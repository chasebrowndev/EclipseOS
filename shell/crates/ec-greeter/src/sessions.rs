// SPDX-License-Identifier: AGPL-3.0-only
//! The sessions the greeter may start (ADR 0126, amendment 2026-12-04). **TCB-adjacent.**
//!
//! A session's launch command comes from exactly one place: a desktop file in
//! [`SESSIONS_DIR`] that root owns and nobody else can write. Not the layout file,
//! not the settings, not the UI, not the environment. Every file, the directory
//! and the command it names are checked, and an entry that fails any check is
//! dropped whole (fail closed). Names are text from a file, so they go through
//! `ec_glance::clean` like any device text.
//!
//! The parser is strict and small on purpose: a `[Desktop Entry]` group, `Key=value`
//! lines, no escapes, no field codes, no arguments. Anything it does not
//! understand refuses the entry.

use std::fs::{self, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// Where the installed sessions are listed. Root-owned, world-readable.
pub const SESSIONS_DIR: &str = "/usr/share/wayland-sessions";
/// The owner every trusted path must have.
pub const ROOT_UID: u32 = 0;
/// A desktop file larger than this is refused (bytes).
pub const MAX_SESSION_FILE: u64 = 4096;
/// The most sessions offered. Entries past this are not read.
pub const MAX_SESSIONS: usize = 16;
/// The most directory entries looked at. Anything past this is not read.
pub const MAX_DIR_ENTRIES: usize = 64;
/// A longest accepted Exec path, in bytes.
const MAX_EXEC: usize = 255;
/// A longest accepted file name (the session id), in bytes.
const MAX_ID: usize = 128;
const ENTRY_GROUP: &str = "Desktop Entry";

/// A session the greeter may start. `exec` is the command greetd runs; it stays in
/// the backend and never reaches the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// The desktop file's name, e.g. `abyss.desktop`. The only handle the UI has.
    pub id: String,
    /// The display name, cleaned of control characters and capped in length.
    pub name: String,
    /// The absolute path of the command, with no arguments.
    pub exec: String,
}

/// The facts of a file the trust rule reads. Built from metadata, so tests can
/// state any owner and mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub uid: u32,
    pub mode: u32,
    pub len: u64,
    pub regular: bool,
}

fn facts(md: &Metadata) -> Facts {
    Facts {
        uid: md.uid(),
        mode: md.mode(),
        len: md.len(),
        regular: md.is_file(),
    }
}

/// A regular file that `owner` owns and that neither group nor others can write.
pub fn trusted(f: Facts, owner: u32) -> bool {
    f.regular && f.uid == owner && f.mode & 0o022 == 0
}

/// A trusted file that someone may also run.
pub fn runnable(f: Facts, owner: u32) -> bool {
    trusted(f, owner) && f.mode & 0o111 != 0
}

/// A directory that `owner` owns and that group and others cannot write.
fn trusted_dir(md: &Metadata, owner: u32) -> bool {
    md.is_dir() && md.uid() == owner && md.mode() & 0o022 == 0
}

/// The Exec value, syntax only: one absolute path, no arguments, no field codes
/// (`%f`), no shell metacharacters, no `.` or `..` parts. Greetd runs it without
/// a shell, so this is defence in depth, not the only guard.
pub fn valid_exec(exec: &str) -> bool {
    if exec.is_empty() || exec.len() > MAX_EXEC || !exec.starts_with('/') || exec.ends_with('/') {
        return false;
    }
    let plain = exec
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'+'));
    plain
        && exec
            .split('/')
            .skip(1)
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// What a desktop file says, after the strict parse and before the file-system checks.
#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub exec: String,
}

/// Set a key once; a repeat refuses the whole file.
fn once<'a>(slot: &mut Option<&'a str>, value: &'a str) -> Option<()> {
    if slot.is_some() {
        return None;
    }
    *slot = Some(value);
    Some(())
}

