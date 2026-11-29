// SPDX-License-Identifier: AGPL-3.0-only
//! ec-remote-gateway (ADR 0133): the remote-shell add-on's gateway. It serves one page over a
//! `0600` unix socket that `tailscale serve` proxies to, checks who is asking and the master
//! password, and asks each shared session's server for a lease. The server enforces the
//! lease; this process holds no screen state and owns no pty.

// A command-line tool: its subcommands talk to the owner on stdout.
#![allow(clippy::print_stdout)]

mod cli;
mod http;
mod mux;
mod net;
mod serve;
mod store;
mod tailscale;
mod ws;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const USAGE: &str = "usage: ec-remote-gateway <command>\n\
  serve [--listen unix:PATH|tcp:127.0.0.1:PORT] [--assets DIR] [--host NAME] [--dev-login LOGIN]\n\
  passwd [--stdin]       set the dedicated master password\n\
  setup [--dry-run]      connect to Tailscale (serve, allowlist, host)\n\
  share [SESSION]        let the phone unlock SESSION (default: remote)\n\
  unshare [SESSION]      take it back; ends any lease\n\
  lock                   end every lease now\n\
  status                 what is shared, locked or unlocked\n";

/// Sessions the phone may use when none is named.
const DEFAULT_SESSION: &str = "remote";
const DEFAULT_ASSETS: &str = "/usr/share/eclipse/remote-shell";
/// Connections handled at once.
const MAX_CONNS: usize = 32;

fn default_listen() -> Option<net::Listen> {
    Some(net::Listen::Unix(
        store::runtime_dir()?.join("remote-shell.sock"),
    ))
}

fn flag(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = (!args.is_empty()).then(|| args.remove(0)) else {
        eprint!("{USAGE}");
        return 64;
    };
    let session = |a: &[String]| {
        a.first()
            .cloned()
            .unwrap_or_else(|| DEFAULT_SESSION.to_owned())
    };
    match cmd.as_str() {
        "passwd" => cli::passwd(args.iter().any(|a| a == "--stdin")),
        "share" => cli::share(&session(&args), true),
        "unshare" => cli::share(&session(&args), false),
        "lock" => cli::lock(),
        "status" => cli::status(),
        "setup" => {
            let dry = args.iter().any(|a| a == "--dry-run");
            let Some(listen) = default_listen() else {
                eprintln!("ec-remote-gateway: XDG_RUNTIME_DIR is not set");
                return 1;
            };
            cli::setup(&listen, dry)
        }
        "serve" => serve_cmd(args),
        _ => {
            eprint!("{USAGE}");
            64
        }
    }
}

fn serve_cmd(mut args: Vec<String>) -> i32 {
    let listen = match flag(&mut args, "--listen") {
        Some(s) => match net::Listen::parse(&s) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("ec-remote-gateway: {e}");
                return 64;
            }
        },
        None => match default_listen() {
            Some(l) => l,
            None => {
                eprintln!("ec-remote-gateway: XDG_RUNTIME_DIR is not set");
                return 1;
            }
        },
    };
    let assets =
        flag(&mut args, "--assets").map_or_else(|| PathBuf::from(DEFAULT_ASSETS), PathBuf::from);
    let dev_login = flag(&mut args, "--dev-login");
    let (Some(dir), Some(allow_path), Some(password_path)) = (
        store::state_dir(),
        store::allow_path(),
        store::password_path(),
    ) else {
        eprintln!("ec-remote-gateway: HOME is not set");
        return 1;
    };
    let host = flag(&mut args, "--host").or_else(|| cli::saved_host(&dir));
    if dev_login.is_some() {
        if !matches!(listen, net::Listen::Tcp(_)) {
            eprintln!("ec-remote-gateway: --dev-login is for loopback development only");
            return 64;
        }
        eprintln!(
            "ec-remote-gateway: DEVELOPMENT MODE: acting as {:?} without Tailscale. Do not expose this.",
            dev_login.as_deref().unwrap_or("")
        );
    } else if host.is_none() {
        eprintln!("ec-remote-gateway: no host is recorded; run `apoth remote setup` first");
        return 1;
    }
    if tailscale::funnel_on() {
        eprintln!(
            "ec-remote-gateway: Tailscale Funnel is on, which would make the shell public. \
             Refusing to start. Turn it off with `tailscale funnel reset`."
        );
        return 1;
    }
    let listener = match net::Listener::bind(&listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("ec-remote-gateway: cannot listen on {listen:?}: {e}");
            return 1;
        }
    };
    let shared = serve::Shared::new(serve::Cfg {
        assets,
        host,
        dev_login,
        allow_path,
        password_path,
    });
    eprintln!("ec-remote-gateway: listening on {listen:?}");
    let live = Arc::new(AtomicUsize::new(0));
    loop {
        let s = match listener.accept() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("ec-remote-gateway: accept failed: {e}");
                std::thread::sleep(std::time::Duration::from_millis(200));
                continue;
            }
        };
        if live.fetch_add(1, Ordering::AcqRel) >= MAX_CONNS {
            live.fetch_sub(1, Ordering::AcqRel);
            continue;
        }
        let (sh, live) = (shared.clone(), live.clone());
        std::thread::spawn(move || {
            serve::handle(&sh, s);
            live.fetch_sub(1, Ordering::AcqRel);
        });
    }
}
