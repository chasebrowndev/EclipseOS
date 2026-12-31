// SPDX-License-Identifier: AGPL-3.0-only
//! The gateway's request handling (ADR 0133).
//!
//! Every request first passes `identify`: it came through `tailscale serve` (its identity
//! header is present), for the expected `Host`, from a login on the allowlist. A login is
//! never enough to get a shell: `POST /api/login` also needs the master password, then asks
//! each shared session's server for a lease. The server decides; the cookie only remembers
//! that this browser passed, and dies with the lease.

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apoth_proto::mux::{Decoded, RecordDecoder, ViewMsg};
use ec_ipc::accent::Accent;
use serde_json::{Value, json};
use zeroize::Zeroize;

use crate::http::{self, ParseError, Request, Response};
use crate::mux::{self, Conn};
use crate::net::Stream;
use crate::store::{self, Limiter};
use crate::ws::{self, Frame};

const COOKIE: &str = "ec_rs";
const INDEX: &str = include_str!("../web/index.html");
const CSS: &str = include_str!("../web/app.css");
const JS: &str = include_str!("../web/app.js");
const MANIFEST: &str = include_str!("../web/manifest.webmanifest");
const ICON: &str = include_str!("../web/icon.svg");

pub(crate) struct Cfg {
    /// Where `apoth_web.wasm` lives (packaged under /usr/share/eclipse/remote-shell).
    pub(crate) assets: PathBuf,
    /// The MagicDNS name the page is served under; a request for any other `Host` is refused
    /// (DNS rebinding). `None` only in development.
    pub(crate) host: Option<String>,
    /// Development only: skip the Tailscale identity header and act as this login.
    pub(crate) dev_login: Option<String>,
    pub(crate) allow_path: PathBuf,
    pub(crate) password_path: PathBuf,
}

struct Token {
    login: String,
    until: Instant,
}

pub(crate) struct Shared {
    pub(crate) cfg: Cfg,
    limiter: Mutex<Limiter>,
    tokens: Mutex<HashMap<String, Token>>,
}

impl Shared {
    pub(crate) fn new(cfg: Cfg) -> Arc<Shared> {
        Arc::new(Shared {
            cfg,
            limiter: Mutex::new(Limiter::default()),
            tokens: Mutex::new(HashMap::new()),
        })
    }

    fn token_valid(&self, tok: &str, login: &str) -> Option<Instant> {
        let mut t = self.tokens.lock().ok()?;
        let now = Instant::now();
        t.retain(|_, v| v.until > now);
        t.get(tok).filter(|v| v.login == login).map(|v| v.until)
    }

