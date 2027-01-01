// SPDX-License-Identifier: AGPL-3.0-only
//! Apotheosis command-line client: control socket, config, icat, play.
//!
//! Governing spec: T-12 (`docs/ECLIPSEOS_SPECS_APOTHEOSIS.md`). Exit codes (T-12 §5):
//! 0 ok, 1 error, 2 usage, 3 denied, 4 no instance.
#![forbid(unsafe_code)]

mod askpass;
mod config;
mod ctl;
mod doctor;
mod icat;
mod play;
mod proxy;
mod remote;
mod server;
mod ssh;

use apoth_config::fs::RealFs;
use std::ffi::OsString;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // ssh runs `$SSH_ASKPASS PROMPT` (T-22 §3): one argument that is no command of ours,
    // only on the ssh child `apoth ssh` armed.
    if args.len() == 1
        && std::env::var_os(apoth_proto::askpass::ENV_SOCK).is_some()
        && !is_command(&args[0])
    {
        std::process::exit(askpass::run(&args));
    }
    let code = match args.first().map(String::as_str) {
        Some("config") => config_cmd(&args[1..]),
        Some("shell-init") => shell_init(&args[1..]),
        Some("terminfo") => terminfo_cmd(&args[1..]),
        Some("icat") => icat::run(&args[1..]),
        Some("play") => play::run(&args[1..]),
        Some("server") => server::server(&args[1..]),
        Some("attach") => server::attach(&args[1..]),
        Some("detach") => server::detach(&args[1..]),
        Some("ssh") => ssh::run(&args[1..]),
        Some("proxy") => proxy::run(&args[1..]),
        Some("remote") => remote::run(&args[1..]),
        Some("askpass") => askpass::run(&args[1..]),
        Some("-h" | "--help" | "help") => {
            let _ = std::io::Write::write_all(&mut std::io::stdout(), ctl::help_text().as_bytes());
            0
        }
        Some(_) => socket(&args),
        None => {
            let _ = std::io::Write::write_all(&mut std::io::stderr(), ctl::HELP.as_bytes());
            2
        }
    };
    std::process::exit(code);
}

/// A first argument this binary treats as a command (or a global option).
fn is_command(a: &str) -> bool {
    a.starts_with('-')
        || matches!(
            a,
            "config"
                | "shell-init"
                | "terminfo"
                | "icat"
                | "play"
                | "server"
                | "attach"
                | "detach"
                | "ssh"
                | "proxy"
                | "remote"
                | "askpass"
                | "help"
        )
        || ctl::COMMANDS.contains(&a)
        || ctl::NOT_YET.contains(&a)
}

/// A socket command (global options first).
fn socket(args: &[String]) -> i32 {
    let (opts, rest) = match ctl::parse_global(args) {
        Ok(v) => v,
        Err(m) => {
            eprintln!("apoth: {m}");
            return ctl::USAGE;
        }
    };
    let Some((cmd, rest)) = rest.split_first() else {
        eprintln!("apoth: missing command\n\n{}", ctl::HELP);
        return ctl::USAGE;
    };
    // `apoth set` saves to the file like `apoth config set`; `--temp` is the socket form.
    if cmd == "set" && !ctl::is_temp(rest) {
        if opts.target.is_some() || opts.socket.is_some() {
            eprintln!("apoth set: --match and --socket apply only to `set --temp`");
            return ctl::USAGE;
        }
        let mut a = vec!["set".to_owned()];
        if opts.json {
            a.push("--json".into());
        }
        a.extend(rest.iter().cloned());
        return config_cmd(&a);
    }
    if cmd == "doctor" {
        return doctor::run(&opts);
    }
    if ctl::NOT_YET.contains(&cmd.as_str()) {
        eprintln!(
            "apoth {}: `{cmd}` is not yet implemented",
            env!("CARGO_PKG_VERSION")
        );
        return ctl::ERROR;
    }
    if !ctl::COMMANDS.contains(&cmd.as_str()) {
        eprintln!("apoth: unknown command `{cmd}`\n\n{}", ctl::HELP);
        return ctl::USAGE;
    }
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    ctl::run(cmd, rest, opts, &mut out, &mut err)
}

