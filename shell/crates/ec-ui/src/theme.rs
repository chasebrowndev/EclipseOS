// SPDX-License-Identifier: AGPL-3.0-only
//! The Eclipse theme, and style functions for iced's stock widgets.
//!
//! iced's own widgets are kept wherever they can be styled into the spec —
//! a hand-written text input would be a worse text input. Only the controls
//! the spec describes geometrically (the 44×25 toggle, the bar chart) are
//! written from scratch, in [`crate::widget`].

use iced::{
    border,
    widget::{button, container, pick_list, radio, rule, scrollable, slider, text, text_editor, text_input},
    Background, Border, Color, Shadow, Theme, Vector,
};

use crate::tokens::{bar, color, radius, size, space};

/// The theme every Eclipse binary runs.
///
/// The palette is the fallback for anything not explicitly styled; the style
/// functions below are what actually produce the look. `background` is the
/// warm base so that an unstyled surface is at worst plain, never blue-grey.
pub fn theme() -> Theme {
    Theme::custom(
        "Eclipse",
        iced::theme::Palette {
            background: color::base(),
            text: color::text(),
            primary: color::accent(),
            success: color::ok(),
            warning: color::accent(),
            danger: color::danger(),
        },
    )
}

/// A panel: the spec's glass — a thin white fill and a hairline border. A
/// tile inside a window, not a sheet floating over the desktop, so it casts
/// no drop of its own: the window already has the compositor's shadow, and a
/// 70px shadow per card under translucent glass is a grey bruise around
/// every block.
///
/// The fill is deliberately thin (`.045`, inside the spec's `.035–.06`). On a
/// settings pane it composites over the content column's smoked glass (or
/// its opaque fallback); on a layer surface over the compositor's blur of
/// whatever is behind. Depth is the border doing its job — never fill
/// opacity, which is what turns glass back into grey paint.
///
/// `radius` is a parameter rather than [`radius::CARD`] baked in, because the
/// glass this fn draws has to live-sync to the compositor's own
/// `decoration.rounding` (`ec_ui::ipc::fetch_config_radius`) — a caller
/// with no live value yet still passes `radius::CARD` explicitly, so the
/// fallback stays visible at the call site instead of hiding in here.
pub fn panel(radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(color::glass())),
        border: Border {
            color: color::border(),
            width: space::HAIRLINE,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// A surface that floats over live wallpaper: a toast card, the launcher
/// sheet, the control centre. Distinct from [`panel`] because it has no
/// window ground underneath it — only the compositor's material.
///
/// `blur` is `decoration.blur.mode != "off"`, read over `get_config`
/// ([`crate::ipc::fetch_blur`]). With it on, the compositor draws the whole
/// material *under* this surface — blur, vibrancy, a near-white hairline rim
/// and a soft offset shadow — so the client lays only a light tint
/// ([`color::sheet_tint()`]) and no border or shadow of its own: a second rim
/// or a second shadow on top of the compositor's is exactly the doubled edge
/// this avoids.
///
/// With it off there is nothing behind the tint, so the ground is the opaque
/// [`color::glass_deep_backed()`] (BLUR-01) and the client draws its own
/// hairline to hold an edge against an arbitrary photograph.
pub fn surface(radius: f32, blur: bool) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(if blur {
            color::sheet_tint()
        } else {
            color::glass_deep_backed()
        })),
        border: Border {
            color: if blur {
                Color::TRANSPARENT
            } else {
                color::border_strong()
            },
            width: space::HAIRLINE,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// A context menu's ground.
///
/// Opaque whatever the blur setting. A menu is aimed at, not glanced at: the
/// row under the pointer has to be the most definite thing on the screen for
/// the moment it is open, and smoked glass over a paragraph of text is how a
/// verb becomes unreadable. It is also an xdg popup, which the compositor
/// does not give the layer material, so it keeps [`surface`]'s blur-off
/// hairline as its own edge.
pub fn menu_surface(radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |t: &Theme| container::Style {
        background: Some(Background::Color(color::menu_ground())),
        ..surface(radius, false)(t)
    }
}

/// The bar's ground. `radius` live-syncs to the compositor's `bar.rounding`,
/// kept apart from [`panel`]/[`surface`]'s `decoration.rounding` because the
/// bar sheet's corner is its own setting (COMP-13 §1.2).
///
/// With `blur` on it is the thinnest glass on screen — [`color::bar_tint()`]
/// and no border, the compositor's rim and shadow being the whole of its
/// edge. With it off it falls back to the opaque [`color::glass_deep_backed()`]
/// and a faint hairline (BLUR-01): the bar's silhouette should be read from
/// its shape, not announced by its outline.
pub fn bar_ground(radius: f32, blur: bool) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(if blur {
            color::bar_tint()
        } else {
            color::glass_deep_backed()
        })),
        border: Border {
            color: if blur {
                Color::TRANSPARENT
            } else {
                color::hairline()
            },
            width: space::HAIRLINE,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// The bar pill's ground when the pill is a compositor pane: [`bar_ground`],
/// except that in the light scheme with the glass live it paints no tint of
/// its own. The compositor's pane already carries the light frost, the veil
/// and the rim; the client's `bar_tint` (frost at .30) stacked on top of that
/// whitened the whole pill into an opaque white slab over any backdrop. The
/// dark scheme is unchanged: it keeps [`bar_ground`] exactly.
pub fn bar_pane_ground(radius: f32, blur: bool) -> impl Fn(&Theme) -> container::Style {
    move |t: &Theme| {
        let mut style = bar_ground(radius, blur)(t);
        if crate::surface::is_light() && crate::glass::available() && blur {
            style.background = None;
        }
        style
    }
}

/// The folded bar's ground: [`bar_ground`]'s sheet seen edge-on, as a
/// dormant bar cell — the same tint, ringed by the ghost rim a minimized
/// chip wears ([`color::cell_rim_away()`]), with blur on as well as off.
///
/// The one place a glass surface carries its own rim, because at 2–16 px the
/// compositor's rim and shadow do not read: the strip was a flat band with
/// nothing to say where it ends. The rim follows the capsule, so it is the
/// curve at either end that the eye picks up, not a straight edge. `radius`
/// is the caller's, already clamped to half the strip's height so this ring
/// and the compositor's mask share one outline. `rim` in `0..=1` is how much
/// of the ring shows: the caller fades it in as the pill thins into the
/// strip, so the ring never pops onto a sheet that still looks like the pill.
pub fn bar_folded(radius: f32, blur: bool, rim: f32) -> impl Fn(&Theme) -> container::Style {
    move |t: &Theme| container::Style {
        border: Border {
            // Blur off, the pill already wears a hairline of the same weight,
            // so there is nothing to fade in.
            color: if blur {
                color::cell_rim_away().scale_alpha(rim)
            } else {
                color::cell_rim_away()
            },
            width: space::HAIRLINE,
            radius: radius.into(),
        },
        ..bar_ground(radius, blur)(t)
    }
}

/// One level of inset inside a panel. The spec's limit — there is no
/// `inset_inside_inset`, on purpose. Its fill is
/// `decoration.surface.inset-fill` (white on dark, the ink step on light), its rim [`crate::surface::RIM_PER_FILL`]
/// times that.
pub fn inset(_t: &Theme) -> container::Style {
    let (fill, rim) = inset_colors();
    container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: rim,
            width: 1.0,
            radius: radius::INSET.into(),
        },
        ..container::Style::default()
    }
}

