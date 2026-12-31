// SPDX-License-Identifier: AGPL-3.0-only
//! The Apotheosis terminal emulator.
//!
//! Governing spec: T-00 (`docs/ECLIPSEOS_SPECS_APOTHEOSIS.md`).
#![forbid(unsafe_code)]

mod app;
mod askpass;
mod attach;
mod binds;
mod copymode;
mod ctl;
mod domain;
mod glyphs;
mod hints;
mod hook;
mod layout;
mod mediahost;
mod mousectl;
mod nav;
mod notify;
mod open;
mod palette;
mod pane;
mod paste;
mod pointer;
mod portal;
mod profiles;
mod reload;
mod render;
mod rules;
mod search;
mod secret_prompt;
mod security;
mod server;
mod settings;
mod stats;
mod ui;
mod view;
mod workers;

use std::io::IsTerminal;

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// EX_UNAVAILABLE: no usable GPU or compositor.
const EX_UNAVAILABLE: i32 = 69;
/// EX_USAGE.
const EX_USAGE: i32 = 64;

const HELP: &str = "\
Usage: apotheosis [OPTIONS] [-e COMMAND [ARGS...]]

Options:
  -e COMMAND [ARGS...]   run COMMAND instead of the shell (consumes the rest)
  -o KEY=VALUE           override a config key for this run (repeatable)
  --cwd DIR              start in DIR (also --working-directory, -D; a local file:// URI)
  --title TITLE          title of the first tab
  --app-id ID            Wayland app id (on Abyss it must start with org.eclipseos.Apotheosis)
  --class ID             alias of --app-id
  --new-instance         do not hand the launch to a running instance
  --wait                 when handed to a running instance, wait for the command and exit
                         with its status
  --profile NAME         start with the named profile (T-11 §6)
  --server               run the session daemon: panes outlive the window (T-21)
  --attach               open a window on the session daemon's panes
  --session NAME         the daemon session for --server / --attach (default: default)
  --domain NAME          open a window in the config's ssh domain NAME (T-22 §4, §5)
  --hold                 keep a pane open after its command ends, with its exit status;
                         Enter runs the command again (panes.remain-on-exit always)
  --layout NAME          start with the named layout (~/.config/eclipse/layouts/NAME.kdl)
  -h, --help             show this help
  -V, --version          show the version
";

/// A run's command line.
#[derive(Debug, Default, PartialEq, Eq)]
struct Run {
    command: Option<Vec<String>>,
    launch: Vec<(String, String)>,
    app_id: Option<String>,
    cwd: Option<String>,
    title: Option<String>,
    new_instance: bool,
    wait: bool,
    hold: bool,
    profile: Option<String>,
    layout: Option<String>,
    server: bool,
    attach: bool,
    session: Option<String>,
    domain: Option<String>,
}

// Parsed once at startup: the size of `Run` does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, PartialEq, Eq)]
enum Cli {
    Run(Run),
    Help,
    Version,
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Cli, String> {
    let mut it = args.into_iter();
    let mut r = Run::default();
    while let Some(a) = it.next() {
        let mut val = |flag: &str| it.next().ok_or(format!("{flag} needs a value"));
        match a.as_str() {
            "-h" | "--help" => return Ok(Cli::Help),
            "-V" | "--version" => return Ok(Cli::Version),
            "-e" => {
                let rest: Vec<String> = it.by_ref().collect();
                if rest.is_empty() {
                    return Err("-e needs a command".into());
                }
                r.command = Some(rest);
            }
            "--app-id" | "--class" => r.app_id = Some(val("--app-id")?),
            "--cwd" | "--working-directory" | "-D" => {
                r.cwd = Some(cwd_arg(val("--cwd")?)?);
            }
            "--title" => r.title = Some(val("--title")?),
            "--profile" => r.profile = Some(val("--profile")?),
            "--layout" => r.layout = Some(val("--layout")?),
            "--new-instance" => r.new_instance = true,
            "--server" => r.server = true,
            "--attach" => r.attach = true,
            "--session" => r.session = Some(val("--session")?),
            "--domain" => r.domain = Some(val("--domain")?),
            "--wait" => r.wait = true,
            "--hold" => r.hold = true,
            "-o" => {
                let kv = val("-o")?;
                let (k, v) = kv.split_once('=').ok_or("-o needs KEY=VALUE")?;
                r.launch.push((k.to_owned(), v.to_owned()));
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    if r.server && r.attach {
        return Err("--server and --attach exclude each other".into());
    }
    if r.domain.is_some() && (r.server || r.attach) {
        return Err("--domain excludes --server and --attach".into());
    }
    if r.layout.is_some()
        && (r.command.is_some() || r.cwd.is_some() || r.title.is_some() || r.profile.is_some())
    {
        return Err("--layout takes no -e, --cwd, --title or --profile".into());
    }
    if r.layout.is_some() && (r.server || r.attach || r.domain.is_some()) {
        return Err("--layout excludes --server, --attach and --domain".into());
    }
    if r.hold && r.attach {
        return Err("--hold does not apply to --attach".into());
    }
    if r.hold && r.server {
        return Err("--hold is not available with --server yet".into());
    }
    Ok(Cli::Run(r))
}

/// A `--cwd` value: a plain path as written, or a `file://` URI naming this host (SHELLINTEGRATION-13).
fn cwd_arg(v: String) -> Result<String, String> {
    if v.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:")) {
        return ctl::osc7::local_path(&v, &ctl::osc7::hostname())
            .map(|p| p.to_string_lossy().into_owned())
            .ok_or_else(|| "--working-directory takes a local file:// URI".to_string());
    }
    Ok(v)
}

/// `--cwd`, made absolute against ours.
fn absolute(p: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(p);
    if path.is_absolute() {
        return path.to_owned();
    }
    std::env::current_dir().map_or_else(|_| path.to_owned(), |d| d.join(path))
}

/// The `launch` a second launch sends (T-12 §5).
fn launch_request(r: &Run) -> apoth_proto::params::Launch {
    let cwd = r
        .cwd
        .as_deref()
        .map(absolute)
        .or_else(|| std::env::current_dir().ok());
    apoth_proto::params::Launch {
        argv: r.command.clone().unwrap_or_default(),
        cwd: cwd.map(|p| p.to_string_lossy().into_owned()),
        env: ctl::launch::launch_env(),
        activation_token: std::env::var("XDG_ACTIVATION_TOKEN").ok(),
        overrides: r.launch.iter().cloned().collect(),
        title: r.title.clone(),
        app_id: r.app_id.clone(),
        profile: r.profile.clone(),
        layout: r.layout.clone(),
        hold: r.hold,
        wait: r.wait,
        target: None,
    }
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let reg = tracing_subscriber::registry().with(filter);
    if !std::io::stderr().is_terminal()
        && let Ok(j) = tracing_journald::layer()
    {
        let _ = reg
            .with(j.with_syslog_identifier("apotheosis".into()))
            .try_init();
        return;
    }
    let _ = reg
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .try_init();
}

/// Log a fatal startup error and exit. A terminal already shows the log line; otherwise
/// (compositor spawn) stderr is the only other place it would land.
fn fail(code: i32, msg: &str) -> ! {
    tracing::error!(code, "{msg}");
    if !std::io::stderr().is_terminal() {
        eprintln!("apotheosis: {msg}");
    }
    std::process::exit(code)
}

/// Panics go to the log with their location and thread, never the payload (it can carry
/// pane text).
fn log_panics() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = info
            .location()
            .map_or_else(String::new, ToString::to_string);
        let thread = std::thread::current();
        tracing::error!(at, thread = thread.name().unwrap_or("?"), "panic");
        prev(info);
    }));
}

