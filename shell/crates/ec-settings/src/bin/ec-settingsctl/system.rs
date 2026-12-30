// SPDX-License-Identifier: AGPL-3.0-only
//! Startup, login, lock layout, updates, history and animation presets: each
//! through the Settings page's own state type and write path.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use ec_boot::BootConfig;
use ec_greeter::{Clock, Settings};
use ec_ipc::progress::{socket_path, Request as Progress};
use ec_layout::Layout;
use ec_services::session::{Action as Power, Session};
use ec_services::updates::{self, After, Event, Update};
use ec_settings::animations::{self, PackPreset};
use ec_settings::conn::{Conn, Problem};
use ec_settings::login_screen::{self as login, lock, Action, LoginScreen, Outcome, Wallpaper};
use ec_settings::startup::{self, Request, Startup};
use serde_json::{json, Value};

use crate::cli::Args;
use crate::{data, done, dry, usage, Fail, Res};

/// `KEY=VALUE` pairs, each key once and in `allowed`.
fn pairs<'a>(a: &'a Args, allowed: &[&str]) -> Result<Vec<(&'a str, &'a str)>, Fail> {
    if a.pos.is_empty() {
        return Err(usage(format!("needs KEY=VALUE; keys: {}", allowed.join(", "))));
    }
    let mut out: Vec<(&str, &str)> = Vec::new();
    for word in &a.pos {
        let (k, v) = word
            .split_once('=')
            .ok_or_else(|| usage(format!("`{word}` is not KEY=VALUE")))?;
        if !allowed.contains(&k) {
            return Err(usage(format!("unknown key `{k}`; keys: {}", allowed.join(", "))));
        }
        if out.iter().any(|(seen, _)| *seen == k) {
            return Err(usage(format!("`{k}` is given twice")));
        }
        out.push((k, v));
    }
    Ok(out)
}

fn read_input(file: &str, limit: u64) -> Result<String, Fail> {
    let mut text = String::new();
    let read = if file == "-" {
        std::io::stdin().lock().take(limit + 1).read_to_string(&mut text)
    } else {
        std::fs::File::open(file).and_then(|f| f.take(limit + 1).read_to_string(&mut text))
    };
    read.map_err(|e| format!("{file}: {e}"))?;
    if text.len() as u64 > limit {
        return Err(Fail::Error(format!("{file} is larger than {limit} bytes")));
    }
    Ok(text)
}

/// A layout's text from a file or stdin. Its parser is strict about blank
/// lines, and `jq -r` adds one, so trailing ones are dropped.
fn read_layout(file: &str) -> Result<String, Fail> {
    let text = read_input(file, ec_layout::MAX_LINES_BYTES as u64)?;
    Ok(format!("{}\n", text.trim_end()))
}

// ---- boot ------------------------------------------------------------------

fn boot_json(c: &BootConfig) -> Value {
    json!({
        "menu": c.menu,
        "messages": c.messages,
        "palette": c.palette,
        "accent": format!("{:06x}", c.accent),
    })
}

fn startup_page() -> Startup {
    // The accent the helper is sent is the desktop's, as on the page.
    let themed = ec_ui::ipc::sync_theme_now();
    let mut s = Startup::read(Path::new("/"));
    if !themed {
        s.accent = s.conf.accent;
    }
    s
}

pub fn boot_get(a: &Args) -> Res {
    a.exactly::<0>()?;
    let s = startup_page();
    let mut v = boot_json(&s.conf);
    v["helper_installed"] = json!(s.installed);
    data(v)
}

fn boot_run(a: &Args, mut page: Startup, req: Request) -> Res {
    if !page.installed && !a.dry_run {
        return Err(Fail::Error(format!("{} is not installed", ec_boot::HELPER)));
    }
    page.installed = true;
    let Some(job) = page.begin(req) else {
        return done(false, "Nothing to change.");
    };
    if a.dry_run {
        return dry(json!({
            "would": "run pkexec",
            "argv": job.argv,
            "stdin": String::from_utf8_lossy(&job.stdin),
        }));
    }
    let outcome = startup::run_job(&*startup::runner(), &job);
    match outcome {
        Outcome::Done => done(true, format!("Saved. {}", startup::NOTE)),
        Outcome::Dismissed => Err(Fail::Error("the password prompt was dismissed".into())),
        other => Err(Fail::Error(startup::message(&other))),
    }
}

