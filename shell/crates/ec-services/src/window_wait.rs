// SPDX-License-Identifier: AGPL-3.0-only
//! Waiting for the window of an app that was just launched.
//!
//! A launcher (the centred one, the bar's start menu) spawns a process and the
//! app's window appears some time later, a delay that varies per program. The
//! launcher shows "Starting <App>…" in between and closes the moment the
//! compositor holds a window it did not hold at launch. This module is the
//! shared half: a snapshot of the window handles, the blocking watch for a new
//! one over the control socket, and the clock that bounds the wait.
//!
//! Fail-soft: with no control socket there is nothing to watch, and the wait
//! is only [`FALLBACK`] long. Nothing here is in the TCB; it reads the window
//! list the owner socket already offers.
//!
//! The socket calls are not stubbed here: a caller's own tests must wrap
//! [`window_handles`] and [`wait_for_new_window`] so they never read a live
//! session.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use ec_ipc::{Client, EventKind};
use serde_json::Value;

/// How long a launcher waits for the app's window before it closes anyway:
/// some apps start into the tray and never map one, and some are slow.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// The wait when the socket cannot be watched: with no way to see the window,
/// the "Starting" strip is a courtesy for this long only.
pub const FALLBACK: Duration = Duration::from_millis(1500);

/// One turn of the "Starting" spinner.
pub const SPIN_PERIOD: Duration = Duration::from_millis(ec_style_tokens::motion::SPINNER_MS);

/// One launch being waited on.
#[derive(Debug, Clone)]
pub struct Wait {
    /// Window handles before the launch; `None` when the socket could not be
    /// read, in which case nothing is watched.
    pub baseline: Option<BTreeSet<u64>>,
    pub since: Instant,
}

impl Wait {
    pub fn new(baseline: Option<BTreeSet<u64>>, since: Instant) -> Self {
        Wait { baseline, since }
    }

    /// How long to wait in total.
    pub fn timeout(&self) -> Duration {
        if self.baseline.is_some() {
            TIMEOUT
        } else {
            FALLBACK
        }
    }

    /// Whether the wait has run out.
    pub fn expired(&self) -> bool {
        self.since.elapsed() >= self.timeout()
    }

    /// The spinner's turn, in revolutions.
    pub fn phase(&self) -> f32 {
        (self.since.elapsed().as_secs_f32() / SPIN_PERIOD.as_secs_f32()).fract()
    }
}

/// Handles of every window the compositor holds now (minimised included), or
/// `None` when the socket cannot answer.
pub fn window_handles() -> Option<BTreeSet<u64>> {
    let mut client = Client::connect().ok()?;
    handles_of(&mut client)
}

fn handles_of(client: &mut Client) -> Option<BTreeSet<u64>> {
    let reply = client.call("get_windows", Value::Null).ok()?;
    handles_in(&reply)
}

/// The `handle`s in a `get_windows` reply; `None` when it is not a list.
pub fn handles_in(reply: &Value) -> Option<BTreeSet<u64>> {
    Some(
        reply
            .as_array()?
            .iter()
            .filter_map(|w| w.get("handle").and_then(Value::as_u64))
            .collect(),
    )
}

/// Whether `now` holds a window `before` did not.
pub fn has_new_window(before: &BTreeSet<u64>, now: &BTreeSet<u64>) -> bool {
    now.difference(before).next().is_some()
}

/// Blocks until a window outside `before` exists, then returns `true`.
/// Returns `false` when the socket is lost for good. Subscribes first and
/// reads afterwards, so a window mapped in between is not missed.
pub fn wait_for_new_window(before: &BTreeSet<u64>) -> bool {
    let Ok(mut client) = Client::connect() else {
        return false;
    };
    if client.subscribe(&[EventKind::Window]).is_err() {
        return false;
    }
    loop {
        match handles_of(&mut client) {
            Some(now) if has_new_window(before, &now) => return true,
            Some(_) => {}
            None => return false,
        }
        loop {
            match client.wait_event() {
                Ok(ev) if ev.kind == EventKind::Window => break,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_handle_outside_the_snapshot_counts() {
        let before: BTreeSet<u64> = [1, 2].into();
        assert!(!has_new_window(&before, &[1, 2].into()));
        assert!(!has_new_window(&before, &[2].into()));
        assert!(has_new_window(&before, &[1, 2, 7].into()));
    }

    #[test]
    fn handles_are_read_from_a_get_windows_reply() {
        let reply = json!([{"handle": 3, "app_id": "a"}, {"handle": 9}, {"title": "no handle"}]);
        assert_eq!(handles_in(&reply), Some([3, 9].into()));
        assert_eq!(handles_in(&json!({})), None);
    }

    #[test]
    fn the_wait_is_long_with_a_socket_and_short_without() {
        let now = Instant::now();
        assert_eq!(Wait::new(Some(BTreeSet::new()), now).timeout(), TIMEOUT);
        assert_eq!(Wait::new(None, now).timeout(), FALLBACK);
        assert!(FALLBACK < TIMEOUT);
    }

    #[test]
    fn a_wait_expires_at_its_timeout() {
        let fresh = Wait::new(Some(BTreeSet::new()), Instant::now());
        assert!(!fresh.expired());
        let old = Wait::new(Some(BTreeSet::new()), Instant::now() - TIMEOUT);
        assert!(old.expired());
        let blind = Wait::new(None, Instant::now() - FALLBACK);
        assert!(blind.expired());
    }
}
