// SPDX-License-Identifier: AGPL-3.0-only
//! Live window thumbnails for the taskbar's group popup (COMP-05 §7.1, C-24,
//! ADR 0090): the picture of each window of a group, drawn by the compositor
//! into the slot the bar names.
//!
//! The socket methods `show_window_thumbs` and `hide_window_thumbs` drive it.
//! Like the hover preview it holds no input (pointer events reach the popup the
//! bar draws underneath), and no pixel leaves the compositor: the bar sends
//! rectangles, the compositor draws the windows into them.
//!
//! Each showing replaces the whole set, so it is idempotent: the bar re-sends
//! it when it scrolls, resizes or the hover changes. It ends by `hide`, by a
//! card's window closing (that card goes, the last one takes the set with it),
//! by the lock, by the switcher or the overview opening, by leaving `de`, and
//! by a 30 s timer each showing renews (a bar that died with thumbnails up).
//!
//! Redaction is the preview's: [`thumbs::shown`] decides every frame. A
//! protected window gets no card at all (the bar draws its own placeholder), a
//! redacted one the blank padlock card with no title, a node-redacted one its
//! pixels under opaque covers. Textures live in the shared store under
//! `handle | KEY`, so one window can be a hover preview and a group thumbnail
//! at once without the two fighting over one texture's size.

use std::time::Duration;

use smithay::{
    desktop::Window,
    reexports::calloop::{
        timer::{TimeoutAction, Timer},
        RegistrationToken,
    },
    utils::{IsAlive, Logical, Point, Rectangle},
};

use ec_abyss_render::overview::{cover_in_thumb, fit_slot, ThumbView};

use crate::{shell, state::AbyssState};

use super::{thumbs, Frame};

type Rect = Rectangle<i32, Logical>;

/// How long thumbnails stay when nobody hides them.
pub const IDLE: Duration = Duration::from_secs(30);

/// The most cards one showing may hold.
pub const MAX_CARDS: usize = 16;

/// Set on a thumbnail's store key, so it never shares a texture with the same
/// window's hover preview, the switcher or the overview (window handles are a
/// small counter and never reach it).
pub const KEY: u64 = 1 << 63;

#[derive(Debug, Clone)]
struct Card {
    window: Window,
    handle: u64,
    /// The slot the thumbnail is fitted into, global logical.
    slot: Rect,
    /// Darkening of the thumbnail, 0.0 to 1.0.
    dim: f32,
}

#[derive(Debug)]
struct GroupOpen {
    cards: Vec<Card>,
    clip: Option<Rect>,
    timer: Option<RegistrationToken>,
    /// Which showing the safety timer belongs to.
    serial: u64,
}

/// The shown thumbnails, if any. Plain data owned by `AbyssState` (through
/// [`thumbs::Thumbs`]).
#[derive(Debug, Default)]
pub struct Group {
    open: Option<GroupOpen>,
    serial: u64,
}

impl Group {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The handles of the cards held, in the order sent.
    pub fn handles(&self) -> Vec<u64> {
        self.open
            .as_ref()
            .map_or_else(Vec::new, |o| o.cards.iter().map(|c| c.handle).collect())
    }

    /// The slot of the card of window `handle`.
    pub fn slot_of(&self, handle: u64) -> Option<Rect> {
        self.open
            .as_ref()?
            .cards
            .iter()
            .find(|c| c.handle == handle)
            .map(|c| c.slot)
    }

    pub fn clip(&self) -> Option<Rect> {
        self.open.as_ref().and_then(|o| o.clip)
    }

    /// The serial of the showing the safety timer would end.
    pub fn serial(&self) -> u64 {
        self.open.as_ref().map_or(0, |o| o.serial)
    }
}

/// Drop the thumbnails without damage or pointer work: another overlay is
/// opening, or everything is closing.
pub(super) fn close_quietly(state: &mut AbyssState) {
    if let Some(o) = state.thumbs.group.open.take() {
        if let Some(t) = o.timer {
            state.loop_handle.remove(t);
        }
    }
}

/// Show thumbnails of `cards` (a window, its handle, its slot (global
/// logical) and its dim, 0.0 to 1.0) clipped to `clip`, replacing whatever was shown. The handles of the
/// windows that are drawn: a protected window is left out (no card for it), a
/// redacted one is in (its card is the blank placeholder). An error names why
/// nothing was shown: the mode is not `de`, the session is locked or a prompt
/// holds the seat, or the switcher or overview is open.
pub fn show(
    state: &mut AbyssState,
    cards: &[(Window, u64, Rect, f32)],
    clip: Option<Rect>,
) -> Result<Vec<u64>, &'static str> {
    if !super::allowed(state) {
        return Err("thumbnails need mode \"de\" and a live session");
    }
    if super::holds_keys(state) {
        return Err("the switcher or the overview is open");
    }
    let drawn = cards
        .iter()
        .filter(|(w, ..)| thumbs::shown(state, w).is_some())
        .map(|(_, h, ..)| *h)
        .collect();
    // This showing replaces the last, and renews the safety timer.
    close_quietly(state);
    state.thumbs.group.serial += 1;
    let serial = state.thumbs.group.serial;
    let timer = state
        .loop_handle
        .insert_source(Timer::from_duration(IDLE), move |_, _, state| {
            idle_expired(state, serial);
            TimeoutAction::Drop
        })
        .ok();
    state.thumbs.group.open = Some(GroupOpen {
        cards: cards
            .iter()
            .map(|(window, handle, slot, dim)| Card {
                window: window.clone(),
                handle: *handle,
                slot: *slot,
                dim: *dim,
            })
            .collect(),
        clip,
        timer,
        serial,
    });
    crate::backend::damage_all(state);
    Ok(drawn)
}

