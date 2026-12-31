// SPDX-License-Identifier: AGPL-3.0-only

//! Open with: shared-mime-info globs, `mimeapps.list`, `.desktop` Exec
//! expansion, the application lists behind the "Open with" menus, and a
//! detached launch (FOG §Desktop interop).
//!
//! Content sniffing is phase 2 in the spec; here it is only a text-or-binary
//! guess for names no glob matches.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ec_fog_proto::{AppInfo, MAX_APPS};
use rustix::io::Errno;

/// Longest `Name`, `Icon` or id kept in an [`AppInfo`], in bytes.
const MAX_FIELD: usize = 256;
/// Largest `.desktop` file read; larger ones are unusable.
const MAX_DESKTOP: u64 = 256 << 10;
/// Directory entries read per applications directory by [`installed`].
const MAX_SCAN: usize = 4096;

/// XDG base directories, resolved once per request.
#[derive(Debug, Clone, Default)]
pub struct Xdg {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub config_dirs: Vec<PathBuf>,
    pub data_home: PathBuf,
    pub data_dirs: Vec<PathBuf>,
    /// `XDG_CURRENT_DESKTOP`, lowercased, for `$desktop-mimeapps.list`.
    pub desktops: Vec<String>,
    /// Locale names for `Name[locale]`, most specific first.
    pub locales: Vec<String>,
}

impl Xdg {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let one = |var: &str, dflt: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(dflt))
        };
        let many = |var: &str, dflt: &[&str]| {
            let v: Vec<PathBuf> = std::env::var_os(var)
                .map(|s| {
                    std::env::split_paths(&s)
                        .filter(|p| p.is_absolute())
                        .collect()
                })
                .unwrap_or_default();
            if v.is_empty() {
                dflt.iter().map(PathBuf::from).collect()
            } else {
                v
            }
        };
        Self {
            config_home: one("XDG_CONFIG_HOME", ".config"),
            config_dirs: many("XDG_CONFIG_DIRS", &["/etc/xdg"]),
            data_home: one("XDG_DATA_HOME", ".local/share"),
            data_dirs: many("XDG_DATA_DIRS", &["/usr/local/share", "/usr/share"]),
            desktops: std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .split(':')
                .filter(|d| !d.is_empty())
                .map(str::to_lowercase)
                .collect(),
            locales: locales_from_env(),
            home,
        }
    }

    /// `$XDG_DATA_HOME` then `$XDG_DATA_DIRS`.
    fn data(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.data_home).chain(&self.data_dirs)
    }

    /// `mimeapps.list` files, highest precedence first (mime-apps spec).
    fn mimeapps_lists(&self) -> Vec<PathBuf> {
        let dirs = std::iter::once(self.config_home.clone())
            .chain(self.config_dirs.iter().cloned())
            .chain(self.data().map(|d| d.join("applications")));
        let mut out = Vec::new();
        for dir in dirs {
            for d in &self.desktops {
                out.push(dir.join(format!("{d}-mimeapps.list")));
            }
            out.push(dir.join("mimeapps.list"));
        }
        out
    }
}

/// Open `path` (a non-directory) with `app`, else its default handler.
/// `ENOEXEC` means no usable application.
pub fn open(xdg: &Xdg, path: &Path, app: Option<&str>) -> io::Result<()> {
    let entry = match app {
        Some(id) => find_desktop(xdg, id).ok_or(Errno::NOEXEC)?,
        None => {
            let db = Db::load(xdg);
            let mime = db.mime(path);
            db.handlers(xdg, &mime)
                .into_iter()
                .next()
                .ok_or(Errno::NOEXEC)?
                .1
        }
    };
    spawn(command(&entry, &[path])?)
}

/// Launch `app` on `paths` (non-directories, already checked). One launch
/// takes them all when the Exec line has a list code (`%F`, `%U`), else one
/// launch per path. The outcome of each path, in order, is its errno on
/// failure. An unknown or unusable `app` is `ENOEXEC` for the whole request.
pub fn open_with(xdg: &Xdg, paths: &[&Path], app: &str) -> Result<Vec<Result<(), i32>>, Errno> {
    let entry = find_desktop(xdg, app).ok_or(Errno::NOEXEC)?;
    let mut out = Vec::with_capacity(paths.len());
    for group in launch_groups(&entry.exec, paths) {
        let res = command(&entry, &group)
            .and_then(spawn)
            .map_err(|e| e.raw_os_error().unwrap_or(Errno::IO.raw_os_error()));
        out.extend(group.iter().map(|_| res));
    }
    Ok(out)
}

/// `Ok` when `path` exists and is not a directory, else its errno.
pub fn check_file(path: &Path) -> io::Result<()> {
    if fs::metadata(path)?.is_dir() {
        return Err(Errno::ISDIR.into());
    }
    Ok(())
}

// ---- MIME type -------------------------------------------------------------

/// The MIME type of `path` (see [`Db::mime`]).
pub fn mime_type(xdg: &Xdg, path: &Path) -> String {
    Db::load(xdg).mime(path)
}

fn looks_text(b: &[u8]) -> bool {
    if b.contains(&0) {
        return false;
    }
    match std::str::from_utf8(b) {
        Ok(_) => true,
        // A multibyte char cut off by the read is still text.
        Err(e) => e.error_len().is_none(),
    }
}