    fn mint(&self, login: &str, until: Instant) -> Option<String> {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).ok()?;
        let tok: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        self.tokens.lock().ok()?.insert(
            tok.clone(),
            Token {
                login: login.to_owned(),
                until,
            },
        );
        Some(tok)
    }

    fn set_until(&self, tok: &str, until: Instant) {
        if let Ok(mut t) = self.tokens.lock()
            && let Some(v) = t.get_mut(tok)
        {
            v.until = until;
        }
    }

    /// Every lease ended: no cookie is worth anything.
    fn drop_all(&self) {
        if let Ok(mut t) = self.tokens.lock() {
            t.clear();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub(crate) login: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Deny(pub(crate) u16, pub(crate) &'static str);

/// The host the browser asked for. `tailscale serve` proxying to a unix socket rewrites `Host`
/// to `localhost` and carries the real name in `X-Forwarded-Host`, so that wins when present;
/// the socket is `0600` and only the Tailscale daemon (or the owner) can set either.
pub(crate) fn public_host(req: &Request) -> Option<&str> {
    req.header("x-forwarded-host")
        .or_else(|| req.header("host"))
}

/// `name:443` -> `name`: the page may be served on a port other than 443 (another site can own
/// that one), and the browser's host then carries it. Only a trailing all-digit port is removed.
fn strip_port(h: &str) -> &str {
    match h.rsplit_once(':') {
        Some((n, p)) if !n.is_empty() && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            n
        }
        _ => h,
    }
}

/// Who is asking. Fail-closed: no header, wrong host or an empty allowlist all deny.
pub(crate) fn identify(
    host: Option<&str>,
    dev_login: Option<&str>,
    req_host: Option<&str>,
    tailscale_login: Option<&str>,
    allow: &[String],
) -> Result<Identity, Deny> {
    if let Some(h) = host
        && req_host
            .map(|r| strip_port(r).to_ascii_lowercase())
            .as_deref()
            != Some(&h.to_ascii_lowercase())
    {
        return Err(Deny(403, "wrong host"));
    }
    let login = match (dev_login, tailscale_login) {
        (Some(d), _) => d,
        (None, Some(l)) if !l.is_empty() => l,
        _ => return Err(Deny(403, "open this page through your tailnet address")),
    };
    if allow.is_empty() {
        return Err(Deny(
            403,
            "no login is allowed yet: run `apoth remote setup` on the host",
        ));
    }
    if !allow.iter().any(|a| a == login) {
        return Err(Deny(403, "this login is not on the allowlist"));
    }
    Ok(Identity {
        login: login.to_owned(),
    })
}

/// The `Origin` of a websocket upgrade must be this page's own origin.
pub(crate) fn origin_ok(origin: Option<&str>, host: Option<&str>) -> bool {
    let (Some(o), Some(h)) = (origin, host) else {
        return false;
    };
    let rest = o
        .strip_prefix("https://")
        .or_else(|| o.strip_prefix("http://"));
    rest.is_some_and(|r| r.eq_ignore_ascii_case(h))
}

fn read_password(body: &mut Vec<u8>) -> Option<zeroize::Zeroizing<String>> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let pw = v.get("password")?.as_str()?.to_owned();
    body.zeroize();
    Some(zeroize::Zeroizing::new(pw))
}

fn session_json(rows: &[(String, mux::Lease)]) -> Value {
    Value::Array(
        rows.iter()
            .filter(|(_, l)| l.shared)
            .map(|(n, l)| json!({"name": n, "remaining_s": l.remaining_s}))
            .collect(),
    )
}

fn cookie_header(tok: &str, max_age: u64) -> String {
    format!("{COOKIE}={tok}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={max_age}")
}

fn clear_cookie() -> String {
    cookie_header("", 0)
}

fn min_remaining(rows: &[(String, mux::Lease)]) -> u32 {
    rows.iter()
        .filter(|(_, l)| l.shared && l.remaining_s > 0)
        .map(|(_, l)| l.remaining_s)
        .min()
        .unwrap_or(0)
}

fn verify_password(sh: &Shared, mut body: Vec<u8>) -> Result<(), Response> {
    let now = Instant::now();
    if let Ok(mut l) = sh.limiter.lock()
        && let Some(wait) = l.locked_for(now)
    {
        let mut r = Response::json(
            429,
            &json!({"error": "too many wrong passwords", "retry_after_s": wait.as_secs() + 1}),
        );
        r.extra
            .push(("Retry-After", (wait.as_secs() + 1).to_string()));
        return Err(r);
    }
    let Some(pw) = read_password(&mut body) else {
        return Err(Response::json(
            400,
            &json!({"error": "send {\"password\": ...}"}),
        ));
    };
    let Ok(verifier) = std::fs::read_to_string(&sh.cfg.password_path) else {
        return Err(Response::json(
            503,
            &json!({"error": "no master password is set: run `apoth remote passwd` on the host"}),
        ));
    };
    if store::check_verifier(&verifier, &pw) {
        if let Ok(mut l) = sh.limiter.lock() {
            l.record_success();
        }
        Ok(())
    } else {
        if let Ok(mut l) = sh.limiter.lock() {
            l.record_failure(Instant::now());
        }
        Err(Response::json(401, &json!({"error": "wrong password"})))
    }
}

/// Handle one connection.
pub(crate) fn handle(sh: &Arc<Shared>, mut s: Stream) {
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let probe = match s.try_clone() {
        Ok(p) => p,
        Err(_) => return,
    };
    let req = match http::read_request(&mut s, |d| {
        let _ = probe.set_read_timeout(Some(d));
    }) {
        Ok(r) => r,
        Err(ParseError::TooLarge) => {
            let _ = Response::text(413, "too large").write(&mut s);
            return;
        }
        Err(ParseError::Bad(why)) => {
            let _ = Response::text(400, why).write(&mut s);
            return;
        }
        Err(ParseError::Incomplete) => return,
    };
    let allow = store::read_allow(&sh.cfg.allow_path);
    let id = match identify(
        sh.cfg.host.as_deref(),
        sh.cfg.dev_login.as_deref(),
        public_host(&req),
        req.header("tailscale-user-login"),
        &allow,
    ) {
        Ok(i) => i,
        Err(Deny(code, why)) => {
            let _ = Response::text(code, why).write(&mut s);
            return;
        }
    };
    if req.path == "/ws" {
        return relay(sh, &id, &req, s);
    }
    let resp = route(sh, &id, req);
    let _ = resp.write(&mut s);
}

/// The desktop accent, or the shipped one when no compositor answers.
fn accent() -> Accent {
    ec_ipc::accent::accent().unwrap_or_default()
}

/// The stylesheet with the accent appended: the page's CSP rules out inline style.
fn themed_css(a: Accent) -> String {
    format!(
        "{CSS}\n:root{{--accent:#{:06x}}}\n@media(prefers-color-scheme:light){{:root{{--accent:#{:06x}}}}}\n",
        a.text_dark, a.text_light
    )
}

fn themed_icon(a: Accent) -> String {
    ICON.replace("#f2c33c", &format!("#{:06x}", a.fill))
}

fn route(sh: &Arc<Shared>, id: &Identity, req: Request) -> Response {
    let tok = req.cookie(COOKIE).map(str::to_owned);
    let valid = tok
        .as_deref()
        .and_then(|t| sh.token_valid(t, &id.login).map(|u| (t.to_owned(), u)));
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => Response::new(200, "text/html; charset=utf-8", INDEX),
        ("GET", "/app.css") => Response::new(200, "text/css; charset=utf-8", themed_css(accent())),
        ("GET", "/app.js") => Response::new(200, "text/javascript; charset=utf-8", JS),
        ("GET", "/manifest.webmanifest") => {
            Response::new(200, "application/manifest+json", MANIFEST)
        }
        ("GET", "/icon.svg") => Response::new(200, "image/svg+xml", themed_icon(accent())),
        ("GET", "/apoth_web.wasm") => match std::fs::read(sh.cfg.assets.join("apoth_web.wasm")) {
            Ok(b) => Response::new(200, "application/wasm", b),
            Err(_) => Response::text(404, "the terminal module is not installed"),
        },
        ("GET", "/api/status") => {
            let rows = mux::statuses();
            let left = min_remaining(&rows);
            Response::json(
                200,
                &json!({
                    "login": id.login,
                    "unlocked": valid.is_some() && left > 0,
                    "remaining_s": if valid.is_some() { left } else { 0 },
                    "sessions": session_json(&rows),
                    "password_set": sh.cfg.password_path.exists(),
                }),
            )
        }
        ("POST", "/api/login") => login(sh, id, req),
        ("POST", "/api/extend") => {
            let Some((tok, _)) = valid else {
                return Response::json(401, &json!({"error": "locked"}));
            };
            if let Err(r) = verify_password(sh, req.body) {
                return r;
            }
            let mut denied = None;
            let mut rows = Vec::new();
            for (name, l) in mux::statuses() {
                if !l.shared || l.remaining_s == 0 {
                    continue;
                }
                match mux::lease_once(&name, &ViewMsg::LeaseExtend) {
                    Ok(l) => rows.push((name, l)),
                    Err(why) => denied = Some(why),
                }
            }
            if rows.is_empty() {
                return Response::json(
                    409,
                    &json!({"error": denied.unwrap_or_else(|| "nothing to extend".to_owned())}),
                );
            }
            let left = min_remaining(&rows);
            sh.set_until(&tok, Instant::now() + Duration::from_secs(u64::from(left)));
            Response::json(
                200,
                &json!({"unlocked": true, "remaining_s": left, "sessions": session_json(&rows)}),
            )
        }
        ("POST", "/api/lock") => {
            for (name, l) in mux::statuses() {
                if l.shared {
                    let _ = mux::lease_once(&name, &ViewMsg::LeaseRevoke);
                }
            }
            sh.drop_all();
            let mut r = Response::json(200, &json!({"unlocked": false}));
            r.set_cookie = Some(clear_cookie());
            r
        }
        (_, "/api/status" | "/api/login" | "/api/extend" | "/api/lock") => {
            Response::text(405, "method not allowed")
        }
        _ => Response::text(404, "not found"),
    }
}