/// Take the thumbnails down. True when some were up.
pub fn hide(state: &mut AbyssState) -> bool {
    let was = state.thumbs.group.is_open();
    close_quietly(state);
    if was {
        if !super::any_open(state) {
            state.thumbs.release();
            state.overlay_cache.clear();
        }
        crate::backend::damage_all(state);
    }
    was
}

/// The safety timer of showing `serial` fired.
pub fn idle_expired(state: &mut AbyssState, serial: u64) {
    if state
        .thumbs
        .group
        .open
        .as_ref()
        .is_some_and(|o| o.serial == serial)
    {
        tracing::info!("window thumbnails timed out");
        // The timer is the caller; it drops itself.
        if let Some(o) = &mut state.thumbs.group.open {
            o.timer = None;
        }
        hide(state);
    }
}

/// Drop the cards whose window is gone (or on no output); the set ends with
/// its last card. (The lock and the mode are `super::validate`'s.)
pub(super) fn validate(state: &mut AbyssState) {
    let Some(open) = &state.thumbs.group.open else {
        return;
    };
    let live: Vec<bool> = open
        .cards
        .iter()
        .map(|c| c.window.alive() && shell::output_of_window(state, &c.window).is_some())
        .collect();
    if live.iter().all(|l| *l) {
        return;
    }
    if !live.iter().any(|l| *l) {
        hide(state);
        return;
    }
    if let Some(o) = &mut state.thumbs.group.open {
        let mut keep = live.into_iter();
        o.cards.retain(|_| keep.next().unwrap_or(false));
    }
    crate::backend::damage_all(state);
}

/// What output `output` draws of the thumbnails this frame: the views and the
/// textures they need. Decided from the state alone, every window judged by
/// [`thumbs::shown`] here, before any GPU work. A card belongs to the output
/// its slot's centre is on.
fn parts(state: &AbyssState, output: u64) -> Option<(Rect, Vec<ThumbView>, Vec<thumbs::Wanted>)> {
    let o = state.thumbs.group.open.as_ref()?;
    let entry = state.outputs.get(output)?;
    let output_rect = state.space.output_geometry(&entry.output)?;
    let scale = entry.output.current_scale().fractional_scale();
    let mut views = Vec::with_capacity(o.cards.len());
    let mut wanted = Vec::with_capacity(o.cards.len());
    for card in &o.cards {
        let centre = Point::<f64, Logical>::from((
            f64::from(card.slot.loc.x) + f64::from(card.slot.size.w) / 2.0,
            f64::from(card.slot.loc.y) + f64::from(card.slot.size.h) / 2.0,
        ));
        if !card.window.alive() || !output_rect.to_f64().contains(centre) {
            continue;
        }
        // Decided afresh every frame, before any GPU work for this window.
        let Some(shown) = thumbs::shown(state, &card.window) else {
            continue;
        };
        let rect = fit_slot(shown.size(), card.slot);
        let key = KEY | card.handle;
        let (hidden, covers) = match &shown.face {
            thumbs::Face::Hidden => (true, Vec::new()),
            thumbs::Face::Pixels { covers } => (
                false,
                covers
                    .iter()
                    .filter_map(|c| cover_in_thumb(shown.global, *c, rect))
                    .collect(),
            ),
        };
        views.push(ThumbView {
            id: key,
            rect,
            clip: o.clip,
            hidden,
            covers,
            dim: card.dim,
        });
        wanted.push(thumbs::Wanted {
            window: card.window.clone(),
            handle: key,
            size: super::thumb_px(rect.size, scale),
            shown,
        });
    }
    Some((output_rect, views, wanted))
}

/// The group thumbnails of `output` merged into `base` (the frame of whatever
/// else is open on it, a hover preview or the switcher), or a frame of their
/// own. `None` when there is nothing to draw on this output.
pub(super) fn merge(state: &AbyssState, output: u64, base: Option<Frame>) -> Option<Frame> {
    let Some((output_rect, views, wanted)) = parts(state, output).filter(|(_, v, _)| !v.is_empty()) else {
        return base;
    };
    let mut frame = base.unwrap_or_else(|| Frame {
        output,
        view: ec_abyss_render::overview::OverlayView {
            output_rect,
            ..Default::default()
        },
        wanted: Vec::new(),
    });
    frame.view.thumbs = views;
    frame.view.thumb_radius = state.config.decoration.rounding.max(0);
    frame.wanted.extend(wanted);
    Some(frame)
}