/// The strict parse. `None` refuses the file: a bad line, a repeated key, a
/// missing or wrong `Type`, `Hidden=true`, `NoDisplay=true`, no usable `Name`,
/// or an `Exec` that is not a plain absolute path. Keys in other groups are read
/// as nothing (`[Desktop Action ...]` is not used here).
pub fn parse(text: &str) -> Option<Entry> {
    if text.len() as u64 > MAX_SESSION_FILE || text.chars().any(|c| c.is_control() && c != '\n') {
        return None;
    }
    let mut group: Option<&str> = None;
    let mut seen_entry = false;
    let (mut kind, mut name, mut exec, mut hidden, mut no_display) = (None, None, None, None, None);
    for line in text.split('\n') {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if header == ENTRY_GROUP {
                if seen_entry {
                    return None;
                }
                seen_entry = true;
            }
            group = Some(header);
            continue;
        }
        if group != Some(ENTRY_GROUP) {
            continue;
        }
        let (key, value) = line.split_once('=')?;
        // A localised key (`Name[de]`) is not one we read.
        if key.contains('[') {
            continue;
        }
        if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || key.is_empty() {
            return None;
        }
        match key {
            "Type" => once(&mut kind, value)?,
            "Name" => once(&mut name, value)?,
            "Exec" => once(&mut exec, value)?,
            "Hidden" => once(&mut hidden, value)?,
            "NoDisplay" => once(&mut no_display, value)?,
            _ => {}
        }
    }
    if !seen_entry || kind != Some("Application") {
        return None;
    }
    for flag in [hidden, no_display].into_iter().flatten() {
        match flag {
            "true" => return None,
            "false" => {}
            _ => return None,
        }
    }
    let name = ec_glance::clean(name?);
    if name.is_empty() {
        return None;
    }
    let exec = exec?;
    if !valid_exec(exec) {
        return None;
    }
    Some(Entry {
        name,
        exec: exec.to_owned(),
    })
}