fn boot_edit(conf: BootConfig, accent: u32, edits: &[(&str, &str)]) -> Result<BootConfig, Fail> {
    let mut c = BootConfig { accent, ..conf };
    for (k, v) in edits {
        let on = on_off(v).ok_or_else(|| usage(format!("{k} takes on or off")))?;
        match *k {
            "menu" => c.menu = on,
            "messages" => c.messages = on,
            _ => c.palette = on,
        }
    }
    Ok(c)
}

pub fn on_off(v: &str) -> Option<bool> {
    match v {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

pub fn boot_set(a: &Args) -> Res {
    let edits = pairs(a, &["menu", "messages", "palette"])?;
    let page = startup_page();
    let c = boot_edit(page.conf, page.accent, &edits)?;
    boot_run(a, page, Request::Set(c))
}

pub fn boot_reset(a: &Args) -> Res {
    a.exactly::<0>()?;
    boot_run(a, startup_page(), Request::Reset)
}

// ---- login screen ----------------------------------------------------------

/// What the machine has; `None` is the shipped look. A file that is there but
/// cannot be read is refused, so a write never drops what it held.
fn stored_login() -> Result<Option<Settings>, Fail> {
    let file = login::settings_file();
    match std::fs::read_to_string(&file) {
        Ok(t) => Settings::parse(&t)
            .map(Some)
            .map_err(|e| Fail::Error(format!("{}: {e}; `login reset` restores it", file.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Fail::Error(format!("{}: {e}", file.display()))),
    }
}

pub fn login_get(a: &Args) -> Res {
    a.exactly::<0>()?;
    let s = stored_login()?.unwrap_or_default();
    data(json!({
        "wallpaper": s.wallpaper,
        "theme": s.theme.map(|t| json!({
            "base": format!("#{:06x}", t.base),
            "ink": format!("#{:06x}", t.ink),
            "accent": format!("#{:06x}", t.accent),
            "accent_text": format!("#{:06x}", t.accent_text),
        })),
        "greeting": s.greeting,
        "clock": s.clock.map(clock_name),
        "layout": s.layout.map(|l| l.to_lines()),
    }))
}

fn clock_name(c: Clock) -> &'static str {
    Clock::ALL
        .iter()
        .zip(["24h", "12h", "24h-date", "12h-date"])
        .find_map(|(x, n)| (*x == c).then_some(n))
        .unwrap_or("24h")
}

/// The page as it would be with `edits` made: what Apply then sends.
fn login_edit(
    current: Option<Settings>,
    accounts: usize,
    edits: &[(&str, &str)],
    active_theme: &mut dyn FnMut() -> Option<ec_greeter::Theme>,
    layout_file: &mut dyn FnMut(&str) -> Result<String, Fail>,
) -> Result<LoginScreen, Fail> {
    let mut p = LoginScreen::default();
    p.accounts = accounts;
    // The stored theme stays unless one is asked for.
    p.theme = current.as_ref().and_then(|s| s.theme);
    p.adopt(current);
    for (k, v) in edits {
        match *k {
            "wallpaper" if *v == "none" => p.wallpaper = Wallpaper::Shipped,
            "wallpaper" => p.wallpaper = Wallpaper::New(login::convert_file(Path::new(v))?),
            "theme" => match *v {
                "none" => p.use_theme = false,
                "current" => {
                    p.theme = Some(active_theme().ok_or_else(|| {
                        Fail::Error(
                            "no usable theme: the compositor is not answering, or its colours fail the contrast check".into(),
                        )
                    })?);
                    p.use_theme = true;
                }
                _ => return Err(usage("theme takes current or none")),
            },
            "greeting" => p.greeting = login::clean_greeting(v),
            "clock" => {
                p.clock = match *v {
                    "default" => None,
                    name => Some(
                        Clock::ALL
                            .into_iter()
                            .find(|c| clock_name(*c) == name)
                            .ok_or_else(|| usage("clock takes 24h, 12h, 24h-date, 12h-date or default"))?,
                    ),
                }
            }
            _ => {
                p.layout = match *v {
                    "default" => Layout::default(),
                    file => {
                        let text = layout_file(file)?;
                        let l = Layout::from_lines(&text).map_err(|e| format!("not a layout: {e:?}"))?;
                        ec_layout::validate_for(&l, accounts)
                            .map_err(|e| format!("not a login layout: {e:?}"))?;
                        l
                    }
                }
            }
        }
    }
    Ok(p)
}

fn login_outcome(action: Action, outcome: Outcome) -> Res {
    if outcome.is_success() {
        done(true, outcome.message(action))
    } else {
        Err(Fail::Error(outcome.message(action)))
    }
}

pub fn login_set(a: &Args) -> Res {
    let edits = pairs(a, &["wallpaper", "theme", "greeting", "clock", "layout"])?;
    let p = login_edit(
        stored_login()?,
        login::login_accounts(),
        &edits,
        &mut || login::active_theme(&mut Conn::new()),
        &mut read_layout,
    )?;
    if !p.can_apply() {
        return done(false, "Nothing to change.");
    }
    if a.dry_run {
        let image = match &p.wallpaper {
            Wallpaper::New(i) => json!({"width": i.width, "height": i.height}),
            _ => Value::Null,
        };
        return dry(json!({
            "would": "run pkexec",
            "argv": [login::HELPER, "apply"],
            "settings": p.pending().to_text(),
            "image": image,
        }));
    }
    login_outcome(
        Action::Apply,
        login::run_action(&*login::runner(), Action::Apply, &p.frame()),
    )
}

pub fn login_reset(a: &Args) -> Res {
    a.exactly::<0>()?;
    if a.dry_run {
        return dry(json!({"would": "run pkexec", "argv": [login::HELPER, "reset"]}));
    }
    login_outcome(
        Action::Reset,
        login::run_action(&*login::runner(), Action::Reset, &[]),
    )
}

// ---- lock layout -----------------------------------------------------------

fn lock_path() -> Result<std::path::PathBuf, Fail> {
    lock::path().ok_or_else(|| Fail::Error("neither XDG_CONFIG_HOME nor HOME is set".into()))
}

pub fn lock_get(a: &Args) -> Res {
    a.exactly::<0>()?;
    let path = lock_path()?;
    let layout = lock::read(&path);
    data(json!({
        "path": path,
        "custom": layout != Layout::lock_default(),
        "layout": layout.to_lines(),
    }))
}

fn lock_write(a: &Args, layout: Layout) -> Res {
    let path = lock_path()?;
    if layout == lock::read(&path) && (layout != Layout::lock_default() || !path.exists()) {
        return done(false, "Nothing to change.");
    }
    if a.dry_run {
        let default = layout == Layout::lock_default();
        return dry(json!({
            "would": if default { "delete" } else { "write" },
            "path": path,
            "layout": layout.to_lines(),
        }));
    }
    lock::write(&path, &layout).map_err(|e| format!("{}: {e}", path.display()))?;
    done(true, "Saved. It shows the next time the screen locks.")
}

pub fn lock_set(a: &Args) -> Res {
    let [file] = a.exactly()?;
    let text = read_layout(file)?;
    lock_write(a, lock::parse_text(&text)?)
}

pub fn lock_reset(a: &Args) -> Res {
    a.exactly::<0>()?;
    lock_write(a, Layout::lock_default())
}

// ---- updates ---------------------------------------------------------------

fn pending_json(u: &Update) -> Result<Value, Fail> {
    match u {
        Update::Pending {
            total,
            eclipse_pending,
            eclipse,
        } => Ok(json!({
            "total": total,
            "eclipse_pending": eclipse_pending,
            "eclipse": eclipse
                .iter()
                .map(|p| json!({"name": p.name, "old": p.old, "new": p.new}))
                .collect::<Vec<_>>(),
        })),
        _ => Err(Fail::Error(
            "unable to check: it needs checkupdates (pacman-contrib) and a network link".into(),
        )),
    }
}

pub fn updates_check(a: &Args) -> Res {
    a.exactly::<0>()?;
    data(pending_json(&updates::discover(&updates::SystemRunner))?)
}

fn reboot_offered() -> bool {
    Session::connect()
        .map(|s| s.availability(Power::Reboot).offered())
        .unwrap_or(false)
}

pub fn updates_apply(a: &Args) -> Res {
    a.exactly::<0>()?;
    if !a.flag("--reboot") {
        return Err(usage("an update is applied only with --reboot"));
    }
    if !reboot_offered() {
        return Err(Fail::Error(
            "logind does not offer a reboot to this session".into(),
        ));
    }
    if a.dry_run {
        let found = updates::discover(&updates::SystemRunner);
        let pending = pending_json(&found)?;
        let argv = updates::plan(pending["eclipse_pending"] == json!(true))?;
        return dry(json!({"would": "upgrade, then reboot", "argv": argv, "pending": pending}));
    }
    let handle = updates::spawn();
    let wait = |limit: Duration| -> Option<Update> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            if let Some(u) = handle.try_recv() {
                return Some(u);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    };
    let found = wait(Duration::from_secs(180)).ok_or_else(|| Fail::Error("the check timed out".into()))?;
    pending_json(&found)?;
    handle.apply(After::Reboot);
    loop {
        // The service bounds the upgrade itself and always reports its end.
        let Some(update) = wait(Duration::from_secs(1)) else {
            continue;
        };
        let Update::Event(event) = update else {
            continue;
        };
        match event {
            Event::Started { .. } => eprintln!("upgrading"),
            Event::Phase(p) => eprintln!("{p:?}"),
            Event::Cancelled => return Err(Fail::Error("cancelled; nothing was installed".into())),
            Event::Refused { reason } | Event::Failed { reason } => return Err(Fail::Error(reason)),
            Event::Installed { .. } => break,
        }
    }
    // logind may still refuse the reboot.
    if let Some(Update::Event(Event::Failed { reason })) = wait(Duration::from_secs(5)) {
        return Err(Fail::Error(reason));
    }
    done(true, "Installed. Restarting now.")
}

/// The running upgrade, as the bar's progress feed holds it.
fn upgrade_job() -> Option<Option<Value>> {
    let mut stream = UnixStream::connect(socket_path()?).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let line = Progress::List.encode().ok()?;
    writeln!(stream, "{line}").ok()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).ok()?;
    let reply: Value = serde_json::from_str(&reply).ok()?;
    let jobs = reply.get("jobs")?.as_array()?;
    Some(jobs.iter().find(|j| j["id"] == updates::JOB_ID).cloned())
}

pub fn updates_status(a: &Args) -> Res {
    a.exactly::<0>()?;
    let job = upgrade_job();
    data(json!({
        "version": env!("CARGO_PKG_VERSION"),
        // `null`: no progress feed (no taskbar) to ask.
        "running": job.as_ref().map(Option::is_some),
        "fraction": job.flatten().map(|j| j["fraction"].clone()),
    }))
}

// ---- history ---------------------------------------------------------------

pub fn history_clear(a: &Args) -> Res {
    a.exactly::<0>()?;
    if a.dry_run {
        return dry(json!({"would": "clear the launcher and settings search history"}));
    }
    ec_services::frecency::clear_all().map_err(|e| e.to_string())?;
    done(true, "History cleared.")
}

// ---- animations ------------------------------------------------------------

fn problem(p: Problem) -> Fail {
    Fail::Error(format!("{}: {}", p.headline(), p.detail()))
}

struct Live {
    conn: Conn,
    model: ec_abyss_config::animations::Animations,
    packs: Vec<PackPreset>,
}

fn live() -> Result<Live, Fail> {
    let mut conn = Conn::new();
    let rows = conn.load_schema().map_err(problem)?;
    Ok(Live {
        model: animations::model_from(&rows, None),
        packs: animations::pack_presets_in(&conn.animations),
        conn,
    })
}

fn send(a: &Args, conn: &mut Conn, edits: &[(String, Value)]) -> Res {
    if edits.is_empty() {
        return done(false, "Nothing to change.");
    }
    if a.dry_run {
        let edits: Vec<Value> = edits
            .iter()
            .map(|(p, v)| json!({"path": p, "value": v}))
            .collect();
        return dry(json!({"would": "set_config_values", "edits": edits}));
    }
    let restart = conn.set_many(edits).map_err(problem)?;
    done(
        true,
        if restart {
            "Saved; restart the compositor to apply."
        } else {
            "Saved."
        },
    )
}

pub fn anim_list(a: &Args) -> Res {
    use ec_abyss_config::animations::Preset;
    a.exactly::<0>()?;
    let l = live()?;
    data(json!({
        "preset": l.model.preset.key(),
        "presets": Preset::ALL.iter().map(|p| p.key()).collect::<Vec<_>>(),
        "packs": l.packs.iter().map(|p| json!({"id": p.id, "label": p.label})).collect::<Vec<_>>(),
        "overridden": l.model.overrides.keys().map(|e| e.key()).collect::<Vec<_>>(),
    }))
}

pub fn anim_preset(a: &Args) -> Res {
    use ec_abyss_config::animations::Preset;
    let [name] = a.exactly()?;
    let preset = Preset::parse(name).ok_or_else(|| {
        let all: Vec<&str> = Preset::ALL.iter().map(|p| p.key()).collect();
        usage(format!("no preset `{name}`; one of {}", all.join(", ")))
    })?;
    let mut l = live()?;
    let edits = animations::preset_edits(&l.model, preset, &[]);
    send(a, &mut l.conn, &edits)
}

pub fn anim_pack(a: &Args) -> Res {
    let [name] = a.exactly()?;
    let mut l = live()?;
    let pack = l
        .packs
        .iter()
        .find(|p| p.id == name || p.label == name)
        .ok_or_else(|| Fail::Error(format!("no pack preset `{name}`; see `animations list`")))?;
    let edits = animations::preset_edits(&l.model, pack.base, &pack.styles);
    send(a, &mut l.conn, &edits)
}

pub fn anim_reset(a: &Args) -> Res {
    use ec_abyss_config::animations::Event as Anim;
    if a.pos.len() > 1 || (a.flag("--all") && !a.pos.is_empty()) {
        return Err(usage("reset takes one EVENT, or --all"));
    }
    let one = match a.pos.first() {
        Some(name) => Some(Anim::parse(name).ok_or_else(|| {
            let all: Vec<&str> = Anim::ALL.iter().map(|e| e.key()).collect();
            usage(format!("no event `{name}`; one of {}", all.join(", ")))
        })?),
        None => None,
    };
    let mut l = live()?;
    let events: Vec<Anim> = match one {
        Some(ev) => l.model.overrides.keys().copied().filter(|e| *e == ev).collect(),
        None => l.model.overrides.keys().copied().collect(),
    };
    let edits: Vec<_> = events.into_iter().flat_map(animations::reset_edits).collect();
    send(a, &mut l.conn, &edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(current: Option<Settings>, edits: &[(&str, &str)]) -> Result<LoginScreen, Fail> {
        login_edit(current, 1, edits, &mut || None, &mut |_| {
            Err(Fail::Error("no file".into()))
        })
    }

    #[test]
    fn a_login_set_keeps_the_stored_wallpaper_and_theme() {
        let current = Settings {
            wallpaper: true,
            theme: Some(ec_greeter::Theme {
                base: 1,
                ink: 2,
                accent: 3,
                accent_text: 4,
            }),
            ..Settings::default()
        };
        let p = edit(Some(current.clone()), &[("greeting", "hi")]).unwrap();
        let sent = p.pending();
        assert!(sent.wallpaper && sent.theme == current.theme);
        assert_eq!(sent.greeting.as_deref(), Some("hi"));
        assert!(p.can_apply());
        assert!(!edit(Some(current.clone()), &[("clock", "default")])
            .unwrap()
            .can_apply());
        let p = edit(Some(current), &[("wallpaper", "none"), ("theme", "none")]).unwrap();
        assert!(!p.pending().wallpaper && p.pending().theme.is_none());
    }

    #[test]
    fn a_login_value_that_is_not_one_is_refused() {
        assert!(matches!(edit(None, &[("clock", "noon")]), Err(Fail::Usage(_))));
        assert!(matches!(edit(None, &[("theme", "current")]), Err(Fail::Error(_))));
        assert!(edit(None, &[("wallpaper", "/nonexistent.png")]).is_err());
        for c in Clock::ALL {
            let name = clock_name(c);
            assert_eq!(edit(None, &[("clock", name)]).unwrap().clock, Some(c));
        }
    }

    #[test]
    fn the_animation_examples_name_real_presets_and_events() {
        for c in crate::cli::COMMANDS {
            let last = c.example.rsplit(' ').next().unwrap_or_default();
            if c.path == "animations preset" {
                assert!(
                    ec_abyss_config::animations::Preset::parse(last).is_some(),
                    "{last}"
                );
            }
            if c.path == "animations reset" {
                assert!(
                    ec_abyss_config::animations::Event::parse(last).is_some(),
                    "{last}"
                );
            }
        }
    }

    #[test]
    fn boot_set_changes_only_what_is_named() {
        let c = boot_edit(BootConfig::default(), 0x112233, &[("menu", "on")]).unwrap();
        assert!(c.menu && !c.messages && c.palette);
        assert_eq!(c.accent, 0x112233);
        assert!(boot_edit(c, 0, &[("menu", "yes")]).is_err());
    }
}