/// Best `globs2` match: literal names beat patterns, then weight, then the
/// longest pattern. Earlier files win ties.
pub fn glob_match<'a>(files: impl IntoIterator<Item = &'a str>, name: &[u8]) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let mut best: Option<((bool, u32, usize), &str)> = None;
    for line in files.into_iter().flat_map(str::lines) {
        if line.starts_with('#') {
            continue;
        }
        let mut f = line.split(':');
        let (Some(w), Some(mime), Some(glob)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if glob == "__NOGLOBS__" {
            continue;
        }
        let cs = f.next().is_some_and(|fl| fl.split(',').any(|x| x == "cs"));
        let hay: &[u8] = if cs { name } else { &lower };
        let pat = if cs {
            glob.as_bytes().to_vec()
        } else {
            glob.as_bytes().to_ascii_lowercase()
        };
        if !fnmatch(&pat, hay) {
            continue;
        }
        let literal = !glob.contains(['*', '?', '[']);
        let key = (literal, w.parse().unwrap_or(50), glob.len());
        if best.is_none_or(|(k, _)| key > k) {
            best = Some((key, mime));
        }
    }
    best.map(|(_, m)| m.to_string())
}

/// Shell-style glob: `*`, `?`, `[...]` (with `!` negation and ranges).
fn fnmatch(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() {
            match p[pi] {
                b'*' => {
                    star = Some((pi, si));
                    pi += 1;
                    continue;
                }
                b'?' => {
                    pi += 1;
                    si += 1;
                    continue;
                }
                b'[' => {
                    if let Some((ok, len)) = class(&p[pi..], s[si]) {
                        if ok {
                            pi += len;
                            si += 1;
                            continue;
                        }
                    } else if s[si] == b'[' {
                        pi += 1;
                        si += 1;
                        continue;
                    }
                }
                c if c == s[si] => {
                    pi += 1;
                    si += 1;
                    continue;
                }
                _ => {}
            }
        }
        match star {
            Some((sp, ss)) => {
                pi = sp + 1;
                si = ss + 1;
                star = Some((sp, ss + 1));
            }
            None => return false,
        }
    }
    p[pi..].iter().all(|&c| c == b'*')
}

/// Match `c` against the bracket class at the start of `p`; returns whether it
/// matched and the class length, or `None` for an unterminated `[`.
fn class(p: &[u8], c: u8) -> Option<(bool, usize)> {
    let mut i = 1;
    let neg = matches!(p.get(i), Some(b'!' | b'^'));
    if neg {
        i += 1;
    }
    let mut hit = false;
    let mut first = true;
    loop {
        let lo = *p.get(i)?;
        if lo == b']' && !first {
            return Some((hit != neg, i + 1));
        }
        first = false;
        if p.get(i + 1) == Some(&b'-') && p.get(i + 2).is_some_and(|&h| h != b']') {
            hit |= (lo..=p[i + 2]).contains(&c);
            i += 3;
        } else {
            hit |= lo == c;
            i += 1;
        }
    }
}

// ---- Handler resolution -----------------------------------------------------

/// Most handlers [`Db::handlers`] returns for one MIME type.
const MAX_HANDLERS: usize = 64;

/// Shared-mime-info and mimeapps data for one request, read once.
pub struct Db {
    globs: Vec<String>,
    subclasses: Vec<String>,
    lists: Vec<String>,
    caches: Vec<String>,
}

impl Db {
    pub fn load(xdg: &Xdg) -> Self {
        Self {
            globs: xdg
                .data()
                .filter_map(|d| fs::read_to_string(d.join("mime/globs2")).ok())
                .collect(),
            subclasses: xdg
                .data()
                .filter_map(|d| fs::read_to_string(d.join("mime/subclasses")).ok())
                .collect(),
            lists: xdg
                .mimeapps_lists()
                .iter()
                .filter_map(|p| fs::read_to_string(p).ok())
                .collect(),
            caches: xdg
                .data()
                .filter_map(|d| fs::read_to_string(d.join("applications/mimeinfo.cache")).ok())
                .collect(),
        }
    }

    /// The MIME type of `path`: the best shared-mime-info glob, else a text or
    /// binary guess from the first bytes.
    pub fn mime(&self, path: &Path) -> String {
        let name = path.file_name().map(OsStr::as_bytes).unwrap_or_default();
        if let Some(m) = glob_match(self.globs.iter().map(String::as_str), name) {
            return m;
        }
        let mut head = [0u8; 512];
        let n = fs::File::open(path)
            .and_then(|mut f| f.read(&mut head))
            .unwrap_or(0);
        if looks_text(&head[..n]) {
            "text/plain".into()
        } else {
            "application/octet-stream".into()
        }
    }

    /// `mime` and its ancestors from `mime/subclasses`, nearest first. Every
    /// `text/*` falls back to `text/plain`.
    fn lineage(&self, mime: &str) -> Vec<String> {
        let mut out = vec![mime.to_string()];
        let mut i = 0;
        while i < out.len() {
            for line in self.subclasses.iter().flat_map(|s| s.lines()) {
                if let Some((child, parent)) = line.split_once(' ') {
                    if child == out[i] && !out.iter().any(|m| m == parent) {
                        out.push(parent.to_string());
                    }
                }
            }
            i += 1;
        }
        if mime.starts_with("text/") && !out.iter().any(|m| m == "text/plain") {
            out.push("text/plain".into());
        }
        out
    }

    /// Usable handlers for `mime`, best first, each id once (at most
    /// [`MAX_HANDLERS`]). Per type in [`Db::lineage`]: the defaults in
    /// precedence order, then the added associations (a file's removals hide
    /// lower-precedence additions), then `mimeinfo.cache`. Ids that do not
    /// resolve to a `.desktop` file are skipped. Hidden-from-menu entries are
    /// kept, since a default may be hidden yet still open its files; see
    /// [`DesktopEntry::shown`].
    pub fn handlers(&self, xdg: &Xdg, mime: &str) -> Vec<(String, DesktopEntry)> {
        let mut out = Vec::new();
        let mut tried: HashSet<String> = HashSet::new();
        for m in self.lineage(mime) {
            let parsed: Vec<Assoc> = self.lists.iter().map(|t| assoc(t, &m)).collect();
            let mut ids: Vec<String> = parsed
                .iter()
                .flat_map(|a| a.default.iter().cloned())
                .collect();
            let mut removed: HashSet<String> = HashSet::new();
            for a in &parsed {
                removed.extend(a.removed.iter().cloned());
                ids.extend(a.added.iter().filter(|id| !removed.contains(*id)).cloned());
            }
            ids.extend(
                self.caches
                    .iter()
                    .flat_map(|t| assoc(t, &m).added)
                    .filter(|id| !removed.contains(id)),
            );
            for id in ids {
                if out.len() >= MAX_HANDLERS {
                    return out;
                }
                if !tried.insert(id.clone()) {
                    continue;
                }
                if let Some(e) = find_desktop(xdg, &id) {
                    out.push((id, e));
                }
            }
        }
        out
    }
}

