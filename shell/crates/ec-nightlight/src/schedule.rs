// SPDX-License-Identifier: AGPL-3.0-only
//! The effective settings, the schedule and the fade (ADR 0142).
//!
//! Everything here is pure: local time and the clock come in as arguments, so
//! the midnight wrap and the fade are testable without a wall clock.
//! There is no sunrise or sunset: the schedule is a fixed local-time window
//! and nothing about where the machine is is ever read (ADR 0084).

use crate::ramp::{MAX_DIM, MIN_K, NEUTRAL_K};
use serde_json::Value;

/// The `night-light.*` keys, as `ec-ctl config get` reads them.
pub const KEYS: [&str; 6] = [
    "night-light.enabled",
    "night-light.temperature",
    "night-light.dim",
    "night-light.schedule",
    "night-light.from",
    "night-light.to",
];

/// What the screen should be doing: a tint and a dim, both fading together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub kelvin: u32,
    pub dim: u32,
}

impl Target {
    /// No tint, no dim: the identity ramp.
    pub const NEUTRAL: Target = Target {
        kelvin: NEUTRAL_K,
        dim: 0,
    };

    pub fn is_neutral(self) -> bool {
        self == Self::NEUTRAL
    }
}

/// How long a change takes to fade, seconds.
pub const FADE_SECS: f64 = 3.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub temperature: u32,
    /// Percent dimmed, `0..=70`.
    pub dim: u32,
    /// `schedule "custom"`.
    pub scheduled: bool,
    /// Minutes after local midnight.
    pub from: u16,
    pub to: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            temperature: 3400,
            dim: 0,
            scheduled: false,
            from: 21 * 60,
            to: 7 * 60,
        }
    }
}

/// `"HH:MM"` to minutes after midnight.
pub fn parse_hhmm(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl Settings {
    /// Apply one key's `get_config` value. An unusable value leaves the field
    /// as it was.
    pub fn set(&mut self, key: &str, v: &Value) {
        match key {
            "night-light.enabled" => {
                if let Some(b) = v.as_bool() {
                    self.enabled = b;
                }
            }
            "night-light.temperature" => {
                if let Some(k) = v.as_u64() {
                    self.temperature = (k as u32).clamp(MIN_K, NEUTRAL_K);
                }
            }
            "night-light.dim" => {
                if let Some(d) = v.as_u64() {
                    self.dim = (d as u32).min(MAX_DIM as u32);
                }
            }
            "night-light.schedule" => match v.as_str() {
                Some("custom") => self.scheduled = true,
                Some("off") => self.scheduled = false,
                _ => {}
            },
            "night-light.from" => {
                if let Some(m) = v.as_str().and_then(parse_hhmm) {
                    self.from = m;
                }
            }
            "night-light.to" => {
                if let Some(m) = v.as_str().and_then(parse_hhmm) {
                    self.to = m;
                }
            }
            _ => {}
        }
    }

    /// Is `now` (minutes after local midnight) inside the window? A window
    /// whose end is before its start runs past midnight; equal times are an
    /// empty window, not a full day.
    pub fn in_window(&self, now: u16) -> bool {
        match self.from.cmp(&self.to) {
            std::cmp::Ordering::Equal => false,
            std::cmp::Ordering::Less => self.from <= now && now < self.to,
            std::cmp::Ordering::Greater => now >= self.from || now < self.to,
        }
    }

    /// What to hold at `now`: [`Target::NEUTRAL`] when night light is off.
    /// Dim and temperature are independent: dim alone is 6500 K with a dim.
    pub fn target(&self, now: u16) -> Target {
        let on = self.enabled && (!self.scheduled || self.in_window(now));
        if on {
            Target {
                kelvin: self.temperature,
                dim: self.dim,
            }
        } else {
            Target::NEUTRAL
        }
    }
}

/// The `value` of a `get_config {path}` reply.
pub fn value_of(reply: &Value) -> Option<&Value> {
    reply.get("keys")?.as_array()?.first()?.get("value")
}

/// Minutes after local midnight, now.
pub fn local_minutes() -> u16 {
    // SAFETY: `time` takes a null pointer and `localtime_r` writes only to our
    // zeroed `tm`; both are thread-safe.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        (tm.tm_hour as u16 * 60 + tm.tm_min as u16) % 1440
    }
}