/// The [`inset`] material's fill and rim, for a control that draws its own
/// quads (the toggle) or composes a state on top (the slider, the pick list):
/// one source, so every quiet box in a pane is the same box.
pub fn inset_colors() -> (Color, Color) {
    let fill = crate::surface::current().inset_fill;
    (
        crate::surface::group_fill(fill, color::palette().cell, crate::surface::DEFAULT.inset_fill),
        crate::surface::group_rim(fill),
    )
}

/// A pressable cell of the [`inset`] material: the same quiet fill, thin rim
/// and radius, its hover and press a small step up both (never the pill's
/// slab). The ink stays secondary, brightening under the pointer.
pub fn inset_cell(t: &Theme, status: button::Status) -> button::Style {
    let base = inset(t);
    let (f, r) = match status {
        button::Status::Pressed => (color::INSET_PRESS_FILL, color::INSET_HOVER_RIM),
        button::Status::Hovered => (color::INSET_HOVER_FILL, color::INSET_HOVER_RIM),
        _ => (1.0, 1.0),
    };
    let fill = match base.background {
        Some(Background::Color(c)) => c.scale_alpha(f),
        _ => Color::TRANSPARENT,
    };
    button::Style {
        background: Some(Background::Color(fill)),
        text_color: if matches!(status, button::Status::Active | button::Status::Disabled) {
            color::text_secondary()
        } else {
            color::text()
        },
        border: Border {
            color: base.border.color.scale_alpha(r),
            radius: radius::PILL.into(),
            ..base.border
        },
        ..button::Style::default()
    }
}