/// A file name the greeter reads: `*.desktop`, plain characters, no leading dot.
fn is_id(name: &str) -> bool {
    name.len() <= MAX_ID
        && name.ends_with(".desktop")
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Load one session from `dir` with the trust rule for `owner`. The file is
/// opened without following links and checked on its own descriptor, so a file
/// swapped between the look and the open is refused.
fn load(dir: &Path, id: &str, owner: u32) -> Option<Session> {
    let path = dir.join(id);
    let before = fs::symlink_metadata(&path).ok()?;
    if !trusted(facts(&before), owner) || before.len() > MAX_SESSION_FILE {
        return None;
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .ok()?;
    let opened = file.metadata().ok()?;
    if opened.dev() != before.dev()
        || opened.ino() != before.ino()
        || !trusted(facts(&opened), owner)
        || opened.len() > MAX_SESSION_FILE
    {
        return None;
    }
    let mut text = String::new();
    file.by_ref()
        .take(MAX_SESSION_FILE + 1)
        .read_to_string(&mut text)
        .ok()?;
    let entry = parse(&text)?;
    // The command that will run: its own file must be root's and runnable, and so
    // must the directory it sits in, or someone could swap the file after this check.
    // Followed, since /usr/bin links are normal; the facts of what is reached count.
    let target = fs::metadata(&entry.exec).ok()?;
    if !runnable(facts(&target), owner) {
        return None;
    }
    let parent = Path::new(&entry.exec).parent()?;
    if !trusted_dir(&fs::metadata(parent).ok()?, owner) {
        return None;
    }
    Some(Session {
        id: id.to_owned(),
        name: entry.name,
        exec: entry.exec,
    })
}

/// The sessions in [`SESSIONS_DIR`], trusted as root's. Empty when nothing is
/// valid, and the greeter then starts its built-in session.
pub fn discover() -> Vec<Session> {
    discover_in(Path::new(SESSIONS_DIR), ROOT_UID)
}

/// [`discover`] for a directory and the owner the trust rule demands. Sorted by
/// id, at most [`MAX_SESSIONS`]. A directory that is a link, or that `owner` does
/// not own or others can write, yields nothing.
pub fn discover_in(dir: &Path, owner: u32) -> Vec<Session> {
    let Ok(md) = fs::symlink_metadata(dir) else {
        return Vec::new();
    };
    if !trusted_dir(&md, owner) {
        return Vec::new();
    }
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = read
        .take(MAX_DIR_ENTRIES)
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_id(n))
        .collect();
    ids.sort();
    ids.iter()
        .filter_map(|id| load(dir, id, owner))
        .take(MAX_SESSIONS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const GOOD: &str = "[Desktop Entry]\nName=Abyss\nExec=/usr/bin/abyss-session\nType=Application\n";

    #[test]
    fn a_plain_entry_parses() {
        let e = parse(GOOD).expect("valid entry");
        assert_eq!(e.name, "Abyss");
        assert_eq!(e.exec, "/usr/bin/abyss-session");
    }

    #[test]
    fn hidden_and_no_display_refuse_and_false_is_accepted() {
        assert!(parse(&format!("{GOOD}Hidden=true\n")).is_none());
        assert!(parse(&format!("{GOOD}NoDisplay=true\n")).is_none());
        assert!(parse(&format!("{GOOD}Hidden=false\nNoDisplay=false\n")).is_some());
        assert!(parse(&format!("{GOOD}Hidden=maybe\n")).is_none());
    }

    #[test]
    fn type_must_be_application() {
        assert!(parse(&GOOD.replace("Application", "Link")).is_none());
        assert!(parse(&GOOD.replace("Type=Application\n", "")).is_none());
    }

    #[test]
    fn a_relative_or_argumented_or_coded_exec_refuses() {
        for exec in [
            "Exec=abyss-session",
            "Exec=./abyss-session",
            "Exec=../abyss-session",
            "Exec=/usr/bin/abyss-session --previous",
            "Exec=/usr/bin/abyss-session %f",
            "Exec=/usr/bin/abyss-session %%",
            "Exec=/usr/bin/x;rm",
            "Exec=/usr/bin/x|cat",
            "Exec=/usr/bin/x&",
            "Exec=/usr/bin/x$HOME",
            "Exec=/usr/bin/x`id`",
            "Exec=/usr/bin/x>/tmp/y",
            "Exec=\"/usr/bin/x\"",
            "Exec=/usr/bin//x",
            "Exec=/usr/bin/",
            "Exec=",
        ] {
            let text = GOOD.replace("Exec=/usr/bin/abyss-session", exec);
            assert!(parse(&text).is_none(), "{exec} must refuse");
        }
    }

    #[test]
    fn a_missing_name_or_a_name_of_control_text_refuses() {
        assert!(parse(&GOOD.replace("Name=Abyss\n", "")).is_none());
        assert!(parse(&GOOD.replace("Name=Abyss", "Name=\u{1b}[31m\u{7}")).is_none());
    }

    #[test]
    fn the_name_is_trimmed_and_capped() {
        let long = "x".repeat(200);
        let e = parse(&GOOD.replace("Name=Abyss", &format!("Name=  Abyss {long}"))).unwrap();
        assert!(e.name.starts_with("Abyss xxx"));
        assert!(e.name.chars().count() <= 32);
        assert!(!e.name.starts_with(' ') && !e.name.ends_with(' '));
    }

    #[test]
    fn repeated_keys_and_stray_lines_refuse() {
        assert!(parse(&format!("{GOOD}Exec=/usr/bin/other\n")).is_none());
        assert!(parse(&format!("{GOOD}junk line\n")).is_none());
        assert!(parse(&format!("{GOOD}[Desktop Entry]\n")).is_none());
        assert!(parse(&format!("{GOOD}\tExec=/x\n")).is_none(), "a tab is refused");
    }

    #[test]
    fn other_groups_and_localised_keys_are_not_read() {
        let text = format!(
            "{GOOD}Name[de]=Abyss DE\nComment=hi\n[Desktop Action new]\nExec=/usr/bin/other %f\nName=Other\n"
        );
        let e = parse(&text).unwrap();
        assert_eq!(e.exec, "/usr/bin/abyss-session");
        assert_eq!(e.name, "Abyss");
    }

    #[test]
    fn an_oversize_file_refuses() {
        let pad = "#".repeat(MAX_SESSION_FILE as usize);
        assert!(parse(&format!("{GOOD}{pad}")).is_none());
    }

    #[test]
    fn exec_syntax_accepts_only_plain_absolute_paths() {
        assert!(valid_exec("/usr/bin/abyss-session"));
        assert!(valid_exec("/usr/bin/abyss_session+2.0-x"));
        assert!(!valid_exec("/usr/bin/a b"));
        assert!(!valid_exec("/usr/bin/a\\b"));
        assert!(!valid_exec(&format!("/{}", "a".repeat(MAX_EXEC))));
    }

    #[test]
    fn trust_needs_the_owner_a_regular_file_and_no_group_or_other_write() {
        let f = |uid, mode, regular| Facts {
            uid,
            mode,
            len: 10,
            regular,
        };
        assert!(trusted(f(0, 0o100644, true), 0));
        assert!(!trusted(f(1000, 0o100644, true), 0), "not root's");
        assert!(!trusted(f(0, 0o100664, true), 0), "group-writable");
        assert!(!trusted(f(0, 0o100646, true), 0), "other-writable");
        assert!(!trusted(f(0, 0o040755, false), 0), "not a regular file");
        assert!(runnable(f(0, 0o100755, true), 0));
        assert!(!runnable(f(0, 0o100644, true), 0), "not executable");
    }

    /// A scratch directory of desktop files under the temp dir, for one test.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ecg-sessions-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, body: &str, mode: u32) {
        let p = dir.join(name);
        fs::write(&p, body).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn me(dir: &Path) -> u32 {
        fs::metadata(dir).unwrap().uid()
    }

    /// An executable the entries may name.
    fn target(dir: &Path) -> String {
        let p = dir.join("session-bin");
        write(dir, "session-bin", "#!/bin/sh\n", 0o755);
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn discovery_keeps_the_valid_entries_and_drops_the_rest() {
        let dir = scratch("valid");
        let bin = target(&dir);
        let good = |name: &str| format!("[Desktop Entry]\nName={name}\nExec={bin}\nType=Application\n");
        write(&dir, "abyss.desktop", &good("Abyss"), 0o644);
        write(
            &dir,
            "hidden.desktop",
            &format!("{}Hidden=true\n", good("Gone")),
            0o644,
        );
        write(
            &dir,
            "args.desktop",
            &good("Args").replace(&bin, &format!("{bin} --previous")),
            0o644,
        );
        write(&dir, "world.desktop", &good("World"), 0o666);
        write(&dir, "group.desktop", &good("Group"), 0o664);
        write(&dir, "notdesktop.txt", &good("Text"), 0o644);
        write(&dir, ".hidden.desktop", &good("Dot"), 0o644);
        write(&dir, "big.desktop", &"#".repeat(5000), 0o644);
        write(
            &dir,
            "missing.desktop",
            &format!("[Desktop Entry]\nName=M\nExec={bin}-gone\nType=Application\n"),
            0o644,
        );
        std::os::unix::fs::symlink(dir.join("abyss.desktop"), dir.join("link.desktop")).unwrap();
        fs::create_dir_all(dir.join("sub.desktop")).unwrap();

        let got = discover_in(&dir, me(&dir));
        let ids: Vec<&str> = got.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["abyss.desktop"]);
        assert_eq!(got[0].name, "Abyss");
        assert_eq!(got[0].exec, bin);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_or_directory_not_owned_by_the_trusted_owner_is_dropped() {
        let dir = scratch("owner");
        let bin = target(&dir);
        write(
            &dir,
            "abyss.desktop",
            &format!("[Desktop Entry]\nName=Abyss\nExec={bin}\nType=Application\n"),
            0o644,
        );
        // The test user is not root: asking for root's files finds none of ours.
        assert!(discover_in(&dir, me(&dir) + 1).is_empty());
        assert!(!discover_in(&dir, me(&dir)).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_writable_directory_yields_nothing() {
        let dir = scratch("dirmode");
        let bin = target(&dir);
        write(
            &dir,
            "abyss.desktop",
            &format!("[Desktop Entry]\nName=Abyss\nExec={bin}\nType=Application\n"),
            0o644,
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o775)).unwrap();
        assert!(discover_in(&dir, me(&dir)).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_command_in_a_directory_others_can_write_is_dropped() {
        let dir = scratch("execdir");
        let bin_dir = dir.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o775)).unwrap();
        let bin = bin_dir.join("session-bin");
        write(&bin_dir, "session-bin", "#!/bin/sh\n", 0o755);
        write(
            &dir,
            "abyss.desktop",
            &format!(
                "[Desktop Entry]\nName=Abyss\nExec={}\nType=Application\n",
                bin.display()
            ),
            0o644,
        );
        assert!(
            discover_in(&dir, me(&dir)).is_empty(),
            "a swappable command is refused"
        );
        fs::set_permissions(&bin_dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(discover_in(&dir, me(&dir)).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_directory_is_no_sessions() {
        assert!(discover_in(Path::new("/nonexistent/ecg-sessions"), 0).is_empty());
    }

    #[test]
    fn the_list_is_capped() {
        let dir = scratch("cap");
        let bin = target(&dir);
        for i in 0..(MAX_SESSIONS + 4) {
            write(
                &dir,
                &format!("s{i:02}.desktop"),
                &format!("[Desktop Entry]\nName=S{i}\nExec={bin}\nType=Application\n"),
                0o644,
            );
        }
        assert_eq!(discover_in(&dir, me(&dir)).len(), MAX_SESSIONS);
        let _ = fs::remove_dir_all(&dir);
    }
}
