// SPDX-License-Identifier: AGPL-3.0-only
//! `night-light { … }`: the colour-temperature filter's settings (ADR 0142).
//!
//! The compositor does not act on these. `ec-nightlight`, a user unit, reads
//! them over the control socket and drives `zwlr_gamma_control_v1`. No
//! location is ever involved (ADR 0084): there is a manual switch and a fixed
//! local-time window, nothing else.

use super::*;

/// Warmest and coolest temperature a user may ask for, in Kelvin. 6500 is the
/// display's own white point and means no change.
pub const MIN_KELVIN: i64 = 1900;
pub const MAX_KELVIN: i64 = 6500;
pub const DEFAULT_KELVIN: i64 = 3400;
/// Most the screen may be dimmed, percent.
pub const MAX_DIM: i64 = 70;
pub const SCHEDULES: &[&str] = &["off", "custom"];
pub const DEFAULT_FROM: &str = "21:00";
pub const DEFAULT_TO: &str = "07:00";

/// `night-light.schedule`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NightSchedule {
    /// Warm whenever `enabled`.
    Off,
    /// While `enabled`, warm only between `from` and `to` (local time,
    /// wrapping midnight).
    Custom,
}

impl NightSchedule {
    pub fn key(self) -> &'static str {
        match self {
            NightSchedule::Off => "off",
            NightSchedule::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NightLight {
    pub enabled: bool,
    pub temperature: u16,
    /// Percent brightness reduction, `0..=MAX_DIM`.
    pub dim: u8,
    pub schedule: NightSchedule,
    /// Minutes after local midnight, `0..1440`.
    pub from: u16,
    pub to: u16,
}

impl Default for NightLight {
    fn default() -> Self {
        Self {
            enabled: false,
            temperature: DEFAULT_KELVIN as u16,
            dim: 0,
            schedule: NightSchedule::Off,
            from: parse_hhmm(DEFAULT_FROM).unwrap_or(21 * 60),
            to: parse_hhmm(DEFAULT_TO).unwrap_or(7 * 60),
        }
    }
}

/// `"HH:MM"` (24 hour, two digits each) to minutes after midnight.
pub fn parse_hhmm(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Minutes after midnight back to `"HH:MM"`.
pub fn format_hhmm(minutes: u16) -> String {
    format!("{:02}:{:02}", (minutes / 60) % 24, minutes % 60)
}

impl Config {
    /// `night-light { enabled #true; temperature 3400; schedule "custom";
    /// from "21:00"; to "07:00" }`. A bad value is refused and the default
    /// stays.
    pub(crate) fn apply_night_light(&mut self, node: &KdlNode) {
        let Some(children) = node.children() else { return };
        for n in children.nodes() {
            match n.name().value() {
                "enabled" => {
                    if let Some(b) = self.flag(n) {
                        self.night_light.enabled = b;
                    }
                }
                "temperature" => match arg(n).and_then(KdlValue::as_integer) {
                    Some(v) if (MIN_KELVIN..=MAX_KELVIN).contains(&(v as i64)) => {
                        self.night_light.temperature = v as u16;
                    }
                    _ => self.reject(
                        n,
                        format!(
                            "night-light.temperature must be an integer {MIN_KELVIN}..={MAX_KELVIN} (Kelvin)"
                        ),
                    ),
                },
                "dim" => match arg(n).and_then(KdlValue::as_integer) {
                    Some(v) if (0..=i128::from(MAX_DIM)).contains(&v) => self.night_light.dim = v as u8,
                    _ => self.reject(
                        n,
                        format!("night-light.dim must be an integer 0..={MAX_DIM} (percent)"),
                    ),
                },
                "schedule" => match arg(n).and_then(KdlValue::as_string) {
                    Some("off") => self.night_light.schedule = NightSchedule::Off,
                    Some("custom") => self.night_light.schedule = NightSchedule::Custom,
                    other => self.reject(
                        n,
                        format!(
                            "night-light.schedule must be one of {} (other={other:?})",
                            SCHEDULES.join(", ")
                        ),
                    ),
                },
                name @ ("from" | "to") => match arg(n).and_then(KdlValue::as_string).and_then(parse_hhmm) {
                    Some(m) if name == "from" => self.night_light.from = m,
                    Some(m) => self.night_light.to = m,
                    None => self.reject(n, format!("night-light.{name} must be a 24-hour \"HH:MM\" time")),
                },
                _ => self.unknown_key(n, "night-light", "night-light key"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Config {
        let doc: KdlDocument = src.parse().unwrap();
        let mut c = Config::default();
        c.apply(&doc, &mut Vec::new());
        c
    }

    #[test]
    fn hhmm_round_trips_and_refuses_junk() {
        assert_eq!(parse_hhmm("21:00"), Some(1260));
        assert_eq!(parse_hhmm("00:00"), Some(0));
        assert_eq!(parse_hhmm("23:59"), Some(1439));
        assert_eq!(format_hhmm(1260), "21:00");
        for bad in ["24:00", "7:00", "07:60", "0700", "", "ab:cd", "07:0", "-1:00"] {
            assert_eq!(parse_hhmm(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn defaults_are_off_and_warm_evenings() {
        let c = Config::default();
        assert!(!c.night_light.enabled);
        assert_eq!(c.night_light.temperature, 3400);
        assert_eq!(c.night_light.dim, 0);
        assert_eq!(c.night_light.schedule, NightSchedule::Off);
        assert_eq!(format_hhmm(c.night_light.from), "21:00");
        assert_eq!(format_hhmm(c.night_light.to), "07:00");
    }

    #[test]
    fn a_block_parses() {
        let c = parse(
            r#"night-light { enabled #true; temperature 2700; dim 25; schedule "custom"; from "22:30"; to "06:15" }"#,
        );
        assert!(c.night_light.enabled);
        assert_eq!(c.night_light.temperature, 2700);
        assert_eq!(c.night_light.dim, 25);
        assert_eq!(c.night_light.schedule, NightSchedule::Custom);
        assert_eq!(format_hhmm(c.night_light.from), "22:30");
        assert_eq!(format_hhmm(c.night_light.to), "06:15");
    }

    #[test]
    fn dim_takes_both_ends_of_its_range() {
        for (src, want) in [("dim 0", 0), ("dim 70", 70)] {
            let c = parse(&format!("night-light {{ {src} }}"));
            assert_eq!(c.night_light.dim, want);
            assert!(c.errors.is_empty());
        }
    }

    #[test]
    fn bad_values_are_refused_and_keep_the_default() {
        for src in [
            r#"night-light { temperature 1000 }"#,
            r#"night-light { temperature 9000 }"#,
            r#"night-light { temperature "warm" }"#,
            r#"night-light { dim -1 }"#,
            r#"night-light { dim 71 }"#,
            r#"night-light { dim "x" }"#,
            r#"night-light { dim 12.5 }"#,
            r#"night-light { schedule "sunset" }"#,
            r#"night-light { from "25:00" }"#,
            r#"night-light { to "7am" }"#,
            r#"night-light { enabled "yes" }"#,
            r#"night-light { colour 1 }"#,
        ] {
            let c = parse(src);
            assert_eq!(c.night_light, NightLight::default(), "{src}");
            assert!(!c.errors.is_empty(), "{src} should be reported");
        }
    }
}
