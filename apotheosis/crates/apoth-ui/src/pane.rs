// SPDX-License-Identifier: AGPL-3.0-only
//! Pane frame, split handle and resize margin (T-08 §4, T-13 §3).

use crate::draw::{DrawList, Rim};
use crate::geom::{Point, Rect};
use crate::hit::{HitTree, Layer};
use crate::state::{ControlState, UiState, WidgetId, chip_over_glass, label_colour, surface};
use crate::text::{Measure, TextRun};
use crate::tokens::{Palette, Rgba, metrics, radius, size, space};

/// `panes.frame`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameMode {
    Full,
    Titles,
    None,
}

#[derive(Clone, Debug)]
pub struct PaneSpec {
    pub id: WidgetId,
    pub rect: Rect,
    pub focused: bool,
    /// Built with [`TextRun::program`].
    pub title: Option<TextRun>,
    pub mode: FrameMode,
    /// `panes.inactive-dim`, 0 disables.
    pub inactive_dim: f32,
    /// A floating pane (MUX-18): stands on its own glass ([`draw_float_backing`]).
    pub floating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneLayout {
    pub frame: Rect,
    pub title_row: Option<Rect>,
    /// Where the terminal grid is drawn.
    pub grid: Rect,
}

pub fn layout(s: &PaneSpec) -> PaneLayout {
    let inner = match s.mode {
        FrameMode::Full => s.rect.inset(metrics::RIM_W),
        FrameMode::Titles | FrameMode::None => s.rect,
    };
    if s.mode != FrameMode::None && s.title.is_some() {
        let (row, grid) = inner.split_top(metrics::PANE_TITLE_H);
        PaneLayout {
            frame: s.rect,
            title_row: Some(row),
            grid,
        }
    } else {
        PaneLayout {
            frame: s.rect,
            title_row: None,
            grid: inner,
        }
    }
}

impl PaneLayout {
    /// Frame (below handles) and the resize margin ring (above the grid).
    pub fn register(&self, id: WidgetId, tree: &mut HitTree) {
        tree.add(id, Layer::PaneFrame, self.frame);
        tree.add(id.child(1), Layer::Grid, self.grid);
    }
}

pub fn draw(s: &PaneSpec, l: &PaneLayout, pal: &Palette, out: &mut DrawList) {
    if s.mode == FrameMode::Full {
        // Focused pane = brighter rim. A float stands alone over other panes, so its rim runs
        // a step brighter than a tiled pane's.
        let colour = match (s.focused, s.floating) {
            (true, true) => pal.cell_focus_rim_hover,
            (true, false) => pal.cell_focus_rim,
            (false, true) => pal.cell_rim_hover,
            (false, false) => pal.cell_rim,
        };
        out.rect(
            s.rect,
            radius::INSET,
            crate::tokens::Rgba::CLEAR,
            Some(Rim {
                width: metrics::RIM_W,
                colour,
            }),
        );
    }
    if let (Some(row), Some(title)) = (l.title_row, &s.title) {
        let mut run = title.clone();
        run.max_width = Some((row.w - 2.0 * space::SM).max(0.0));
        let colour = if s.focused {
            pal.text
        } else {
            pal.text_secondary
        };
        out.text(
            run,
            Point::new(row.x + space::SM, row.y + (row.h - size::BODY_SMALL) / 2.0),
            colour,
        );
    }
    if !s.focused && s.inactive_dim > 0.0 {
        out.rect(
            l.grid,
            0.0,
            pal.dim.alpha(s.inactive_dim.clamp(0.0, 1.0)),
            None,
        );
    }
}

/// The glass a floating pane stands on, drawn before (under) its grid: a soft shadow for
/// depth and the frost + tint layer, so the panes beneath cannot ghost through its text.
/// Its rim and dim come from [`draw`], over the grid.
pub fn draw_float_backing(s: &PaneSpec, pal: &Palette, out: &mut DrawList) {
    out.cmds.push(crate::draw::Cmd::Shadow {
        rect: Rect::new(s.rect.x, s.rect.y + metrics::FLOAT_DROP, s.rect.w, s.rect.h),
        radius: radius::INSET,
        spread: space::LG,
        alpha: pal.float_shadow,
    });
    if !out.glass {
        out.rect(
            s.rect,
            radius::INSET,
            pal.base.alpha(crate::tokens::alpha::FLOAT_BACKING),
            None,
        );
    }
    crate::state::glass(out, s.rect, radius::INSET, crate::tokens::Rgba::CLEAR, pal);
}

/// A draggable divider between panes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitHandle {
    pub id: WidgetId,
    pub rect: Rect,
    /// The divider line runs vertically (panes side by side).
    pub vertical: bool,
}