/// [`inset_cell`] as the sheet's default action: the same box, marked by a
/// gold label and a gold-tinted rim, never a gold fill. `enabled` false dims
/// the label only.
pub fn inset_cell_default(enabled: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t: &Theme, status: button::Status| {
        let status = if enabled { status } else { button::Status::Active };
        let mut s = inset_cell(t, status);
        let r = match status {
            button::Status::Hovered | button::Status::Pressed => color::SELECTED_HOVER_RIM,
            _ => 1.0,
        };
        s.border.color = color::accent_border().scale_alpha(r);
        s.text_color = if enabled {
            color::accent_text()
        } else {
            color::text_tertiary()
        };
        s
    }
}

/// An [`inset`] field: the inset's fill and rim, its focus the rim alone one
/// step crisper ([`color::INSET_FOCUS_RIM`]) — glassy, not glowy, no halo.
pub fn inset_field(focused: bool) -> impl Fn(&Theme) -> container::Style {
    move |t: &Theme| {
        let mut s = inset(t);
        if focused {
            s.border.color = s.border.color.scale_alpha(color::INSET_FOCUS_RIM);
        }
        s
    }
}

/// The ground a dimmed run is veiled with, blur off: the same inset fill and
/// rim as [`inset`], with the content faded by [`color::veil()`]. Live with
/// `decoration.surface.inset-fill`, like [`inset`].
pub fn veil() -> crate::widget::Ground {
    let fill = crate::surface::current().inset_fill;
    crate::widget::Ground {
        base: color::veil(),
        fill: crate::surface::group_fill(fill, color::palette().cell, crate::surface::DEFAULT.inset_fill),
        rim: crate::surface::group_rim(fill),
    }
}

/// The window ground, at `radius` — the compositor's live
/// `decoration.rounding`, so the ground is concentric with the corner mask
/// abyss cuts the window to.
pub fn window(radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(color::base())),
        border: border::rounded(radius),
        ..container::Style::default()
    }
}

/// The left sidebar: darker than anything beside it. With `blur` on it is
/// the translucent [`color::sidebar()`] over the compositor's blur — the one
/// part of a settings window that lets the desktop through — and with it off
/// the same colour pre-composited over the window base.
pub fn sidebar(blur: bool) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(if blur {
            color::sidebar()
        } else {
            color::sidebar_backed()
        })),
        ..container::Style::default()
    }
}

/// The content column beside a [`sidebar`], in a window that is itself
/// transparent. With `blur` on it is [`color::content()`] — the same smoked
/// glass as the sidebar, a step lighter — so the window reads as one pane of
/// glass with a hairline down it, not a glass rail beside an opaque slab.
/// With it off there is nothing behind the window, and the ground is the
/// opaque [`color::content_backed()`]. Square: the compositor's corner mask
/// rounds it.
pub fn content_ground(blur: bool) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(if blur {
            color::content()
        } else {
            color::content_backed()
        })),
        ..container::Style::default()
    }
}

/// One window's material: the rail, the column, or a whole window body. Its
/// ground is [`color::base()`] at `decoration.surface.tint` with blur on, and
/// opaque [`color::base()`] with blur off, so the window is one material and the
/// 1px rule between halves does the parting. Square: the compositor's corner
/// mask rounds it.
pub fn window_pane(blur: bool) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        // A lens window's material is the compositor's: no client tint on it.
        background: (!(blur && crate::glass::lens_root())).then(|| {
            Background::Color(if blur {
                crate::surface::tint(crate::surface::current().tint)
            } else {
                color::base()
            })
        }),
        ..container::Style::default()
    }
}

/// A Settings card. `hairline` is set with blur off or `blur`: the same radius
/// as [`panel`], a fill of `decoration.surface.card-fill` (white on dark, the
/// ink step on light) and a rim at
/// [`crate::surface::RIM_PER_FILL`] times that fill, and no shadow, so the edge
/// is the card and nothing lifts it off the ground. Clear of it, the card is
/// [`panel`]'s glass.
pub fn card(radius: f32, hairline: bool) -> impl Fn(&Theme) -> container::Style {
    move |t: &Theme| {
        if !hairline {
            return panel(radius)(t);
        }
        let fill = crate::surface::current().card_fill;
        container::Style {
            background: Some(Background::Color(crate::surface::group_fill(
                fill,
                color::palette().lift_soft,
                crate::surface::DEFAULT.card_fill,
            ))),
            border: Border {
                color: crate::surface::group_rim(fill),
                width: space::HAIRLINE,
                radius: radius.into(),
            },
            ..container::Style::default()
        }
    }
}

