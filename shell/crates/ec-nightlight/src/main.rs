// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-nightlight`: see the library docs. One thread, one `poll` loop over the
//! Wayland socket and the control socket; the schedule is re-checked on a
//! timer and the fade steps on a short one while it runs.

use std::time::{Duration, Instant};

use ec_nightlight::{
    gamma::Gamma,
    schedule::{local_minutes, Fade, Target},
    source::Source,
};

/// Slow tick: schedule edges, failed outputs, a clock that jumped.
const SLOW_MS: i32 = 15_000;
/// Fade step: ~20 updates a second.
const FADE_MS: i32 = 50;

fn main() {
    let mut gamma = match Gamma::connect() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("ec-nightlight: {e}");
            std::process::exit(1);
        }
    };
    let epoch = Instant::now();
    let now = || epoch.elapsed().as_secs_f64();
    let mut source = Source::new();
    let mut fade = Fade::at(Target::NEUTRAL);
    let mut slow = Instant::now();
    let mut last_outputs = 0;
    source.service();

    loop {
        let target = source.settings.target(local_minutes());
        fade.retarget(now(), target);
        let t = now();
        let (k, d) = fade.value(t);
        let level = (k.round() as u32, d.round() as u32);
        // Neutral (6500 K and no dim) and settled: let go of the outputs.
        let settled_neutral = fade.settled(t) && fade.target().is_neutral();
        gamma.apply((!settled_neutral).then_some(level));

        let fd = source.fd();
        let timeout = match (fade.settled(t), fd) {
            (false, _) => FADE_MS,
            // Not connected to the control socket yet: look again soon.
            (true, None) => 1000,
            (true, Some(_)) => SLOW_MS,
        };
        let ready = match gamma.wait(fd, timeout) {
            Ok(r) => r,
            Err(e) => {
                // The Wayland connection is gone (the compositor ended).
                eprintln!("ec-nightlight: wayland connection lost: {e}");
                std::process::exit(1);
            }
        };
        let _ = ready; // the control socket is drained by `service` either way
        let changed = source.service();
        let hotplug = gamma.outputs() != last_outputs;
        last_outputs = gamma.outputs();
        if changed || hotplug || slow.elapsed() >= Duration::from_millis(SLOW_MS as u64) {
            slow = Instant::now();
            gamma.retry_failed();
        }
    }
}