fn main() {
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("apotheosis: {e}\n\n{HELP}");
            std::process::exit(EX_USAGE);
        }
    };
    match cli {
        Cli::Help => {
            let _ = std::io::Write::write_all(&mut std::io::stdout(), HELP.as_bytes());
        }
        Cli::Version => {
            let _ = std::io::Write::write_all(
                &mut std::io::stdout(),
                concat!("apotheosis ", env!("CARGO_PKG_VERSION"), "\n").as_bytes(),
            );
        }
        Cli::Run(r) => {
            init_logging();
            log_panics();
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                pid = std::process::id(),
                server = r.server,
                attach = r.attach,
                "starting"
            );
            if let Some(name) = r.layout.as_deref()
                && let Err(why) = app::layouts::load(name)
            {
                fail(EX_USAGE, &format!("layout {name:?} not usable: {why}"));
            }
            if let Some(p) = &r.profile {
                settings::set_launch_profile(p);
            }
            if r.server {
                let startup = settings::Settings::load(r.launch);
                let interpreters = startup
                    .reloader
                    .config()
                    .list("socket.interpreters")
                    .to_vec();
                let opts = server::Options {
                    session: r.session.unwrap_or_else(|| server::DEFAULT_SESSION.into()),
                    command: r.command,
                    cwd: r.cwd.as_deref().map(absolute),
                };
                let code = server::run(startup.settings, interpreters, opts);
                tracing::info!(code, "session server exited");
                std::process::exit(code);
            }
            // `--attach` opens its own window on the session, never a tab elsewhere.
            if !r.new_instance
                && !r.attach
                && r.domain.is_none()
                && let ctl::launch::Handoff::Done(code) = ctl::launch::hand_off(launch_request(&r))
            {
                tracing::info!(code, "launch handed to the running instance");
                std::process::exit(code);
            }
            let startup = settings::Settings::load(r.launch);
            let session = r
                .session
                .clone()
                .unwrap_or_else(|| server::DEFAULT_SESSION.into());
            // `--domain NAME` (T-22 §4, §5): the config's `domain "NAME" { ssh ...; persist ... }`.
            let domain = r.domain.as_deref().map(|n| {
                let cfg = startup.reloader.config();
                let found = cfg
                    .domains
                    .iter()
                    .find(|d| d.value.name == n)
                    .map(|d| (d.value.ssh.clone(), d.value.persist.clone()));
                match found {
                    Some((Some(dest), persist)) => {
                        let mode =
                            domain::Persist::resolve(persist.as_deref(), cfg.str("remote.persist"));
                        (n.to_owned(), dest, mode)
                    }
                    Some((None, _)) => {
                        fail(EX_USAGE, &format!("domain {n:?} names no ssh host"));
                    }
                    None => {
                        fail(EX_USAGE, &format!("no domain {n:?} in the config"));
                    }
                }
            });
            let mut ssh_domain = None;
            let attach = if let Some((name, dest, mode)) = domain {
                match domain::use_remote(mode, || domain::probe(&dest), &dest) {
                    Ok(true) => Some(attach::Attach::Ssh(attach::SshTarget {
                        dest,
                        session: session.clone(),
                    })),
                    Ok(false) => {
                        // Local panes running ssh; with the daemon on they are its panes
                        // (session `ssh-<domain>`), so they outlive this window.
                        let argv = domain::pane_argv(&dest, None);
                        ssh_domain = Some(dest);
                        if startup.settings.server_mode {
                            let s = r
                                .session
                                .clone()
                                .unwrap_or_else(|| domain::local_session(&name));
                            match attach::ensure_server(&s, Some(&argv))
                                .and_then(|()| attach::connect(&s))
                            {
                                Ok(h) => Some(attach::Attach::Local(h)),
                                Err(e) => {
                                    tracing::warn!(
                                        "session server unavailable, using local panes: {e}"
                                    );
                                    None
                                }
                            }
                        } else {
                            None
                        }
                    }
                    Err(m) => {
                        fail(1, &m);
                    }
                }
            } else if r.attach {
                match attach::connect(&session) {
                    Ok(h) => Some(attach::Attach::Local(h)),
                    Err(e) => {
                        fail(1, &format!("cannot attach to session {session:?}: {e}"));
                    }
                }
            } else if startup.settings.server_mode {
                // `sessions.server on` (T-21 §3): the window is a view; a refusal (this
                // process runs inside one of the server's panes, say) falls back to local panes.
                match attach::ensure_server(&session, None).and_then(|()| attach::connect(&session))
                {
                    Ok(h) => Some(attach::Attach::Local(h)),
                    Err(e) => {
                        tracing::warn!("session server unavailable, using local panes: {e}");
                        None
                    }
                }
            } else {
                None
            };
            let first = app::FirstPane {
                cwd: r.cwd.as_deref().map(absolute),
                title: r.title,
                ssh_domain,
                hold: r.hold,
                layout: r.layout,
            };
            match app::run(startup, r.command, r.app_id, first, attach) {
                Ok(code) => {
                    tracing::info!(code, "exiting");
                    std::process::exit(code)
                }
                Err(e) => fail(EX_UNAVAILABLE, &e.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Result<Cli, String> {
        parse_args(a.iter().map(|s| (*s).to_owned()))
    }

    #[test]
    fn working_directory_takes_paths_and_local_file_uris() {
        for flag in ["--cwd", "--working-directory", "-D"] {
            assert_eq!(
                p(&[flag, "/tmp"]),
                Ok(Cli::Run(Run {
                    cwd: Some("/tmp".into()),
                    ..Run::default()
                })),
                "{flag}"
            );
        }
        assert_eq!(
            p(&["--working-directory", "file:///tmp/a%20b"]),
            Ok(Cli::Run(Run {
                cwd: Some("/tmp/a b".into()),
                ..Run::default()
            }))
        );
        assert_eq!(
            p(&["-D", "file://localhost/tmp"]),
            Ok(Cli::Run(Run {
                cwd: Some("/tmp".into()),
                ..Run::default()
            }))
        );
        assert!(p(&["-D", "file://elsewhere.invalid/tmp"]).is_err());
        assert!(p(&["-D", "file:///a%zz"]).is_err());
    }

    #[test]
    fn parses_flags() {
        assert_eq!(p(&["--version"]), Ok(Cli::Version));
        assert_eq!(
            p(&["-o", "a.b=c", "-e", "ls", "-l"]),
            Ok(Cli::Run(Run {
                command: Some(vec!["ls".into(), "-l".into()]),
                launch: vec![("a.b".into(), "c".into())],
                ..Run::default()
            }))
        );
        assert_eq!(
            p(&["--app-id", "org.eclipseos.Apotheosis.Foo", "-e", "ls"]),
            Ok(Cli::Run(Run {
                command: Some(vec!["ls".into()]),
                app_id: Some("org.eclipseos.Apotheosis.Foo".into()),
                ..Run::default()
            }))
        );
        assert_eq!(
            p(&["--class", "x"]),
            Ok(Cli::Run(Run {
                app_id: Some("x".into()),
                ..Run::default()
            }))
        );
        assert_eq!(
            p(&[
                "--cwd",
                "/tmp",
                "--title",
                "t",
                "--new-instance",
                "--wait",
                "--hold"
            ]),
            Ok(Cli::Run(Run {
                cwd: Some("/tmp".into()),
                title: Some("t".into()),
                new_instance: true,
                wait: true,
                hold: true,
                ..Run::default()
            }))
        );
        assert!(p(&["--app-id"]).is_err());
        assert!(p(&["--cwd"]).is_err());
        assert!(p(&["-e"]).is_err());
        assert!(p(&["-o", "x"]).is_err());
        assert!(p(&["--nope"]).is_err());
        assert!(p(&["--server", "--attach"]).is_err());
        assert!(p(&["--session"]).is_err());
        assert!(p(&["--domain", "h", "--attach"]).is_err());
        assert_eq!(
            p(&["--domain", "h"]),
            Ok(Cli::Run(Run {
                domain: Some("h".into()),
                ..Run::default()
            }))
        );
        assert_eq!(
            p(&["--server", "--session", "w", "-e", "sh"]),
            Ok(Cli::Run(Run {
                command: Some(vec!["sh".into()]),
                server: true,
                session: Some("w".into()),
                ..Run::default()
            }))
        );
    }

    #[test]
    fn second_launch_request() {
        let r = Run {
            command: Some(vec!["make".into()]),
            launch: vec![("font.size".into(), "12".into())],
            cwd: Some("/srv".into()),
            title: Some("build".into()),
            wait: true,
            ..Run::default()
        };
        let l = launch_request(&r);
        assert_eq!(l.argv, ["make"]);
        assert_eq!(l.cwd.as_deref(), Some("/srv"));
        assert_eq!(l.title.as_deref(), Some("build"));
        assert_eq!(l.overrides.get("font.size").map(String::as_str), Some("12"));
        assert!(l.wait && !l.hold);
    }

    #[test]
    fn hold_and_layout_parse_with_their_scope_rules() {
        // `--hold` takes the command after it: the dead-pane case of T-13 §4.
        assert_eq!(
            p(&["--hold", "-e", "systemctl", "--user", "--failed"]),
            Ok(Cli::Run(Run {
                hold: true,
                command: Some(vec!["systemctl".into(), "--user".into(), "--failed".into()]),
                ..Run::default()
            }))
        );
        assert_eq!(
            p(&["--layout", "dev"]),
            Ok(Cli::Run(Run {
                layout: Some("dev".into()),
                ..Run::default()
            }))
        );
        // A layout owns its panes' commands and place; one-pane flags are refused.
        assert!(p(&["--layout", "dev", "-e", "sh"]).is_err());
        assert!(p(&["--layout", "dev", "--cwd", "/"]).is_err());
        assert!(p(&["--layout", "dev", "--title", "t"]).is_err());
        assert!(p(&["--layout", "dev", "--profile", "p"]).is_err());
        assert!(p(&["--layout", "dev", "--server"]).is_err());
        assert!(p(&["--layout", "dev", "--attach"]).is_err());
        assert!(p(&["--layout", "dev", "--domain", "h"]).is_err());
        // `--hold` on an attached window starts nothing; under --server it is not built yet.
        assert!(p(&["--hold", "--attach"]).is_err());
        assert!(p(&["--hold", "--server"]).is_err());
    }
}
