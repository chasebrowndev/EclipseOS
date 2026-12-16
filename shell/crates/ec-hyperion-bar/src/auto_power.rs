// SPDX-License-Identifier: AGPL-3.0-only
//! Smart power management: the profile follows the desired one (low battery,
//! else a game window, else idle). Pure decision logic; `app.rs` feeds it and carries out the
//! answer through the ordinary power-profiles request path.

use ec_services::power_profiles::Profile;

/// Whether `app_id` names a game window: a Steam game (`steam_app_<id>`,
/// any case) or the gamescope session. No allocation.
pub fn is_game(app_id: &str) -> bool {
    const STEAM: &[u8] = b"steam_app_";
    app_id
        .as_bytes()
        .get(..STEAM.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(STEAM))
        || app_id.eq_ignore_ascii_case("gamescope")
}

/// Extra percentage points above the threshold before a low battery counts
/// as recovered, so a reading hovering on the line does not flap.
pub const LOW_BATTERY_HYSTERESIS: u8 = 3;

/// The four `power.*` settings besides `power.smart`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerCfg {
    pub gaming: Profile,
    pub idle: Profile,
    pub low_percent: u8,
    pub low: Profile,
}

impl Default for PowerCfg {
    fn default() -> Self {
        Self {
            gaming: Profile::Performance,
            idle: Profile::Balanced,
            low_percent: 25,
            low: Profile::PowerSaver,
        }
    }
}

/// What the battery says, reduced to what the rule needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryReading {
    pub percent: u8,
    /// Running on battery (not charging, not full, not unknown).
    pub discharging: bool,
}

/// Everything one evaluation looks at.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    /// `power.smart`.
    pub smart: bool,
    pub cfg: PowerCfg,
    pub game_open: bool,
    /// The profile in effect, counting a request still in flight.
    pub active: Profile,
    /// The profiles the daemon offers.
    pub profiles: &'a [Profile],
    /// The daemon reports degraded performance (Performance is not asked for).
    pub degraded: bool,
    /// `None` when there is no battery.
    pub battery: Option<BatteryReading>,
}

impl Inputs<'_> {
    fn offered(&self, p: Profile) -> bool {
        self.profiles.contains(&p) && !(p == Profile::Performance && self.degraded)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    Low,
    Game,
    Idle,
}

/// Remembers the last desired profile and what we asked for, so it acts only
/// on edges and only undoes its own change.
#[derive(Debug, Default)]
pub struct AutoPower {
    /// In the low-battery state (with hysteresis).
    low: bool,
    /// The desired profile at the last evaluation while smart was on.
    last: Option<Profile>,
    /// The profile we last requested, still ours to release.
    held: Option<Profile>,
}

impl AutoPower {
    /// The profile to request now, if any. Call only when the power service
    /// is Ready.
    pub fn update(&mut self, i: Inputs) -> Option<Profile> {
        if !i.smart {
            self.low = false;
            self.last = None;
            let held = self.held.take()?;
            return (held != i.cfg.idle && i.active == held && i.offered(i.cfg.idle)).then_some(i.cfg.idle);
        }
        self.low = i.battery.is_some_and(|b| {
            let limit = if self.low {
                i.cfg.low_percent.saturating_add(LOW_BATTERY_HYSTERESIS)
            } else {
                i.cfg.low_percent + 1
            };
            b.discharging && b.percent < limit
        });
        let (cause, desired) = if self.low {
            (Cause::Low, i.cfg.low)
        } else if i.game_open {
            (Cause::Game, i.cfg.gaming)
        } else {
            (Cause::Idle, i.cfg.idle)
        };
        let prev = self.last.replace(desired);
        if prev == Some(desired) {
            return None;
        }
        // First look (startup, or smart just turned on) with nothing special
        // going on: leave the human's choice alone.
        if prev.is_none() && cause == Cause::Idle {
            return None;
        }
        if !i.offered(desired) || i.active == desired {
            self.held = None;
            return None;
        }
        self.held = Some(desired);
        Some(desired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Profile::*;

    const ALL: &[Profile] = &Profile::ALL;

    fn inp(active: Profile) -> Inputs<'static> {
        Inputs {
            smart: true,
            cfg: PowerCfg::default(),
            game_open: false,
            active,
            profiles: ALL,
            degraded: false,
            battery: None,
        }
    }

    fn game(active: Profile, open: bool) -> Inputs<'static> {
        Inputs {
            game_open: open,
            ..inp(active)
        }
    }

