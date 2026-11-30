// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-remote-gateway` subcommands (ADR 0133): the owner's side of the add-on, run at the
//! host. `apoth remote ...` runs these. Nothing here can mint a lease: that is the gateway's
//! alone, after the master password.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use apoth_proto::mux::ViewMsg;
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
use zeroize::Zeroizing;

use crate::{mux, net, store, tailscale};

/// A line from the terminal with echo off. Reads `/dev/tty`, so it works under a pipe and
/// never needs a paste.
fn read_secret(prompt: &str) -> io::Result<Zeroizing<String>> {
    let tty = File::options().read(true).write(true).open("/dev/tty")?;
    let orig = tcgetattr(&tty)?;
    let mut quiet = orig.clone();
    quiet.local_modes.remove(LocalModes::ECHO);
    tcsetattr(&tty, OptionalActions::Flush, &quiet)?;
    struct Restore<'a>(&'a File, rustix::termios::Termios);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = tcsetattr(self.0, OptionalActions::Flush, &self.1);
        }
    }
    let _restore = Restore(&tty, orig);
    let mut out = tty.try_clone()?;
    write!(out, "{prompt}")?;
    out.flush()?;
    let mut line = Zeroizing::new(String::new());
    BufReader::new(&tty).read_line(&mut line)?;
    writeln!(out)?;
    let trimmed = line.trim_end_matches(['\n', '\r']).to_owned();
    Ok(Zeroizing::new(trimmed))
}

/// `passwd --stdin`: one line from a pipe, for provisioning scripts and tests. The tty
/// prompt below stays the default; this never prompts, so a bad entry is an error.
fn passwd_stdin() -> i32 {
    let mut line = Zeroizing::new(String::new());
    if io::stdin().lock().read_line(&mut line).is_err() {
        eprintln!("ec-remote-gateway: cannot read standard input");
        return 1;
    }
    let pw = Zeroizing::new(line.trim_end_matches(['\n', '\r']).to_owned());
    if pw.chars().count() < store::MIN_LEN {
        eprintln!(
            "ec-remote-gateway: use at least {} characters",
            store::MIN_LEN
        );
        return 1;
    }
    save_password(&pw)
}

fn save_password(pw: &str) -> i32 {
    let Some(path) = store::password_path() else {
        eprintln!("ec-remote-gateway: HOME is not set");
        return 1;
    };
    let v = match store::make_verifier(pw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ec-remote-gateway: {e}");
            return 1;
        }
    };
    let ok = path
        .parent()
        .map_or(Ok(()), store::private_dir)
        .and_then(|()| store::write_private(&path, v.as_bytes()));
    match ok {
        Ok(()) => {
            println!("Saved.");
            0
        }
        Err(e) => {
            eprintln!("ec-remote-gateway: cannot write {}: {e}", path.display());
            1
        }
    }
}

/// `passwd`: set the dedicated master password. Re-asks on a bad entry, never needs a paste.
pub(crate) fn passwd(stdin: bool) -> i32 {
    if stdin {
        return passwd_stdin();
    }
    println!(
        "Set the remote-shell master password. It is separate from your login password,\n\
         stored only as an Argon2id hash, and asked for on your phone to unlock the shell."
    );
    let pw = loop {
        let a = match read_secret("New master password: ") {
            Ok(a) => a,
            Err(e) => {
                eprintln!("ec-remote-gateway: cannot read the terminal: {e}");
                return 1;
            }
        };
        if a.chars().count() < store::MIN_LEN {
            eprintln!("Use at least {} characters. Try again.", store::MIN_LEN);
            continue;
        }
        let b = match read_secret("Again: ") {
            Ok(b) => b,
            Err(e) => {
                eprintln!("ec-remote-gateway: cannot read the terminal: {e}");
                return 1;
            }
        };
        if *a != *b {
            eprintln!("They did not match. Try again.");
            continue;
        }
        break a;
    };
    save_password(&pw)
}

fn apotheosis_bin() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("apotheosis")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| "apotheosis".into())
}