/// The window-level style of a transparent toplevel: no background, so the
/// compositor's blur shows wherever a child does not paint.
pub fn clear_window<S>(_state: &S, theme: &Theme) -> iced::theme::Style {
    iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    }
}

/// A nav item. `active` gets the translucent fill; the 3px accent bar at its
/// left edge is drawn by [`crate::widget::nav_item`], because a container
/// border cannot be one-sided.
pub fn nav(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (fill, rim) = inset_colors();
        button::Style {
            background: Some(Background::Color(match (active, hovered) {
                (true, _) => fill,
                (false, true) => color::nav_hover(),
                (false, false) => Color::TRANSPARENT,
            })),
            text_color: if active {
                color::text()
            } else {
                color::text_secondary()
            },
            border: Border {
                color: if active { rim } else { Color::TRANSPARENT },
                width: if active { 1.0 } else { 0.0 },
                radius: radius::INSET.into(),
            },
            ..button::Style::default()
        }
    }
}

/// A pill control. `selected` is the one accent state — segmented choices use
/// this, and only one member of a group may be selected at a time, which is
/// what keeps a pane from showing two competing yellows. The selected pill is
/// [`inset_cell_default`] in the pill's shape: the quiet inset fill, a gold
/// label and a gold-tinted rim, never a gold fill.
pub fn pill(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| {
        if selected {
            let mut s = inset_cell_default(true)(t, status);
            s.border.radius = radius::PILL.into();
            return s;
        }
        // The same quiet inset as the selected pill, minus the gold: an
        // unselected segment must not read as a grey slab.
        inset_cell(t, status)
    }
}

/// A chip on a spatial canvas: an object, not a verb. `selected` is the
/// pane's one yellow when a canvas is its hero: a gold label and rim on the
/// same lift ground, never a gold fill.
pub fn chip(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(if hovered {
                color::lift()
            } else {
                color::lift_soft()
            })),
            text_color: if selected {
                color::accent_text()
            } else {
                color::text()
            },
            border: Border {
                color: if selected {
                    color::accent_border()
                } else {
                    color::border()
                },
                width: 1.0,
                radius: radius::CHIP.into(),
            },
            ..button::Style::default()
        }
    }
}

/// Which of the bar cell's three looks a cell wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellTone {
    /// Every cell at rest: the neutral glass lozenge.
    #[default]
    Plain,
    /// The focused window, and the current workspace tile: the same
    /// lozenge a step clearer — a brighter white fill and rim — with a gold
    /// label. The gold is on the label only: no gold ground, no glow.
    Focused,
    /// A minimized window: no fill, a ghost rim, no shadow.
    Away,
    /// A member of a list of cells, at rest: no fill, no rim, no drop —
    /// nothing at all until the pointer lands on it, when it lifts into the
    /// [`CellTone::Plain`] lozenge. Eight rows each wearing a rim is eight
    /// outlines ruled down a sheet, which is the stroke-as-structure look
    /// the glass replaced; only the rows that mean something show a ground.
    Latent,
}

/// `true` is the focused cell, `false` a plain one — the two every caller
/// but a minimized chip needs.
impl From<bool> for CellTone {
    fn from(accent: bool) -> Self {
        if accent {
            CellTone::Focused
        } else {
            CellTone::Plain
        }
    }
}

/// A cell on the taskbar: a window chip, a widget, a pager tile, the
/// launcher. One ground for all of them, so a chip and a widget sitting side
/// by side on the bar read as one family (ADR 0065).
///
/// Each is a small glass lozenge on the bar's glass: a faint white fill
/// ([`color::cell()`]), a hairline just inside the edge ([`color::cell_rim()`])
/// and a soft drop under it ([`color::cell_shadow()`]). In dark the pointer brightens
/// the fill and the rim together and a press brightens the fill again; in light
/// the pointer darkens them (ink) and a press darkens the fill again. A
/// [`CellTone::Focused`] cell is the same glass a step clearer: a brighter
/// white fill ([`color::cell_focus()`]) and rim ([`color::cell_focus_rim()`]),
/// the same neutral drop, and a gold label — the bar's one resting yellow
/// besides the current workspace tile. The accent is never a ground, an
/// outline or a glow. A
/// [`CellTone::Away`] (minimized) cell has no fill and no drop, only a ghost
/// rim, and is lifted by the pointer like any other.
pub fn bar_cell(tone: impl Into<CellTone>) -> impl Fn(&Theme, button::Status) -> button::Style {
    glass_cell(tone, bar::RADIUS_CELL)
}