/// Parsed `mimeapps.list` or `mimeinfo.cache` groups relevant to one type.
#[derive(Default)]
struct Assoc {
    default: Vec<String>,
    added: Vec<String>,
    removed: Vec<String>,
}

fn assoc(text: &str, mime: &str) -> Assoc {
    let mut a = Assoc::default();
    let mut group = "";
    for line in text.lines().map(str::trim) {
        if let Some(g) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            group = g;
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if k.trim() != mime {
            continue;
        }
        let ids = v.split(';').map(str::trim).filter(|s| !s.is_empty());
        let dest = match group {
            "Default Applications" => &mut a.default,
            "Added Associations" | "MIME Cache" => &mut a.added,
            "Removed Associations" => &mut a.removed,
            _ => continue,
        };
        dest.extend(ids.map(String::from));
    }
    a
}

/// The handler for `mime` (or its nearest ancestor that has one): its
/// desktop id and entry. The first of [`Db::handlers`].
pub fn resolve(xdg: &Xdg, mime: &str) -> Option<(String, DesktopEntry)> {
    Db::load(xdg).handlers(xdg, mime).into_iter().next()
}

/// The fields of a `.desktop` file Fog uses: to launch it, and to list it in
/// the "Open with" menus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopEntry {
    /// `Exec`, string-unescaped; field codes still in place.
    pub exec: String,
    pub terminal: bool,
    /// `Name`, unlocalized.
    pub name: Option<String>,
    /// `Name[locale]` values, at most [`MAX_LOCALES`].
    pub names: Vec<(String, String)>,
    pub icon: Option<String>,
    pub no_display: bool,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
    pub try_exec: Option<String>,
}

/// Most `Name[locale]` values kept from one entry.
const MAX_LOCALES: usize = 64;

impl DesktopEntry {
    /// `None` unless the file is a visible `Type=Application` with `Exec`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut d = Self::default();
        let (mut ty, mut hidden) = (None, false);
        let mut in_main = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_main = line == "[Desktop Entry]";
                continue;
            }
            if !in_main || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "Exec" => d.exec = unescape(v),
                "Type" => ty = Some(v.to_string()),
                "Hidden" => hidden = v == "true",
                "Terminal" => d.terminal = v == "true",
                "Name" => d.name = Some(unescape(v)),
                "Icon" => d.icon = Some(unescape(v)),
                "NoDisplay" => d.no_display = v == "true",
                "OnlyShowIn" => d.only_show_in = semicolons(v),
                "NotShowIn" => d.not_show_in = semicolons(v),
                "TryExec" => d.try_exec = Some(unescape(v)),
                other => {
                    if let Some(loc) = other
                        .strip_prefix("Name[")
                        .and_then(|r| r.strip_suffix(']'))
                    {
                        if d.names.len() < MAX_LOCALES {
                            d.names.push((loc.to_string(), unescape(v)));
                        }
                    }
                }
            }
        }
        (ty.as_deref() == Some("Application") && !hidden && !d.exec.trim().is_empty()).then_some(d)
    }

    /// Whether the "Open with" menus list this entry: not `NoDisplay`,
    /// `OnlyShowIn` names one of the session's desktops, `NotShowIn` names
    /// none of them, and `TryExec` resolves to an executable. Opening a file
    /// by an explicit id does not apply these.
    pub fn shown(&self, xdg: &Xdg) -> bool {
        let here = |names: &[String]| {
            names
                .iter()
                .any(|n| xdg.desktops.iter().any(|d| d.eq_ignore_ascii_case(n)))
        };
        !self.no_display
            && (self.only_show_in.is_empty() || here(&self.only_show_in))
            && !here(&self.not_show_in)
            && self.try_exec.as_deref().is_none_or(try_exec_ok)
    }

    /// The display name for the first of `locales` that has one, else `Name`.
    pub fn localized_name(&self, locales: &[String]) -> Option<&str> {
        locales
            .iter()
            .find_map(|l| {
                self.names
                    .iter()
                    .find(|(k, _)| k == l)
                    .and_then(|(_, v)| nonempty(v))
            })
            .or_else(|| self.name.as_deref().and_then(nonempty))
    }
}

/// `s` unless it is blank.
fn nonempty(s: &str) -> Option<&str> {
    (!s.trim().is_empty()).then_some(s)
}

