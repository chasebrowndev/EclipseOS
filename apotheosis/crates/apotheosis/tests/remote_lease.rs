// SPDX-License-Identifier: AGPL-3.0-only
//! The remote-shell lease (ADR 0133, T-21 §3 "Leased peer"): `apotheosis --server` with no
//! compositor, and a protocol client that stands in for the gateway.
//!
//! The test binary is the gateway through the debug-build hook `APOTH_TEST_GATEWAY_EXE`,
//! the session starts shared through `APOTH_TEST_SHARED`, the compositor's indicator is the
//! test double `APOTH_TEST_INDICATOR`, and the lease limits shrink to milliseconds through
//! `APOTH_TEST_LEASE=cap,window,gap`. A single process cannot be both the owner's tool and
//! the gateway, so the owner-side rules (who may share, mint or revoke) are unit tests in
//! `server/auth.rs`.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use apoth_proto::mux::{Decoded, MUX_MINOR, RecordDecoder, ServerMsg, ViewMsg};

struct Server {
    child: Child,
    dir: PathBuf,
    sock: PathBuf,
    indicator_log: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Opts {
    shared: bool,
    gateway: bool,
    indicator: &'static str,
    lease: &'static str,
}

impl Opts {
    fn gateway() -> Opts {
        Opts {
            shared: true,
            gateway: true,
            indicator: "log",
            lease: "2000,1500,100",
        }
    }
}

fn start(name: &str, o: &Opts) -> Server {
    let dir = std::env::temp_dir().join(format!("aprl{name}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home/.config")).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let indicator_log = dir.join("indicator.log");
    let (child, sock) = spawn(&dir, &indicator_log, o);
    Server {
        child,
        dir,
        sock,
        indicator_log,
    }
}

impl Server {
    /// Kill the server and start it again in the same directories (a reboot of the session).
    fn restart(&mut self, o: &Opts) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.sock);
        let (child, sock) = spawn(&self.dir, &self.indicator_log, o);
        self.child = child;
        self.sock = sock;
    }
}

fn spawn(dir: &Path, indicator_log: &Path, o: &Opts) -> (Child, PathBuf) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_apotheosis"));
    c.env("XDG_RUNTIME_DIR", dir)
        .env("HOME", dir.join("home"))
        // The owner's share marker goes here, never into the developer's real state dir.
        .env("XDG_STATE_HOME", dir.join("home/.local/state"))
        .env("XDG_CONFIG_HOME", dir.join("home/.config"))
        .env("XDG_CACHE_HOME", dir.join("home/.cache"))
        .env("SHELL", "/bin/sh")
        .env("ENV", "/dev/null")
        .env_remove("APOTHEOSIS_SOCKET")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("APOTH_TEST_ATTACH_EXE")
        .env_remove("APOTH_TEST_SHARED")
        .env_remove("APOTH_TEST_GATEWAY_EXE")
        .env("APOTH_TEST_LEASE", o.lease)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if o.shared {
        c.env("APOTH_TEST_SHARED", "1");
    }
    if o.gateway {
        // The client is this test binary, which is not `ec-remote-gateway serve`; the debug
        // hook stands in for the daemon's argv (tests/e2e.rs in apoth-gateway checks the real one).
        c.env("APOTH_TEST_GATEWAY_ANYARGV", "1");
        c.env("APOTH_TEST_GATEWAY_EXE", std::env::current_exe().unwrap());
    } else {
        // Pre-granted as a plain view, so it is a peer that is not the gateway.
        c.env("APOTH_TEST_ATTACH_EXE", std::env::current_exe().unwrap());
    }
    match o.indicator {
        "log" => c.env(
            "APOTH_TEST_INDICATOR",
            format!("file:{}", indicator_log.display()),
        ),
        // The production default: no compositor channel at all.
        "" => c.env_remove("APOTH_TEST_INDICATOR"),
        other => c.env("APOTH_TEST_INDICATOR", other),
    };
    let child = c
        .args(["--server", "--session", "t"])
        .spawn()
        .expect("spawn the server");
    let sock = dir.join("apotheosis/server-t.sock");
    let t0 = Instant::now();
    while UnixStream::connect(&sock).is_err() {
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "the server never listened"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    (child, sock)
}

struct Client {
    s: UnixStream,
    dec: RecordDecoder,
    got: Vec<ServerMsg>,
    eof: bool,
}

impl Client {
    fn connect(sock: &Path) -> Client {
        let s = UnixStream::connect(sock).expect("connect");
        s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        let mut c = Client {
            s,
            dec: RecordDecoder::new(),
            got: Vec::new(),
            eof: false,
        };
        c.send(&ViewMsg::Hello {
            major: apoth_proto::mux::MUX_MAJOR,
            minor: MUX_MINOR,
            caps: Vec::new(),
            client: "test-gateway".into(),
        });
        c.expect(|m| matches!(m, ServerMsg::Welcome { .. }), "welcome");
        c
    }