/// [`bar_cell`]'s material at any corner: the one glass cell of the desktop.
///
/// The bar's cells are capsules because they are concentric with the bar's
/// capsule; a cell on a floating sheet (a launcher row, its prompt) is
/// concentric with the sheet instead, so the radius is the caller's and
/// everything else — fill, inside rim, drop, how the pointer lifts it, where
/// the gold goes — is this one function, so a launcher row and a taskbar chip
/// cannot drift into two materials.
pub fn glass_cell(
    tone: impl Into<CellTone>,
    radius: f32,
) -> impl Fn(&Theme, button::Status) -> button::Style {
    let tone = tone.into();
    move |_t, status| {
        let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let pressed = matches!(status, button::Status::Pressed);
        let background = match (tone, status) {
            (CellTone::Focused, button::Status::Pressed) => color::cell_focus_press(),
            (CellTone::Focused, button::Status::Hovered) => color::cell_focus_hover(),
            (CellTone::Focused, _) => color::cell_focus(),
            (_, button::Status::Pressed) => color::cell_press(),
            (_, button::Status::Hovered) => color::cell_hover(),
            (CellTone::Away | CellTone::Latent, _) => Color::TRANSPARENT,
            (CellTone::Plain, _) => color::cell(),
        };
        let rim = match (tone, lit) {
            (CellTone::Focused, true) => color::cell_focus_rim_hover(),
            (CellTone::Focused, false) => color::cell_focus_rim(),
            (_, true) => color::cell_rim_hover(),
            (CellTone::Away, false) => color::cell_rim_away(),
            (CellTone::Latent, false) => Color::TRANSPARENT,
            (_, false) => color::cell_rim(),
        };
        // A pressed cell is pushed into the glass, and a minimized or latent
        // one at rest is not lifted off it at all: neither casts a drop.
        let resting = matches!(tone, CellTone::Away | CellTone::Latent) && !lit;
        let shadow = if pressed || resting {
            Shadow::default()
        } else {
            Shadow {
                color: color::cell_shadow(),
                offset: Vector::new(0.0, bar::CELL_SHADOW_Y),
                blur_radius: bar::CELL_SHADOW_BLUR,
            }
        };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: if tone == CellTone::Focused {
                color::accent_text()
            } else {
                color::text()
            },
            border: Border {
                color: rim,
                width: space::HAIRLINE,
                radius: radius.into(),
            },
            shadow,
            ..button::Style::default()
        }
    }
}

/// `style` without its ground when the compositor draws it as a glass pane
/// ([`crate::glass`]): no fill, no rim, no drop, the label ink kept. Unchanged
/// otherwise, so the blur-off look stays what it was.
pub fn bare_if_glass(mut style: button::Style) -> button::Style {
    if crate::glass::available() {
        style.background = None;
        style.border.color = Color::TRANSPARENT;
        style.shadow = Shadow::default();
    }
    style
}

/// [`bare_if_glass`] for a static card's container style.
pub fn bare_container_if_glass(mut style: container::Style) -> container::Style {
    if crate::glass::available() {
        style.background = None;
        style.border.color = Color::TRANSPARENT;
        style.shadow = Shadow::default();
    }
    style
}

/// A destructive action. Never accented — see the note on [`color::danger()`].
pub fn danger(_t: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(Color {
            a: if hovered { 0.18 } else { 0.10 },
            ..color::danger()
        })),
        text_color: color::danger(),
        border: Border {
            color: Color {
                a: 0.32,
                ..color::danger()
            },
            width: 1.0,
            radius: radius::PILL.into(),
        },
        ..button::Style::default()
    }
}

pub fn text_primary(_t: &Theme) -> text::Style {
    text::Style {
        color: Some(color::text()),
    }
}

pub fn text_secondary(_t: &Theme) -> text::Style {
    text::Style {
        color: Some(color::text_secondary()),
    }
}

