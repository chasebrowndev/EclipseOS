// SPDX-License-Identifier: AGPL-3.0-only
//! Client for the abyss human control socket (COMP-13 §2).
//!
//! The compositor speaks line-delimited JSON-RPC 2.0 on
//! `$XDG_RUNTIME_DIR/eclipse/abyss.sock`. Every part of the desktop — bar,
//! control centre, settings — talks to it through this crate, so there is one
//! place that knows the wire format and one place to fix when it changes.
//!
//! Three properties are deliberate:
//!
//! * **No authority.** This is the asking half. It has no capability of its
//!   own; the compositor's gate decides, and a [`Error::Denied`] is a normal
//!   outcome to render, not an error to retry around.
//! * **No runtime.** The socket is an fd. [`Client::as_raw_fd`] hands it to
//!   the caller's own `calloop` loop, which is how every DE binary is built.
//! * **No blocking reads on the event path.** [`Client::poll_event`] returns
//!   `None` rather than waiting, so a bar that is also drawing never stalls
//!   on the compositor.
//!
//! A call *does* block, on a socket the compositor services between frames.
//! That is the right trade for a settings toggle and the wrong one for a
//! render loop; see [`Client::call`].

use std::{
    io::{ErrorKind, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    time::Duration,
};

use serde_json::{json, Value};

/// Event kinds the compositor will send (COMP-13 §2.1). Mirrors `EVENTS` in
/// `ec_abyss::ipc::methods`; an unknown kind is refused by the server, so this
/// list existing as a type saves a round trip to find out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Workspace,
    Window,
    Focus,
    Output,
    AgentActivity,
    ConfigError,
    /// A reload of the config succeeded; the payload is empty and clients
    /// refetch what they care about (COMP-13 §1.2).
    Config,
    /// A chord the compositor forwards rather than acting on (COMP-18 §4).
    Keybind,
    /// `open_launcher` relayed to the bar (`bar.launcher-style "menu"`):
    /// `{"action": "open", "output": <id>, "output_name": "<connector>"}`.
    Launcher,
    /// `open_power` relayed to the bar (short power-key press), same shape as
    /// `Launcher`: `{"action": "open", "output": <id>, "output_name": "<connector>"}`.
    Power,
    /// Whether a personal secret is set: `{"set": bool}`. Never the phrase
    /// itself (COMP-10 §2).
    Phrase,
    /// How many consent prompts are parked: `{"count": N}`. A count, never
    /// content (A-08 §7, COMP-10 §3.13).
    DecisionsPending,
    /// The effective scheme or active theme's seeds changed; the payload is the
    /// `get_theme` reply (ADR 0084).
    Theme,
    /// A human capture (screen share, recording) started or stopped:
    /// `{"active": bool}` (ADR 0106).
    Capture,
    /// A contained panic turned a compositor feature off for the rest of the
    /// session: `{"feature": "overview" | "annotations" | "queries"}`, plus `"method"` for a query method. Replayed
    /// on every `subscribe` while it stands (ADR 0102).
    FeatureDisabled,
    /// The session lock changed: the [`LockState`] shape (ADR 0099).
    Lock,
    /// The compositor is exiting on purpose (a clean shutdown): `{}`. Sent once,
    /// just before the control socket closes. A crash or power loss never sends
    /// it, which is how `ec-services` tells a clean end from an unclean one
    /// (ADR 0131).
    SessionEnd,
    /// The remote shell's trusted-indicator state changed (ADR 0134):
    /// `{state: locked|unlocked|attached, remaining_s, views}`.
    RemoteShell,
}

impl EventKind {
    pub const ALL: &'static [EventKind] = &[
        EventKind::Workspace,
        EventKind::Window,
        EventKind::Focus,
        EventKind::Output,
        EventKind::AgentActivity,
        EventKind::ConfigError,
        EventKind::Config,
        EventKind::Keybind,
        EventKind::Launcher,
        EventKind::Power,
        EventKind::Phrase,
        EventKind::DecisionsPending,
        EventKind::Theme,
        EventKind::Capture,
        EventKind::FeatureDisabled,
        EventKind::Lock,
        EventKind::SessionEnd,
        EventKind::RemoteShell,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Workspace => "workspace",
            EventKind::Window => "window",
            EventKind::Focus => "focus",
            EventKind::Output => "output",
            EventKind::AgentActivity => "agent-activity",
            EventKind::ConfigError => "config-error",
            EventKind::Config => "config",
            EventKind::Keybind => "keybind",
            EventKind::Launcher => "launcher",
            EventKind::Power => "power",
            EventKind::Phrase => "phrase",
            EventKind::DecisionsPending => "decisions_pending",
            EventKind::Theme => "theme",
            EventKind::Capture => "capture",
            EventKind::FeatureDisabled => "feature-disabled",
            EventKind::Lock => "lock",
            EventKind::SessionEnd => "session-end",
            EventKind::RemoteShell => "remote-shell",
        }
    }

    pub fn parse(s: &str) -> Option<EventKind> {
        EventKind::ALL.iter().copied().find(|k| k.as_str() == s)
    }
}