    fn send(&mut self, m: &ViewMsg) {
        let _ = self.s.write_all(&m.encode());
    }

    fn pump(&mut self) {
        let mut buf = [0u8; 65536];
        match self.s.read(&mut buf) {
            Ok(0) => self.eof = true,
            Ok(n) => self.dec.feed(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => self.eof = true,
        }
        while let Some(r) = self.dec.next_record() {
            if let Ok(Ok(Decoded::Msg(m))) = r.map(ServerMsg::decode) {
                self.got.push(m);
            }
        }
    }

    /// Wait up to 5 s for a message matching `f`; consumes everything before it.
    fn expect(&mut self, f: impl Fn(&ServerMsg) -> bool, what: &str) -> ServerMsg {
        let t0 = Instant::now();
        loop {
            if let Some(k) = self.got.iter().position(&f) {
                let m = self.got.remove(k);
                self.got.drain(..k.min(self.got.len()));
                return m;
            }
            assert!(
                !self.eof,
                "stream ended while waiting for {what}: {:?}",
                self.got
            );
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "timed out waiting for {what}: {:?}",
                self.got
            );
            self.pump();
        }
    }

    fn refused(&mut self) -> String {
        match self.expect(|m| matches!(m, ServerMsg::Refused { .. }), "refusal") {
            ServerMsg::Refused { reason } => reason,
            _ => unreachable!(),
        }
    }

    fn denied(&mut self) -> String {
        match self.expect(
            |m| matches!(m, ServerMsg::LeaseDenied { .. }),
            "lease denial",
        ) {
            ServerMsg::LeaseDenied { reason } => reason,
            _ => unreachable!(),
        }
    }

    fn lease(&mut self) -> (bool, u32) {
        match self.expect(|m| matches!(m, ServerMsg::Lease { .. }), "lease record") {
            ServerMsg::Lease {
                shared,
                remaining_s,
            } => (shared, remaining_s),
            _ => unreachable!(),
        }
    }

    /// Whether the server closed the stream within `ms`.
    fn closed_within(&mut self, ms: u64) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(ms) {
            self.pump();
            if self.eof {
                return true;
            }
        }
        false
    }
}

fn grant(device: &str) -> ViewMsg {
    ViewMsg::LeaseGrant {
        device: device.into(),
    }
}

fn log(s: &Server) -> Vec<String> {
    std::fs::read_to_string(&s.indicator_log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn locked_until_a_lease_then_attached_then_locked_again() {
    let s = start("flow", &Opts::gateway());

    // Locked: no attach.
    let mut c = Client::connect(&s.sock);
    c.send(&ViewMsg::Attach);
    assert!(c.refused().contains("locked"));

    // Unlock.
    let mut c = Client::connect(&s.sock);
    c.send(&grant("pixel 9"));
    let (shared, left) = c.lease();
    assert!(shared && (1..=2).contains(&left), "lease {left}");
    assert!(
        log(&s)
            .iter()
            .any(|l| l.starts_with("unlocked") && l.ends_with("pixel 9")),
        "the compositor was told it is unlocked: {:?}",
        log(&s)
    );

    // Attach: the panes and a snapshot arrive, and the indicator says attached.
    c.send(&ViewMsg::Attach);
    c.expect(|m| matches!(m, ServerMsg::Panes(_)), "pane list");
    c.expect(|m| matches!(m, ServerMsg::SnapBegin { .. }), "snapshot");
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        log(&s).iter().any(|l| l.starts_with("attached ")),
        "{:?}",
        log(&s)
    );

    // Extending right away is too early (2000 ms left, window 1500 ms).
    c.send(&ViewMsg::LeaseExtend);
    assert!(c.denied().contains("last 15 minutes"));
    // Inside the window it resets to the cap.
    std::thread::sleep(Duration::from_millis(700));
    c.send(&ViewMsg::LeaseExtend);
    let (_, left) = c.lease();
    assert!((1..=2).contains(&left));

    // Left alone it lapses: the stream stays open, but it stops seeing panes.
    let (_, left) = loop {
        let r = c.lease();
        if r.1 == 0 {
            break r;
        }
    };
    assert_eq!(left, 0);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        log(&s).last().map(String::as_str),
        Some("locked"),
        "{:?}",
        log(&s)
    );

    // And a fresh attach is refused again.
    let mut again = Client::connect(&s.sock);
    again.send(&ViewMsg::Attach);
    assert!(again.refused().contains("locked"));
}

