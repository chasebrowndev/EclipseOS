// SPDX-License-Identifier: AGPL-3.0-only
//! The compositor's remote-shell indicator, as the server sees it (ADR 0134).
//!
//! "No indicator, no shell": the server grants a lease only after the compositor accepted
//! the report that says so, and drops the lease when a later report is refused. The
//! compositor draws; the server, which enforces the lease, is the only reporter.
//!
//! The compositor side is the gated `remote_shell_state` method on the control socket
//! (abyss, hook `remote-shell`). Anything but an `ok` answer, including no compositor at
//! all, is a refusal, so a lease never stands without the light.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// One report is one short, bounded round trip on the server's single thread.
const ROUND_TRIP: Duration = Duration::from_millis(250);

/// What the compositor is told. A closed set: no text but the device label, which it treats
/// as data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// No lease. The indicator is not drawn.
    Locked,
    /// A shell could be opened right now (a lease is live, nobody attached).
    Unlocked { remaining_s: u32, device: String },
    /// A remote view is attached.
    Attached {
        remaining_s: u32,
        views: u32,
        device: String,
    },
}

/// Why a report did not go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refused;

pub(crate) trait Indicator {
    /// Tell the compositor. `Err` means it is absent, off for this add-on or refused.
    fn report(&mut self, state: &State) -> Result<(), Refused>;
}

/// The request body for `state`: a closed set of fields, no free text but the device label.
fn request(state: &State) -> String {
    let params = match state {
        State::Locked => serde_json::json!({"state": "locked"}),
        State::Unlocked {
            remaining_s,
            device,
        } => serde_json::json!({
            "state": "unlocked", "remaining_s": remaining_s, "device": device,
        }),
        State::Attached {
            remaining_s,
            views,
            device,
        } => serde_json::json!({
            "state": "attached", "remaining_s": remaining_s, "views": views, "device": device,
        }),
    };
    serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "remote_shell_state", "params": params,
    })
    .to_string()
}

/// Whether a reply line is a success (`result` present, no `error`).
fn accepted(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .is_some_and(|v| v.get("error").is_none() && v.get("result").is_some())
}

/// The compositor's control socket (`$XDG_RUNTIME_DIR/eclipse/abyss.sock`).
pub(crate) struct Abyss {
    sock: PathBuf,
}

/// Where abyss's control socket is: the same rule as `ec_ipc` (`ECLIPSE_SOCKET_DIR` wins, which a
/// nested or headless session sets for its children, else `$XDG_RUNTIME_DIR/eclipse`).
fn socket_in(socket_dir: Option<&OsStr>, runtime: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(d) = socket_dir.filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d).join("abyss.sock"));
    }
    runtime.map(|r| PathBuf::from(r).join("eclipse/abyss.sock"))
}

impl Abyss {
    pub(crate) fn new() -> Option<Abyss> {
        let sock = socket_in(
            std::env::var_os("ECLIPSE_SOCKET_DIR").as_deref(),
            std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
        )?;
        Some(Abyss { sock })
    }
}

impl Indicator for Abyss {
    fn report(&mut self, state: &State) -> Result<(), Refused> {
        let s = UnixStream::connect(&self.sock).map_err(|_| Refused)?;
        s.set_read_timeout(Some(ROUND_TRIP)).map_err(|_| Refused)?;
        s.set_write_timeout(Some(ROUND_TRIP)).map_err(|_| Refused)?;
        let mut w = &s;
        w.write_all(request(state).as_bytes())
            .map_err(|_| Refused)?;
        w.write_all(b"\n").map_err(|_| Refused)?;
        let mut line = String::new();
        BufReader::new(&s)
            .read_line(&mut line)
            .map_err(|_| Refused)?;
        if accepted(&line) {
            Ok(())
        } else {
            Err(Refused)
        }
    }
}

/// No compositor channel at all: refuses everything but `Locked`, which can never harm.
pub(crate) struct Unavailable;

impl Indicator for Unavailable {
    fn report(&mut self, state: &State) -> Result<(), Refused> {
        if matches!(state, State::Locked) {
            Ok(())
        } else {
            Err(Refused)
        }
    }
}