/// The session lock as the compositor reports it (`get_lock_state`, the
/// `lock` event; ADR 0099). There is no unlock call: only the locker unlocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LockState {
    /// The session is locked: only the locker's surface or the compositor's
    /// fallback is on screen.
    pub locked: bool,
    /// A locker has been asked for (the lock command ran, or a relaunch is
    /// scheduled after the locker died) and none holds the session yet.
    pub pending: bool,
    /// A live locker holds the session. `locked && !locker_alive` is the
    /// fallback screen.
    pub locker_alive: bool,
}

impl LockState {
    /// Parse a `get_lock_state` reply or `lock` event payload. `None` if it is
    /// not that shape.
    pub fn from_value(v: &Value) -> Option<LockState> {
        let b = |k: &str| v.get(k).and_then(Value::as_bool);
        Some(LockState {
            locked: b("locked")?,
            pending: b("pending")?,
            locker_alive: b("locker_alive")?,
        })
    }
}

/// One notification from the compositor.
#[derive(Debug, Clone)]
pub struct Event {
    pub kind: EventKind,
    /// The notification's `params`, whatever shape that kind carries.
    pub data: Value,
}

impl Event {
    /// The `active` flag of a `capture` event.
    pub fn capture_active(&self) -> Option<bool> {
        if self.kind != EventKind::Capture {
            return None;
        }
        self.data.get("active")?.as_bool()
    }

    /// The payload of a `lock` event.
    pub fn lock_state(&self) -> Option<LockState> {
        if self.kind != EventKind::Lock {
            return None;
        }
        LockState::from_value(&self.data)
    }

    /// The parked-prompt count of a `decisions_pending` event.
    pub fn decisions_pending(&self) -> Option<u32> {
        if self.kind != EventKind::DecisionsPending {
            return None;
        }
        self.data
            .get("count")?
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
    }
}

#[derive(Debug)]
pub enum Error {
    /// The socket is not there, or not ours. A shell binary started before
    /// the compositor sees this and should retry, not fail.
    Connect(String),
    Io(std::io::Error),
    /// The compositor refused. `code` is the JSON-RPC code — `-32000` is the
    /// gate saying no, which is a thing to show the user, not a bug.
    Rpc {
        code: i32,
        message: String,
    },
    /// Something arrived that is not the protocol.
    Protocol(String),
}

impl Error {
    /// True when the gate refused (COMP-13 §2.2). Worth distinguishing: a
    /// denial is a policy answer, and a GUI shows it rather than retrying.
    pub fn is_denied(&self) -> bool {
        matches!(self, Error::Rpc { code: -32000, .. })
    }

    /// True when the call was rate-limited (`-32002`, A-08 §7
    /// `show_decisions`). The message names `retry_after_ms`.
    pub fn is_rate_limited(&self) -> bool {
        matches!(self, Error::Rpc { code: -32002, .. })
    }

    /// True when the method is not implemented yet (`-32001`). A pane can
    /// grey itself out instead of showing an error.
    pub fn is_unimplemented(&self) -> bool {
        matches!(self, Error::Rpc { code: -32001, .. })
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Connect(m) => write!(f, "cannot reach the compositor: {m}"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Rpc { code, message } => write!(f, "{message} (code {code})"),
            Error::Protocol(m) => write!(f, "protocol error: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

type Result<T> = std::result::Result<T, Error>;

pub mod accent;
pub mod addons;
pub use addons::{Addon, Addons};
pub mod desktop;
pub use desktop::{Desktop, DesktopGrid, Direction, Drag, OutputDesktops};
pub mod progress;
pub mod widgets;
pub use widgets::{Approval, Widget, WidgetKind, WidgetOp, WidgetStatus, WriteResult};

/// Longest line accepted from the compositor. Matches the server's per-client
/// write queue (`MAX_OUT` in `ec-abyss/src/ipc`), the most it can ever send in
/// one reply; the `get_config {schema:true}` reply alone is past 64 KiB. Anything
/// longer is a bug on one side and we drop the connection rather than grow a
/// buffer to meet it.
const MAX_LINE: usize = 256 * 1024;

/// The default socket path. `$XDG_RUNTIME_DIR` is per-user and mode 0700,
/// which is what makes an unauthenticated socket acceptable here.
pub fn default_socket() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ECLIPSE_SOCKET_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("abyss.sock"));
    }
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("eclipse/abyss.sock"))
}

