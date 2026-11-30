// SPDX-License-Identifier: AGPL-3.0-only
//! `remote_shell_state` (ADR 0134): the Apotheosis session server tells the compositor whether
//! the remote shell is locked, unlocked (a phone could open a shell) or attached (one is open),
//! and the compositor draws the trusted indicator itself.
//!
//! The reporter is the server that enforces the lease, never the gateway, so a rogue gateway
//! cannot hide it. Only the installed `apotheosis` executable may call this (ADR 0094 admission
//! by the peer's `/proc/<pid>/exe`, after the owner-uid check every method has). The server
//! beats while a lease is live; if the beats stop, the indicator lapses on its own after
//! [`LAPSE`], which is correct because a dead server has no shell to show.
//!
//! Nothing here draws or decides authority: it holds a closed enum, two counters and a short
//! printable device label, and says so on the `remote-shell` event.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ec_abyss_render::capture_eye::Mode;
use ec_abyss_wire::rpc::RpcError;
use serde_json::{json, Value};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::state::AbyssState;

/// The server beats at least this often while a lease is live; three missed beats lapse it.
pub const LAPSE: Duration = Duration::from_secs(15);
/// How often a live report is re-checked for having lapsed.
const POLL: Duration = Duration::from_secs(1);
/// Longest device label kept.
const DEVICE_MAX: usize = 48;

/// What the server last reported (never `locked`: that clears it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub mode: Mode,
    pub remaining_s: u32,
    pub views: u32,
    pub device: String,
    pub at: Instant,
}

/// The indicator's state: the latest report, what was last announced, the timer.
#[derive(Debug, Default)]
pub struct RemoteShell {
    report: Option<Report>,
    announced: Option<(Mode, u32)>,
    polling: bool,
}

impl RemoteShell {
    /// What to draw now: the mode while the report is fresh.
    pub fn mode(&self, now: Instant) -> Option<Mode> {
        self.report
            .as_ref()
            .filter(|r| now.saturating_duration_since(r.at) < LAPSE)
            .map(|r| r.mode)
    }
}

/// Executables admitted to report: the packaged binary, the local install, and the user's own
/// `~/.local/bin` (a developer's install; same uid as the owner, who could already speak to
/// this socket, so the check narrows the surface rather than defending against the owner).
pub fn admitted_paths(home: Option<&Path>) -> Vec<PathBuf> {
    let mut v = vec![
        PathBuf::from("/usr/bin/apotheosis"),
        PathBuf::from("/usr/local/bin/apotheosis"),
    ];
    if let Some(h) = home {
        v.push(h.join(".local/bin/apotheosis"));
    }
    v
}

/// `exe` (a `/proc/<pid>/exe` target, already symlink-free) is one of `admitted`, directly or
/// through a symlink at the admitted path.
pub fn exe_admitted(exe: &Path, admitted: &[PathBuf]) -> bool {
    admitted
        .iter()
        .any(|a| a == exe || std::fs::canonicalize(a).is_ok_and(|c| c == exe))
}

/// A device label: printable ASCII, bounded, never empty.
pub fn clean_device(raw: &str) -> String {
    let s: String = raw
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(DEVICE_MAX)
        .collect();
    let s = s.trim();
    if s.is_empty() {
        "unknown device".to_owned()
    } else {
        s.to_owned()
    }
}

/// Parse the params into `None` (locked) or a report stamped `now`.
pub fn parse(params: &Value, now: Instant) -> Result<Option<Report>, RpcError> {
    let u32_of = |k: &str| -> Result<u32, RpcError> {
        match params.get(k) {
            None => Ok(0),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| RpcError::invalid_params("remaining_s and views must be small numbers")),
        }
    };
    let mode = match params.get("state").and_then(Value::as_str) {
        Some("locked") => return Ok(None),
        Some("unlocked") => Mode::Unlocked,
        Some("attached") => Mode::Attached,
        _ => {
            return Err(RpcError::invalid_params(
                "state must be locked, unlocked or attached",
            ));
        }
    };
    Ok(Some(Report {
        mode,
        remaining_s: u32_of("remaining_s")?,
        views: u32_of("views")?,
        device: clean_device(params.get("device").and_then(Value::as_str).unwrap_or("")),
        at: now,
    }))
}

