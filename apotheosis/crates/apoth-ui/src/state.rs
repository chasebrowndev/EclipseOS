// SPDX-License-Identifier: AGPL-3.0-only
//! Retained per-widget state keyed by stable ids, and the state -> colour mapping.

use crate::draw::{DrawList, PaneState, PaneTone, Rim};
use crate::geom::Rect;
use crate::tokens::{Palette, Rgba, alpha, metrics};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId(pub u64);

impl WidgetId {
    /// A stable child id: same parent and index always give the same id.
    pub fn child(self, n: u64) -> WidgetId {
        WidgetId(self.0.wrapping_mul(0x0000_0100_0000_01b3).rotate_left(7) ^ n.wrapping_add(1))
    }
}

/// Pointer and keyboard interaction state for the whole interface.
#[derive(Clone, Debug, Default)]
pub struct UiState {
    pub hover: Option<WidgetId>,
    pub pressed: Option<WidgetId>,
    pub focus: Option<WidgetId>,
    /// Focus arrived by keyboard: only then is a focus rim drawn (T-08 §5).
    pub focus_from_keyboard: bool,
}

impl UiState {
    pub fn set_hover(&mut self, id: Option<WidgetId>) {
        self.hover = id;
    }

    pub fn press(&mut self, id: WidgetId) {
        self.pressed = Some(id);
        self.focus = Some(id);
        self.focus_from_keyboard = false;
    }

    pub fn release(&mut self) -> Option<WidgetId> {
        self.pressed.take()
    }

    pub fn focus_by_keyboard(&mut self, id: WidgetId) {
        self.focus = Some(id);
        self.focus_from_keyboard = true;
    }

    /// The five visual states of one control.
    pub fn control(&self, id: WidgetId, disabled: bool, selected: bool) -> ControlState {
        ControlState {
            hover: self.hover == Some(id),
            pressed: self.pressed == Some(id),
            focus_kb: self.focus == Some(id) && self.focus_from_keyboard,
            disabled,
            selected,
        }
    }
}

/// Rest / hover / pressed / keyboard-focused / disabled, plus `selected` (active tab,
/// primary button), which uses the brighter "focus" fill family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ControlState {
    pub hover: bool,
    pub pressed: bool,
    pub focus_kb: bool,
    pub disabled: bool,
    pub selected: bool,
}

/// Fill and rim for a control: focus and selection are a brighter fill plus a crisp rim.
pub fn surface(p: &Palette, s: ControlState) -> (Rgba, Rim) {
    let bright = s.selected || s.focus_kb;
    let active = !s.disabled;
    let fill = match (bright, active && s.pressed, active && s.hover) {
        (true, true, _) => p.cell_focus_press,
        (true, _, true) => p.cell_focus_hover,
        (true, _, _) => p.cell_focus,
        (false, true, _) => p.cell_press,
        (false, _, true) => p.cell_hover,
        _ => p.cell,
    };
    let rim = if s.focus_kb && active {
        Rim {
            width: metrics::FOCUS_RIM_W,
            colour: p.accent,
        }
    } else {
        let colour = match (bright, active && s.hover) {
            (true, true) => p.cell_focus_rim_hover,
            (true, false) => p.cell_focus_rim,
            (false, true) => p.cell_rim_hover,
            (false, false) => p.cell_rim,
        };
        Rim {
            width: metrics::RIM_W,
            colour,
        }
    };
    if s.disabled {
        (
            fill,
            Rim {
                width: rim.width,
                colour: p.hairline,
            },
        )
    } else {
        (fill, rim)
    }
}

/// The accent treatment (the Send button of `ec-secret-prompt`): the neutral inset's own quiet
/// fill and rim step, marked by a clearer neutral fill and rim and a gold label, never a gold fill or rim. Hover
/// and press are a small step up the neutral ladder and the rim; keyboard focus is the crisp
/// accent rim over the hover fill. Disabled ignores the pointer and loses the gold rim.
pub fn accent_surface(p: &Palette, s: ControlState) -> (Rgba, Rim) {
    // STYLE.md bar cells: the marked cell is the same glass a step clearer, a neutral
    // hairline, gold on the label only.
    let active = !s.disabled;
    let (fill, rim_c) = match (active && s.pressed, active && s.hover) {
        (true, _) => (p.cell_focus_press, p.cell_focus_rim),
        (_, true) => (p.cell_focus_hover, p.cell_focus_rim_hover),
        _ => (p.cell_focus, p.cell_focus_rim),
    };
    let rim = if s.disabled {
        Rim {
            width: metrics::RIM_W,
            colour: p.hairline,
        }
    } else if s.focus_kb {
        Rim {
            width: metrics::FOCUS_RIM_W,
            colour: p.accent,
        }
    } else {
        Rim {
            width: metrics::RIM_W,
            colour: rim_c,
        }
    };
    (if s.disabled { p.cell } else { fill }, rim)
}