/// Handle centred on `pos` (x for a vertical divider, y otherwise) across `area`.
pub fn split_handle(id: WidgetId, area: Rect, pos: f32, vertical: bool) -> SplitHandle {
    let t = metrics::SPLIT_HANDLE;
    let rect = if vertical {
        Rect::new(pos - t / 2.0, area.y, t, area.h)
    } else {
        Rect::new(area.x, pos - t / 2.0, area.w, t)
    };
    SplitHandle { id, rect, vertical }
}

impl SplitHandle {
    pub fn register(&self, tree: &mut HitTree) {
        tree.add(self.id, Layer::Handle, self.rect);
    }

    /// New divider ratio (0..1 of `area`) for the pointer, keeping `min` px per side.
    pub fn ratio_for(&self, area: Rect, pointer: Point, min: f32) -> f32 {
        let (lo, len, p) = if self.vertical {
            (area.x, area.w, pointer.x)
        } else {
            (area.y, area.h, pointer.y)
        };
        if len <= 0.0 {
            return 0.5;
        }
        let lo_r = (min / len).min(0.5);
        ((p - lo) / len).clamp(lo_r, 1.0 - lo_r)
    }

    /// Only shown while hovered or dragged: a short grip, brighter when pressed.
    pub fn draw(&self, ui: &UiState, pal: &Palette, out: &mut DrawList) {
        let st = ui.control(self.id, false, false);
        if !(st.hover || st.pressed || st.focus_kb) {
            return;
        }
        let g = space::XS;
        let long = space::LG * 2.0;
        let grip = if self.vertical {
            Rect::new(
                self.rect.x + (self.rect.w - g) / 2.0,
                self.rect.y + (self.rect.h - long) / 2.0,
                g,
                long,
            )
        } else {
            Rect::new(
                self.rect.x + (self.rect.w - long) / 2.0,
                self.rect.y + (self.rect.h - g) / 2.0,
                long,
                g,
            )
        };
        let (fill, rim) = surface(
            pal,
            crate::state::ControlState {
                selected: true,
                ..st
            },
        );
        out.rect(grip, radius::PILL, fill, Some(rim));
    }
}

/// Thin ring just outside a pane that starts a resize (below frames, above the grid).
pub fn register_resize_margin(id: WidgetId, rect: Rect, tree: &mut HitTree) {
    let m = metrics::RESIZE_MARGIN;
    let (top, rest) = rect.split_top(m);
    let (mid, bottom) = rest.split_bottom(m);
    tree.add(id.child(2), Layer::ResizeMargin, top);
    tree.add(id.child(3), Layer::ResizeMargin, bottom);
    tree.add(
        id.child(4),
        Layer::ResizeMargin,
        Rect::new(mid.x, mid.y, m, mid.h),
    );
    tree.add(
        id.child(5),
        Layer::ResizeMargin,
        Rect::new(mid.right() - m, mid.y, m, mid.h),
    );
}

/// The visual bell (`bell.visual`): the pane's rim brightens for a moment. A single pane has
/// no frame, so the bell draws its own rim; it never moves anything and never glows.
pub fn draw_bell(rect: Rect, pal: &Palette, out: &mut DrawList) {
    out.rect(
        rect,
        radius::INSET,
        crate::tokens::Rgba::CLEAR,
        Some(Rim {
            width: metrics::BELL_RIM_W,
            colour: pal.cell_focus_rim_hover.scaled(crate::tokens::alpha::BELL),
        }),
    );
}

/// A stack's one-line header (MUX-17, T-13 §3): the title of a collapsed member, or of the
/// expanded member of a horizontal stack (`selected`). Built with [`TextRun::program`].
#[derive(Clone, Debug)]
pub struct HeaderSpec {
    pub id: WidgetId,
    /// The header's cell row, interface units.
    pub rect: Rect,
    pub title: TextRun,
    pub selected: bool,
}

