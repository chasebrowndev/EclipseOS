// SPDX-License-Identifier: AGPL-3.0-only
//! The remote-shell lease (ADR 0133): how long the gateway may keep a phone attached.
//!
//! A pure state machine over `Instant`s so the rules are tested without a clock or a
//! socket. The server owns it, not the gateway: a gateway that is buggy, or whose web
//! session was stolen, cannot give itself more time than this allows.
//!
//! - A lease exists only on a session the owner **shared**.
//! - A grant lasts at most `cap` (3600 s). Granting while one is live changes nothing.
//! - `extend` resets the lease to the cap, but only with `extend_window` (900 s) or less
//!   left, so the page's 15 / 10 / 5 minute prompts are the only way to top it up.
//! - Grants and extends are at least `min_gap` apart (a limiter on top of the gateway's own
//!   password limiter).
//! - Un-sharing a session ends its lease.

use std::time::{Duration, Instant};

/// The lease limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cfg {
    /// The longest a grant or extend runs.
    pub(crate) cap: Duration,
    /// `extend` is accepted with at most this much left.
    pub(crate) extend_window: Duration,
    /// Least time between two grants or extends.
    pub(crate) min_gap: Duration,
}

impl Default for Cfg {
    fn default() -> Cfg {
        Cfg {
            cap: Duration::from_secs(3600),
            extend_window: Duration::from_secs(900),
            min_gap: Duration::from_secs(5),
        }
    }
}

impl Cfg {
    /// The production limits; debug builds also take `APOTH_TEST_LEASE=cap_ms,window_ms,gap_ms`
    /// from the server's environment so the integration tests can run in milliseconds
    /// (whoever sets the server's environment owns it already).
    pub(crate) fn from_env() -> Cfg {
        #[cfg(debug_assertions)]
        if let Some(v) = std::env::var_os("APOTH_TEST_LEASE")
            && let Some(v) = v.to_str()
        {
            let n: Vec<u64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if let [cap, window, gap] = n[..] {
                return Cfg {
                    cap: Duration::from_millis(cap),
                    extend_window: Duration::from_millis(window),
                    min_gap: Duration::from_millis(gap),
                };
            }
        }
        Cfg::default()
    }
}

/// Why a lease request was refused (the words go to the user, never include content).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Denied {
    NotShared,
    Throttled,
    NotActive,
    TooEarly,
}

impl Denied {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Denied::NotShared => "this session is not shared for remote use",
            Denied::Throttled => "too many lease requests; wait a few seconds",
            Denied::NotActive => "no lease is running; unlock again",
            Denied::TooEarly => "the lease can only be extended in its last 15 minutes",
        }
    }
}

/// One session's lease.
#[derive(Debug)]
pub(crate) struct Lease {
    cfg: Cfg,
    shared: bool,
    expires: Option<Instant>,
    last_op: Option<Instant>,
}

impl Lease {
    pub(crate) fn new(cfg: Cfg) -> Lease {
        Lease {
            cfg,
            shared: false,
            expires: None,
            last_op: None,
        }
    }

    pub(crate) fn shared(&self) -> bool {
        self.shared
    }

    /// Share or unshare. Unsharing ends a running lease; returns whether one was running.
    pub(crate) fn set_shared(&mut self, on: bool) -> bool {
        self.shared = on;
        if on {
            return false;
        }
        self.revoke()
    }

    /// Live at `now`.
    pub(crate) fn live(&self, now: Instant) -> bool {
        self.shared && self.expires.is_some_and(|e| now < e)
    }

    /// Whole seconds left, rounded up; 0 when locked.
    pub(crate) fn remaining_s(&self, now: Instant) -> u32 {
        match self.expires {
            Some(e) if self.shared && now < e => {
                let d = e - now;
                (d.as_secs() + u64::from(d.subsec_nanos() > 0)).min(u64::from(u32::MAX)) as u32
            }
            _ => 0,
        }
    }

