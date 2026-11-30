// SPDX-License-Identifier: AGPL-3.0-only
//! The remote shell end to end (ADR 0133): a real `apotheosis --server`, the real
//! `ec-remote-gateway`, and a client that speaks HTTP and WebSocket to it by hand.
//!
//! Skipped (with a message) when the sibling `apotheosis` binary is not built. The gateway
//! runs in its development mode (loopback TCP, `--dev-login`), which still checks the
//! allowlist, the master password, the lease and the server's refusals; only the Tailscale
//! identity header is replaced.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use apoth_proto::mux::{Decoded, PaneEntry, RecordDecoder, ServerMsg, ViewMsg};

const PASSWORD: &str = "correct horse battery";

fn gateway_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ec-remote-gateway"))
}

fn apotheosis_bin() -> Option<PathBuf> {
    let p = gateway_bin().parent()?.join("apotheosis");
    p.is_file().then_some(p)
}

struct Rig {
    dir: PathBuf,
    server: Child,
    gateway: Child,
    port: u16,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.gateway.kill();
        let _ = self.gateway.wait();
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn env(c: &mut Command, dir: &Path) {
    c.env("XDG_RUNTIME_DIR", dir)
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("home/.config"))
        .env("XDG_CACHE_HOME", dir.join("home/.cache"))
        .env("SHELL", "/bin/sh")
        .env("ENV", "/dev/null")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("APOTHEOSIS_SOCKET");
}

