// SPDX-License-Identifier: AGPL-3.0-only
//! The bar's reveal drawers: wifi, bluetooth (and, in later changes, audio and
//! the calendar). The same mechanism as the start menu (`menu.rs`) — the bar
//! surface itself grows, and a panel rolls out of the pill under (or, on a
//! bottom bar, over) the cell that opened it — instead of a popup surface.
//!
//! The panel's extent follows an [`Animated`] height in pixels. A change in
//! what the content needs ([`Drawer::retarget_height`]) moves the same
//! animation to a new target: the drawer never closes and reopens, so a scan
//! that adds three networks grows the sheet instead of flickering it.
//!
//! This file is the state and its pure rules; the bar surface's size, input
//! region and keyboard mode are `app.rs`'s, and the drawing is `view.rs`'s.

use std::time::Instant;

use ec_ui::motion::{content_alpha, Animated, Motion, CLOSE_SCALE, OPEN_SCALE};
use ec_ui::tokens::{bar, drawer};

use crate::menu::{Rect, BIG};

/// What a drawer is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerKind {
    Wifi,
    Bluetooth,
    Audio,
    Calendar,
    Battery,
    QuickActions,
    Progress,
    Power,
    /// The notification list, rolled out of the bell.
    History,
    /// A group chip's window cards (`mode "de"`), rolled out under the chip.
    /// Its width is the cards' (see [`Drawer::open_wide`]), not a constant.
    Group,
}

impl DrawerKind {
    /// The panel's width. One width for every kind today; a kind that needs
    /// more room (the calendar) says so here and the region follows.
    pub fn width(self) -> f32 {
        match self {
            DrawerKind::Wifi | DrawerKind::Bluetooth | DrawerKind::Audio | DrawerKind::Progress => drawer::W,
            DrawerKind::Battery | DrawerKind::QuickActions | DrawerKind::Power | DrawerKind::History => {
                drawer::WIDE_W
            }
            DrawerKind::Calendar => drawer::CAL_W,
            // Set per opening, from the cards; this is the floor.
            DrawerKind::Group => drawer::WIDE_W,
        }
    }
}

pub struct Drawer {
    /// What the panel holds. Kept while it closes, so the view has something
    /// to draw as it rolls back in; look at [`Drawer::showing`] first.
    pub kind: Option<DrawerKind>,
    /// Where the drawer is going: open or closed.
    pub open: bool,
    /// The panel's left edge, surface-local, already clamped so the panel fits
    /// the surface (see [`panel_left`]).
    left: f32,
    /// The panel's height fully out: what the content needs right now.
    pub height: f32,
    /// Pixels of the panel the surface holds: follows `height` while open and
    /// zero while closed.
    pub reveal: Animated,
    /// The height the content's fade measures the reveal against: the full
    /// height, except that a sheet whose rows are already out and which then
    /// grows (a scan adding networks) holds the height it had, so the rows
    /// stay put instead of fading as the new room opens.
    fade_ref: f32,
    /// The input-region boxes last sent to the surface (see `app::sync_region`).
    pub region: Option<Vec<Rect>>,
    /// The panel's width when its kind has none of its own (the group's cards).
    wide: f32,
}

impl Drawer {
    pub fn new(motion: Motion) -> Self {
        Drawer {
            kind: None,
            open: false,
            left: 0.0,
            height: 0.0,
            reveal: Animated::new(0.0, motion),
            fade_ref: 1.0,
            region: None,
            wide: 0.0,
        }
    }

    /// [`Drawer::open`] for a kind whose width is the content's: `width` px.
    pub fn open_wide(&mut self, kind: DrawerKind, left: f32, width: f32, full: f32, now: Instant) {
        self.wide = width;
        self.open(kind, left, full, now);
    }

    /// Open `kind` with its panel at `left`, `full` pixels tall. When another
    /// kind is already out the panel changes hands without closing.
    pub fn open(&mut self, kind: DrawerKind, left: f32, full: f32, now: Instant) {
        self.kind = Some(kind);
        self.left = left;
        self.height = full;
        self.hold_fade_ref(full);
        self.open = true;
        self.bound();
        self.reveal.set_target_scaled(full, OPEN_SCALE, now);
    }

