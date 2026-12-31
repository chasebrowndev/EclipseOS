// SPDX-License-Identifier: AGPL-3.0-only
//! How a modal prompt arrives and leaves (`prompt-open`, `prompt-close`,
//! COMP-02 §9). Only the style and timing are the owner's to choose, from the
//! built-in set; nothing here touches what the prompt says, its colours, or
//! when it may be answered.

use std::time::{Duration, Instant};

use ec_abyss_config::animations::Event;
use smithay::utils::{Logical, Rectangle, Size};

use crate::{
    render::anim::{self, curve::Leg, track::Transform},
    state::AbyssState,
};

/// An entrance is over before the prompt can be answered, whatever duration is
/// configured: nothing is ever clicked while it is still moving.
const MAX_OPEN: Duration = super::ARM;
/// A closing prompt is drawn over clients that already have input again, so it
/// leaves quickly whatever is configured.
const MAX_CLOSE: Duration = Duration::from_millis(300);
/// Frames keep coming this long past the end, so the last one is at rest.
const SETTLE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy)]
pub(super) struct Motion {
    leg: Leg,
    style: &'static str,
    leaving: bool,
}

impl Motion {
    /// `None` when the configuration, reduced motion or load shedding says the
    /// prompt simply appears or goes.
    pub(super) fn new(state: &AbyssState, leaving: bool) -> Option<Motion> {
        let event = if leaving {
            Event::PromptClose
        } else {
            Event::PromptOpen
        };
        let (mut leg, style) = anim::resolve(
            &state.config.animations,
            event,
            Instant::now(),
            state.borders.anim.shed(),
        )?;
        leg.duration = leg.duration.min(if leaving { MAX_CLOSE } else { MAX_OPEN });
        Some(Motion { leg, style, leaving })
    }

    /// How `panel` (output-local logical) is drawn at `now`, and how far in the
    /// dim behind it is, 0..=1.
    pub(super) fn sample(
        &self,
        panel: Rectangle<i32, Logical>,
        output: Size<i32, Logical>,
        now: Instant,
    ) -> (Transform, f32) {
        let track = anim::prompt_track(self.leg, self.style, self.leaving, panel, output);
        let t = Transform::identity().compose(track.at(now).0);
        let run = now.saturating_duration_since(self.leg.start).as_secs_f32();
        let done = (run / self.leg.duration.as_secs_f32().max(f32::EPSILON)).min(1.0);
        (t, if self.leaving { 1.0 - done } else { done })
    }

    pub(super) fn running(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.leg.start) < self.leg.duration + SETTLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_abyss_config::animations::Override;

    fn notice() -> super::super::modal::Modal {
        super::super::modal::Modal::new(
            1,
            "Heading",
            None,
            "Body",
            "",
            "",
            vec![super::super::modal::Button {
                label: "OK",
                role: super::super::modal::Role::Safe,
            }],
        )
        .unwrap()
    }

    #[test]
    fn a_configured_duration_cannot_outlast_the_arming_delay() {
        let mut h = crate::shell::focus::state_tests::harness();
        for ev in [Event::PromptOpen, Event::PromptClose] {
            h.state.config.animations.overrides.insert(
                ev,
                Override {
                    duration_ms: Some(60_000),
                    ..Default::default()
                },
            );
        }
        assert!(Motion::new(&h.state, false).unwrap().leg.duration <= super::super::ARM);
        assert!(Motion::new(&h.state, true).unwrap().leg.duration <= MAX_CLOSE);
    }

    #[test]
    fn an_answered_prompt_frees_the_seat_at_once_and_only_its_picture_leaves() {
        let mut h = crate::shell::focus::state_tests::harness();
        assert!(super::super::open(&mut h.state, notice()));
        assert!(h.state.trusted_ui.animating());
        super::super::key(&mut h.state, smithay::input::keyboard::Keysym::Escape);
        assert!(!h.state.trusted_ui.is_open());
        assert!(!super::super::holds_seat(&h.state));
        assert!(h.state.trusted_ui.leaving.is_some());
    }
}