    /// When the running lease lapses (the server's poll deadline).
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.expires
    }

    fn throttled(&self, now: Instant) -> bool {
        self.last_op
            .is_some_and(|t| now.saturating_duration_since(t) < self.cfg.min_gap)
    }

    /// Start a lease. With one already live it changes nothing: a second login on the same
    /// lease is not a way to extend it.
    pub(crate) fn grant(&mut self, now: Instant) -> Result<(), Denied> {
        if !self.shared {
            return Err(Denied::NotShared);
        }
        if self.live(now) {
            return Ok(());
        }
        if self.throttled(now) {
            return Err(Denied::Throttled);
        }
        self.last_op = Some(now);
        self.expires = Some(now + self.cfg.cap);
        Ok(())
    }

    /// Reset a live lease to the cap, in its last `extend_window` only.
    pub(crate) fn extend(&mut self, now: Instant) -> Result<(), Denied> {
        if !self.shared {
            return Err(Denied::NotShared);
        }
        let Some(e) = self.expires.filter(|&e| now < e) else {
            return Err(Denied::NotActive);
        };
        if e - now > self.cfg.extend_window {
            return Err(Denied::TooEarly);
        }
        if self.throttled(now) {
            return Err(Denied::Throttled);
        }
        self.last_op = Some(now);
        self.expires = Some(now + self.cfg.cap);
        Ok(())
    }

    /// End it now. Returns whether one was running.
    pub(crate) fn revoke(&mut self) -> bool {
        self.expires.take().is_some()
    }

    /// Clear a lapsed lease. Returns true exactly once, when it lapses.
    pub(crate) fn lapse(&mut self, now: Instant) -> bool {
        match self.expires {
            Some(e) if now >= e => {
                self.expires = None;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    fn cfg() -> Cfg {
        Cfg::default()
    }

    fn shared() -> Lease {
        let mut l = Lease::new(cfg());
        l.set_shared(true);
        l
    }

    #[test]
    fn nothing_without_sharing() {
        let t = Instant::now();
        let mut l = Lease::new(cfg());
        assert_eq!(l.grant(t), Err(Denied::NotShared));
        assert_eq!(l.extend(t), Err(Denied::NotShared));
        assert!(!l.live(t));
        assert_eq!(l.remaining_s(t), 0);
    }

    #[test]
    fn a_grant_runs_for_the_cap_and_lapses_once() {
        let t = Instant::now();
        let mut l = shared();
        assert_eq!(l.grant(t), Ok(()));
        assert!(l.live(t));
        assert_eq!(l.remaining_s(t), 3600);
        assert_eq!(l.remaining_s(t + 3599 * S), 1);
        assert!(!l.lapse(t + 3599 * S));
        assert!(!l.live(t + 3600 * S));
        assert_eq!(l.remaining_s(t + 3600 * S), 0);
        assert!(l.lapse(t + 3600 * S));
        assert!(!l.lapse(t + 3601 * S), "lapses are reported once");
    }

    #[test]
    fn granting_again_while_live_does_not_extend() {
        let t = Instant::now();
        let mut l = shared();
        l.grant(t).unwrap();
        assert_eq!(l.grant(t + 100 * S), Ok(()));
        assert_eq!(l.remaining_s(t + 100 * S), 3500);
    }

    #[test]
    fn extend_only_in_the_last_window() {
        let t = Instant::now();
        let mut l = shared();
        l.grant(t).unwrap();
        // 3600 left, then 901 left: too early.
        assert_eq!(l.extend(t + 10 * S), Err(Denied::TooEarly));
        assert_eq!(l.extend(t + 2699 * S), Err(Denied::TooEarly));
        // Exactly 900 left: allowed, and resets to the cap from now.
        assert_eq!(l.extend(t + 2700 * S), Ok(()));
        assert_eq!(l.remaining_s(t + 2700 * S), 3600);
    }

    #[test]
    fn extend_needs_a_live_lease() {
        let t = Instant::now();
        let mut l = shared();
        assert_eq!(l.extend(t), Err(Denied::NotActive));
        l.grant(t).unwrap();
        assert_eq!(l.extend(t + 3600 * S), Err(Denied::NotActive));
    }

    #[test]
    fn grants_and_extends_are_rate_limited() {
        let t = Instant::now();
        let mut l = shared();
        l.grant(t).unwrap();
        l.revoke();
        assert_eq!(l.grant(t + 2 * S), Err(Denied::Throttled));
        assert_eq!(l.grant(t + 5 * S), Ok(()));
    }

    #[test]
    fn revoke_and_unshare_end_it() {
        let t = Instant::now();
        let mut l = shared();
        l.grant(t).unwrap();
        assert!(l.revoke());
        assert!(!l.live(t));
        assert!(!l.revoke(), "nothing left to revoke");
        l.grant(t + 10 * S).unwrap();
        assert!(l.set_shared(false), "unsharing ends a running lease");
        assert!(!l.live(t + 10 * S));
        // Sharing again does not resurrect it.
        l.set_shared(true);
        assert!(!l.live(t + 11 * S));
    }

    #[test]
    fn an_unshared_session_reads_as_locked_even_with_a_stale_expiry() {
        let t = Instant::now();
        let mut l = shared();
        l.grant(t).unwrap();
        l.shared = false;
        assert!(!l.live(t));
        assert_eq!(l.remaining_s(t), 0);
    }
}