/// Debug builds only: `APOTH_TEST_INDICATOR=ok` accepts reports, `refuse` refuses them, and
/// `file:/path` accepts and appends one line per report so a test can read them back.
#[cfg(debug_assertions)]
pub(crate) struct Test {
    accept: bool,
    log: Option<std::path::PathBuf>,
}

#[cfg(debug_assertions)]
impl Indicator for Test {
    fn report(&mut self, state: &State) -> Result<(), Refused> {
        if let Some(p) = &self.log {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
            {
                let _ = writeln!(f, "{}", line(state));
            }
        }
        if self.accept || matches!(state, State::Locked) {
            Ok(())
        } else {
            Err(Refused)
        }
    }
}

/// One line per report, for the test double (no content: states and the device label only).
#[cfg(debug_assertions)]
fn line(s: &State) -> String {
    match s {
        State::Locked => "locked".to_owned(),
        State::Unlocked {
            remaining_s,
            device,
        } => format!("unlocked {remaining_s} {device}"),
        State::Attached {
            remaining_s,
            views,
            device,
        } => format!("attached {remaining_s} {views} {device}"),
    }
}

/// The indicator this server uses.
pub(crate) fn open() -> Box<dyn Indicator> {
    #[cfg(debug_assertions)]
    if let Some(v) = std::env::var_os("APOTH_TEST_INDICATOR") {
        let v = v.to_string_lossy();
        if let Some(path) = v.strip_prefix("file:") {
            return Box::new(Test {
                accept: true,
                log: Some(path.into()),
            });
        }
        return Box::new(Test {
            accept: v == "ok",
            log: None,
        });
    }
    match Abyss::new() {
        Some(a) => Box::new(a),
        None => Box::new(Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_a_closed_shape() {
        let v: serde_json::Value = serde_json::from_str(&request(&State::Attached {
            remaining_s: 90,
            views: 1,
            device: "pixel".into(),
        }))
        .unwrap();
        assert_eq!(v["method"], "remote_shell_state");
        assert_eq!(v["params"]["state"], "attached");
        assert_eq!(v["params"]["remaining_s"], 90);
        assert_eq!(v["params"]["views"], 1);
        assert_eq!(v["params"]["device"], "pixel");
        let l: serde_json::Value = serde_json::from_str(&request(&State::Locked)).unwrap();
        assert_eq!(l["params"], serde_json::json!({"state": "locked"}));
    }

    #[test]
    fn only_a_result_is_an_acceptance() {
        assert!(accepted(r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#));
        assert!(!accepted(
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32001,"message":"off"}}"#
        ));
        assert!(!accepted(r#"{"jsonrpc":"2.0","id":1}"#));
        assert!(!accepted("not json"));
        assert!(!accepted(""));
    }

    #[test]
    fn the_socket_follows_ec_ipcs_rule() {
        let rt = OsStr::new("/run/user/1000");
        let dir = OsStr::new("/run/user/1000/eclipse-headless-wayland-1");
        assert_eq!(
            socket_in(None, Some(rt)),
            Some(PathBuf::from("/run/user/1000/eclipse/abyss.sock"))
        );
        assert_eq!(
            socket_in(Some(dir), Some(rt)),
            Some(PathBuf::from(
                "/run/user/1000/eclipse-headless-wayland-1/abyss.sock"
            ))
        );
        // An empty override is no override.
        assert_eq!(
            socket_in(Some(OsStr::new("")), Some(rt)),
            Some(PathBuf::from("/run/user/1000/eclipse/abyss.sock"))
        );
        assert_eq!(socket_in(None, None), None);
    }

    #[test]
    fn no_compositor_means_no_light() {
        let mut a = Abyss {
            sock: "/nonexistent/abyss.sock".into(),
        };
        assert_eq!(
            a.report(&State::Unlocked {
                remaining_s: 1,
                device: "x".into()
            }),
            Err(Refused)
        );
    }

    #[test]
    fn the_default_refuses_everything_but_locked() {
        let mut i = Unavailable;
        assert!(i.report(&State::Locked).is_ok());
        let u = State::Unlocked {
            remaining_s: 10,
            device: "x".into(),
        };
        assert_eq!(i.report(&u), Err(Refused));
    }
}