pub struct Client {
    sock: UnixStream,
    inbuf: Vec<u8>,
    next_id: u64,
    /// Events that arrived while a call was waiting for its reply. The
    /// compositor interleaves them freely, and dropping them because the user
    /// happened to click something is how a bar goes stale.
    pending: std::collections::VecDeque<Event>,
}

impl Client {
    /// Connect to the default socket.
    pub fn connect() -> Result<Client> {
        let path = default_socket().ok_or_else(|| Error::Connect("XDG_RUNTIME_DIR is not set".into()))?;
        Client::connect_to(&path)
    }

    pub fn connect_to(path: &std::path::Path) -> Result<Client> {
        let sock =
            UnixStream::connect(path).map_err(|e| Error::Connect(format!("{}: {e}", path.display())))?;
        // The server checks our uid; we check its. A socket at this path
        // owned by someone else is either a mistake or someone waiting to be
        // handed a settings change, and either way we do not talk to it.
        let peer = peer_uid(&sock)?;
        // SAFETY: getuid is always safe; it reads a process property.
        let us = unsafe { libc::getuid() };
        if peer != us {
            return Err(Error::Connect(format!(
                "{} is owned by uid {peer}, not {us}",
                path.display()
            )));
        }
        sock.set_nonblocking(true)?;
        Ok(Client {
            sock,
            inbuf: Vec::new(),
            next_id: 1,
            pending: std::collections::VecDeque::new(),
        })
    }

    /// The socket, for the caller's own event loop. Register it readable and
    /// call [`Client::poll_event`] until it returns `None`.
    pub fn as_raw_fd(&self) -> RawFd {
        self.sock.as_raw_fd()
    }

    /// Send a request and wait for its reply, queueing any events that arrive
    /// first.
    ///
    /// This blocks. The compositor dispatches this socket between frames on
    /// its own loop, so the wait is bounded by a frame in practice — fine for
    /// a button press, wrong inside a paint. Anything on a hot path should
    /// subscribe instead of polling.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.write_line(&req.to_string())?;