    fn bat(active: Profile, percent: u8, discharging: bool) -> Inputs<'static> {
        Inputs {
            battery: Some(BatteryReading { percent, discharging }),
            ..inp(active)
        }
    }

    #[test]
    fn game_ids() {
        assert!(is_game("steam_app_730"));
        assert!(is_game("Steam_App_1"));
        assert!(is_game("gamescope"));
        assert!(is_game("GameScope"));
        assert!(!is_game("steam"));
        assert!(!is_game("steam_app"));
        assert!(!is_game("firefox"));
        assert!(!is_game(""));
        assert!(!is_game("é_steam_app_"));
    }

    #[test]
    fn startup_idle_does_not_stomp_the_saved_choice() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(inp(PowerSaver)), None);
        assert_eq!(a.update(inp(PowerSaver)), None);
    }

    #[test]
    fn game_raises_then_idle_returns() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Balanced, false)), None);
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
        assert_eq!(a.update(game(Performance, true)), None);
        assert_eq!(a.update(game(Performance, false)), Some(Balanced));
        assert_eq!(a.update(game(Balanced, false)), None);
    }

    #[test]
    fn game_open_at_startup_acts() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
    }

    #[test]
    fn manual_change_stays_until_the_next_edge() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
        // Human drops to saver mid-game: not fought, however often we look.
        assert_eq!(a.update(game(PowerSaver, true)), None);
        assert_eq!(a.update(game(PowerSaver, true)), None);
        // Next edge acts.
        assert_eq!(a.update(game(PowerSaver, false)), Some(Balanced));
    }

    #[test]
    fn already_desired_requests_nothing() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Performance, true)), None);
        assert_eq!(a.update(game(Performance, false)), Some(Balanced));
    }

    #[test]
    fn unoffered_or_degraded_is_skipped() {
        let mut a = AutoPower::default();
        let deg = Inputs {
            degraded: true,
            ..game(Balanced, true)
        };
        assert_eq!(a.update(deg), None);
        let mut b = AutoPower::default();
        let none = Inputs {
            profiles: &[PowerSaver, Balanced],
            ..game(Balanced, true)
        };
        assert_eq!(b.update(none), None);
    }

    #[test]
    fn low_battery_requests_low_profile_and_recovers() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(bat(Balanced, 40, true)), None);
        assert_eq!(a.update(bat(Balanced, 26, true)), None);
        assert_eq!(a.update(bat(Balanced, 25, true)), Some(PowerSaver));
        assert_eq!(a.update(bat(PowerSaver, 20, true)), None);
        // Plugged in.
        assert_eq!(a.update(bat(PowerSaver, 20, false)), Some(Balanced));
        assert_eq!(a.update(bat(Balanced, 21, false)), None);
    }

    #[test]
    fn hysteresis_holds_until_threshold_plus_three() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(bat(Balanced, 25, true)), Some(PowerSaver));
        assert_eq!(a.update(bat(PowerSaver, 26, true)), None);
        assert_eq!(a.update(bat(PowerSaver, 27, true)), None);
        assert_eq!(a.update(bat(PowerSaver, 25, true)), None);
        assert_eq!(a.update(bat(PowerSaver, 28, true)), Some(Balanced));
        // Re-entering needs the plain threshold again.
        assert_eq!(a.update(bat(Balanced, 26, true)), None);
        assert_eq!(a.update(bat(Balanced, 25, true)), Some(PowerSaver));
    }

    #[test]
    fn low_overrides_gaming() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
        let low_game = |p, pct| Inputs {
            game_open: true,
            ..bat(p, pct, true)
        };
        assert_eq!(a.update(low_game(Performance, 20)), Some(PowerSaver));
        // Game closing while low changes nothing.
        assert_eq!(
            a.update(Inputs {
                game_open: false,
                ..bat(PowerSaver, 20, true)
            }),
            None
        );
        assert_eq!(a.update(low_game(PowerSaver, 20)), None);
        // Plugging in with the game open goes to gaming.
        assert_eq!(
            a.update(Inputs {
                game_open: true,
                ..bat(PowerSaver, 20, false)
            }),
            Some(Performance)
        );
    }

    #[test]
    fn game_opening_while_low_never_requests_performance() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(bat(Balanced, 10, true)), Some(PowerSaver));
        let g = Inputs {
            game_open: true,
            ..bat(PowerSaver, 10, true)
        };
        assert_eq!(a.update(g), None);
    }

    #[test]
    fn low_at_startup_acts_but_already_there_does_not() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(bat(Balanced, 10, true)), Some(PowerSaver));
        let mut b = AutoPower::default();
        assert_eq!(b.update(bat(PowerSaver, 10, true)), None);
    }

    #[test]
    fn config_change_is_an_edge() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
        let cfg = PowerCfg {
            gaming: Balanced,
            ..PowerCfg::default()
        };
        assert_eq!(
            a.update(Inputs {
                cfg,
                ..game(Performance, true)
            }),
            Some(Balanced)
        );
        let cfg = PowerCfg {
            low_percent: 50,
            ..PowerCfg::default()
        };
        let i = Inputs {
            cfg,
            ..bat(Balanced, 40, true)
        };
        assert_eq!(a.update(i), Some(PowerSaver));
    }

    #[test]
    fn custom_profiles_are_used() {
        let cfg = PowerCfg {
            gaming: Balanced,
            idle: PowerSaver,
            low_percent: 10,
            low: PowerSaver,
        };
        let mut a = AutoPower::default();
        let g = |p, open| Inputs { cfg, ..game(p, open) };
        assert_eq!(a.update(g(PowerSaver, true)), Some(Balanced));
        assert_eq!(a.update(g(Balanced, false)), Some(PowerSaver));
    }

    #[test]
    fn smart_off_releases_our_raise_only() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
        let off = Inputs {
            smart: false,
            ..game(Performance, true)
        };
        assert_eq!(a.update(off), Some(Balanced));
        assert_eq!(a.update(off), None);
        // A human change since means nothing is released.
        let mut b = AutoPower::default();
        assert_eq!(b.update(game(Balanced, true)), Some(Performance));
        let off = Inputs {
            smart: false,
            ..game(PowerSaver, true)
        };
        assert_eq!(b.update(off), None);
    }

    #[test]
    fn smart_off_does_nothing_without_a_raise() {
        let mut a = AutoPower::default();
        let off = Inputs {
            smart: false,
            ..game(PowerSaver, true)
        };
        assert_eq!(a.update(off), None);
    }

    #[test]
    fn re_enabling_mid_game_raises_and_idle_enable_is_quiet() {
        let mut a = AutoPower::default();
        let off = Inputs {
            smart: false,
            ..game(Balanced, true)
        };
        assert_eq!(a.update(off), None);
        assert_eq!(a.update(game(Balanced, true)), Some(Performance));
        let mut b = AutoPower::default();
        assert_eq!(
            b.update(Inputs {
                smart: false,
                ..inp(PowerSaver)
            }),
            None
        );
        assert_eq!(b.update(inp(PowerSaver)), None);
    }

    #[test]
    fn full_or_charging_is_not_low() {
        let mut a = AutoPower::default();
        assert_eq!(a.update(bat(Balanced, 5, false)), None);
    }

    #[test]
    fn unoffered_low_profile_is_skipped_and_still_outranks_gaming() {
        let mut a = AutoPower::default();
        let i = Inputs {
            profiles: &[Balanced, Performance],
            game_open: true,
            ..bat(Balanced, 10, true)
        };
        assert_eq!(a.update(i), None);
    }
}