/// A linear fade of both the temperature and the dim.
#[derive(Debug, Clone)]
pub struct Fade {
    from: (f32, f32),
    to: Target,
    start: f64,
}

impl Fade {
    /// Settled at `t`.
    pub fn at(t: Target) -> Self {
        Self {
            from: (t.kelvin as f32, t.dim as f32),
            to: t,
            start: 0.0,
        }
    }

    pub fn target(&self) -> Target {
        self.to
    }

    /// `(kelvin, dim percent)` at `now` (seconds, any monotonic origin).
    pub fn value(&self, now: f64) -> (f32, f32) {
        let t = ((now - self.start) / FADE_SECS).clamp(0.0, 1.0) as f32;
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        (
            lerp(self.from.0, self.to.kelvin as f32),
            lerp(self.from.1, self.to.dim as f32),
        )
    }

    pub fn settled(&self, now: f64) -> bool {
        now - self.start >= FADE_SECS
            || (self.from.0 == self.to.kelvin as f32 && self.from.1 == self.to.dim as f32)
    }

    /// Head for `t` from wherever the fade is now. A no-op when already
    /// heading there, so a repeated check does not restart the fade.
    pub fn retarget(&mut self, now: f64, t: Target) {
        if t == self.to {
            return;
        }
        self.from = self.value(now);
        self.to = t;
        self.start = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn s(from: &str, to: &str) -> Settings {
        Settings {
            enabled: true,
            scheduled: true,
            from: parse_hhmm(from).unwrap(),
            to: parse_hhmm(to).unwrap(),
            ..Settings::default()
        }
    }

    fn at(h: u16, m: u16) -> u16 {
        h * 60 + m
    }

    #[test]
    fn a_same_day_window() {
        let w = s("09:00", "17:00");
        assert!(!w.in_window(at(8, 59)));
        assert!(w.in_window(at(9, 0)));
        assert!(w.in_window(at(16, 59)));
        assert!(!w.in_window(at(17, 0)), "the end is exclusive");
    }

    #[test]
    fn a_window_wraps_midnight() {
        let w = s("21:00", "07:00");
        assert!(!w.in_window(at(20, 59)));
        assert!(w.in_window(at(21, 0)));
        assert!(w.in_window(at(23, 59)));
        assert!(w.in_window(at(0, 0)));
        assert!(w.in_window(at(6, 59)));
        assert!(!w.in_window(at(7, 0)));
        assert!(!w.in_window(at(12, 0)));
    }

    #[test]
    fn equal_times_are_an_empty_window() {
        let w = s("21:00", "21:00");
        for m in [0, at(21, 0), at(12, 0), 1439] {
            assert!(!w.in_window(m));
            assert!(w.target(m).is_neutral());
        }
    }

    #[test]
    fn target_follows_the_switch_and_the_schedule() {
        let mut w = s("21:00", "07:00");
        assert_eq!(w.target(at(22, 0)), Target { kelvin: 3400, dim: 0 });
        assert!(w.target(at(12, 0)).is_neutral());
        w.scheduled = false;
        assert_eq!(w.target(at(12, 0)).kelvin, 3400, "no schedule: always on");
        w.enabled = false;
        assert!(w.target(at(22, 0)).is_neutral());
        w.scheduled = true;
        assert!(w.target(at(22, 0)).is_neutral(), "the switch is the master");
    }

    #[test]
    fn hhmm_is_strict() {
        assert_eq!(parse_hhmm("07:05"), Some(425));
        for bad in ["7:05", "24:00", "07:60", "", "0705", "aa:bb"] {
            assert_eq!(parse_hhmm(bad), None);
        }
    }

    #[test]
    fn settings_read_from_get_config_values() {
        let mut st = Settings::default();
        st.set("night-light.enabled", &json!(true));
        st.set("night-light.temperature", &json!(2500));
        st.set("night-light.dim", &json!(30));
        st.set("night-light.schedule", &json!("custom"));
        st.set("night-light.from", &json!("22:15"));
        st.set("night-light.to", &json!("06:45"));
        assert_eq!(
            st,
            Settings {
                enabled: true,
                temperature: 2500,
                dim: 30,
                scheduled: true,
                from: at(22, 15),
                to: at(6, 45)
            }
        );
        // Junk changes nothing; out-of-range temperature is clamped.
        st.set("night-light.enabled", &json!("yes"));
        st.set("night-light.from", &json!("late"));
        st.set("night-light.temperature", &json!(100));
        assert!(st.enabled);
        assert_eq!(st.from, at(22, 15));
        assert_eq!(st.temperature, MIN_K);
        st.set("night-light.dim", &json!(99));
        assert_eq!(st.dim, 70, "the cap holds here too");
        st.set("night-light.dim", &json!("lots"));
        assert_eq!(st.dim, 70);
    }

    #[test]
    fn the_reply_value_is_found() {
        let r = json!({"keys": [{"path": "night-light.enabled", "value": true}]});
        assert_eq!(value_of(&r), Some(&json!(true)));
        assert_eq!(value_of(&json!({})), None);
    }

    #[test]
    fn dim_alone_is_neutral_temperature_with_a_dim() {
        let mut w = Settings {
            enabled: true,
            temperature: NEUTRAL_K,
            dim: 40,
            ..Settings::default()
        };
        assert_eq!(
            w.target(0),
            Target {
                kelvin: NEUTRAL_K,
                dim: 40
            }
        );
        assert!(
            !w.target(0).is_neutral(),
            "a dim alone is not the settled-neutral state"
        );
        w.dim = 0;
        assert!(w.target(0).is_neutral() || w.temperature != NEUTRAL_K);
        w.temperature = 3400;
        w.dim = 20;
        w.scheduled = true;
        w.from = 60;
        w.to = 120;
        assert!(w.target(0).is_neutral(), "the schedule gates the dim too");
    }

    #[test]
    fn a_fade_runs_over_its_duration_and_retargets_from_where_it_is() {
        let t = |kelvin, dim| Target { kelvin, dim };
        let mut f = Fade::at(Target::NEUTRAL);
        assert!(f.settled(0.0));
        f.retarget(10.0, t(3500, 40));
        assert_eq!(f.value(10.0), (6500.0, 0.0));
        let (k, d) = f.value(10.0 + FADE_SECS / 2.0);
        assert!(
            (k - 5000.0).abs() < 1.0 && (d - 20.0).abs() < 0.1,
            "dim fades with the tint"
        );
        assert!(!f.settled(11.0));
        assert!(f.settled(10.0 + FADE_SECS));
        assert_eq!(f.value(99.0), (3500.0, 40.0));
        // A dim-only change is a fade too.
        let mut f = Fade::at(Target::NEUTRAL);
        f.retarget(0.0, t(6500, 50));
        assert!(!f.settled(1.0));
        // Reverse half way: starts from the midpoint, not from the old end.
        let mut f = Fade::at(Target::NEUTRAL);
        f.retarget(0.0, t(3500, 40));
        f.retarget(FADE_SECS / 2.0, Target::NEUTRAL);
        let (k, d) = f.value(FADE_SECS / 2.0);
        assert!((k - 5000.0).abs() < 1.0 && (d - 20.0).abs() < 0.1);
        // Asking for the same target again does not restart it.
        let before = f.value(FADE_SECS);
        f.retarget(FADE_SECS, Target::NEUTRAL);
        assert_eq!(f.value(FADE_SECS), before);
    }
}