        loop {
            let line = self.read_line_blocking()?;
            let msg: Value =
                serde_json::from_str(&line).map_err(|e| Error::Protocol(format!("{e}: {line:?}")))?;
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = msg.get("error") {
                    return Err(Error::Rpc {
                        code: err.get("code").and_then(Value::as_i64).unwrap_or(0) as i32,
                        message: err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown error")
                            .to_string(),
                    });
                }
                return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
            }
            if let Some(ev) = as_event(&msg) {
                self.pending.push_back(ev);
            }
            // Anything else is a reply to a request we no longer care about.
            // Dropping it is correct: ids are never reused.
        }
    }

    /// Ask for these event kinds. Replaces any previous subscription, which
    /// is the server's semantics — `subs` is assigned, not extended.
    /// Ask the compositor to open the decision queue (COMP-10 §3.13). The
    /// compositor limits this to 1/s; see [`Error::is_rate_limited`].
    pub fn show_decisions(&mut self) -> Result<()> {
        self.call("show_decisions", Value::Null).map(drop)
    }

    /// Ask the compositor to open its secret-store prompt (S-08 §2, ADR
    /// 0077): first-run setup when brokerd has no store yet, unlock when it
    /// is locked, nothing when it is unlocked. The passphrase is typed into
    /// the compositor's prompt; this call returns as soon as it is asked.
    pub fn secrets_unlock_prompt(&mut self) -> Result<()> {
        self.call("secrets_unlock_prompt", Value::Null).map(drop)
    }

    /// Begin installing an agent package from `dir`. `dir` must be absolute;
    /// the review and the decision happen in a trusted modal, not here.
    pub fn agent_install(&mut self, dir: &std::path::Path) -> Result<()> {
        let path = dir
            .to_str()
            .ok_or_else(|| Error::Protocol("path is not UTF-8".into()))?;
        self.call("agent_install", json!({ "path": path })).map(drop)
    }

    /// The session lock state (ADR 0099).
    pub fn lock_state(&mut self) -> Result<LockState> {
        let v = self.call("get_lock_state", json!({}))?;
        LockState::from_value(&v).ok_or_else(|| Error::Protocol(format!("not a lock state: {v}")))
    }

    /// Run the configured `idle.lock-command`. `Ok(false)` when a live locker
    /// already holds the session. Fails when no lock command is configured.
    pub fn lock_session(&mut self) -> Result<bool> {
        let v = self.call("lock_session", json!({}))?;
        Ok(v.get("spawned").and_then(Value::as_bool).unwrap_or(false))
    }

    pub fn subscribe(&mut self, kinds: &[EventKind]) -> Result<()> {
        let names: Vec<&str> = kinds.iter().map(|k| k.as_str()).collect();
        self.call("subscribe", json!({"events": names}))?;
        Ok(())
    }

    pub fn unsubscribe(&mut self) -> Result<()> {
        self.call("unsubscribe", json!({}))?;
        Ok(())
    }

    /// Next event, or `None` when the socket has nothing right now.
    ///
    /// Never blocks. `Err` here means the connection is gone and the client
    /// should be rebuilt — the compositor restarting is an ordinary thing for
    /// a bar to survive.
    pub fn poll_event(&mut self) -> Result<Option<Event>> {
        if let Some(ev) = self.pending.pop_front() {
            return Ok(Some(ev));
        }
        loop {
            let Some(line) = self.read_line_nonblocking()? else {
                return Ok(None);
            };
            let msg: Value =
                serde_json::from_str(&line).map_err(|e| Error::Protocol(format!("{e}: {line:?}")))?;
            if let Some(ev) = as_event(&msg) {
                return Ok(Some(ev));
            }
        }
    }

    /// Next event, waiting as long as it takes. For a client on a thread of
    /// its own with nothing else to wait on; a GUI loop wants
    /// [`Client::poll_event`]. `Err` means the connection is gone.
    pub fn wait_event(&mut self) -> Result<Event> {
        loop {
            if let Some(ev) = self.poll_event()? {
                return Ok(ev);
            }
            // Idle is idle: an hour between wake-ups, not a poll interval.
            wait_readable(self.sock.as_raw_fd(), Duration::from_secs(3600))?;
        }
    }

    fn write_line(&mut self, line: &str) -> Result<()> {
        // The write side stays blocking in effect: a request is small enough
        // that a partial write means the compositor is wedged, and looping
        // here is simpler than a second outbound queue in every client.
        self.sock.set_nonblocking(false)?;
        let r = self
            .sock
            .write_all(line.as_bytes())
            .and_then(|()| self.sock.write_all(b"\n"))
            .and_then(|()| self.sock.flush());
        self.sock.set_nonblocking(true)?;
        r.map_err(Error::Io)
    }

    fn take_line(&mut self) -> Option<String> {
        let pos = self.inbuf.iter().position(|b| *b == b'\n')?;
        let line = self.inbuf.drain(..=pos).collect::<Vec<_>>();
        Some(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned())
    }

    fn read_line_nonblocking(&mut self) -> Result<Option<String>> {
        if let Some(l) = self.take_line() {
            return Ok(Some(l));
        }
        let mut buf = [0u8; 4096];
        loop {
            match self.sock.read(&mut buf) {
                Ok(0) => return Err(Error::Connect("the compositor closed the socket".into())),
                Ok(n) => {
                    if self.inbuf.len() + n > MAX_LINE {
                        return Err(Error::Protocol("line too long".into()));
                    }
                    self.inbuf.extend_from_slice(&buf[..n]);
                    if let Some(l) = self.take_line() {
                        return Ok(Some(l));
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(Error::Io(e)),
            }
        }
    }

    fn read_line_blocking(&mut self) -> Result<String> {
        loop {
            if let Some(l) = self.read_line_nonblocking()? {
                return Ok(l);
            }
            // Wait on the fd rather than spinning. No timeout: the socket is
            // the compositor, and if it is gone the read returns 0 and we
            // report a closed connection.
            wait_readable(self.sock.as_raw_fd(), Duration::from_millis(500))?;
        }
    }
}

/// A JSON-RPC notification (no `id`) whose method names an event kind.
fn as_event(msg: &Value) -> Option<Event> {
    if msg.get("id").is_some() {
        return None;
    }
    // The server's shape (`ec_abyss::ipc::emit`): one `event` method whose
    // params name the kind and carry its payload.
    if msg.get("method")?.as_str()? != "event" {
        return None;
    }
    let params = msg.get("params")?;
    let kind = EventKind::parse(params.get("event")?.as_str()?)?;
    Some(Event {
        kind,
        data: params.get("data").cloned().unwrap_or(Value::Null),
    })
}

fn peer_uid(sock: &UnixStream) -> Result<u32> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are correctly sized for SO_PEERCRED on a
    // connected AF_UNIX socket, which is what `sock` is.
    let rc = unsafe {
        libc::getsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::addr_of_mut!(cred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(cred.uid)
}

fn wait_readable(fd: RawFd, timeout: Duration) -> Result<()> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd, count 1.
    let rc = unsafe { libc::poll(&mut pfd, 1, timeout.as_millis() as libc::c_int) };
    if rc < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() == ErrorKind::Interrupted {
            return Ok(());
        }
        return Err(Error::Io(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_event_kind_round_trips_through_its_wire_name() {
        for k in EventKind::ALL {
            assert_eq!(EventKind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(EventKind::parse("nonsense"), None);
    }

    #[test]
    fn lock_state_parses_its_three_fields() {
        let v = json!({"locked": true, "pending": false, "locker_alive": false});
        assert_eq!(
            LockState::from_value(&v),
            Some(LockState {
                locked: true,
                pending: false,
                locker_alive: false
            })
        );
        assert_eq!(LockState::from_value(&json!({"locked": true})), None);
        let ev = Event {
            kind: EventKind::Lock,
            data: v,
        };
        assert_eq!(ev.lock_state().map(|s| s.locked), Some(true));
        assert_eq!(EventKind::parse("lock"), Some(EventKind::Lock));
    }

    #[test]
    fn decisions_pending_event_carries_a_count() {
        let msg = json!({"jsonrpc":"2.0","method":"event",
            "params":{"event":"decisions_pending","data":{"count":4}}});
        let ev = as_event(&msg).expect("event");
        assert_eq!(ev.kind, EventKind::DecisionsPending);
        assert_eq!(ev.decisions_pending(), Some(4));
        let other = Event {
            kind: EventKind::Focus,
            data: json!({"count": 4}),
        };
        assert_eq!(other.decisions_pending(), None);
    }

    #[test]
    fn a_reply_past_64_kib_is_read_and_one_past_the_cap_is_refused() {
        use std::io::Write;
        let read = |len: usize| {
            let (sock, mut peer) = UnixStream::pair().unwrap();
            let writer = std::thread::spawn(move || {
                let mut line = vec![b'x'; len];
                line.push(b'\n');
                let _ = peer.write_all(&line);
            });
            let mut client = Client {
                sock,
                inbuf: Vec::new(),
                next_id: 1,
                pending: Default::default(),
            };
            let got = client.read_line_blocking();
            drop(client);
            writer.join().unwrap();
            got
        };
        assert_eq!(read(65_561).unwrap().len(), 65_561);
        assert!(matches!(read(MAX_LINE + 4096), Err(Error::Protocol(_))));
    }

    #[test]
    fn rate_limited_is_distinguishable() {
        let e = Error::Rpc {
            code: -32002,
            message: "rate_limited: retry_after_ms=900".into(),
        };
        assert!(e.is_rate_limited() && !e.is_denied());
    }

    #[test]
    fn a_reply_is_not_mistaken_for_an_event() {
        let reply = json!({"jsonrpc": "2.0", "id": 7, "result": {}});
        assert!(as_event(&reply).is_none());
        let ev = json!({"jsonrpc": "2.0", "method": "event",
                        "params": {"event": "focus", "data": {"handle": 3}}});
        let got = as_event(&ev).unwrap();
        assert_eq!(got.kind, EventKind::Focus);
        assert_eq!(got.data["handle"], 3);
        // A notification for something we do not model is ignored rather than
        // guessed at, so a server that grows a kind does not crash a bar.
        let unknown = json!({"jsonrpc": "2.0", "method": "event",
                             "params": {"event": "future-thing", "data": {}}});
        assert!(as_event(&unknown).is_none());
        // The kind is never the method name; that shape was a client-side
        // invention and must not be accepted.
        let wrong = json!({"jsonrpc": "2.0", "method": "focus", "params": {}});
        assert!(as_event(&wrong).is_none());
    }

    #[test]
    fn a_denial_is_distinguishable_from_a_failure() {
        let denied = Error::Rpc {
            code: -32000,
            message: "denied".into(),
        };
        assert!(denied.is_denied());
        assert!(!denied.is_unimplemented());
        assert!(!Error::Protocol("x".into()).is_denied());
    }
}