fn login(sh: &Arc<Shared>, id: &Identity, req: Request) -> Response {
    if let Err(r) = verify_password(sh, req.body) {
        return r;
    }
    let mut rows = Vec::new();
    let mut denied = None;
    let mut any_shared = false;
    for (name, l) in mux::statuses() {
        if !l.shared {
            continue;
        }
        any_shared = true;
        match mux::lease_once(
            &name,
            &ViewMsg::LeaseGrant {
                device: id.login.clone(),
            },
        ) {
            Ok(l) if l.remaining_s > 0 => rows.push((name, l)),
            Ok(_) => denied = Some("the session did not start a lease".to_owned()),
            Err(why) => denied = Some(why),
        }
    }
    if rows.is_empty() {
        let why = if any_shared {
            denied.unwrap_or_else(|| "no lease".to_owned())
        } else {
            "no session is shared: run `apoth remote share` on the host".to_owned()
        };
        return Response::json(403, &json!({"error": why}));
    }
    let left = min_remaining(&rows);
    let until = Instant::now() + Duration::from_secs(u64::from(left));
    let Some(tok) = sh.mint(&id.login, until) else {
        return Response::json(503, &json!({"error": "no entropy"}));
    };
    let mut r = Response::json(
        200,
        &json!({"unlocked": true, "remaining_s": left, "sessions": session_json(&rows)}),
    );
    r.set_cookie = Some(cookie_header(&tok, u64::from(left)));
    r
}