/// Start `apotheosis --server --session NAME` if it is not running, and wait for its socket.
fn ensure_server(session: &str) -> Result<(), String> {
    let path = mux::socket(session).ok_or("session names are 1-64 of A-Z a-z 0-9 . _ -")?;
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Ok(());
    }
    Command::new(apotheosis_bin())
        .args(["--server", "--session", session])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start apotheosis: {e}"))?;
    let t0 = Instant::now();
    while std::os::unix::net::UnixStream::connect(&path).is_err() {
        if t0.elapsed() > Duration::from_secs(10) {
            return Err("the session server did not start".to_owned());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

pub(crate) fn share(session: &str, on: bool) -> i32 {
    if on && let Err(e) = ensure_server(session) {
        eprintln!("ec-remote-gateway: {e}");
        return 1;
    }
    match mux::lease_once(session, &ViewMsg::Share { on }) {
        Ok(l) => {
            if on {
                println!(
                    "Session {session:?} is shared. It can be unlocked from your phone \
                     (shared: {}).",
                    l.shared
                );
            } else {
                println!("Session {session:?} is private again; any remote lease has ended.");
            }
            0
        }
        Err(e) => {
            eprintln!("ec-remote-gateway: {e}");
            1
        }
    }
}

/// End every lease now.
pub(crate) fn lock() -> i32 {
    let mut n = 0;
    for (name, l) in mux::statuses() {
        if l.remaining_s > 0 && mux::lease_once(&name, &ViewMsg::LeaseRevoke).is_ok() {
            n += 1;
        }
    }
    println!("Locked {n} session(s).");
    0
}

pub(crate) fn status() -> i32 {
    let rows = mux::statuses();
    if rows.is_empty() {
        println!("No session server is running.");
    }
    for (name, l) in rows {
        let state = match (l.shared, l.remaining_s) {
            (false, _) => "private".to_owned(),
            (true, 0) => "shared, locked".to_owned(),
            (true, s) => format!("shared, unlocked for {}m{:02}s", s / 60, s % 60),
        };
        println!("{name}: {state}");
    }
    println!(
        "master password: {}",
        if store::password_path().is_some_and(|p| p.exists()) {
            "set"
        } else {
            "not set (apoth remote passwd)"
        }
    );
    println!(
        "allowlist: {}",
        store::allow_path()
            .map(|p| store::read_allow(&p))
            .map_or_else(|| "?".to_owned(), |a| a.join(", "))
    );
    if tailscale::funnel_on() {
        println!(
            "WARNING: Tailscale Funnel is on. The shell would be public; the gateway refuses to run."
        );
    }
    0
}

/// `setup`: connect the gateway to Tailscale. `dry` prints what it would do.
pub(crate) fn setup(listen: &net::Listen, dry: bool) -> i32 {
    if !tailscale::installed() {
        println!(
            "Tailscale is not installed. The remote shell is reached over your tailnet, so you\n\
             need one first. Install: {}\n\
             Downloads: {}\n\
             Then run `tailscale up` and `apoth remote setup` again.",
            tailscale::INSTALL_URL,
            tailscale::DOWNLOAD_URL
        );
        return 1;
    }
    let me = match tailscale::me() {
        Ok(m) => m,
        Err(e) => {
            println!("{e}");
            println!("Set up a tailnet: {}", tailscale::INSTALL_URL);
            return 1;
        }
    };
    if tailscale::funnel_on() {
        println!(
            "Tailscale Funnel is on, which would put the shell on the public internet.\n\
             Turn it off first: `tailscale funnel reset`. Nothing was changed."
        );
        return 1;
    }
    let Some(sock) = net::socket_path(listen) else {
        eprintln!("ec-remote-gateway: setup needs a unix listen address");
        return 1;
    };
    let (Some(dir), Some(allow)) = (store::state_dir(), store::allow_path()) else {
        eprintln!("ec-remote-gateway: HOME is not set");
        return 1;
    };
    println!("Tailnet login: {}", me.login);
    // Never replace another site on this tailnet name: take 443 only when it is free.
    let port = tailscale::pick_port(&tailscale::serve_state(), &sock.display().to_string());
    let addr = page_address(&me.dns_name, port);
    println!("Page address:  {addr}");
    if dry {
        println!(
            "(dry run) would allow {}, record the host, and run tailscale serve.",
            me.login
        );
        return 0;
    }
    let write = || -> io::Result<()> {
        store::private_dir(&dir)?;
        if !allow.exists() {
            store::write_private(
                &allow,
                format!(
                    "# Tailscale logins that may reach the page.\n{}\n",
                    me.login
                )
                .as_bytes(),
            )?;
        }
        store::write_private(&dir.join("host"), format!("{}\n", me.dns_name).as_bytes())
    };
    if let Err(e) = write() {
        eprintln!("ec-remote-gateway: cannot write state: {e}");
        return 1;
    }
    if let Err(e) = tailscale::serve_socket(sock, port) {
        println!(
            "`tailscale serve` failed: {e}\n\
             If it says access denied, allow your user once: `sudo tailscale set --operator=$USER`."
        );
        return 1;
    }
    println!(
        "\nDone. Open {addr} on your phone (on the tailnet), then use Share > Add to\n\
         Home Screen so you never type it. For a shorter address, rename your tailnet in the\n\
         Tailscale admin console. Next: `apoth remote passwd`, `apoth remote share`, and start\n\
         the gateway (systemctl --user start ec-remote-gateway).",
    );
    0
}

/// `https://HOST/`, or `https://HOST:PORT/` when the page is not on 443.
pub(crate) fn page_address(host: &str, port: u16) -> String {
    if port == 443 {
        format!("https://{host}/")
    } else {
        format!("https://{host}:{port}/")
    }
}

/// The saved MagicDNS host `setup` recorded.
pub(crate) fn saved_host(dir: &Path) -> Option<String> {
    let h = std::fs::read_to_string(dir.join("host")).ok()?;
    let h = h.trim();
    (!h.is_empty()).then(|| h.to_owned())
}