#[test]
fn revoking_ends_it_at_once() {
    let s = start("revoke", &Opts::gateway());
    let mut c = Client::connect(&s.sock);
    c.send(&grant("pixel"));
    c.lease();
    c.send(&ViewMsg::Attach);
    c.expect(|m| matches!(m, ServerMsg::SnapBegin { .. }), "snapshot");
    c.send(&ViewMsg::LeaseRevoke);
    let (_, left) = c.lease();
    assert_eq!(left, 0);
    c.send(&ViewMsg::Resync { pane: 1 });
    c.send(&ViewMsg::Input {
        pane: 1,
        bytes: b"echo SHOULD-NOT-RUN\n".to_vec(),
    });
    std::thread::sleep(Duration::from_millis(300));
    c.pump();
    assert!(
        !c.got
            .iter()
            .any(|m| matches!(m, ServerMsg::Tee { .. } | ServerMsg::SnapBegin { .. })),
        "no content after the lease ended: {:?}",
        c.got
    );
}

#[test]
fn an_unshared_session_has_no_lease_and_the_gateway_cannot_share_it() {
    let mut o = Opts::gateway();
    o.shared = false;
    let s = start("unshared", &o);
    let mut c = Client::connect(&s.sock);
    c.send(&grant("pixel"));
    assert!(c.denied().contains("not shared"));
    c.send(&ViewMsg::Share { on: true });
    assert!(c.denied().contains("owner"));
    let (shared, left) = {
        c.send(&ViewMsg::LeaseStatus);
        c.lease()
    };
    assert!(!shared && left == 0);
}

#[test]
fn no_indicator_no_shell() {
    for ind in ["refuse", "none"] {
        let mut o = Opts::gateway();
        o.indicator = if ind == "none" { "" } else { ind };
        let s = start(&format!("ind{ind}"), &o);
        let mut c = Client::connect(&s.sock);
        c.send(&grant("pixel"));
        assert!(
            c.denied().contains("indicator"),
            "the compositor's refusal ({ind}) must end the lease"
        );
        let (_, left) = {
            c.send(&ViewMsg::LeaseStatus);
            c.lease()
        };
        assert_eq!(left, 0);
        c.send(&ViewMsg::Attach);
        assert!(!c.refused().is_empty());
    }
}

#[test]
fn the_gateway_cannot_kill_the_session_or_detach_other_views() {
    let s = start("limits", &Opts::gateway());
    for m in [ViewMsg::KillSession, ViewMsg::DetachAll] {
        let mut c = Client::connect(&s.sock);
        c.send(&m);
        assert!(
            !c.refused().is_empty(),
            "{m:?} must be refused to the gateway"
        );
        assert!(c.closed_within(2000));
    }
    // The server is still up.
    assert!(UnixStream::connect(&s.sock).is_ok());
}

#[test]
fn a_peer_that_is_not_the_gateway_cannot_mint_a_lease() {
    let mut o = Opts::gateway();
    o.gateway = false;
    let s = start("notgw", &o);
    let mut c = Client::connect(&s.sock);
    c.send(&grant("pixel"));
    assert!(c.denied().contains("gateway"));
    c.send(&ViewMsg::LeaseExtend);
    assert!(c.denied().contains("gateway"));
    // The same peer is the owner's tool: it may share, status and revoke.
    c.send(&ViewMsg::Share { on: true });
    let (shared, _) = c.lease();
    assert!(shared);
}

/// The owner's share survives a restart of the session server, so the phone works after a reboot
/// with no command. It is the owner's tool that writes it, and unsharing removes it.
#[test]
fn the_owners_share_survives_a_restart() {
    let o = Opts {
        shared: false,
        gateway: false,
        indicator: "log",
        lease: "2000,1500,100",
    };
    let mut s = start("persist", &o);
    let shared = |s: &Server| {
        let mut c = Client::connect(&s.sock);
        c.send(&ViewMsg::LeaseStatus);
        c.lease().0
    };
    assert!(!shared(&s), "a fresh session is private");

    let mut c = Client::connect(&s.sock);
    c.send(&ViewMsg::Share { on: true });
    assert!(c.lease().0);
    drop(c);
    assert!(
        s.dir
            .join("home/.local/state/eclipse/remote-shell/shared/t")
            .exists(),
        "the choice is written"
    );
    s.restart(&o);
    assert!(shared(&s), "still shared after a restart");

    let mut c = Client::connect(&s.sock);
    c.send(&ViewMsg::Share { on: false });
    assert!(!c.lease().0);
    drop(c);
    s.restart(&o);
    assert!(!shared(&s), "private again stays private after a restart");
}