/// One header line. A collapsed member rests as a quiet hairline with no fill, so the stack
/// reads as a list of lines; hover, press, keyboard focus and the selected member take the
/// chip family (a brighter fill and a crisp rim, never a halo).
pub fn draw_header(h: &HeaderSpec, ui: &UiState, pal: &Palette, out: &mut DrawList) {
    let st = ui.control(h.id, false, h.selected);
    let r = h.rect.inset(space::XS / 2.0);
    if st.hover || st.pressed || st.focus_kb || h.selected {
        chip_over_glass(
            out,
            r,
            radius::INSET,
            st,
            surface(pal, st),
            metrics::TAB_PANE_ALPHA,
        );
    } else {
        out.rect(
            r,
            radius::INSET,
            Rgba::CLEAR,
            Some(Rim {
                width: metrics::RIM_W,
                colour: pal.hairline,
            }),
        );
    }
    let mut run = h.title.clone();
    run.max_width = Some((r.w - 2.0 * space::SM).max(0.0));
    out.text(
        run,
        Point::new(r.x + space::SM, r.y + (r.h - size::BODY_SMALL) / 2.0),
        label_colour(pal, st),
    );
}

/// What a pane in the broadcast group shows (T-13 §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BroadcastMark {
    /// Typed input reaches this pane (and the source, when it is the source).
    On,
    /// The source is in the credential state: broadcast is suspended.
    Paused,
}

/// A pane's broadcast indicator: its frame in interface units and its state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneMark {
    pub id: WidgetId,
    pub rect: Rect,
    pub kind: BroadcastMark,
}

/// The persistent broadcast indicator (T-13 §5): an accent rim round the pane and a small
/// glass tag in its top right, reading "broadcast" or "paused". Drawn over the pane, always
/// (no frame mode hides it).
pub fn draw_broadcast(m: &PaneMark, pal: &Palette, measure: &dyn Measure, out: &mut DrawList) {
    out.rect(
        m.rect,
        radius::INSET,
        Rgba::CLEAR,
        Some(Rim {
            width: metrics::RIM_W,
            colour: pal.accent_border,
        }),
    );
    let (text, ink) = match m.kind {
        BroadcastMark::On => ("broadcast", pal.accent_text),
        BroadcastMark::Paused => ("paused", pal.text_secondary),
    };
    let run = TextRun::interface(text, size::MICRO);
    let w = measure.width(&run) + 2.0 * space::SM;
    let tag = Rect::new(
        m.rect.right() - space::XS - w,
        m.rect.y + space::XS,
        w,
        metrics::PROFILE_H,
    );
    let lit = ControlState {
        selected: true,
        ..ControlState::default()
    };
    chip_over_glass(
        out,
        tag,
        radius::PILL,
        lit,
        surface(pal, lit),
        metrics::TAB_PANE_ALPHA,
    );
    out.text(
        run,
        Point::new(tag.x + space::SM, tag.y + (tag.h - size::MICRO) / 2.0),
        ink,
    );
}

/// A tiled pane's title on the row reserved above its grid (`panes.frame titles`, T-08 §4).
/// The focused pane's title is the primary ink; a hairline parts the row from the grid.
/// Built with [`TextRun::program`].
#[derive(Clone, Debug)]
pub struct PaneTitle {
    pub id: WidgetId,
    /// The reserved row, interface units.
    pub row: Rect,
    pub title: TextRun,
    pub focused: bool,
}

pub fn draw_title(t: &PaneTitle, pal: &Palette, out: &mut DrawList) {
    let mut run = t.title.clone();
    run.max_width = Some((t.row.w - 2.0 * space::SM).max(0.0));
    let ink: ControlState = ControlState {
        selected: t.focused,
        ..ControlState::default()
    };
    out.text(
        run,
        Point::new(
            t.row.x + space::SM,
            t.row.y + (t.row.h - size::BODY_SMALL) / 2.0,
        ),
        label_colour(pal, ink),
    );
    out.rect(
        Rect::new(
            t.row.x,
            t.row.bottom() - metrics::RIM_W,
            t.row.w,
            metrics::RIM_W,
        ),
        0.0,
        pal.hairline,
        None,
    );
}