/// Records the page may send to the session. Everything else (a second `Hello`, `Share`, any
/// lease message, `KillSession`, `DetachAll`) is dropped: the gateway speaks for itself, and
/// a logged-in page is not a way to widen what the lease allows.
fn page_may_send(m: &ViewMsg) -> bool {
    matches!(
        m,
        ViewMsg::Attach
            | ViewMsg::List
            | ViewMsg::Input { .. }
            | ViewMsg::Resize { .. }
            | ViewMsg::Spawn { .. }
            | ViewMsg::Close { .. }
            | ViewMsg::Resync { .. }
            | ViewMsg::Detach
    )
}

fn relay(sh: &Arc<Shared>, id: &Identity, req: &Request, mut s: Stream) {
    let deny = |s: &mut Stream, code: u16, why: &str| {
        let _ = Response::text(code, why).write(s);
    };
    let Some(key) = req.header("sec-websocket-key") else {
        return deny(&mut s, 400, "not a websocket upgrade");
    };
    if !req
        .header("upgrade")
        .is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
    {
        return deny(&mut s, 400, "not a websocket upgrade");
    }
    if !origin_ok(req.header("origin"), public_host(req)) {
        return deny(&mut s, 403, "bad origin");
    }
    let Some(tok) = req
        .cookie(COOKIE)
        .filter(|t| sh.token_valid(t, &id.login).is_some())
        .map(str::to_owned)
    else {
        return deny(&mut s, 401, "locked");
    };
    let session = req.query.get("session").cloned().unwrap_or_default();
    let (mut up, welcome) = match Conn::open(&session) {
        Ok(x) => x,
        Err(why) => return deny(&mut s, 404, &why),
    };
    if s.write_all(ws::upgrade_response(key).as_bytes()).is_err() {
        return;
    }
    let _ = s.set_read_timeout(None);
    let writer = match s.try_clone() {
        Ok(w) => Arc::new(Mutex::new(w)),
        Err(_) => return,
    };
    let down = match up.stream.try_clone() {
        Ok(d) => d,
        Err(_) => return,
    };
    if ws::write_frame(
        &mut *writer.lock().unwrap_or_else(|e| e.into_inner()),
        ws::OP_BINARY,
        &welcome,
    )
    .is_err()
    {
        return;
    }
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));

    // Page -> session.
    let reader = {
        let (alive, writer, sh) = (alive.clone(), writer.clone(), sh.clone());
        let login = id.login.clone();
        let tok = tok.clone();
        std::thread::spawn(move || {
            let mut dec = RecordDecoder::new();
            loop {
                if sh.token_valid(&tok, &login).is_none() {
                    break;
                }
                match ws::read_frame(&mut s) {
                    Ok(Some(Frame::Binary(b))) => {
                        dec.feed(&b);
                        while let Some(r) = dec.next_record() {
                            let Ok(Ok(Decoded::Msg(m))) = r.map(ViewMsg::decode) else {
                                continue;
                            };
                            if page_may_send(&m) && up.send(&m).is_err() {
                                alive.store(false, std::sync::atomic::Ordering::Relaxed);
                                return;
                            }
                        }
                        if dec.is_poisoned() {
                            break;
                        }
                    }
                    Ok(Some(Frame::Ping(p))) => {
                        let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = ws::write_frame(&mut *w, ws::OP_PONG, &p);
                    }
                    Ok(Some(Frame::Pong)) => {}
                    Ok(Some(Frame::Close)) | Ok(None) | Err(_) => break,
                }
            }
            alive.store(false, std::sync::atomic::Ordering::Relaxed);
            up.stream.shutdown(std::net::Shutdown::Both).ok();
            s.shutdown();
        })
    };

    // Session -> page, raw bytes in order; the page's decoder reassembles records. The
    // read timeout lets the loop notice a lapsed token or a closed page.
    let mut down = down;
    let mut buf = vec![0u8; 64 * 1024];
    while alive.load(std::sync::atomic::Ordering::Relaxed) {
        if sh.token_valid(&tok, &id.login).is_none() {
            break;
        }
        match io::Read::read(&mut down, &mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
                if ws::write_frame(&mut *w, ws::OP_BINARY, &buf[..n]).is_err() {
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(_) => break,
        }
    }
    alive.store(false, std::sync::atomic::Ordering::Relaxed);
    {
        let mut w = writer.lock().unwrap_or_else(|e| e.into_inner());
        let _ = ws::write_frame(&mut *w, ws::OP_CLOSE, &[]);
        w.shutdown();
    }
    let _ = down.shutdown(std::net::Shutdown::Both);
    let _ = reader.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow() -> Vec<String> {
        vec!["me@example.com".to_owned()]
    }

    #[test]
    fn only_an_allowed_login_through_tailscale_gets_in() {
        let ok = identify(
            Some("m.ts.net"),
            None,
            Some("m.ts.net"),
            Some("me@example.com"),
            &allow(),
        );
        assert_eq!(ok.unwrap().login, "me@example.com");
        // Wrong host (DNS rebinding), no identity header, a stranger on the tailnet, and an
        // empty allowlist all deny.
        let deny = |h, l, a: &[String]| identify(Some("m.ts.net"), None, h, l, a).unwrap_err();
        assert_eq!(
            deny(Some("evil.test"), Some("me@example.com"), &allow()).1,
            "wrong host"
        );
        assert_eq!(deny(None, Some("me@example.com"), &allow()).0, 403);
        assert_eq!(deny(Some("m.ts.net"), None, &allow()).0, 403);
        assert_eq!(deny(Some("m.ts.net"), Some(""), &allow()).0, 403);
        assert!(
            deny(Some("m.ts.net"), Some("friend@example.com"), &allow())
                .1
                .contains("allowlist")
        );
        assert!(
            deny(Some("m.ts.net"), Some("me@example.com"), &[])
                .1
                .contains("setup")
        );
        // Case does not matter for the host.
        assert!(
            identify(
                Some("M.ts.net"),
                None,
                Some("m.TS.net"),
                Some("me@example.com"),
                &allow()
            )
            .is_ok()
        );
    }

    /// `tailscale serve` to a unix socket sends `Host: localhost` and the real name in
    /// `X-Forwarded-Host` (seen on the wire). The browser's host is the forwarded one.
    #[test]
    fn behind_tailscale_serve_the_forwarded_host_is_the_host() {
        let head = |h: &str| {
            http::parse_head(format!("GET / HTTP/1.1\r\n{h}\r\n\r\n").as_bytes())
                .unwrap()
                .0
        };
        let via_serve = head(
            "Host: localhost\r\nX-Forwarded-Host: m.ts.net\r\nTailscale-User-Login: me@example.com",
        );
        assert_eq!(public_host(&via_serve), Some("m.ts.net"));
        let ok = identify(
            Some("m.ts.net"),
            None,
            public_host(&via_serve),
            via_serve.header("tailscale-user-login"),
            &allow(),
        );
        assert_eq!(ok.unwrap().login, "me@example.com");
        assert!(origin_ok(Some("https://m.ts.net"), public_host(&via_serve)));
        // The forwarded name still has to be the right one.
        let evil = head("Host: localhost\r\nX-Forwarded-Host: evil.test");
        assert_eq!(
            identify(
                Some("m.ts.net"),
                None,
                public_host(&evil),
                Some("me@example.com"),
                &allow()
            )
            .unwrap_err()
            .1,
            "wrong host"
        );
        // Without a proxy (dev loopback) it is plain Host.
        assert_eq!(
            public_host(&head("Host: 127.0.0.1:8787")),
            Some("127.0.0.1:8787")
        );
    }

    #[test]
    fn the_host_may_carry_the_port_the_page_is_served_on() {
        assert_eq!(strip_port("m.ts.net:8443"), "m.ts.net");
        assert_eq!(strip_port("m.ts.net"), "m.ts.net");
        assert_eq!(strip_port("m.ts.net:"), "m.ts.net:");
        assert_eq!(strip_port("m.ts.net:x"), "m.ts.net:x");
        let ok = |h| {
            identify(
                Some("m.ts.net"),
                None,
                Some(h),
                Some("me@example.com"),
                &allow(),
            )
            .is_ok()
        };
        assert!(ok("m.ts.net") && ok("m.ts.net:8443") && ok("M.TS.NET:443"));
        // Only the port is tolerated; the name must still be exact.
        assert!(!ok("evil.test:8443") && !ok("m.ts.net.evil.test:8443") && !ok("m.ts.net:8443:1"));
    }

    #[test]
    fn the_dev_login_still_has_to_be_allowed() {
        assert!(identify(None, Some("dev"), None, None, &["dev".to_owned()]).is_ok());
        assert!(identify(None, Some("dev"), None, None, &allow()).is_err());
    }

    #[test]
    fn a_websocket_origin_must_be_this_page() {
        assert!(origin_ok(Some("https://m.ts.net"), Some("m.ts.net")));
        assert!(origin_ok(
            Some("http://127.0.0.1:8787"),
            Some("127.0.0.1:8787")
        ));
        assert!(!origin_ok(Some("https://evil.test"), Some("m.ts.net")));
        assert!(!origin_ok(
            Some("https://m.ts.net.evil.test"),
            Some("m.ts.net")
        ));
        assert!(!origin_ok(None, Some("m.ts.net")));
        assert!(!origin_ok(Some("null"), Some("m.ts.net")));
        assert!(!origin_ok(Some("https://m.ts.net"), None));
    }

    #[test]
    fn the_page_cannot_widen_the_lease() {
        assert!(page_may_send(&ViewMsg::Attach));
        assert!(page_may_send(&ViewMsg::Input {
            pane: 1,
            bytes: vec![]
        }));
        for m in [
            ViewMsg::KillSession,
            ViewMsg::DetachAll,
            ViewMsg::Share { on: true },
            ViewMsg::LeaseGrant { device: "x".into() },
            ViewMsg::LeaseExtend,
            ViewMsg::LeaseRevoke,
            ViewMsg::LeaseStatus,
            ViewMsg::Hello {
                major: 1,
                minor: 2,
                caps: vec![],
                client: "x".into(),
            },
        ] {
            assert!(!page_may_send(&m), "{m:?}");
        }
    }

    #[test]
    fn the_cookie_is_locked_down() {
        let c = cookie_header("abc", 3600);
        for f in [
            "HttpOnly",
            "Secure",
            "SameSite=Strict",
            "Path=/",
            "Max-Age=3600",
        ] {
            assert!(c.contains(f), "{f}");
        }
        assert!(clear_cookie().contains("Max-Age=0"));
    }
}