fn name(m: Mode) -> &'static str {
    match m {
        Mode::Unlocked => "unlocked",
        Mode::Attached => "attached",
    }
}

/// The method.
pub(crate) fn remote_shell_state(
    state: &mut AbyssState,
    conn: u64,
    params: &Value,
) -> Result<Value, RpcError> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let admitted = state
        .ipc
        .peer_pid(conn)
        .and_then(crate::protocols::standard::data_control::exe_of_pid)
        .is_some_and(|exe| exe_admitted(&exe, &admitted_paths(home.as_deref())));
    if !admitted {
        return Err(RpcError::denied(
            "only the Apotheosis session server may report the remote shell",
        ));
    }
    let report = parse(params, Instant::now())?;
    apply(state, report);
    Ok(json!({"ok": true}))
}

/// Set the report, announce a change, keep the lapse timer running.
pub fn apply(state: &mut AbyssState, report: Option<Report>) {
    let key = report.as_ref().map(|r| (r.mode, r.views));
    if state.remote_shell.report.is_none() {
        if let Some(r) = &report {
            // A lease starting is the one moment worth a journal line: who, never what.
            tracing::info!(device = %r.device, "remote shell indicator on");
        }
    }
    let remaining = report.as_ref().map_or(0, |r| r.remaining_s);
    state.remote_shell.report = report;
    if key != state.remote_shell.announced {
        state.remote_shell.announced = key;
        let (st, views) = key.map_or(("locked", 0), |(m, v)| (name(m), v));
        crate::ipc::emit(
            state,
            "remote-shell",
            json!({"state": st, "remaining_s": remaining, "views": views}),
        );
        // The indicator is trusted UI: repaint every output now, not at the next frame.
        crate::backend::damage_all(state);
        // The eye is the indicator: wake its timer so a moving pupil keeps getting frames.
        crate::backend::eye_kick(state);
    }
    arm(state);
}

fn arm(state: &mut AbyssState) {
    if state.remote_shell.report.is_none() || state.remote_shell.polling {
        return;
    }
    state.remote_shell.polling = true;
    let armed = state
        .loop_handle
        .insert_source(Timer::from_duration(POLL), |_, _, st| tick(st));
    if armed.is_err() {
        state.remote_shell.polling = false;
    }
}

fn tick(st: &mut AbyssState) -> TimeoutAction {
    let live = st.remote_shell.mode(Instant::now()).is_some();
    if live {
        return TimeoutAction::ToDuration(POLL);
    }
    st.remote_shell.polling = false;
    if st.remote_shell.report.is_some() {
        tracing::info!("remote shell indicator lapsed: the session server stopped reporting");
        apply(st, None);
    }
    TimeoutAction::Drop
}