pub fn text_tertiary(_t: &Theme) -> text::Style {
    text::Style {
        color: Some(color::text_tertiary()),
    }
}

/// The one live value on a pane.
pub fn text_accent(_t: &Theme) -> text::Style {
    text::Style {
        color: Some(color::accent_text()),
    }
}

pub fn text_danger(_t: &Theme) -> text::Style {
    text::Style {
        color: Some(color::danger()),
    }
}

/// Hairline between rows. Thickness is the `Rule`'s own, not the style's.
pub fn hairline(_t: &Theme) -> rule::Style {
    rule::Style {
        color: color::hairline(),
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

/// A slider on the quiet inset: the rail is the inset's own fill, its rim and
/// the filled run go from faint to strong gold as `frac` (the value's place in
/// its range, 0..=1) approaches the end, and the handle is gold. At 0 the rim
/// is the neutral inset rim; at 1 it is the crisp accent rim
/// ([`color::SLIDER_RIM_MAX`] steps of `accent_border`). No halo.
pub fn eclipse_slider(frac: f32) -> impl Fn(&Theme, slider::Status) -> slider::Style {
    let f = if frac.is_finite() {
        frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
    move |_t: &Theme, status: slider::Status| {
        let (ground, neutral) = inset_colors();
        let gold = color::accent_border().scale_alpha(color::SLIDER_RIM_MAX);
        let rim = Color {
            r: neutral.r + (gold.r - neutral.r) * f,
            g: neutral.g + (gold.g - neutral.g) * f,
            b: neutral.b + (gold.b - neutral.b) * f,
            a: neutral.a + (gold.a - neutral.a) * f,
        };
        let run = color::accent().scale_alpha(color::SLIDER_RUN_MIN + (1.0 - color::SLIDER_RUN_MIN) * f);
        let knob = if matches!(status, slider::Status::Dragged) {
            space::SLIDER_KNOB_DRAG
        } else {
            space::SLIDER_KNOB
        };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (Background::Color(run), Background::Color(ground)),
                width: space::SLIDER_RAIL,
                border: Border {
                    color: rim,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: knob },
                background: Background::Color(color::accent()),
                border_color: Color::TRANSPARENT,
                border_width: 0.0,
            },
        }
    }
}

/// [`eclipse_slider`] for a control that does not apply right now: the run and
/// the knob are neutral, not gold, so a switched-off setting does not read as
/// live. Still draggable. No halo, no gradient: only the ink changes.
pub fn eclipse_slider_idle() -> impl Fn(&Theme, slider::Status) -> slider::Style {
    move |_t: &Theme, status: slider::Status| {
        let (ground, neutral) = inset_colors();
        let knob = if matches!(status, slider::Status::Dragged) {
            space::SLIDER_KNOB_DRAG
        } else {
            space::SLIDER_KNOB
        };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (
                    Background::Color(color::text_tertiary()),
                    Background::Color(ground),
                ),
                width: space::SLIDER_RAIL,
                border: Border {
                    color: neutral,
                    width: 1.0,
                    radius: radius::PILL.into(),
                },
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: knob },
                background: Background::Color(color::text_secondary()),
                border_color: Color::TRANSPARENT,
                border_width: 0.0,
            },
        }
    }
}

pub fn eclipse_radio(_t: &Theme, status: radio::Status) -> radio::Style {
    let selected = match status {
        radio::Status::Active { is_selected } | radio::Status::Hovered { is_selected } => is_selected,
    };
    radio::Style {
        background: Background::Color(Color::TRANSPARENT),
        dot_color: color::accent(),
        border_width: 1.0,
        border_color: if selected {
            color::accent()
        } else {
            color::border_strong()
        },
        text_color: None,
    }
}

pub fn eclipse_input(_t: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    let (fill, rim) = inset_colors();
    text_input::Style {
        background: Background::Color(fill),
        border: Border {
            // The inset's focus is its rim one step crisper, never gold.
            color: if focused {
                rim.scale_alpha(color::INSET_FOCUS_RIM)
            } else {
                rim
            },
            width: 1.0,
            radius: radius::INSET.into(),
        },
        icon: color::text_tertiary(),
        placeholder: color::text_tertiary(),
        value: color::text(),
        selection: Color {
            a: 0.28,
            ..color::accent()
        },
    }
}