fn semicolons(v: &str) -> Vec<String> {
    v.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// `TryExec`: an absolute path that is executable, or a name on `PATH`.
fn try_exec_ok(t: &str) -> bool {
    if t.starts_with('/') {
        is_exec(Path::new(t))
    } else {
        which(t).is_some()
    }
}

/// Locale names for `Name[...]`, most specific first, from the first of
/// `LC_ALL`, `LC_MESSAGES` and `LANG` that is set.
fn locales_from_env() -> Vec<String> {
    let raw = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default();
    locale_candidates(&raw)
}

/// `lang[_COUNTRY][.ENCODING][@MODIFIER]` to the names a desktop file may use.
fn locale_candidates(raw: &str) -> Vec<String> {
    let (head, modifier) = match raw.split_once('@') {
        Some((h, m)) => (h, Some(m)),
        None => (raw, None),
    };
    let head = head.split('.').next().unwrap_or("");
    let (lang, country) = match head.split_once('_') {
        Some((l, c)) => (l, Some(c)),
        None => (head, None),
    };
    if lang.is_empty() || lang == "C" || lang == "POSIX" {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(c) = country {
        if let Some(m) = modifier {
            out.push(format!("{lang}_{c}@{m}"));
        }
        out.push(format!("{lang}_{c}"));
    }
    if let Some(m) = modifier {
        out.push(format!("{lang}@{m}"));
    }
    out.push(lang.to_string());
    out
}

/// Desktop entry string unescaping: `\s \n \t \r \\`.
fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Load `id` from `$XDG_DATA_HOME/applications` then `$XDG_DATA_DIRS`: the
/// first file of that name decides. Ids that could escape the applications
/// directory are refused.
pub fn find_desktop(xdg: &Xdg, id: &str) -> Option<DesktopEntry> {
    if !valid_id(id) {
        return None;
    }
    xdg.data()
        .find_map(|d| {
            let p = d.join("applications").join(id);
            fs::metadata(&p).is_ok().then(|| read_desktop(&p))
        })
        .flatten()
        .and_then(|t| DesktopEntry::parse(&t))
}

fn valid_id(id: &str) -> bool {
    id.ends_with(".desktop") && !id.starts_with('.') && !id.contains('/')
}

/// A desktop file's text, at most [`MAX_DESKTOP`] bytes and valid UTF-8.
fn read_desktop(p: &Path) -> Option<String> {
    let mut s = String::new();
    fs::File::open(p)
        .ok()?
        .take(MAX_DESKTOP + 1)
        .read_to_string(&mut s)
        .ok()?;
    (s.len() as u64 <= MAX_DESKTOP).then_some(s)
}

/// Every visible installed application, one per desktop id, sorted by display
/// name then id, at most [`MAX_APPS`]. Per applications directory, at most
/// [`MAX_SCAN`] entries are read. As in [`find_desktop`], the first file of a
/// name decides, even when it is hidden.
pub fn installed(xdg: &Xdg) -> Vec<AppInfo> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut apps: Vec<AppInfo> = Vec::new();
    for dir in xdg.data().map(|d| d.join("applications")) {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.take(MAX_SCAN).flatten() {
            let Ok(id) = ent.file_name().into_string() else {
                continue;
            };
            if !valid_id(&id) || !seen.insert(id.clone()) {
                continue;
            }
            let Some(e) = read_desktop(&ent.path())
                .as_deref()
                .and_then(DesktopEntry::parse)
            else {
                continue;
            };
            if e.shown(xdg) {
                apps.push(app_info(&id, &e, &xdg.locales));
            }
        }
    }
    apps.sort_by_key(|a| (a.name.to_lowercase(), a.id.clone()));
    apps.truncate(MAX_APPS);
    apps
}

/// Applications that can open every path in `paths` (non-directories, already
/// checked), filtered as [`installed`] is. Default first: an application ranks
/// by how many of the paths name it as their own default, and ties keep the
/// order of the first path's handlers. Empty when none opens them all.
pub fn apps_for(xdg: &Xdg, paths: &[&Path]) -> Vec<AppInfo> {
    let db = Db::load(xdg);
    let mut per: Vec<Vec<(String, DesktopEntry)>> = Vec::with_capacity(paths.len());
    let mut defaults: HashMap<String, usize> = HashMap::new();
    for p in paths {
        let all = db.handlers(xdg, &db.mime(p));
        if let Some((id, _)) = all.first() {
            *defaults.entry(id.clone()).or_default() += 1;
        }
        per.push(all.into_iter().filter(|(_, e)| e.shown(xdg)).collect());
    }
    let Some((first, rest)) = per.split_first() else {
        return Vec::new();
    };
    let mut ids: Vec<String> = first.iter().map(|(id, _)| id.clone()).collect();
    for other in rest {
        let have: HashSet<&str> = other.iter().map(|(id, _)| id.as_str()).collect();
        ids.retain(|id| have.contains(id.as_str()));
    }
    ids.sort_by_key(|id| Reverse(defaults.get(id).copied().unwrap_or(0)));
    let entries: HashMap<&str, &DesktopEntry> = per
        .iter()
        .flatten()
        .map(|(id, e)| (id.as_str(), e))
        .collect();
    ids.iter()
        .filter_map(|id| {
            entries
                .get(id.as_str())
                .map(|e| app_info(id, e, &xdg.locales))
        })
        .take(MAX_APPS)
        .collect()
}

fn app_info(id: &str, e: &DesktopEntry, locales: &[String]) -> AppInfo {
    let name = e.localized_name(locales).map_or_else(
        || id.trim_end_matches(".desktop").to_string(),
        str::to_string,
    );
    AppInfo {
        id: clip(id.to_string()),
        name: clip(name),
        icon: clip(e.icon.as_deref().unwrap_or("").to_string()),
    }
}

/// `s` cut to [`MAX_FIELD`] bytes on a character boundary.
fn clip(mut s: String) -> String {
    if s.len() > MAX_FIELD {
        let mut end = MAX_FIELD;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

// ---- Exec expansion and launch ----------------------------------------------

/// Split `exec` per the desktop entry quoting rules and expand field codes
/// for one local file: `%f %F` to the path, `%u %U` to its `file://` URI,
/// `%%` to `%`; `%i %c %k` and the deprecated codes are dropped. With no
/// file code the path is appended.
pub fn expand_exec(exec: &str, path: &Path) -> io::Result<Vec<OsString>> {
    expand_argv(exec, &[path])
}

/// [`expand_exec`] for `files`. A `%F` or `%U` standing alone as an argument
/// becomes every file (one argument each); inside a longer argument it is
/// the first file, as `%f` and `%u` are.
fn expand_argv(exec: &str, files: &[&Path]) -> io::Result<Vec<OsString>> {
    let Some(first) = files.first() else {
        return Err(Errno::NOEXEC.into());
    };
    let file = first.as_os_str().as_bytes();
    let uri = file_uri(file);
    let mut used = false;
    let mut argv = Vec::new();
    for tok in split_exec(exec).ok_or(Errno::NOEXEC)? {
        let t = tok.as_bytes();
        if matches!(t, b"%i" | b"%c" | b"%k") {
            continue;
        }
        if files.len() > 1 && matches!(t, b"%F" | b"%U") {
            for f in files {
                argv.push(if t == b"%F" {
                    f.as_os_str().to_owned()
                } else {
                    file_uri(f.as_os_str().as_bytes()).into()
                });
            }
            used = true;
            continue;
        }
        let mut out = Vec::with_capacity(t.len());
        let mut i = 0;
        while i < t.len() {
            if t[i] != b'%' || i + 1 == t.len() {
                out.push(t[i]);
                i += 1;
                continue;
            }
            match t[i + 1] {
                b'f' | b'F' => {
                    out.extend_from_slice(file);
                    used = true;
                }
                b'u' | b'U' => {
                    out.extend_from_slice(uri.as_bytes());
                    used = true;
                }
                b'%' => out.push(b'%'),
                _ => {}
            }
            i += 2;
        }
        // A token that was only a dropped code vanishes.
        if !out.is_empty() || t.is_empty() {
            argv.push(OsString::from_vec(out));
        }
    }
    if argv.is_empty() {
        return Err(Errno::NOEXEC.into());
    }
    if !used {
        argv.push(first.as_os_str().to_owned());
    }
    Ok(argv)
}

/// The paths each launch of `exec` takes: all of them in one launch when the
/// Exec line has a list code, else one launch per path.
fn launch_groups<'a>(exec: &str, paths: &[&'a Path]) -> Vec<Vec<&'a Path>> {
    if paths.len() > 1 && takes_list(exec) {
        vec![paths.to_vec()]
    } else {
        paths.iter().map(|p| vec![*p]).collect()
    }
}