    pub fn close(&mut self, now: Instant) {
        self.open = false;
        self.fade_ref = self.height.max(1.0);
        self.bound();
        self.reveal.set_target_scaled(0.0, CLOSE_SCALE, now);
    }

    /// The reveal may not leave `0..=` the larger of the full height and
    /// where it is now: a reversal while the spring is moving fast must not
    /// swing it past either end.
    fn bound(&mut self) {
        let hi = self.height.max(self.reveal.value());
        self.reveal.set_range(0.0, hi);
    }

    /// The fade measures against `full`, unless the rows are already fully
    /// out of an open sheet, in which case against what is out now.
    fn hold_fade_ref(&mut self, full: f32) {
        let out = self.reveal.value();
        let shown = self.open && content_alpha(out / self.fade_ref.max(1.0)) >= 1.0;
        self.fade_ref = if shown {
            out.min(full).max(1.0)
        } else {
            full.max(1.0)
        };
    }

    /// Open `kind`, or close it if it is the one already out. Returns whether
    /// a drawer is open afterwards.
    pub fn toggle(&mut self, kind: DrawerKind, left: f32, full: f32, now: Instant) -> bool {
        if self.is_open(kind) {
            self.close(now);
            false
        } else {
            self.open(kind, left, full, now);
            true
        }
    }

    /// Move an open drawer to a new full height without closing it. Returns
    /// whether anything moved.
    pub fn retarget_height(&mut self, full: f32, now: Instant) -> bool {
        if !self.open || (self.height - full).abs() < 0.5 {
            return false;
        }
        self.height = full;
        self.hold_fade_ref(full);
        self.bound();
        self.reveal.set_target_scaled(full, OPEN_SCALE, now);
        true
    }

    /// Open, or still rolling in.
    pub fn showing(&self) -> bool {
        self.open || self.reveal.value() > 0.0
    }

    pub fn is_open(&self, kind: DrawerKind) -> bool {
        self.open && self.kind == Some(kind)
    }

    /// What the panel holds, while it is out or rolling in.
    pub fn which(&self) -> Option<DrawerKind> {
        self.kind
    }

    /// The panel's left edge in surface pixels.
    pub fn anchor_x(&self) -> f32 {
        self.left
    }

    /// How much of the panel the surface holds right now, in whole pixels,
    /// never more than the sheet's `full_h` (`view::drawer_height`). The view
    /// clips its sheet to this and the surface is this much taller.
    pub fn extent(&self, full_h: u32) -> u32 {
        self.reveal.value().clamp(0.0, full_h as f32).round() as u32
    }

    /// How far out, `0..=1`, for fades that ride the slide.
    pub fn progress(&self, full_h: u32) -> f32 {
        if full_h == 0 {
            return 0.0;
        }
        (self.reveal.value() / full_h as f32).clamp(0.0, 1.0)
    }

    /// How opaque the panel's rows are: they appear over the last of the
    /// slide and go over the first of the close ([`content_alpha`]), a pure
    /// function of the reveal.
    pub fn content_alpha(&self) -> f32 {
        content_alpha(self.reveal.value() / self.fade_ref.max(1.0))
    }

    /// The panel's width: its kind's.
    pub fn width(&self) -> f32 {
        match self.kind {
            Some(DrawerKind::Group) => self.wide,
            Some(kind) => kind.width(),
            None => 0.0,
        }
    }
}

/// The panel's left edge for a cell centred at `center` on a surface
/// `surface_w` wide: centred under the cell, kept inside the surface.
pub fn panel_left(kind: DrawerKind, center: f32, surface_w: f32) -> f32 {
    panel_left_w(kind.width(), center, surface_w)
}

/// The panel's left edge for a panel `w` wide hung from `left`, a chip's left
/// edge: there where it fits, pushed back from the surface's right edge only
/// when it would run off it.
pub fn panel_left_from(w: f32, left: f32, surface_w: f32) -> f32 {
    left.min(surface_w - w).max(0.0).round()
}

/// [`panel_left`] for a panel `w` wide.
pub fn panel_left_w(w: f32, center: f32, surface_w: f32) -> f32 {
    (center - w / 2.0).min(surface_w - w).max(0.0).round()
}