fn rig(name: &str, lease: &str, shared: bool) -> Option<Rig> {
    let Some(apoth) = apotheosis_bin() else {
        eprintln!("skipped: the apotheosis binary is not built next to the gateway");
        return None;
    };
    let dir = std::env::temp_dir().join(format!("gwe2e{name}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home/.config")).unwrap();
    std::fs::create_dir_all(dir.join("state")).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    // The master password, through the same code path an owner uses with a pipe.
    let mut p = Command::new(gateway_bin());
    env(&mut p, &dir);
    let mut child = p
        .args(["passwd", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{PASSWORD}").unwrap();
    assert!(child.wait().unwrap().success(), "passwd --stdin");
    std::fs::write(dir.join("state/eclipse/remote-shell/allow"), "tester\n").unwrap();

    let mut s = Command::new(&apoth);
    env(&mut s, &dir);
    if shared {
        s.env("APOTH_TEST_SHARED", "1");
    }
    s.env("APOTH_TEST_GATEWAY_EXE", gateway_bin())
        .env(
            "APOTH_TEST_INDICATOR",
            format!("file:{}", dir.join("ind.log").display()),
        )
        .env("APOTH_TEST_LEASE", lease)
        .env_remove("APOTH_TEST_ATTACH_EXE")
        .args(["--server", "--session", "remote"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let server = s.spawn().expect("spawn server");
    let sock = dir.join("apotheosis/server-remote.sock");
    let t0 = Instant::now();
    while std::os::unix::net::UnixStream::connect(&sock).is_err() {
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "server never listened"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let port = free_port();
    let mut g = Command::new(gateway_bin());
    env(&mut g, &dir);
    let gateway = g
        .args([
            "serve",
            "--listen",
            &format!("tcp:127.0.0.1:{port}"),
            "--dev-login",
            "tester",
            "--assets",
            dir.to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn gateway");
    let t0 = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "gateway never listened"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    Some(Rig {
        dir,
        server,
        gateway,
        port,
    })
}

struct Reply {
    status: u16,
    head: String,
    body: String,
}

fn http(port: u16, method: &str, path: &str, cookie: Option<&str>, body: &str) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(c) = cookie {
        req.push_str(&format!("Cookie: ec_rs={c}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    Reply {
        status,
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

fn login(port: u16, pw: &str) -> Reply {
    http(
        port,
        "POST",
        "/api/login",
        None,
        &format!("{{\"password\":\"{pw}\"}}"),
    )
}

fn cookie_of(r: &Reply) -> String {
    r.head
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: ec_rs="))
        .and_then(|v| v.split(';').next())
        .expect("a session cookie")
        .to_owned()
}

struct Ws {
    s: TcpStream,
    dec: RecordDecoder,
    msgs: Vec<ServerMsg>,
}

impl Ws {
    /// The handshake's status line, and the socket if it was upgraded.
    fn open(port: u16, cookie: Option<&str>, origin: &str) -> Result<Ws, u16> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let mut req = format!(
            "GET /ws?session=remote HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\nOrigin: {origin}\r\n"
        );
        if let Some(c) = cookie {
            req.push_str(&format!("Cookie: ec_rs={c}\r\n"));
        }
        req.push_str("\r\n");
        s.write_all(req.as_bytes()).unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match s.read(&mut b) {
                Ok(1) => head.push(b[0]),
                Ok(_) => break,
                Err(_) if head.is_empty() => continue,
                Err(_) => break,
            }
            if head.len() > 8192 {
                break;
            }
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let code: u16 = head
            .split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        if code != 101 {
            return Err(code);
        }
        assert!(
            head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "accept key: {head}"
        );
        Ok(Ws {
            s,
            dec: RecordDecoder::new(),
            msgs: Vec::new(),
        })
    }

    fn send(&mut self, m: &ViewMsg) {
        let p = m.encode();
        let mask = [1u8, 2, 3, 4];
        let mut f = vec![0x82];
        if p.len() < 126 {
            f.push(0x80 | p.len() as u8);
        } else {
            f.push(0x80 | 126);
            f.extend_from_slice(&(p.len() as u16).to_be_bytes());
        }
        f.extend_from_slice(&mask);
        f.extend(p.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
        let _ = self.s.write_all(&f);
    }

    /// Read what has arrived: returns false once the server closed.
    fn pump(&mut self) -> bool {
        let mut h = [0u8; 2];
        match self.s.read_exact(&mut h) {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return true;
            }
            Err(_) => return false,
        }
        let op = h[0] & 0x0f;
        let mut len = usize::from(h[1] & 0x7f);
        if len == 126 {
            let mut b = [0u8; 2];
            self.s.read_exact(&mut b).unwrap();
            len = usize::from(u16::from_be_bytes(b));
        } else if len == 127 {
            let mut b = [0u8; 8];
            self.s.read_exact(&mut b).unwrap();
            len = u64::from_be_bytes(b) as usize;
        }
        let mut p = vec![0u8; len];
        self.s
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        self.s.read_exact(&mut p).unwrap();
        self.s
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        match op {
            0x2 => {
                self.dec.feed(&p);
                while let Some(r) = self.dec.next_record() {
                    if let Ok(Ok(Decoded::Msg(m))) = r.map(ServerMsg::decode) {
                        self.msgs.push(m);
                    }
                }
                true
            }
            0x8 => false,
            _ => true,
        }
    }

    fn wait(&mut self, what: &str, f: impl Fn(&[ServerMsg]) -> bool) {
        let t0 = Instant::now();
        while !f(&self.msgs) {
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "timed out waiting for {what}"
            );
            assert!(self.pump(), "the stream closed while waiting for {what}");
        }
    }

    fn screen_has(&self, needle: &str) -> bool {
        self.msgs.iter().any(|m| match m {
            ServerMsg::Tee { bytes, .. } => String::from_utf8_lossy(bytes).contains(needle),
            _ => false,
        })
    }
}

fn indicator(rig: &Rig) -> Vec<String> {
    std::fs::read_to_string(rig.dir.join("ind.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn server_up(rig: &Rig) -> bool {
    std::os::unix::net::UnixStream::connect(rig.dir.join("apotheosis/server-remote.sock")).is_ok()
}

#[test]
fn password_then_lease_then_a_working_shell_then_lock() {
    let Some(rig) = rig("flow", "30000,20000,100", true) else {
        return;
    };
    let port = rig.port;

    // Locked: the page loads, a status says locked, and a websocket is refused.
    assert_eq!(http(port, "GET", "/", None, "").status, 200);
    let st = http(port, "GET", "/api/status", None, "");
    assert!(st.body.contains("\"unlocked\":false"), "{}", st.body);
    assert!(
        st.body.contains("\"remote\""),
        "the shared session is listed: {}",
        st.body
    );
    assert_eq!(
        Ws::open(port, None, &format!("http://127.0.0.1:{port}")).err(),
        Some(401)
    );

    // A wrong password is refused and gets no cookie.
    let bad = login(port, "not the password");
    assert_eq!(bad.status, 401);
    assert!(!bad.head.contains("Set-Cookie: ec_rs=ey"), "{}", bad.head);

    // The right one unlocks: the cookie is locked down and the compositor is told.
    let ok = login(port, PASSWORD);
    assert_eq!(ok.status, 200, "{}", ok.body);
    for f in ["HttpOnly", "Secure", "SameSite=Strict"] {
        assert!(ok.head.contains(f), "{f}: {}", ok.head);
    }
    let cookie = cookie_of(&ok);
    assert!(
        indicator(&rig).iter().any(|l| l.starts_with("unlocked")),
        "{:?}",
        indicator(&rig)
    );

    // A websocket from another origin is refused, even with the cookie.
    assert_eq!(
        Ws::open(port, Some(&cookie), "https://evil.test").err(),
        Some(403)
    );

    // The real thing: attach, type into the shell, see it come back.
    let mut ws =
        Ws::open(port, Some(&cookie), &format!("http://127.0.0.1:{port}")).expect("upgrade");
    ws.wait("welcome", |m| {
        m.iter().any(|x| matches!(x, ServerMsg::Welcome { .. }))
    });
    ws.send(&ViewMsg::Attach);
    ws.wait("panes", |m| {
        m.iter()
            .any(|x| matches!(x, ServerMsg::Panes(p) if !p.is_empty()))
    });
    let pane = ws
        .msgs
        .iter()
        .find_map(|m| match m {
            ServerMsg::Panes(p) => p.first().map(|e: &PaneEntry| e.pane),
            _ => None,
        })
        .unwrap();
    ws.wait("snapshot", |m| {
        m.iter().any(|x| matches!(x, ServerMsg::SnapEnd { .. }))
    });
    ws.send(&ViewMsg::Input {
        pane,
        bytes: b"echo PHONE-$((6*7))\n".to_vec(),
    });
    let t0 = Instant::now();
    while !ws.screen_has("PHONE-42") {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the shell never answered"
        );
        assert!(ws.pump());
    }
    assert!(
        indicator(&rig).iter().any(|l| l.starts_with("attached")),
        "{:?}",
        indicator(&rig)
    );

    // The page cannot widen what the lease allows: these are dropped by the gateway.
    ws.send(&ViewMsg::KillSession);
    ws.send(&ViewMsg::DetachAll);
    ws.send(&ViewMsg::Share { on: false });
    ws.send(&ViewMsg::LeaseRevoke);
    std::thread::sleep(Duration::from_millis(500));
    assert!(server_up(&rig), "the session survived the page's attempts");
    ws.send(&ViewMsg::Input {
        pane,
        bytes: b"echo STILL-HERE\n".to_vec(),
    });
    let t0 = Instant::now();
    while !ws.screen_has("STILL-HERE") {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the lease was cut by a page message"
        );
        assert!(ws.pump());
    }

    // Lock from the page: the stream ends, the cookie is dead, the panes live on.
    let lock = http(port, "POST", "/api/lock", Some(&cookie), "");
    assert_eq!(lock.status, 200);
    let t0 = Instant::now();
    while ws.pump() {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the websocket outlived the lock"
        );
    }
    assert_eq!(
        Ws::open(port, Some(&cookie), &format!("http://127.0.0.1:{port}")).err(),
        Some(401)
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(indicator(&rig).last().map(String::as_str), Some("locked"));
    assert!(server_up(&rig), "locking ends access, not the session");
}

#[test]
fn three_wrong_passwords_lock_everyone_out() {
    let Some(rig) = rig("limit", "30000,20000,100", true) else {
        return;
    };
    let port = rig.port;
    for _ in 0..3 {
        assert_eq!(login(port, "nope nope nope").status, 401);
    }
    // Now even the right password is refused for a while.
    let r = login(port, PASSWORD);
    assert_eq!(r.status, 429, "{}", r.body);
    assert!(r.head.contains("Retry-After"));
}

#[test]
fn the_lease_runs_out_and_reauth_extends_it() {
    // Cap 3 s, extend allowed in the last 2 s.
    let Some(rig) = rig("expiry", "3000,2000,100", true) else {
        return;
    };
    let port = rig.port;
    let ok = login(port, PASSWORD);
    assert_eq!(ok.status, 200, "{}", ok.body);
    let cookie = cookie_of(&ok);

    // Too early: the server refuses and the cookie stays good.
    let early = http(
        port,
        "POST",
        "/api/extend",
        Some(&cookie),
        &format!("{{\"password\":\"{PASSWORD}\"}}"),
    );
    assert_eq!(early.status, 409, "{}", early.body);

    // Inside the window, with the password, it extends.
    std::thread::sleep(Duration::from_millis(1200));
    let ext = http(
        port,
        "POST",
        "/api/extend",
        Some(&cookie),
        &format!("{{\"password\":\"{PASSWORD}\"}}"),
    );
    assert_eq!(ext.status, 200, "{}", ext.body);
    // Extending without the password does not.
    let nopw = http(port, "POST", "/api/extend", Some(&cookie), "{}");
    assert_eq!(nopw.status, 400);

    // Left alone it locks.
    std::thread::sleep(Duration::from_millis(3500));
    let st = http(port, "GET", "/api/status", Some(&cookie), "");
    assert!(st.body.contains("\"unlocked\":false"), "{}", st.body);
    assert_eq!(
        Ws::open(port, Some(&cookie), &format!("http://127.0.0.1:{port}")).err(),
        Some(401)
    );
}

#[test]
fn a_login_that_is_not_allowed_gets_nothing() {
    let Some(rig) = rig("allow", "30000,20000,100", true) else {
        return;
    };
    std::fs::write(
        rig.dir.join("state/eclipse/remote-shell/allow"),
        "someone-else\n",
    )
    .unwrap();
    let r = http(rig.port, "GET", "/api/status", None, "");
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(login(rig.port, PASSWORD).status, 403);
}

/// The owner's `share` is the same binary as the daemon. It must work for the owner (the server
/// refuses the *gateway* the right to share), and only `serve` counts as the gateway: a lease
/// still needs the password afterwards. This is the real argv rule; no debug stand-in is set.
#[test]
fn the_share_command_is_the_owners_tool_and_only_serve_is_the_gateway() {
    let Some(rig) = rig("sharecli", "30000,20000,100", false) else {
        return;
    };
    let port = rig.port;
    // Not shared yet: the page cannot unlock anything.
    let r = login(port, PASSWORD);
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(r.body.contains("no session is shared"), "{}", r.body);

    // The real command, as `apoth remote share` runs it.
    let mut c = Command::new(gateway_bin());
    env(&mut c, &rig.dir);
    let out = c.args(["share", "remote"]).output().unwrap();
    assert!(
        out.status.success(),
        "share failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // Now the page can unlock it, with the password.
    let ok = login(port, PASSWORD);
    assert_eq!(ok.status, 200, "{}", ok.body);
}