/// Whether some argument of `exec` has a `%F` or `%U` code.
fn takes_list(exec: &str) -> bool {
    split_exec(exec).is_some_and(|toks| {
        toks.iter().any(|t| {
            let b = t.as_bytes();
            let mut i = 0;
            while i + 1 < b.len() {
                if b[i] == b'%' {
                    if matches!(b[i + 1], b'F' | b'U') {
                        return true;
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            false
        })
    })
}

/// The argv for `entry` on `files`, with the terminal in front when the entry
/// asks for one.
fn command(entry: &DesktopEntry, files: &[&Path]) -> io::Result<Vec<OsString>> {
    let mut argv = expand_argv(&entry.exec, files)?;
    if entry.terminal {
        let term = ["xdg-terminal-exec", "foot"]
            .into_iter()
            .find_map(which)
            .ok_or(Errno::NOEXEC)?;
        argv.insert(0, term.into_os_string());
    }
    Ok(argv)
}

/// Tokenize an `Exec` value. Double quotes group; inside them `\` escapes
/// the next char. `None` for an unterminated quote.
fn split_exec(exec: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut have) = (false, false);
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                quoted = !quoted;
                have = true;
            }
            '\\' if quoted => cur.push(it.next()?),
            c if c.is_whitespace() && !quoted => {
                if have {
                    out.push(std::mem::take(&mut cur));
                    have = false;
                }
            }
            c => {
                cur.push(c);
                have = true;
            }
        }
    }
    if quoted {
        return None;
    }
    if have {
        out.push(cur);
    }
    Some(out)
}

/// `file://` URI with everything outside RFC 3986 unreserved and `/`
/// percent-encoded.
pub fn file_uri(path: &[u8]) -> String {
    let mut s = String::from("file://");
    for &b in path {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// An executable named `name` on `PATH`.
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| is_exec(p))
}