/// The hook went off, or the session is ending: nothing may stay lit on an add-on that is gone.
pub fn clear(state: &mut AbyssState) {
    if state.remote_shell.report.is_some() {
        apply(state, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_apotheosis_binary_is_admitted() {
        let home = Path::new("/home/me");
        let a = admitted_paths(Some(home));
        assert!(exe_admitted(Path::new("/usr/bin/apotheosis"), &a));
        assert!(exe_admitted(Path::new("/home/me/.local/bin/apotheosis"), &a));
        for no in [
            "/usr/bin/apoth",
            "/tmp/apotheosis",
            "/usr/bin/ec-remote-gateway",
            "/home/me/.local/bin/ec-remote-gateway",
            "/usr/bin/apotheosis (deleted)",
        ] {
            assert!(!exe_admitted(Path::new(no), &a), "{no}");
        }
        assert!(!exe_admitted(
            Path::new("/home/me/.local/bin/apotheosis"),
            &admitted_paths(None)
        ));
    }

    #[test]
    fn a_symlinked_install_is_admitted_by_what_it_points_at() {
        let dir = std::env::temp_dir().join(format!("rsx{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let real = dir.join("target-apotheosis");
        std::fs::write(&real, b"x").unwrap();
        let link = dir.join("bin/apotheosis");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real = std::fs::canonicalize(&real).unwrap();
        assert!(exe_admitted(&real, std::slice::from_ref(&link)));
        assert!(!exe_admitted(Path::new("/usr/bin/other"), &[link]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_report_is_a_closed_shape() {
        let t = Instant::now();
        assert_eq!(parse(&json!({"state": "locked"}), t).ok().unwrap(), None);
        let r = parse(
            &json!({"state": "attached", "remaining_s": 90, "views": 2, "device": "pixel\n\x1b[31m"}),
            t,
        )
        .ok()
        .unwrap()
        .unwrap();
        assert_eq!((r.mode, r.remaining_s, r.views), (Mode::Attached, 90, 2));
        assert_eq!(
            r.device, "pixel[31m",
            "control characters never reach the log or the event"
        );
        for bad in [
            json!({}),
            json!({"state": "open"}),
            json!({"state": "unlocked", "remaining_s": -1}),
            json!({"state": "unlocked", "views": "two"}),
            json!({"state": "unlocked", "remaining_s": 99999999999u64}),
        ] {
            assert!(parse(&bad, t).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_indicator_lapses_without_beats() {
        let t = Instant::now();
        let s = RemoteShell {
            report: parse(&json!({"state": "unlocked"}), t).ok().unwrap(),
            ..RemoteShell::default()
        };
        assert_eq!(s.mode(t), Some(Mode::Unlocked));
        assert_eq!(s.mode(t + LAPSE - Duration::from_secs(1)), Some(Mode::Unlocked));
        assert_eq!(s.mode(t + LAPSE), None);
        assert_eq!(RemoteShell::default().mode(t), None);
    }

    /// The path that runs inside abyss: a report lights the indicator, only a change of shape is
    /// announced (a beat is not), and clearing (hook off, lapse, locked) darkens it and says so.
    #[test]
    fn reports_light_the_indicator_announce_changes_and_clear() {
        let mut h = crate::shell::focus::state_tests::harness();
        let s = &mut h.state;
        let report = |v: Value| parse(&v, Instant::now()).ok().unwrap();
        let _ = crate::ipc::capture::take();
        assert_eq!(s.remote_shell.mode(Instant::now()), None);

        apply(
            s,
            report(json!({"state": "unlocked", "remaining_s": 3600, "device": "pixel"})),
        );
        assert_eq!(s.remote_shell.mode(Instant::now()), Some(Mode::Unlocked));
        assert_eq!(
            crate::ipc::capture::take(),
            [(
                "remote-shell".to_owned(),
                json!({"state": "unlocked", "remaining_s": 3600, "views": 0})
            )]
        );

        // A beat with the same shape lights nothing new and announces nothing.
        apply(
            s,
            report(json!({"state": "unlocked", "remaining_s": 3595, "device": "pixel"})),
        );
        assert!(crate::ipc::capture::take().is_empty());

        apply(
            s,
            report(json!({"state": "attached", "remaining_s": 3590, "views": 1, "device": "pixel"})),
        );
        assert_eq!(s.remote_shell.mode(Instant::now()), Some(Mode::Attached));
        assert_eq!(
            crate::ipc::capture::take(),
            [(
                "remote-shell".to_owned(),
                json!({"state": "attached", "remaining_s": 3590, "views": 1})
            )]
        );

        // The hook going off (or a lapse, or `locked`) clears it and says so, once.
        clear(s);
        assert_eq!(s.remote_shell.mode(Instant::now()), None);
        assert_eq!(
            crate::ipc::capture::take(),
            [(
                "remote-shell".to_owned(),
                json!({"state": "locked", "remaining_s": 0, "views": 0})
            )]
        );
        clear(s);
        assert!(crate::ipc::capture::take().is_empty(), "nothing left to clear");
    }

    #[test]
    fn labels_are_bounded_and_never_empty() {
        assert_eq!(clean_device(""), "unknown device");
        assert_eq!(clean_device("\x07\x1b"), "unknown device");
        assert_eq!(clean_device(&"x".repeat(200)).len(), DEVICE_MAX);
    }
}