/// The same field while its text does not parse: a danger border and no
/// commit path. The tint is deliberately not the accent — a rejected draft is
/// not state, it is a refusal.
pub fn eclipse_input_invalid(t: &Theme, status: text_input::Status) -> text_input::Style {
    text_input::Style {
        border: Border {
            color: color::danger(),
            ..eclipse_input(t, status).border
        },
        ..eclipse_input(t, status)
    }
}

/// A text field that is not a box: the band around it (see
/// [`crate::widget::prompt_band`]) is already the visible container, and a
/// second border inside it would be a card in a card. The selection tint is
/// the only accent it carries, because a caret is furniture, not state.
pub fn prompt_input(_t: &Theme, _status: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        icon: color::text_tertiary(),
        placeholder: color::text_tertiary(),
        value: color::text(),
        selection: Color {
            a: 0.28,
            ..color::accent()
        },
    }
}

/// Scrollbars stay neutral: a scrollbar is not state, and accenting one would
/// spend the pane's single yellow on furniture.
pub fn eclipse_scrollable(_t: &Theme, status: scrollable::Status) -> scrollable::Style {
    let hovered = !matches!(status, scrollable::Status::Active { .. });
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: Background::Color(if hovered {
                color::scroller_hover()
            } else {
                color::scroller()
            }),
            border: border::rounded(radius::PILL),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(color::surface_2()),
            border: Border {
                color: color::border(),
                width: 1.0,
                radius: radius::PILL.into(),
            },
            shadow: Shadow::default(),
            icon: color::text_secondary(),
        },
    }
}

/// A row of the console's fleet: a button that is a whole task. Selected is
/// the same clearer glass as a focused bar cell, but the label stays white:
/// the console's one yellow lives in its header, and a selected row that also
/// glowed gold would be a second.
pub fn fleet_row(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(match (selected, lit) {
                (true, _) => color::cell_focus(),
                (false, true) => color::cell_hover(),
                (false, false) => Color::TRANSPARENT,
            })),
            text_color: color::text(),
            border: Border {
                color: match (selected, lit) {
                    (true, _) => color::cell_focus_rim(),
                    (false, true) => color::cell_rim_hover(),
                    (false, false) => Color::TRANSPARENT,
                },
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..button::Style::default()
        }
    }
}

/// A neutral selected-option pill, for a pane whose accent is already spent
/// elsewhere: the same shape as [`pill`], lifted white instead of yellow.
pub fn pick(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(match (selected, lit) {
                (true, _) => color::highlight(),
                (false, true) => color::lift(),
                (false, false) => color::lift_soft(),
            })),
            text_color: if selected {
                color::text()
            } else {
                color::text_secondary()
            },
            border: Border {
                color: if selected {
                    color::highlight_rim()
                } else {
                    color::border()
                },
                width: space::HAIRLINE,
                radius: radius::PILL.into(),
            },
            ..button::Style::default()
        }
    }
}

/// A quiet text link: no ground, no rim, secondary ink that lifts to primary
/// under the pointer. For "Provenance", "Show", "Delete" — verbs that must be
/// there without being the loudest thing in the row.
pub fn link(_t: &Theme, status: button::Status) -> button::Style {
    let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: None,
        text_color: if lit {
            color::text()
        } else {
            color::text_secondary()
        },
        border: Border::default(),
        ..button::Style::default()
    }
}

/// A pill that is switched off: dimmed to tertiary and inert. Used for a
/// control that exists but cannot act right now (the agent service is away).
pub fn pill_disabled(_t: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: Some(Background::Color(color::lift_soft())),
        text_color: color::text_tertiary(),
        border: Border {
            color: color::hairline(),
            width: space::HAIRLINE,
            radius: radius::PILL.into(),
        },
        ..button::Style::default()
    }
}

/// A post of yours in a thread: a clear lift of white, no rim.
pub fn bubble_human(_t: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::lift())),
        border: border::rounded(radius::CARD),
        ..container::Style::default()
    }
}

/// An agent's post: the darker surface, with a hairline. Darker, not lighter,
/// is how the thread tells agent text from yours before any label is read.
pub fn bubble_agent(_t: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(color::sidebar())),
        border: Border {
            color: color::border(),
            width: space::HAIRLINE,
            radius: radius::CARD.into(),
        },
        ..container::Style::default()
    }
}

/// The ground a reply bar or composer sits on: a rounded inset the editor
/// itself is transparent inside. `lit` brightens the rim for a bar that is
/// waiting on you; it is white, never the accent.
pub fn editor_ground(lit: bool) -> impl Fn(&Theme) -> container::Style {
    move |_t: &Theme| container::Style {
        background: Some(Background::Color(color::lift_soft())),
        border: Border {
            color: if lit {
                color::highlight_rim()
            } else {
                color::border()
            },
            width: space::HAIRLINE,
            radius: radius::CARD.into(),
        },
        ..container::Style::default()
    }
}