/// A regular file with an execute bit.
fn is_exec(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Launch `argv` outside ec-fogd's service cgroup: in a transient user scope
/// when a systemd user manager is running, else in a new session. stdio is
/// /dev/null and no ec-fogd descriptor survives exec. The child is reaped on a
/// detached thread.
fn spawn(mut argv: Vec<OsString>) -> io::Result<()> {
    let manager = std::env::var_os("XDG_RUNTIME_DIR")
        .is_some_and(|d| Path::new(&d).join("systemd/private").exists());
    if let Some(run) = which("systemd-run").filter(|_| manager) {
        let pre = [
            run.into_os_string(),
            "--user".into(),
            "--scope".into(),
            "--collect".into(),
            "--quiet".into(),
            "--".into(),
        ];
        argv.splice(0..0, pre);
    }
    cloexec_all();
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and touches no Rust state.
    unsafe {
        cmd.pre_exec(|| {
            rustix::process::setsid()?;
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Mark every descriptor above stderr close-on-exec. std and tokio open
/// theirs with `O_CLOEXEC` already; this covers inherited ones, such as a
/// socket-activation fd.
fn cloexec_all() {
    let Ok(dir) = fs::read_dir("/proc/self/fd") else {
        return;
    };
    let fds: Vec<i32> = dir
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&fd| fd > 2)
        .collect();
    for fd in fds {
        // SAFETY: fcntl on a possibly stale number only fails with EBADF.
        let fd = unsafe { rustix::fd::BorrowedFd::borrow_raw(fd) };
        if let Ok(fl) = rustix::io::fcntl_getfd(fd) {
            let _ = rustix::io::fcntl_setfd(fd, fl | rustix::io::FdFlags::CLOEXEC);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xdg(root: &Path) -> Xdg {
        Xdg {
            home: root.join("home"),
            config_home: root.join("config"),
            config_dirs: vec![root.join("etc")],
            data_home: root.join("data"),
            data_dirs: vec![root.join("usr")],
            desktops: vec!["abyss".into()],
            locales: Vec::new(),
        }
    }

    fn put(p: &Path, text: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn app(id: &str, dir: &Path) {
        put(
            &dir.join("applications").join(id),
            &format!("[Desktop Entry]\nType=Application\nName={id}\nExec={id} %f\n"),
        );
    }

    fn resolved(x: &Xdg, mime: &str) -> Option<String> {
        resolve(x, mime).map(|(id, _)| id)
    }

    #[test]
    fn mimeapps_precedence() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        for id in [
            "cache.desktop",
            "sys.desktop",
            "user.desktop",
            "added.desktop",
            "de.desktop",
        ] {
            app(id, &x.data_dirs[0]);
        }
        let cache = x.data_dirs[0].join("applications/mimeinfo.cache");
        put(&cache, "[MIME Cache]\ntext/plain=cache.desktop;\n");
        assert_eq!(resolved(&x, "text/plain").as_deref(), Some("cache.desktop"));

        // Added Associations beat mimeinfo.cache.
        put(
            &x.config_dirs[0].join("mimeapps.list"),
            "[Added Associations]\ntext/plain=added.desktop;\n",
        );
        assert_eq!(resolved(&x, "text/plain").as_deref(), Some("added.desktop"));

        // A default anywhere beats every added association.
        put(
            &x.data_dirs[0].join("applications/mimeapps.list"),
            "[Default Applications]\ntext/plain=sys.desktop\n",
        );
        assert_eq!(resolved(&x, "text/plain").as_deref(), Some("sys.desktop"));

        // XDG_CONFIG_HOME beats the data dirs; a missing app is skipped.
        put(
            &x.config_home.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=gone.desktop;user.desktop;\n",
        );
        assert_eq!(resolved(&x, "text/plain").as_deref(), Some("user.desktop"));

        // $desktop-mimeapps.list beats plain mimeapps.list in the same dir.
        put(
            &x.config_home.join("abyss-mimeapps.list"),
            "[Default Applications]\ntext/plain=de.desktop\n",
        );
        assert_eq!(resolved(&x, "text/plain").as_deref(), Some("de.desktop"));
    }

    #[test]
    fn removed_hides_lower_associations() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        app("a.desktop", &x.data_home);
        app("b.desktop", &x.data_home);
        put(
            &x.config_home.join("mimeapps.list"),
            "[Removed Associations]\nimage/png=a.desktop;\n",
        );
        put(
            &x.data_dirs[0].join("applications/mimeinfo.cache"),
            "[MIME Cache]\nimage/png=a.desktop;b.desktop;\n",
        );
        assert_eq!(resolved(&x, "image/png").as_deref(), Some("b.desktop"));
    }

    #[test]
    fn falls_back_to_parent_type() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        app("ed.desktop", &x.data_home);
        put(
            &x.data_dirs[0].join("mime/subclasses"),
            "text/x-rust text/plain\n",
        );
        put(
            &x.config_home.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=ed.desktop\n",
        );
        assert_eq!(resolved(&x, "text/x-rust").as_deref(), Some("ed.desktop"));
        assert_eq!(resolved(&x, "text/x-other").as_deref(), Some("ed.desktop"));
        assert_eq!(resolved(&x, "image/png"), None);
    }

    #[test]
    fn desktop_entry_parse() {
        let e = DesktopEntry::parse(
            "# c\n[Desktop Entry]\nType=Application\nName[de]=X\nExec=foo\\sbar %U\nTerminal=true\n\
             [Desktop Action new]\nExec=other\n",
        )
        .unwrap();
        assert_eq!(e.exec, "foo bar %U");
        assert!(e.terminal);
        assert!(DesktopEntry::parse("[Desktop Entry]\nType=Link\nExec=x\n").is_none());
        assert!(
            DesktopEntry::parse("[Desktop Entry]\nType=Application\nHidden=true\nExec=x\n")
                .is_none()
        );
        assert!(DesktopEntry::parse("[Desktop Entry]\nType=Application\n").is_none());
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        assert!(find_desktop(&x, "../../etc/passwd").is_none());
        assert!(find_desktop(&x, "a/b.desktop").is_none());
    }

    fn argv(exec: &str, path: &[u8]) -> Vec<Vec<u8>> {
        expand_exec(exec, Path::new(OsStr::from_bytes(path)))
            .unwrap()
            .into_iter()
            .map(OsString::into_vec)
            .collect()
    }

    #[test]
    fn exec_field_codes() {
        let v = |xs: &[&[u8]]| xs.iter().map(|x| x.to_vec()).collect::<Vec<_>>();
        assert_eq!(argv("micro %f", b"/a b"), v(&[b"micro", b"/a b"]));
        assert_eq!(argv("mpv -- %F", b"/x"), v(&[b"mpv", b"--", b"/x"]));
        assert_eq!(
            argv("firefox %u", b"/a b/\xff.html"),
            v(&[b"firefox", b"file:///a%20b/%FF.html"])
        );
        assert_eq!(argv("app %U", b"/x"), v(&[b"app", b"file:///x"]));
        assert_eq!(
            argv("app %i %c %k --name=%c %f", b"/x"),
            v(&[b"app", b"--name=", b"/x"])
        );
        assert_eq!(argv("app 100%% %f", b"/x"), v(&[b"app", b"100%", b"/x"]));
        assert_eq!(argv("app --file=%f", b"/x"), v(&[b"app", b"--file=/x"]));
        // No file code: the path is appended.
        assert_eq!(argv("viewer", b"/x"), v(&[b"viewer", b"/x"]));
        assert_eq!(
            argv(r#""/opt/my app/run" "a \"q\" \\ b" %f"#, b"/x"),
            v(&[b"/opt/my app/run", br#"a "q" \ b"#, b"/x"])
        );
        assert_eq!(
            argv(r#"sh -c "" %f"#, b"/x"),
            v(&[b"sh", b"-c", b"", b"/x"])
        );
        assert!(expand_exec("app \"open", Path::new("/x")).is_err());
        assert!(expand_exec("%i", Path::new("/x")).is_err());
    }

    #[test]
    fn globs() {
        let g = "# c\n50:text/plain:*.txt\n50:text/x-c++src:*.C:cs\n50:text/x-csrc:*.c\n\
                 80:application/x-compressed-tar:*.tar.gz\n50:application/gzip:*.gz\n\
                 10:text/x-makefile:makefile\n50:text/x-makefile:Makefile\n60:image/x-z:*.[ab]z\n";
        let m = |n: &[u8]| glob_match([g], n);
        assert_eq!(m(b"a.TXT").as_deref(), Some("text/plain"));
        assert_eq!(m(b"a.C").as_deref(), Some("text/x-c++src"));
        assert_eq!(m(b"a.c").as_deref(), Some("text/x-csrc"));
        assert_eq!(
            m(b"x.tar.gz").as_deref(),
            Some("application/x-compressed-tar")
        );
        assert_eq!(m(b"x.gz").as_deref(), Some("application/gzip"));
        // Literal beats a heavier pattern.
        assert_eq!(m(b"Makefile").as_deref(), Some("text/x-makefile"));
        assert_eq!(m(b"q.bz").as_deref(), Some("image/x-z"));
        assert_eq!(m(b"q.cz"), None);
        assert!(fnmatch(b"[!a]*", b"bc"));
        assert!(!fnmatch(b"[!a]*", b"ac"));
        assert!(fnmatch(b"*.[0-9]", b"x.7"));
    }

    #[test]
    fn mime_type_sniffs_unknown_names() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        put(
            &x.data_dirs[0].join("mime/globs2"),
            "50:text/markdown:*.md\n",
        );
        let md = t.path().join("r.md");
        let txt = t.path().join("README");
        let bin = t.path().join("blob");
        fs::write(&md, b"\0").unwrap();
        fs::write(&txt, "héllo").unwrap();
        fs::write(&bin, b"\x7fELF\0\0").unwrap();
        assert_eq!(mime_type(&x, &md), "text/markdown");
        assert_eq!(mime_type(&x, &txt), "text/plain");
        assert_eq!(mime_type(&x, &bin), "application/octet-stream");
    }

    /// A `.desktop` file with `Name` and `Icon` set from `name`, plus `extra`
    /// lines in its main group.
    fn entry(name: &str, extra: &str) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={name} %F\nIcon=ic-{name}\n{extra}\n"
        )
    }

    fn ids(apps: &[AppInfo]) -> Vec<&str> {
        apps.iter().map(|a| a.id.as_str()).collect()
    }

    #[test]
    fn apps_for_is_default_first_and_must_open_all() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        put(
            &x.data_dirs[0].join("mime/globs2"),
            "50:text/plain:*.txt\n50:image/png:*.png\n",
        );
        for id in ["a", "b", "c"] {
            put(
                &x.data_dirs[0]
                    .join("applications")
                    .join(format!("{id}.desktop")),
                &entry(id, ""),
            );
        }
        put(
            &x.config_home.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=b.desktop\n\
             [Added Associations]\ntext/plain=a.desktop;c.desktop;\nimage/png=c.desktop;b.desktop;\n",
        );
        let (x1, x2, png) = (
            t.path().join("x.txt"),
            t.path().join("y.txt"),
            t.path().join("z.png"),
        );
        for f in [&x1, &x2, &png] {
            fs::write(f, b"hi").unwrap();
        }
        assert_eq!(
            ids(&apps_for(&x, &[&x1, &x2])),
            ["b.desktop", "a.desktop", "c.desktop"]
        );
        // The first path's handler order breaks ties in the defaults count.
        assert_eq!(ids(&apps_for(&x, &[&png, &x1])), ["c.desktop", "b.desktop"]);
        assert_eq!(ids(&apps_for(&x, &[&x1, &png])), ["b.desktop", "c.desktop"]);
        // A default shared by most of the selection ranks first.
        assert_eq!(
            ids(&apps_for(&x, &[&png, &x1, &x2])),
            ["b.desktop", "c.desktop"]
        );
        assert!(apps_for(&x, &[]).is_empty());
    }

    #[test]
    fn menus_hide_nodisplay_tryexec_and_show_in() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        let apps = x.data_dirs[0].join("applications");
        put(&apps.join("a.desktop"), &entry("a", ""));
        put(&apps.join("b.desktop"), &entry("b", ""));
        put(&apps.join("c.desktop"), &entry("c", ""));
        put(&apps.join("nod.desktop"), &entry("nod", "NoDisplay=true\n"));
        put(
            &apps.join("gone.desktop"),
            &entry("gone", "TryExec=/nonexistent/fog-test-binary\n"),
        );
        put(&apps.join("sh.desktop"), &entry("sh", "TryExec=/bin/sh\n"));
        put(
            &apps.join("gnome.desktop"),
            &entry("gnome", "OnlyShowIn=GNOME;\n"),
        );
        put(
            &apps.join("kde.desktop"),
            &entry("kde", "NotShowIn=abyss;\n"),
        );
        put(&apps.join("hid.desktop"), &entry("hid", "Hidden=true\n"));
        // A hidden file shadows a visible one of the same id in a later dir.
        put(
            &x.data_home.join("applications/sh.desktop"),
            &entry("sh", "Hidden=true\n"),
        );
        put(
            &x.config_home.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=b.desktop\n\
             [Added Associations]\ntext/plain=a.desktop;nod.desktop;gone.desktop;gnome.desktop;kde.desktop;hid.desktop;sh.desktop;c.desktop;\n",
        );
        put(&x.data_dirs[0].join("mime/globs2"), "50:text/plain:*.txt\n");
        let f = t.path().join("x.txt");
        fs::write(&f, b"hi").unwrap();

        // Menus: the default and the associations that are visible.
        assert_eq!(
            ids(&apps_for(&x, &[&f])),
            ["b.desktop", "a.desktop", "c.desktop"]
        );
        // Installed: visible apps only, sorted by name; `sh` is shadowed.
        let inst = installed(&x);
        assert_eq!(ids(&inst), ["a.desktop", "b.desktop", "c.desktop"]);
        // Opening by explicit id still accepts a NoDisplay entry.
        assert!(find_desktop(&x, "nod.desktop").is_some());
        assert!(find_desktop(&x, "sh.desktop").is_none());
    }

    #[test]
    fn installed_uses_localized_names_and_icons() {
        let t = tempfile::tempdir().unwrap();
        let mut x = xdg(t.path());
        x.locales = locale_candidates("de_DE.UTF-8");
        let apps = x.data_dirs[0].join("applications");
        put(&apps.join("bee.desktop"), &entry("bee", "Name[de]=Biene\n"));
        put(&apps.join("ant.desktop"), &entry("ant", ""));
        put(
            &apps.join("bare.desktop"),
            "[Desktop Entry]\nType=Application\nExec=bare\n",
        );
        let inst = installed(&x);
        let bee = inst.iter().find(|a| a.id == "bee.desktop").unwrap();
        assert_eq!((bee.name.as_str(), bee.icon.as_str()), ("Biene", "ic-bee"));
        let bare = inst.iter().find(|a| a.id == "bare.desktop").unwrap();
        // No Name: the id stands in; no Icon: empty.
        assert_eq!((bare.name.as_str(), bare.icon.as_str()), ("bare", ""));
        assert_eq!(ids(&inst), ["ant.desktop", "bare.desktop", "bee.desktop"]);
    }

    #[test]
    fn locale_names_most_specific_first() {
        assert_eq!(
            locale_candidates("de_DE.UTF-8@euro"),
            ["de_DE@euro", "de_DE", "de@euro", "de"]
        );
        assert_eq!(locale_candidates("fr.UTF-8"), ["fr"]);
        assert!(locale_candidates("C").is_empty());
        assert!(locale_candidates("POSIX").is_empty());
    }

    #[test]
    fn list_codes_launch_once() {
        let (a, b) = (Path::new("/x a"), Path::new("/y"));
        assert_eq!(launch_groups("viewer %F", &[a, b]), vec![vec![a, b]]);
        assert_eq!(launch_groups("viewer %U", &[a, b]), vec![vec![a, b]]);
        assert_eq!(launch_groups("viewer %f", &[a, b]), vec![vec![a], vec![b]]);
        assert_eq!(launch_groups("viewer", &[a, b]), vec![vec![a], vec![b]]);
        assert_eq!(launch_groups("viewer %F", &[a]), vec![vec![a]]);
        // `%%F` is a literal, not a list code.
        assert!(!takes_list("viewer %%F"));
        let argv = |exec: &str, files: &[&Path]| -> Vec<Vec<u8>> {
            expand_argv(exec, files)
                .unwrap()
                .into_iter()
                .map(OsString::into_vec)
                .collect()
        };
        assert_eq!(
            argv("viewer %F --x %%F", &[a, b]),
            [&b"viewer"[..], b"/x a", b"/y", b"--x", b"%F"]
        );
        assert_eq!(
            argv("viewer %U", &[a, b]),
            [&b"viewer"[..], b"file:///x%20a", b"file:///y"]
        );
    }

    #[test]
    fn open_with_refuses_unknown_apps_without_spawning() {
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        let f = t.path().join("x.txt");
        fs::write(&f, b"hi").unwrap();
        assert_eq!(
            open_with(&x, &[&f], "nope.desktop").unwrap_err(),
            Errno::NOEXEC
        );
        assert_eq!(
            open_with(&x, &[&f], "../x.desktop").unwrap_err(),
            Errno::NOEXEC
        );
        assert!(check_file(t.path()).is_err());
        assert!(check_file(&f).is_ok());
    }

    #[test]
    fn desktop_entry_listing_fields() {
        let e = DesktopEntry::parse(
            "[Desktop Entry]\nType=Application\nName=Micro\nName[de]=Mikro\nIcon=micro\n\
             Exec=micro %F\nNoDisplay=true\nOnlyShowIn=GNOME;KDE;\nTryExec=micro\n",
        )
        .unwrap();
        assert_eq!(e.name.as_deref(), Some("Micro"));
        assert_eq!(e.icon.as_deref(), Some("micro"));
        assert_eq!(e.only_show_in, ["GNOME", "KDE"]);
        assert!(e.no_display);
        assert_eq!(e.localized_name(&["de".into()]), Some("Mikro"));
        assert_eq!(e.localized_name(&["fr".into()]), Some("Micro"));
        let t = tempfile::tempdir().unwrap();
        let x = xdg(t.path());
        assert!(!e.shown(&x));
        let plain = DesktopEntry::parse(&entry("p", "")).unwrap();
        assert!(plain.shown(&x));
        let only = DesktopEntry::parse(&entry("p", "OnlyShowIn=GNOME;\n")).unwrap();
        assert!(!only.shown(&x));
        let mut x2 = xdg(t.path());
        x2.desktops = vec!["gnome".into()];
        assert!(only.shown(&x2));
        assert!(!try_exec_ok("/nonexistent/fog-test-binary"));
        assert!(try_exec_ok("/bin/sh"));
    }

    #[test]
    fn open_with_launches_one_process_for_list_codes() {
        let t = tempfile::tempdir().unwrap();
        let mut x = xdg(t.path());
        x.data_dirs = vec![t.path().join("usr")];
        put(
            &x.data_dirs[0].join("applications/true.desktop"),
            "[Desktop Entry]\nType=Application\nName=true\nExec=/bin/true %F\n",
        );
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        fs::write(&a, b"x").unwrap();
        fs::write(&b, b"x").unwrap();
        let res = open_with(&x, &[&a, &b], "true.desktop").unwrap();
        assert_eq!(res, [Ok(()), Ok(())]);
    }
}