/// `apoth config …` on the real file system.
fn config_cmd(args: &[String]) -> i32 {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        eprintln!("apoth: HOME is not set");
        return 1;
    };
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    let mut ctx = config::Ctx {
        fs: &RealFs,
        home,
        xdg,
        out: &mut out,
        err: &mut err,
    };
    config::run(args, &mut ctx)
}

/// `apoth terminfo [--source | install]` (T-19 §1, PACKAGING-01). Bare or `--source` prints
/// both shipped entries as terminfo source, for `tic -x` at package time. `install` writes
/// the compiled entries under `$TERMINFO`, or `~/.terminfo` when that is unset.
fn terminfo_cmd(args: &[String]) -> i32 {
    match args {
        [] => terminfo_source(),
        [a] if a == "--source" => terminfo_source(),
        [a] if a == "install" => terminfo_install(),
        _ => {
            eprintln!("usage: apoth terminfo [--source | install]");
            ctl::USAGE
        }
    }
}

/// Where `apoth terminfo install` writes: `$TERMINFO` if set and non-empty, else
/// `$HOME/.terminfo`.
fn terminfo_root(terminfo: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    terminfo
        .filter(|t| !t.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| PathBuf::from(h).join(".terminfo")))
}

fn terminfo_install() -> i32 {
    let root = terminfo_root(std::env::var_os("TERMINFO"), std::env::var_os("HOME"));
    let Some(root) = root else {
        eprintln!("apoth terminfo install: HOME is not set");
        return 1;
    };
    match apoth_terminfo::write_tree(&root) {
        Ok(files) => {
            let mut out = std::io::stdout().lock();
            let _ = std::io::Write::write_fmt(
                &mut out,
                format_args!(
                    "apoth terminfo install: {} files under {}\n",
                    files.len(),
                    root.display()
                ),
            );
            ctl::OK
        }
        Err(e) => {
            eprintln!("apoth terminfo install: {}: {e}", root.display());
            1
        }
    }
}

fn terminfo_source() -> i32 {
    let mut out = String::new();
    for v in apoth_terminfo::Variant::ALL {
        out.push_str(&apoth_terminfo::source(&apoth_terminfo::entry(v)));
    }
    let _ = std::io::Write::write_all(&mut std::io::stdout(), out.as_bytes());
    ctl::OK
}

/// `apoth shell-init <shell>`: the snippet panes get, for manual sourcing (T-14 §2).
fn shell_init(args: &[String]) -> i32 {
    let shells = apoth_pty::shell::SHELLS.join("|");
    let [sh] = args else {
        eprintln!("usage: apoth shell-init <{shells}>");
        return ctl::USAGE;
    };
    let Some(s) = apoth_pty::shell::snippet(sh) else {
        eprintln!("apoth shell-init: no snippet for {sh:?} (have {shells})");
        return ctl::USAGE;
    };
    let _ = std::io::Write::write_all(&mut std::io::stdout(), s.as_bytes());
    ctl::OK
}

#[cfg(test)]
mod terminfo_root_tests {
    use super::*;

    #[test]
    fn terminfo_wins_then_home_then_nothing() {
        let t = || Some(OsString::from("/opt/ti"));
        let h = || Some(OsString::from("/home/u"));
        assert_eq!(terminfo_root(t(), h()), Some(PathBuf::from("/opt/ti")));
        assert_eq!(
            terminfo_root(Some(OsString::new()), h()),
            Some(PathBuf::from("/home/u/.terminfo"))
        );
        assert_eq!(
            terminfo_root(None, h()),
            Some(PathBuf::from("/home/u/.terminfo"))
        );
        assert_eq!(terminfo_root(None, None), None);
    }
}