/// A multi-line editor that is not a box: its ground is [`editor_ground`].
pub fn bare_editor(_t: &Theme, status: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border::default(),
        placeholder: color::text_tertiary(),
        value: if matches!(status, text_editor::Status::Disabled) {
            color::text_tertiary()
        } else {
            color::text()
        },
        selection: Color {
            a: 0.28,
            ..color::accent()
        },
    }
}

/// The send button: a disc that lifts to white once there is something to
/// send, and sits as a ghost until then.
pub fn send(ready: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(Background::Color(match (ready, lit) {
                (true, true) => color::highlight_strong(),
                (true, false) => color::highlight(),
                (false, _) => color::lift_soft(),
            })),
            text_color: if ready {
                color::text()
            } else {
                color::text_tertiary()
            },
            border: border::rounded(radius::PILL),
            ..button::Style::default()
        }
    }
}

/// A closed pick list: the [`inset_cell`] box (quiet fill and rim, a step up
/// under the pointer), its rim crisper while the menu is open.
pub fn eclipse_pick_list(t: &Theme, status: pick_list::Status) -> pick_list::Style {
    let (look, open) = match status {
        pick_list::Status::Active => (inset_cell(t, button::Status::Active), false),
        pick_list::Status::Hovered => (inset_cell(t, button::Status::Hovered), false),
        pick_list::Status::Opened { .. } => (inset_cell(t, button::Status::Hovered), true),
    };
    let mut border = look.border;
    if open {
        border.color = border
            .color
            .scale_alpha(color::INSET_FOCUS_RIM / color::INSET_HOVER_RIM);
    }
    pick_list::Style {
        text_color: color::text(),
        placeholder_color: color::text_tertiary(),
        handle_color: color::text_secondary(),
        background: look.background.unwrap_or(Background::Color(Color::TRANSPARENT)),
        border,
    }
}

/// Default text size for a pane's body copy, for `iced::Settings`.
pub const DEFAULT_TEXT_SIZE: f32 = size::BODY;

#[cfg(test)]
mod tests {
    use super::*;

    fn focused(status: button::Status) -> button::Style {
        glass_cell(CellTone::Focused, bar::RADIUS_CELL)(&theme(), status)
    }

    fn fill(s: &button::Style) -> Color {
        match s.background {
            Some(Background::Color(c)) => c,
            _ => Color::TRANSPARENT,
        }
    }

    #[test]
    fn a_focused_cell_lifts_under_the_pointer_and_sinks_when_pressed() {
        let rest = focused(button::Status::Active);
        let hover = focused(button::Status::Hovered);
        let press = focused(button::Status::Pressed);
        assert!(fill(&rest).a < fill(&hover).a && fill(&hover).a < fill(&press).a);
        assert!(rest.border.color.a < hover.border.color.a);
        assert_eq!(press.shadow.color.a, 0.0);
    }

    /// Glassy, not glowy: the focused cell is told apart by a clearer white
    /// material and a gold label, never by gold light on or around it.
    #[test]
    fn a_focused_cell_spends_its_gold_on_the_label_alone() {
        let white = |c: Color| (c.r, c.g, c.b) == (1.0, 1.0, 1.0);
        for status in [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
        ] {
            let s = focused(status);
            assert!(white(fill(&s)) && white(s.border.color));
            let drop = s.shadow.color;
            assert_eq!((drop.r, drop.g, drop.b), (0.0, 0.0, 0.0));
            assert_eq!(s.text_color, color::accent_text());
        }
    }

    /// Distinguishable at a glance: every focused state sits above the plain
    /// cell's same state, so a hovered plain cell never passes for focus.
    #[test]
    fn a_focused_cell_is_clearer_than_a_plain_one_in_every_state() {
        let plain = |st| glass_cell(CellTone::Plain, bar::RADIUS_CELL)(&theme(), st);
        for status in [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
        ] {
            assert!(fill(&focused(status)).a > fill(&plain(status)).a);
            assert!(focused(status).border.color.a > plain(status).border.color.a);
        }
        assert!(fill(&focused(button::Status::Active)).a > fill(&plain(button::Status::Hovered)).a);
    }
}