/// Label (or glyph) colour on an [`accent_surface`]: gold, tertiary when disabled.
pub fn accent_label(p: &Palette, s: ControlState) -> Rgba {
    if s.disabled {
        p.text_tertiary
    } else {
        p.accent_text
    }
}

/// Label colour for a control state.
pub fn label_colour(p: &Palette, s: ControlState) -> Rgba {
    if s.disabled {
        p.text_tertiary
    } else if s.selected || s.hover || s.focus_kb {
        p.text
    } else {
        p.text_secondary
    }
}

/// The pane tone and state of a control (the chip family): selected or keyboard-focused is
/// the clearer tone; hover and pressed lift the rim.
pub fn pane_of(s: ControlState) -> (PaneTone, PaneState) {
    let active = !s.disabled;
    let tone = if s.selected || (s.focus_kb && active) {
        PaneTone::Focused
    } else {
        PaneTone::Plain
    };
    let state = if active && s.pressed {
        PaneState::Pressed
    } else if active && s.hover {
        PaneState::Hover
    } else {
        PaneState::Rest
    };
    (tone, state)
}

/// A control's ground from [`surface`] or [`accent_surface`]. In glass mode the compositor
/// draws the fill and hairline as a pane; only the keyboard focus rim (a crisp gold ring)
/// stays client-drawn.
pub fn chip(out: &mut DrawList, rect: Rect, radius: f32, s: ControlState, ground: (Rgba, Rim)) {
    if out.glass {
        let (tone, state) = pane_of(s);
        out.glass_pane(rect, radius, tone, state, 1.0);
        if s.focus_kb && !s.disabled {
            out.rect(rect, radius, Rgba::CLEAR, Some(ground.1));
        }
    } else {
        out.rect(rect, radius, ground.0, Some(ground.1));
    }
}

/// [`chip`] whose pane erases only `k` of the ground under it: a chip over a window that
/// keeps its own backdrop (the tab strip), so it reads as the same dark glass, not a hole.
pub fn chip_over_glass(
    out: &mut DrawList,
    rect: Rect,
    radius: f32,
    s: ControlState,
    ground: (Rgba, Rim),
    k: f32,
) {
    if out.glass {
        let (tone, state) = pane_of(s);
        out.glass_pane(rect, radius, tone, state, k);
        if s.focus_kb && !s.disabled {
            out.rect(rect, radius, Rgba::CLEAR, Some(ground.1));
        }
    } else {
        out.rect(rect, radius, ground.0, Some(ground.1));
    }
}

/// A faded floating control (a media disc or close button): [`glass_faded`] under the
/// control's state fill; in glass mode one pane that carries the state itself.
pub fn chip_faded(
    out: &mut DrawList,
    rect: Rect,
    radius: f32,
    s: ControlState,
    pal: &Palette,
    k: f32,
) {
    let (fill, rim) = surface(pal, s);
    if out.glass {
        let (tone, state) = pane_of(s);
        out.glass_pane(rect, radius, tone, state, k);
        return;
    }
    glass_faded(out, rect, radius, rim.colour, pal, k);
    if fill != pal.cell && fill != Rgba::CLEAR {
        out.rect(
            rect,
            radius,
            fill.scaled(k),
            Some(Rim {
                width: rim.width,
                colour: rim.colour.scaled(k),
            }),
        );
    }
}

/// A floating glass layer: frost under the sheet tint so the grid beneath cannot ghost
/// through its text, a hairline `rim` (the compositor draws no rim inside the window).
pub fn glass(out: &mut DrawList, rect: Rect, radius: f32, rim: Rgba, pal: &Palette) {
    glass_faded(out, rect, radius, rim, pal, 1.0);
}

/// [`glass`] at opacity `k` in `0..=1` (a fading layer): every alpha is scaled by `k`.
pub fn glass_faded(out: &mut DrawList, rect: Rect, radius: f32, rim: Rgba, pal: &Palette, k: f32) {
    if out.glass {
        out.glass_pane(rect, radius, PaneTone::Plain, PaneState::Rest, k);
        return;
    }
    out.rect(rect, radius, pal.base.alpha(alpha::BACKING).scaled(k), None);
    out.rect(rect, radius, pal.sheet_tint.scaled(k), None);
    // The light catches the layer: one cell step of lift, so it reads as a pane above the
    // window and not as a hole in it.
    out.rect(
        rect,
        radius,
        pal.cell.scaled(k),
        Some(Rim {
            width: metrics::RIM_W,
            colour: rim.scaled(k),
        }),
    );
}