/// The panel's left edge when the drawer has no cell to hang from (the
/// compositor's `power` event with the power widget not on the bar): the panel's
/// right edge sits at the pill's right end, where the power cell would be.
pub fn panel_left_at_end(kind: DrawerKind, surface_w: f32) -> f32 {
    panel_left(kind, surface_w - bar::MARGIN_X - kind.width() / 2.0, surface_w)
}

/// The input region of a top bar with a drawer out, surface-local: the pill
/// on the top edge and the panel's box at `x`, `w` wide under it. Abyss draws
/// the glass as the smooth union of these boxes, so this is also the shape the
/// blur takes.
///
/// The surface never changes size (see `menu::region_bottom` for why), so the
/// panel is cut by its box here, `extent` tall under the pill, not by the
/// surface. Only called with a panel out; closed, the bar's region is
/// `menu::region_top`'s.
pub fn region_top(x: i32, w: i32, extent: u32) -> Vec<Rect> {
    let pill_h = bar::PILL_H as i32;
    vec![(x, 0, w, pill_h + extent as i32), (0, 0, BIG, pill_h)]
}

/// The same for a bottom bar, whose surface never changes size (see
/// `menu::region_bottom` for why): `surface_h` tall for good, the pill on its
/// far edge and the panel's `extent` over it. Only called with a panel out;
/// closed, the bar's region is `menu::region_bottom`'s.
pub fn region_bottom(x: i32, w: i32, surface_h: u32, extent: u32) -> Vec<Rect> {
    let h = surface_h as i32;
    let pill_h = bar::PILL_H as i32;
    vec![
        (x, h - pill_h - extent as i32, w, pill_h + extent as i32),
        (0, h - pill_h, BIG, pill_h),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cellless_panel_ends_at_the_pill_end() {
        let w = DrawerKind::Power.width();
        let left = panel_left_at_end(DrawerKind::Power, 1920.0);
        assert_eq!(left, (1920.0 - bar::MARGIN_X - w).round());
        // A surface narrower than the panel pins it to the edge.
        assert_eq!(panel_left_at_end(DrawerKind::Power, 100.0), 0.0);
    }

    fn snapped() -> Drawer {
        Drawer::new(Motion::SNAP)
    }

    #[test]
    fn a_new_drawer_is_not_showing() {
        let d = snapped();
        assert!(!d.showing());
        assert_eq!(d.extent(200), 0);
        assert_eq!(d.which(), None);
    }

    #[test]
    fn the_extent_follows_the_reveal() {
        let mut d = Drawer::new(Motion::default());
        let t0 = Instant::now();
        d.open(DrawerKind::Wifi, 300.0, 200.0, t0);
        assert!(d.showing());
        assert!(d.reveal.animating());
        // Not out yet; the slide has only just started.
        assert!(d.extent(200) < 200);
        d.reveal.snap(100.0);
        assert_eq!(d.extent(200), 100);
        assert!((d.progress(200) - 0.5).abs() < 1e-6);
        d.reveal.snap(200.0);
        assert_eq!(d.extent(200), 200);
        // A spring can overshoot; the surface never grows past the sheet.
        d.reveal.snap(230.0);
        assert_eq!(d.extent(200), 200);
    }

    #[test]
    fn closing_keeps_showing_until_it_is_in() {
        let mut d = Drawer::new(Motion::default());
        let t0 = Instant::now();
        d.open(DrawerKind::Bluetooth, 300.0, 120.0, t0);
        d.reveal.snap(120.0);
        d.close(t0);
        assert!(!d.open);
        assert!(d.showing(), "still rolling in");
        assert_eq!(
            d.which(),
            Some(DrawerKind::Bluetooth),
            "the view still has its content"
        );
        d.reveal.snap(0.0);
        assert!(!d.showing());
    }

    #[test]
    fn a_height_change_animates_and_never_closes() {
        let mut d = Drawer::new(Motion::default());
        let t0 = Instant::now();
        d.open(DrawerKind::Wifi, 300.0, 100.0, t0);
        d.reveal.snap(100.0);
        assert!(d.retarget_height(180.0, t0));
        assert!(d.open, "still open");
        assert_eq!(d.which(), Some(DrawerKind::Wifi));
        assert_eq!(d.reveal.target(), 180.0);
        // It starts from where it was rather than jumping.
        assert_eq!(d.extent(180), 100);
        assert!(d.reveal.animating());
        // The same height again moves nothing.
        assert!(!d.retarget_height(180.0, t0));
    }

    #[test]
    fn a_height_change_snaps_with_motion_off() {
        let mut d = snapped();
        let t0 = Instant::now();
        d.open(DrawerKind::Wifi, 300.0, 100.0, t0);
        assert_eq!(d.extent(100), 100);
        d.retarget_height(60.0, t0);
        assert_eq!(d.extent(60), 60);
        assert!(d.open);
    }

    #[test]
    fn a_closed_drawer_ignores_a_height_change() {
        let mut d = snapped();
        let t0 = Instant::now();
        d.open(DrawerKind::Wifi, 300.0, 100.0, t0);
        d.close(t0);
        assert!(!d.retarget_height(180.0, t0));
        assert!(!d.showing());
        assert_eq!(d.extent(180), 0, "it does not reopen");
    }

    #[test]
    fn the_same_cell_toggles_and_another_takes_over() {
        let mut d = snapped();
        let t0 = Instant::now();
        assert!(d.toggle(DrawerKind::Wifi, 300.0, 100.0, t0));
        assert!(d.is_open(DrawerKind::Wifi));
        assert!(!d.toggle(DrawerKind::Wifi, 300.0, 100.0, t0));
        assert!(!d.open);
        assert!(d.toggle(DrawerKind::Wifi, 300.0, 100.0, t0));
        // The other cell while this one is out: the panel changes hands
        // without closing.
        assert!(d.toggle(DrawerKind::Bluetooth, 340.0, 140.0, t0));
        assert!(d.is_open(DrawerKind::Bluetooth));
        assert!(!d.is_open(DrawerKind::Wifi));
        assert_eq!(d.anchor_x(), 340.0);
        assert_eq!(d.extent(140), 140);
    }

    #[test]
    fn the_panel_is_centred_under_the_cell_and_kept_on_the_surface() {
        let w = drawer::W;
        let k = DrawerKind::Wifi;
        assert_eq!(panel_left(k, 700.0, 1440.0), (700.0 - w / 2.0).round());
        // Near the right end it stops at the edge.
        assert_eq!(panel_left(k, 1430.0, 1440.0), (1440.0 - w).round());
        // Near the left end, at the surface's origin.
        assert_eq!(panel_left(k, 10.0, 1440.0), 0.0);
        // A surface narrower than the panel does not go negative.
        assert_eq!(panel_left(k, 10.0, 100.0), 0.0);
    }

    #[test]
    fn a_bottom_regions_pill_rides_the_far_edge_of_a_surface_that_never_moves() {
        for extent in [1, 120, 300] {
            let [panel, pill] = region_bottom(400, 248, 480, extent)[..] else {
                panic!("two boxes")
            };
            assert_eq!(pill.1 + pill.3, 480, "extent {extent}");
            assert_eq!(panel.1 + panel.3, 480, "the panel stands on the edge");
            assert_eq!((panel.0, panel.2), (400, 248));
            assert_eq!(panel.3, bar::PILL_H as i32 + extent as i32);
        }
    }

    #[test]
    fn the_region_holds_the_panel_and_the_whole_pill() {
        let [panel, pill] = region_top(400, 248, 150)[..] else {
            panic!("two boxes")
        };
        assert_eq!((panel.0, panel.2), (400, 248));
        assert_eq!(panel.3, bar::PILL_H as i32 + 150);
        assert_eq!((pill.0, pill.1, pill.3), (0, 0, bar::PILL_H as i32));
        assert!(pill.2 >= BIG);
    }

    #[test]
    fn a_group_panel_hangs_from_its_chips_left_edge_and_is_pushed_back_only_when_needed() {
        assert_eq!(panel_left_from(400.0, 90.0, 1500.0), 90.0, "under its chip");
        assert_eq!(
            panel_left_from(400.0, 1300.0, 1500.0),
            1100.0,
            "pushed back from the right edge"
        );
        assert_eq!(
            panel_left_from(2000.0, 90.0, 1500.0),
            0.0,
            "never left of the surface"
        );
    }
}
