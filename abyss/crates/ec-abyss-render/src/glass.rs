// SPDX-License-Identifier: AGPL-3.0-only
//! `eclipse_glass_v1` pane state and look (COMP-02 §9).
//!
//! A DE client hands the compositor a list of rectangles ("panes") on one of
//! its surfaces; the compositor draws real glass under each. This module is
//! the state-free half: the double-buffered pane list as smithay
//! [`Cacheable`] surface state (the protocol handler writes `pending`, the
//! commit latches `current`, the renderer reads `current` straight from the
//! surface), the wire parser, and the pure maps from a pane to what the glass
//! program is told (rim strength, fill lift, bend band).
//!
//! No allocation: the list is a fixed `[Pane; 64]` plus a length.

use ec_protocols::glass::{clamp_bevel_scale, JoinRecord, BEVEL_SCALE_DEFAULT, JOIN_RECORD_BYTES};
use smithay::{
    reexports::wayland_server::DisplayHandle,
    utils::{Logical, Physical, Rectangle, Size},
    wayland::compositor::Cacheable,
};

/// Most panes one `set_panes` may carry.
pub const MAX_PANES: usize = 64;
/// One packed record: nine native-endian 32-bit fields.
pub const RECORD_BYTES: usize = 36;
/// Band width (logical px) of a pane whose bezel is 0.
pub const DEFAULT_BEZEL: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Plain,
    Focused,
    Away,
    Latent,
}

/// `state` bits.
pub const HOVERED: u32 = 1;
pub const PRESSED: u32 = 2;
/// The pane is cut to the set's clip rectangle (protocol version 2).
pub const CLIPPED: u32 = 4;

/// One pane, surface-local logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pane {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub radius: u32,
    pub bezel: u32,
    pub tone: Tone,
    pub state: u32,
    pub alpha: u8,
}

/// Why a `set_panes` array was refused (`bad_pane`, `too_many_panes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// Not a multiple of 36 bytes, an unknown tone, a negative size, or an
    /// alpha above 255.
    BadPane,
    TooManyPanes,
}

/// Most joins one `set_joins` may carry (`too_many_joins`).
pub const MAX_JOINS: usize = 64;
/// Most panes one joined shape may hold; the rest draw alone (ADR 0130).
pub const MAX_SHAPE_PANES: usize = 16;
/// Largest fillet radius a join may ask for, logical px.
pub const MAX_JOIN_RADIUS: u32 = 64;

/// One join of `set_joins` (ADR 0130), checked against the pane list it was
/// latched with: `a` and `b` are indices into it, `a != b`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Join {
    pub a: u8,
    pub b: u8,
    /// Fillet radius where the two panes meet, logical px, at most
    /// [`MAX_JOIN_RADIUS`].
    pub radius: u32,
}

/// Why a `set_joins` array was refused (`bad_join`, `too_many_joins`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    /// Not a multiple of 12 bytes, an index at or past the pane count, or a
    /// pane joined to itself.
    BadJoin,
    TooManyJoins,
}

/// A fixed-capacity join list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinSet {
    joins: [Join; MAX_JOINS],
    len: usize,
}

impl Default for JoinSet {
    fn default() -> Self {
        Self {
            joins: [Join::default(); MAX_JOINS],
            len: 0,
        }
    }
}

impl JoinSet {
    pub fn as_slice(&self) -> &[Join] {
        &self.joins[..self.len]
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Parse a `set_joins` array against a pane list of `panes` entries. An empty
/// array clears the joins. The radius is capped at [`MAX_JOIN_RADIUS`].
pub fn parse_joins(bytes: &[u8], panes: usize) -> Result<JoinSet, JoinError> {
    if bytes.len() % JOIN_RECORD_BYTES != 0 {
        return Err(JoinError::BadJoin);
    }
    let count = bytes.len() / JOIN_RECORD_BYTES;
    if count > MAX_JOINS {
        return Err(JoinError::TooManyJoins);
    }
    let mut set = JoinSet::default();
    for (slot, rec) in set.joins.iter_mut().zip(bytes.chunks_exact(JOIN_RECORD_BYTES)) {
        let rec = JoinRecord::from_bytes(rec).ok_or(JoinError::BadJoin)?;
        let index = |i: u32| usize::try_from(i).ok().filter(|&i| i < panes);
        let (Some(a), Some(b)) = (index(rec.a), index(rec.b)) else {
            return Err(JoinError::BadJoin);
        };
        if a == b {
            return Err(JoinError::BadJoin);
        }
        // Below MAX_PANES, so both indices fit a byte.
        *slot = Join {
            a: a as u8,
            b: b as u8,
            radius: rec.radius.min(MAX_JOIN_RADIUS),
        };
    }
    set.len = count;
    Ok(set)
}

/// A fixed-capacity pane list.
#[derive(Debug, Clone)]
pub struct PaneSet {
    panes: [Pane; MAX_PANES],
    len: usize,
    /// `set_clip` (ADR 0127): the rectangle `CLIPPED` panes are cut to,
    /// surface-local logical. `None` clears it.
    pub clip: Option<Rectangle<i32, Logical>>,
    /// `set_joins` (ADR 0130), latched with the panes. Empty after any
    /// `set_panes`, since the indices refer to the list it replaces.
    joins: JoinSet,
    /// `set_bevel_scale` (ADR 0141): the multiplier on the global lens bevel
    /// for this surface's lens panes. Persists across `set_panes`, as the
    /// clip does; [`BEVEL_SCALE_DEFAULT`] until a client sends it.
    bevel_scale: f32,
}

impl Default for PaneSet {
    fn default() -> Self {
        Self {
            panes: [Pane::default(); MAX_PANES],
            len: 0,
            clip: None,
            joins: JoinSet::default(),
            bevel_scale: BEVEL_SCALE_DEFAULT,
        }
    }
}

impl PartialEq for PaneSet {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
            && self.clip == other.clip
            && self.joins == other.joins
            && self.bevel_scale == other.bevel_scale
    }
}

impl PaneSet {
    pub fn as_slice(&self) -> &[Pane] {
        &self.panes[..self.len]
    }

    /// The bevel scale this surface's lens panes apply (ADR 0141), already
    /// clamped; [`BEVEL_SCALE_DEFAULT`] unless a client set another.
    pub fn bevel_scale(&self) -> f32 {
        self.bevel_scale
    }

    /// Set the bevel scale from the wire value: clamped by
    /// [`clamp_bevel_scale`], so a non-finite or out-of-range request never
    /// reaches the renderer.
    pub fn set_bevel_scale(&mut self, scale: f64) {
        self.bevel_scale = clamp_bevel_scale(scale);
    }

    /// The latched joins (ADR 0130), in array order.
    pub fn joins(&self) -> &[Join] {
        self.joins.as_slice()
    }

    /// Replace the joins; the caller has checked them against this list
    /// ([`parse_joins`]).
    pub fn set_joins(&mut self, joins: JoinSet) {
        self.joins = joins;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bounds of every pane, surface-local logical, clipped to a surface
    /// of `size`; `None` if nothing is left. This, not the pane list, is what
    /// the backdrop is cached on: a chip that grows inside the same bounds
    /// does not re-blur.
    pub fn union(&self, size: smithay::utils::Size<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
        let surface = Rectangle::from_size(size);
        self.as_slice()
            .iter()
            .filter_map(|p| {
                Rectangle::<i32, Logical>::new((p.x, p.y).into(), (p.w, p.h).into()).intersection(surface)
            })
            .filter(|r| !r.is_empty())
            .reduce(|a, b| a.merge(b))
    }
}

/// `set_clip`: a zero width or height clears the clip, a negative one is
/// `bad_pane` (`None`), anything else is the clip rectangle.
pub fn parse_clip(x: i32, y: i32, w: i32, h: i32) -> Option<Option<Rectangle<i32, Logical>>> {
    if w < 0 || h < 0 {
        return None;
    }
    Some((w > 0 && h > 0).then(|| Rectangle::new((x, y).into(), (w, h).into())))
}

/// Parse a `set_panes` array.
pub fn parse_panes(bytes: &[u8]) -> Result<PaneSet, ParseError> {
    if bytes.len() % RECORD_BYTES != 0 {
        return Err(ParseError::BadPane);
    }
    let count = bytes.len() / RECORD_BYTES;
    if count > MAX_PANES {
        return Err(ParseError::TooManyPanes);
    }
    let mut set = PaneSet::default();
    for (slot, rec) in set.panes.iter_mut().zip(bytes.chunks_exact(RECORD_BYTES)) {
        let word = |i: usize| -> [u8; 4] { [rec[i * 4], rec[i * 4 + 1], rec[i * 4 + 2], rec[i * 4 + 3]] };
        let (x, y, w, h) = (
            i32::from_ne_bytes(word(0)),
            i32::from_ne_bytes(word(1)),
            i32::from_ne_bytes(word(2)),
            i32::from_ne_bytes(word(3)),
        );
        let tone = match u32::from_ne_bytes(word(6)) {
            0 => Tone::Plain,
            1 => Tone::Focused,
            2 => Tone::Away,
            3 => Tone::Latent,
            _ => return Err(ParseError::BadPane),
        };
        let alpha = u32::from_ne_bytes(word(8));
        if w < 0 || h < 0 || alpha > 255 {
            return Err(ParseError::BadPane);
        }
        *slot = Pane {
            x,
            y,
            w,
            h,
            radius: u32::from_ne_bytes(word(4)),
            bezel: u32::from_ne_bytes(word(5)),
            tone,
            state: u32::from_ne_bytes(word(7)) & (HOVERED | PRESSED | CLIPPED),
            alpha: alpha as u8,
        };
    }
    set.len = count;
    Ok(set)
}

/// A surface's `eclipse_glass_v1` panes, double-buffered. `None` is "no
/// object": the surface keeps whatever glass it would have had.
#[derive(Debug, Clone, Default)]
pub struct GlassState {
    pub panes: Option<PaneSet>,
}

impl Cacheable for GlassState {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        self.clone()
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// Rim strength relative to a plain cell at rest, from the DE tokens
/// (`CELL_RIM` .016, hover .026, away .006, focus .040, focus hover .055).
const RIM_PLAIN: f32 = 1.0;
const RIM_PLAIN_HOVER: f32 = 1.625;
const RIM_AWAY: f32 = 0.375;
const RIM_FOCUS: f32 = 2.5;
const RIM_FOCUS_HOVER: f32 = 3.4375;

/// The light scheme's pane look (ADR 0084, STYLE.md Light, the `LIGHT` cell
/// table in ec-theme). Each depth step moves toward the ink: a rest fill of
/// ink .065, hover .105, press .145 (`shade`), and an ink hairline of .12 at rest,
/// .18 hovered or focused, .24 focused and hovered. A minimized (`Away`) chip
/// has no fill. The focused pane takes no ink: it is the one lift, with the
/// white `lift` and the crisp ink rim.
///
/// `rim` is scaled so that at the default `glass.rim` (0.5) the base lobe of
/// the shader's hairline (`LINE_BASE` .05, weight `lobe * rim_color.a * 2 *
/// rim`) reads these alphas: `rim = alpha / 0.05`, which is `alpha * 20`.
const LIGHT_REST: f32 = 0.065;
const LIGHT_HOVER: f32 = 0.105;
const LIGHT_PRESS: f32 = 0.145;
const LIGHT_RIM_REST: f32 = 0.12 * 20.0;
const LIGHT_RIM_HOT: f32 = 0.18 * 20.0;
const LIGHT_RIM_FOCUS: f32 = 0.18 * 20.0;
const LIGHT_RIM_FOCUS_HOT: f32 = 0.24 * 20.0;
const LIGHT_RIM_AWAY: f32 = 0.05 * 20.0;

/// The ink (`rgba(26,22,16)`, premultiplied at alpha 1) a light pane's hairline
/// is drawn in. Dark panes keep the white one (`rim_color` opaque white).
pub const LIGHT_RIM_INK: [f32; 4] = [0.102, 0.086, 0.063, 1.0];

/// What the glass program is told for one pane: the rim multiplier, the white
/// fill lift (a small mix toward white), and the light scheme's ink fill
/// (`shade`, a mix toward ink; always 0 on dark). No colour: gold never enters
/// glass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub rim: f32,
    pub lift: f32,
    pub shade: f32,
    /// Weight of the glass smoke and adaptive tint; 1.0 except when stacked.
    pub smoke: f32,
}

/// Stacked glass: a pane whose backdrop already holds a window's own smoked
/// glass (a sheet over a glass window, a chip on its bezel). Smoking it again
/// at full weight darkens two layers into one slab, and the text under it
/// disappears. So it keeps the blur, takes a fraction of the smoke and
/// adaptive tint, and reads as raised by a small white lift, a firmer rim
/// and the contact shadow instead of by being darker.
pub const STACKED_SMOKE: f32 = 0.45;
/// Light glass is a veil already; it thins further so the frosted text under
/// the sheet stays readable against the window's own whitening.
pub const STACKED_SMOKE_LIGHT: f32 = 0.35;
/// White lift added on dark glass (light glass takes none: white on frost
/// lifts nothing, STYLE.md Light).
pub const STACKED_LIFT: f32 = 0.018;
/// Rim multiplier: the hairline is what separates the two layers.
pub const STACKED_RIM: f32 = 1.3;

/// Lens strength share of a pane by its shorter logical side. A small control
/// keeps its lens; a big sheet or card is bent only a hair at its rim, so the
/// backdrop's grid reads straight through it: `FLOOR + (1 - FLOOR) / (1 +
/// (short / LENS_SIZE)^3)`. Continuous and non-increasing in size.
pub const LENS_SIZE: f32 = 64.0;
pub const LENS_FLOOR: f32 = 0.15;
pub fn lens_scale(pane: &Pane) -> f32 {
    let r = pane.w.min(pane.h).max(0) as f32 / LENS_SIZE;
    let floor = if pane.bezel >= SHEET_LENS_BEZEL {
        SHEET_LENS_FLOOR
    } else {
        LENS_FLOOR
    };
    floor + (1.0 - floor) / (1.0 + r * r * r)
}

/// The lens bevel band of a pane that takes the global width (bezel 0), in
/// physical px before the lens caps: the global `lens.bevel` (already scaled
/// to the output) times the surface's bevel scale (ADR 0141). The caller caps
/// it with `effects::lens_bevel` and the small-shape rules as before.
pub fn scaled_lens_bevel(global_px: f32, scale: f32) -> f32 {
    global_px * scale
}

/// The `(strength, bevel)` a lens is drawn with, given the bend `strength` it
/// would take and its bevel band `bevel_px` (physical px, already scaled).
/// A zero band is a flat edge (ADR 0141): no bend at all. Without this the
/// shader's 1 px band floor would bend the edge at full strength.
pub fn flat_bevel_bend(strength: f32, bevel_px: f32) -> (f32, f32) {
    if bevel_px > 0.0 {
        (strength, bevel_px)
    } else {
        (0.0, 0.0)
    }
}

/// A layer surface's lens bevel scale (ADR 0141, `eclipse_lens_v1`): the
/// double-buffered state the protocol writes and the renderer reads. No object
/// is the default, 1.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerLensState {
    pub bevel_scale: f32,
}

impl Default for LayerLensState {
    fn default() -> Self {
        Self {
            bevel_scale: BEVEL_SCALE_DEFAULT,
        }
    }
}

impl Cacheable for LayerLensState {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        *self
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// A pane that asks for a bezel at least this wide (logical px) is a lens
/// sheet: a big pane (a window's whole body) whose client wants its edge bent
/// like a lens, not left almost flat by the size falloff. The existing `bezel`
/// field is the opt-in; no pane in the tree sets one, so every other surface
/// keeps [`LENS_FLOOR`].
pub const SHEET_LENS_BEZEL: u32 = 24;
/// The share of the lens a sheet keeps at any size (vs [`LENS_FLOOR`]).
pub const SHEET_LENS_FLOOR: f32 = 0.6;

impl Look {
    /// This look on glass laid over a window's own glass.
    pub fn stacked(self, light: bool, alpha: u8) -> Look {
        Look {
            rim: self.rim * STACKED_RIM,
            lift: if light {
                self.lift
            } else {
                self.lift + STACKED_LIFT * alpha as f32 / 255.0
            },
            shade: self.shade,
            smoke: if light { STACKED_SMOKE_LIGHT } else { STACKED_SMOKE },
        }
    }
}

/// A light-scheme pane whose shorter side is at least this many logical px is
/// a card (launcher, toast), not a control cell.
pub const SLAB_MIN_SHORT: i32 = 56;
/// How far such a card lifts toward white: the near-opaque near-white slab of the
/// iOS light references (the backdrop shows a few percent at most).
pub const SLAB_LIFT_LIGHT: f32 = 0.86;

/// The white lift of `pane` in the light scheme: `lift`, or the slab lift for a card.
pub fn slab_lift(pane: &Pane, light: bool, lift: f32) -> f32 {
    if light && pane.w.min(pane.h) >= SLAB_MIN_SHORT {
        if pane.alpha == 0 {
            lift
        } else {
            lift.max(SLAB_LIFT_LIGHT)
        }
    } else {
        lift
    }
}

/// A pane lying fully inside an earlier, larger pane of the same surface whose
/// shorter side is at least this many logical px is a CELL: a control sitting on
/// a sheet (search field, selected row, key cap, icon chip), drawn as a fill on
/// the sheet's finished glass rather than as glass of its own.
pub const CELL_PARENT_MIN_SHORT: i32 = 56;

/// The index of pane `i`'s parent card, or `None` when it is not a cell. The
/// parent is the nearest earlier (lower in z) pane that contains it, is larger
/// and has a shorter side of at least [`CELL_PARENT_MIN_SHORT`]. Siblings that
/// merely overlap, a pane that sticks out, a smaller or later container and a
/// small container are not parents.
pub fn cell_parent(panes: &[Pane], i: usize) -> Option<usize> {
    cell_parent_cut(panes, i, None)
}

/// What cuts a pane's box before it is drawn: the surface's own edge (a pane
/// past it is not drawn there, see [`pane_rect`]) and, for a `CLIPPED` pane,
/// the surface's `set_clip` rectangle (ADR 0127).
#[derive(Debug, Clone, Copy)]
pub struct Cut {
    pub surface: Size<i32, Logical>,
    pub clip: Option<Rectangle<i32, Logical>>,
}

/// A pane's box as it is drawn. `None` when the cut leaves nothing.
fn drawn_box(p: &Pane, cut: Option<Cut>) -> Option<Rectangle<i32, Logical>> {
    let whole = Rectangle::new((p.x, p.y).into(), (p.w, p.h).into());
    let Some(cut) = cut else {
        return Some(whole);
    };
    let shown = whole.intersection(Rectangle::from_size(cut.surface))?;
    match cut.clip {
        Some(c) if p.state & CLIPPED != 0 => shown.intersection(c),
        _ => Some(shown),
    }
}

/// [`cell_parent`] judged on what is drawn. A card that scrolls out of its
/// panel, past the surface's edge or the `set_clip` cut, sticks out of the
/// panel by its whole box only; the part that shows still lies on the panel.
/// Judged whole, the peeked card stopped being a cell and drew as free-standing
/// lens glass, with the bright rim and the backdrop's colour a lens has, unlike
/// every full card beside it.
pub fn cell_parent_cut(panes: &[Pane], i: usize, cut: Option<Cut>) -> Option<usize> {
    let cell = panes.get(i)?;
    if cell.w <= 0 || cell.h <= 0 {
        return None;
    }
    let seen = drawn_box(cell, cut)?;
    let area = i64::from(seen.size.w) * i64::from(seen.size.h);
    (0..i).rev().find(|&j| {
        let p = &panes[j];
        p.w.min(p.h) >= CELL_PARENT_MIN_SHORT
            && i64::from(p.w) * i64::from(p.h) > area
            && drawn_box(p, cut).is_some_and(|b| {
                seen.loc.x >= b.loc.x
                    && seen.loc.y >= b.loc.y
                    && seen.loc.x + seen.size.w <= b.loc.x + b.size.w
                    && seen.loc.y + seen.size.h <= b.loc.y + b.size.h
            })
    })
}

/// The widest a focused cell may be, as a multiple of its height, and still be
/// a drop: a round or square marker (the calendar's selected or today day),
/// not a wide selected row or a segmented control.
pub const DROP_MAX_ASPECT: f32 = 1.5;

/// A focused, round-or-square, control-sized pane: the day marker of a
/// calendar. On a taskbar sheet it is glass of its own, a small lens drop, not
/// a fill on its panel (whose fill ramp reads as an inner gradient).
pub fn is_drop(pane: &Pane) -> bool {
    pane.tone == Tone::Focused
        && pane.w > 0
        && pane.h > 0
        && pane.w.min(pane.h) < CELL_PARENT_MIN_SHORT
        && (pane.w.max(pane.h) as f32) <= DROP_MAX_ASPECT * pane.w.min(pane.h) as f32
}

/// A drop's bezel, logical px: a crisp edge, not the bar cell's wide band,
/// which on a 32 px marker shaded the whole cell from rim to centre.
pub const DROP_BEZEL: u32 = 6;

/// The neutral white lift a drop takes in the dark scheme (light glass takes
/// none, as `look` says): the selection is a brighter neutral fill, not a tint.
pub const DROP_LIFT_DARK: f32 = 0.07;

/// A drop's rim strength over a plain cell's: its bright rim is the one lens
/// cue on a small flat-filled marker, and the hairline covers its outer pixel.
pub const DROP_RIM_GAIN: f32 = 2.5;
/// The same in the light scheme, whose pane rim is an ink hairline: nearly
/// off, so the shader's bright white-biased rim carries the edge and no grey
/// outline shades it.
pub const DROP_RIM_GAIN_LIGHT: f32 = 0.2;
/// How much of a drop's rim band is neutral white rather than the backdrop's
/// own colour: the bar pills' rim carries the wallpaper, a drop's must not.
pub const DROP_RIM_NEUTRAL: f32 = 1.0;
/// How far a drop's glass is drawn inside its box, logical px per side: the
/// client's gold hairline sits on the box edge, so the lens rim (its own
/// neutral band) shows just inside it instead of under it.
pub const DROP_INSET: i32 = 1;

/// The pane a [`is_drop`] on a taskbar sheet is drawn as: plain tone, so its
/// rim and lift are the bar cells' neutral glass, not the focused pane's strong
/// rim, which picked up the backdrop's colour as a gold glow, and a narrow
/// [`DROP_BEZEL`]. Any other pane is returned as it is.
pub fn drop_neutral(pane: &Pane, sheet: bool) -> Pane {
    if sheet && is_drop(pane) {
        Pane {
            tone: Tone::Plain,
            bezel: DROP_BEZEL,
            x: pane.x + DROP_INSET,
            y: pane.y + DROP_INSET,
            w: pane.w - 2 * DROP_INSET,
            h: pane.h - 2 * DROP_INSET,
            radius: pane.radius.saturating_sub(DROP_INSET as u32),
            ..*pane
        }
    } else {
        *pane
    }
}

/// [`cell_parent`] for a pane that may sit on a taskbar sheet (`sheet`): a
/// [`is_drop`] there has no parent, so it draws as a lens like the bar's own
/// cells. Everywhere else (`sheet` false: launcher, toasts, cards, windows) it
/// is exactly [`cell_parent`].
pub fn cell_parent_on(panes: &[Pane], i: usize, sheet: bool) -> Option<usize> {
    cell_parent_on_cut(panes, i, sheet, None)
}

/// [`cell_parent_on`] judged on what is drawn (see [`cell_parent_cut`]).
pub fn cell_parent_on_cut(panes: &[Pane], i: usize, sheet: bool, cut: Option<Cut>) -> Option<usize> {
    if sheet && panes.get(i).is_some_and(is_drop) {
        None
    } else {
        cell_parent_cut(panes, i, cut)
    }
}

/// Whether pane `i` is a [`is_drop`] that sits on a card (a day marker on the
/// calendar's panel), as opposed to a drop-shaped chip on the bar itself. Only
/// the former takes the taskbar's drop treatment: the bar's own chips are drawn
/// the same whether or not a drawer is out.
pub fn is_card_drop(panes: &[Pane], i: usize) -> bool {
    is_card_drop_cut(panes, i, None)
}

/// [`is_card_drop`] judged on what is drawn.
pub fn is_card_drop_cut(panes: &[Pane], i: usize, cut: Option<Cut>) -> bool {
    panes.get(i).is_some_and(is_drop) && cell_parent_cut(panes, i, cut).is_some()
}

/// A cell's look: the alpha of the scheme's fill colour (flat, no vertical
/// ramp: a nested cell is the same glass as a bar cell) and the hairline
/// strength.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellLook {
    pub fill: f32,
    pub rim: f32,
}

/// Fill alpha of a plain cell at rest. Dark: the bar cell's rest step
/// (`rgba(255,255,255,.05)`), which renders as written. Light: the rendered
/// step, not the STYLE intent `rgba(26,22,16,.05)`. Measured on the compositor
/// over the light sheet (a clean frame, the client's frost tint on top): an ink
/// fill of .05 or .15 leaves the sheet at 255, .30 darkens it by about 20
/// levels and .50 by about 65. Below about .2 the light cell does not register,
/// so every light step sits above that floor.
const CELL_FILL_D: f32 = 0.05;
const CELL_FILL_L: f32 = 0.26;
/// The extra a focused or selected cell takes. Dark: a step clearer than rest
/// (white `.12`). Light: the focused cell is the one lift, so it takes NO ink
/// (`white .70` over the sheet, STYLE.md Light); its crisp ink rim carries the
/// selection, and it reads lighter than the ink cells beside it.
const CELL_FOCUS_D: f32 = 0.07;
/// The extra a hovered cell takes, and a pressed one (light: on top of the
/// rendered rest step, so each is a step the eye can read).
const CELL_HOT_D: f32 = 0.03;
const CELL_HOT_L: f32 = 0.05;
const CELL_PRESS_D: f32 = 0.07;
const CELL_PRESS_L: f32 = 0.08;

/// The look of a cell, scaled by the pane's alpha; `None` when it draws nothing
/// (the same cases as [`look`]).
pub fn cell_look(pane: &Pane, light: bool) -> Option<CellLook> {
    let l = look(pane, light)?;
    let pressed = pane.state & PRESSED != 0;
    let hot = pressed || pane.state & HOVERED != 0;
    let focus = pane.tone == Tone::Focused;
    let a = pane.alpha as f32 / 255.0;
    // A focused light cell takes no ink: the lift is the sheet showing through
    // a rim, not a fill (STYLE.md Light, selection is the one lift).
    let mut fill = match (light, focus) {
        (true, true) => 0.0,
        (true, false) => CELL_FILL_L,
        (false, _) => CELL_FILL_D,
    };
    if pane.tone == Tone::Away {
        fill *= 0.5;
    }
    if focus && !light {
        fill += CELL_FOCUS_D;
    }
    if hot {
        fill += match (light, pressed) {
            (true, true) => CELL_PRESS_L,
            (true, false) => CELL_HOT_L,
            (false, true) => CELL_PRESS_D,
            (false, false) => CELL_HOT_D,
        };
    }
    Some(CellLook {
        fill: fill * a,
        rim: l.rim,
    })
}

/// How far a cell's contact shadow may reach, logical px: its own reach, no
/// further than the nearest edge of its parent, so it never leaves the card.
pub const CELL_SHADOW_REACH: i32 = 5;
/// The contact shadow's alpha under a cell: dark, and the wider-and-fainter light.
pub const CELL_SHADOW_ALPHA_DARK: f32 = 0.45;
pub const CELL_SHADOW_ALPHA_LIGHT: f32 = 0.22;

pub fn cell_shadow_margin(cell: &Pane, parent: &Pane) -> i32 {
    let to_edges = [
        cell.x - parent.x,
        cell.y - parent.y,
        parent.x + parent.w - (cell.x + cell.w),
        parent.y + parent.h - (cell.y + cell.h),
    ];
    to_edges
        .into_iter()
        .min()
        .unwrap_or(0)
        .clamp(0, CELL_SHADOW_REACH)
}

/// The look of `pane`, or `None` when it draws nothing (latent at rest, or
/// fully transparent). Everything scales by `alpha / 255`. `light` selects the
/// light scheme's table; `false` is the dark table, unchanged.
pub fn look(pane: &Pane, light: bool) -> Option<Look> {
    let pressed = pane.state & PRESSED != 0;
    let hot = pressed || pane.state & HOVERED != 0;
    if pane.alpha == 0 || (pane.tone == Tone::Latent && !hot) {
        return None;
    }
    let (rim, lift, shade) = if light {
        let shade = match (pane.tone, hot, pressed) {
            (Tone::Focused, _, _) | (Tone::Away, false, _) => 0.0,
            (_, false, _) => LIGHT_REST,
            (_, true, false) => LIGHT_HOVER,
            (_, true, true) => LIGHT_PRESS,
        };
        let rim = match (pane.tone, hot) {
            (Tone::Plain | Tone::Latent, false) => LIGHT_RIM_REST,
            (Tone::Plain | Tone::Latent | Tone::Away, true) => LIGHT_RIM_HOT,
            (Tone::Away, false) => LIGHT_RIM_AWAY,
            (Tone::Focused, false) => LIGHT_RIM_FOCUS,
            (Tone::Focused, true) => LIGHT_RIM_FOCUS_HOT,
        };
        // The white lift stays on the focused pane only (white on frost lifts
        // nothing a pointer should not): the dark values, which are small.
        let lift = match (pane.tone, pressed, hot) {
            (Tone::Focused, _, false) => 0.014,
            (Tone::Focused, true, true) => 0.028,
            (Tone::Focused, false, true) => 0.02,
            _ => 0.0,
        };
        (rim, lift, shade)
    } else {
        let (rim, lift) = match (pane.tone, hot) {
            (Tone::Latent, false) => return None,
            (Tone::Plain, false) => (RIM_PLAIN, 0.0),
            (Tone::Plain | Tone::Latent, true) => (RIM_PLAIN_HOVER, if pressed { 0.02 } else { 0.012 }),
            (Tone::Away, false) => (RIM_AWAY, 0.0),
            (Tone::Away, true) => (RIM_PLAIN_HOVER * RIM_AWAY, if pressed { 0.02 } else { 0.012 }),
            (Tone::Focused, false) => (RIM_FOCUS, 0.014),
            (Tone::Focused, true) => (RIM_FOCUS_HOVER, if pressed { 0.028 } else { 0.02 }),
        };
        (rim, lift, 0.0)
    };
    let a = pane.alpha as f32 / 255.0;
    Some(Look {
        rim: rim * a,
        lift: lift * a,
        shade: shade * a,
        smoke: 1.0,
    })
}

/// [`look`] for a pane on glass that is already a window's (see
/// [`STACKED_SMOKE`]), or on bare backdrop when `stacked` is false.
pub fn look_on(pane: &Pane, light: bool, stacked: bool) -> Option<Look> {
    let l = look(pane, light)?;
    Some(if stacked { l.stacked(light, pane.alpha) } else { l })
}

/// Smoke weight of a light-scheme pane of a shaped layer (the taskbar: a pill
/// with cells on it) that is smaller than a card. The smoke weight is what
/// the shader multiplies the light veil, the lens fill and the adaptive tint
/// by, so this thins all three together. The rim, the lift and the blur keep
/// their values. Dark is untouched (`light` gates it).
pub const SHEET_SMOKE_LIGHT: f32 = 0.6;

/// The look of a joined sheet member that is not bar-sized (a drawer panel)
/// takes the look of the bar-sized pill it joins, so the drawer's glass is
/// the pill's material: its smoke (the darkening over the backdrop), its lift,
/// its shade and its rim. `pill` is that pill's look, or `None` when the sheet
/// has no bar-sized member; then, and for a bar-sized member, `own` is kept.
pub fn size_class_look(own: Look, pane: &Pane, pill: Option<Look>) -> Look {
    match pill {
        Some(p) if pane.w.min(pane.h) >= SLAB_MIN_SHORT => Look {
            rim: p.rim,
            lift: p.lift,
            shade: p.shade,
            smoke: p.smoke,
        },
        _ => own,
    }
}

/// The white lift a light-scheme taskbar cell gets (the lift is the frost's
/// white, `mix(c, white, lift)`). It lightens the cell so the wallpaper's tint
/// behind a translucent cell does not show as tan or grey.
pub const SHEET_CELL_LIFT_LIGHT: f32 = 0.22;

/// The longest side of a taskbar cell, physical px. The pill is much longer
/// and keeps no lift; the cells and chips are shorter.
pub const SHEET_CELL_MAX_LONG: i32 = 400;

/// The white lift of a joined member. A member of a sheet that has a bar-sized
/// pill (`has_pill`) keeps `look.lift`, already the pill's ([`size_class_look`]):
/// the slab lift is for a free-standing card, and on a drawer joined to the bar
/// it made the panel near-white against a translucent pill, a step at the join.
/// Any other member is lifted as [`slab_lift`] says, as before.
pub fn joined_lift(pane: &Pane, light: bool, lift: f32, has_pill: bool) -> f32 {
    if has_pill {
        lift
    } else {
        slab_lift(pane, light, lift)
    }
}

/// [`look_on`] for a pane that may sit on a shaped layer. Only a light-scheme
/// pane of such a layer, shorter than [`SLAB_MIN_SHORT`] (a bar-sized pill or
/// cell), gets [`SHEET_SMOKE_LIGHT`]; every other pane's look is returned as
/// is, so launchers, toasts, cards and windows render exactly as before.
pub fn sheet_look(look: Look, pane: &Pane, light: bool, sheet: bool) -> Look {
    if light && sheet && pane.w.min(pane.h) < SLAB_MIN_SHORT {
        let mut out = Look {
            smoke: look.smoke * SHEET_SMOKE_LIGHT,
            ..look
        };
        // A taskbar cell (not the pill, which is far longer) gets a frost of
        // its own, so it reads as clean glass rather than a tan window.
        if pane.w.max(pane.h) <= SHEET_CELL_MAX_LONG {
            out.lift = out.lift.max(SHEET_CELL_LIFT_LIGHT);
        }
        out
    } else {
        look
    }
}

/// A logical box placed at the surface origin `loc` in physical pixels.
fn place(
    logical: Rectangle<i32, Logical>,
    loc: smithay::utils::Point<i32, Physical>,
    scale: smithay::utils::Scale<f64>,
) -> Option<Rectangle<i32, Physical>> {
    let r = Rectangle::<i32, Physical>::new(
        (
            loc.x + (logical.loc.x as f64 * scale.x).round() as i32,
            loc.y + (logical.loc.y as f64 * scale.y).round() as i32,
        )
            .into(),
        (
            (logical.size.w as f64 * scale.x).round() as i32,
            (logical.size.h as f64 * scale.y).round() as i32,
        )
            .into(),
    );
    (!r.is_empty()).then_some(r)
}

/// The pane's whole box, not cut to the surface: the shape a `CLIPPED` pane's
/// corners, rim and bezel are computed from.
pub fn pane_full_rect(
    pane: &Pane,
    loc: smithay::utils::Point<i32, Physical>,
    scale: smithay::utils::Scale<f64>,
) -> Option<Rectangle<i32, Physical>> {
    place(
        Rectangle::<i32, Logical>::new((pane.x, pane.y).into(), (pane.w, pane.h).into()),
        loc,
        scale,
    )
}

/// The set's clip in output-local physical pixels, cut to the surface. `None`
/// when the set has no clip; `Some(None)` when the clip misses the surface
/// (so every clipped pane is hidden).
pub fn clip_rect(
    clip: Option<Rectangle<i32, Logical>>,
    size: smithay::utils::Size<i32, Logical>,
    loc: smithay::utils::Point<i32, Physical>,
    scale: smithay::utils::Scale<f64>,
) -> Option<Option<Rectangle<i32, Physical>>> {
    let clip = clip?;
    Some(
        clip.intersection(Rectangle::from_size(size))
            .and_then(|l| place(l, loc, scale)),
    )
}

/// The pane's box in output-local physical pixels, clipped to the surface
/// (`size`, logical) and to `crop` if given. `loc` is the surface origin,
/// output-local physical; `scale` the output scale.
pub fn pane_rect(
    pane: &Pane,
    size: smithay::utils::Size<i32, Logical>,
    loc: smithay::utils::Point<i32, Physical>,
    scale: smithay::utils::Scale<f64>,
) -> Option<Rectangle<i32, Physical>> {
    let logical = Rectangle::<i32, Logical>::new((pane.x, pane.y).into(), (pane.w, pane.h).into())
        .intersection(Rectangle::from_size(size))?;
    place(logical, loc, scale)
}

/// The pane's bend band in physical px: its bezel (or the default), at most
/// half its shorter side.
pub fn band(pane: &Pane, rect: Rectangle<i32, Physical>, upscale: f64) -> f32 {
    let logical = if pane.bezel == 0 {
        DEFAULT_BEZEL
    } else {
        pane.bezel
    };
    let px = (logical as f64 * upscale) as f32;
    px.min(rect.size.w.min(rect.size.h) as f32 * 0.5).max(1.0)
}

/// A pane's contact shadow: the shell cell's drop (ec-ui `bar::CELL_SHADOW_Y`
/// 1, `CELL_SHADOW_BLUR` 6), drawn by the window shadow program at its rest
/// weight. Logical px.
pub const SHADOW_DROP: i32 = 2;
pub const SHADOW_RANGE: i32 = 10;
/// The light scheme's shadow is wide and faint (iOS light: separation from a
/// soft halo, not a border); the dark one stays tight.
pub const SHADOW_DROP_LIGHT: i32 = 6;
pub const SHADOW_RANGE_LIGHT: i32 = 26;
/// Share of the pane's alpha the light shadow keeps.
pub const SHADOW_ALPHA_LIGHT: f32 = 0.38;

/// `(range, drop)` in logical px for the scheme.
pub fn shadow_extent(light: bool) -> (i32, i32) {
    if light {
        (SHADOW_RANGE_LIGHT, SHADOW_DROP_LIGHT)
    } else {
        (SHADOW_RANGE, SHADOW_DROP)
    }
}

/// Whether `pane` casts a contact shadow, by the shell cell's rule
/// (`ec-ui` `CellTone`): none while pressed (pushed into the glass), none for
/// a minimized or latent cell at rest, none at zero alpha. Everything else,
/// focused included, casts the same rest shadow.
pub fn casts_shadow(pane: &Pane) -> bool {
    let pressed = pane.state & PRESSED != 0;
    let hovered = pane.state & HOVERED != 0;
    let resting = matches!(pane.tone, Tone::Away | Tone::Latent) && !hovered;
    pane.alpha != 0 && !pressed && !resting
}

/// The shadow's area, logical: the cell's box grown by `SHADOW_RANGE` on the
/// sides and top, and by `SHADOW_DROP` more at the bottom. The shader's
/// `size` is this area, so its `range` and `drop` are in the same units.
pub fn shadow_area(cell: Rectangle<i32, Logical>, light: bool) -> Rectangle<i32, Logical> {
    let (range, drop) = shadow_extent(light);
    Rectangle::new(
        (cell.loc.x - range, cell.loc.y - range).into(),
        (cell.size.w + 2 * range, cell.size.h + 2 * range + drop).into(),
    )
}

/// The shadow shader's `[range, radius, drop]` for a cell of corner `radius`
/// (logical px, already grown by any window animation scale).
pub fn shadow_params(radius: f32, light: bool) -> [f32; 3] {
    let (range, drop) = shadow_extent(light);
    [range as f32, radius, drop as f32]
}

/// `of` entry for a pane that draws on its own.
pub const ALONE: u8 = u8::MAX;

/// A joined shape (ADR 0130): up to [`MAX_SHAPE_PANES`] panes drawn as one
/// piece of glass. `members` are pane indices in attachment order: the lowest
/// index first, then each pane reached over a join from one before it, so the
/// shape is drawn at its lowest index. `fillet[k]` is the radius of the join
/// member `k` was reached by (0 for the first).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinedShape {
    pub members: [u8; MAX_SHAPE_PANES],
    pub fillet: [u32; MAX_SHAPE_PANES],
    pub len: usize,
}

impl JoinedShape {
    /// The member indices, in attachment order.
    pub fn members(&self) -> &[u8] {
        &self.members[..self.len]
    }
}

/// The joined shapes of a pane list (see [`find_shapes`]): the shapes in index
/// order, and for each pane the shape it belongs to, or [`ALONE`]. Reused
/// across frames: `find_shapes` clears, not reallocates, it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shapes {
    pub list: Vec<JoinedShape>,
    pub of: [u8; MAX_PANES],
}

impl Default for Shapes {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            of: [ALONE; MAX_PANES],
        }
    }
}

/// Whether pane `i` may take part in a joined shape. It must draw glass on its
/// own: a box with some alpha and a look (a latent pane at rest draws nothing),
/// and not a cell (a fill on its card, see [`cell_parent`]). A pane under a
/// `set_clip` cut is not joined either: the cut is not a union's edge. The
/// `drawn` filter of [`find_shapes`] adds what the renderer also needs.
pub fn joinable(panes: &[Pane], i: usize, clipped: bool) -> bool {
    let Some(p) = panes.get(i) else {
        return false;
    };
    p.w > 0
        && p.h > 0
        && look(p, false).is_some()
        && !(clipped && p.state & CLIPPED != 0)
        && cell_parent(panes, i).is_none()
}

/// Two boxes touch when they overlap or share an edge (closed rectangles
/// intersect). A join between boxes that do not touch has no fillet to span,
/// so it draws as two panes (ADR 0130).
fn touching(a: &Pane, b: &Pane) -> bool {
    let (ax0, ay0) = (i64::from(a.x), i64::from(a.y));
    let (ax1, ay1) = (ax0 + i64::from(a.w), ay0 + i64::from(a.h));
    let (bx0, by0) = (i64::from(b.x), i64::from(b.y));
    let (bx1, by1) = (bx0 + i64::from(b.w), by0 + i64::from(b.h));
    ax0 <= bx1 && bx0 <= ax1 && ay0 <= by1 && by0 <= ay1
}

/// The panes reached from `root` over `edges` (valid joins whose ends are kept),
/// in breadth-first order, each with the join radius it was reached by. Returns
/// how many were reached; `order` holds them from index 0.
fn reach(
    root: usize,
    edges: &[(u8, u8, u32)],
    keep: &[bool; MAX_PANES],
    order: &mut [(u8, u32); MAX_PANES],
) -> usize {
    let mut seen = [false; MAX_PANES];
    order[0] = (root as u8, 0);
    seen[root] = true;
    let (mut len, mut head) = (1, 0);
    while head < len {
        let u = order[head].0 as usize;
        head += 1;
        for &(a, b, radius) in edges {
            let (a, b) = (a as usize, b as usize);
            let v = if a == u {
                b
            } else if b == u {
                a
            } else {
                continue;
            };
            if keep[v] && !seen[v] {
                seen[v] = true;
                order[len] = (v as u8, radius);
                len += 1;
            }
        }
    }
    len
}

/// Group the panes of a surface into joined shapes (ADR 0130), into `out`.
///
/// A join counts when both panes are [`joinable`] and drawn (`drawn`), are
/// distinct, and touch. The panes joined through those form components; a
/// component of two or more is one shape. A component larger than
/// [`MAX_SHAPE_PANES`] keeps its lowest sixteen indices as the shape and the
/// rest draw alone (a limit, not an error). Duplicate joins are harmless.
pub fn find_shapes(
    panes: &[Pane],
    joins: &[Join],
    clipped: bool,
    drawn: impl Fn(usize) -> bool,
    out: &mut Shapes,
) {
    out.list.clear();
    out.of = [ALONE; MAX_PANES];
    let n = panes.len().min(MAX_PANES);
    let mut keep = [false; MAX_PANES];
    for (i, k) in keep.iter_mut().enumerate().take(n) {
        *k = drawn(i) && joinable(panes, i, clipped);
    }
    let mut edges = [(0u8, 0u8, 0u32); MAX_JOINS];
    let mut m = 0;
    for j in joins {
        let (a, b) = (j.a as usize, j.b as usize);
        if a < n && b < n && a != b && keep[a] && keep[b] && touching(&panes[a], &panes[b]) {
            edges[m] = (j.a, j.b, j.radius);
            m += 1;
        }
    }
    let edges = &edges[..m];
    if edges.is_empty() {
        return;
    }
    let mut seen = [false; MAX_PANES];
    let mut order = [(0u8, 0u32); MAX_PANES];
    for root in 0..n {
        if !keep[root] || seen[root] {
            continue;
        }
        let mut len = reach(root, edges, &keep, &mut order);
        if len > MAX_SHAPE_PANES {
            // The lowest sixteen keep their joins; the others draw alone. The
            // root is the component's lowest index, so it stays.
            let mut idx = [0u8; MAX_PANES];
            for (slot, &(p, _)) in idx.iter_mut().zip(&order[..len]) {
                *slot = p;
            }
            idx[..len].sort_unstable();
            for &p in &idx[MAX_SHAPE_PANES..len] {
                keep[p as usize] = false;
            }
            len = reach(root, edges, &keep, &mut order);
        }
        for &(p, _) in &order[..len] {
            seen[p as usize] = true;
        }
        if len < 2 {
            continue;
        }
        let mut shape = JoinedShape {
            members: [0; MAX_SHAPE_PANES],
            fillet: [0; MAX_SHAPE_PANES],
            len,
        };
        for (k, &(p, radius)) in order[..len].iter().enumerate() {
            shape.members[k] = p;
            shape.fillet[k] = radius;
        }
        let id = out.list.len() as u8;
        for &(p, _) in &order[..len] {
            out.of[p as usize] = id;
        }
        out.list.push(shape);
    }
}

/// One member box for [`joined_distance`]: `[x, y, w, h]` (the shape box,
/// gl px), its corner radius and the fillet it joins by.
pub type MemberBox = ([f32; 4], f32, f32);

/// One rounded box at `f` as the joined shader folds it: `(distance, arc
/// centre, outward normal)`, the CPU mirror of effects.rs `shape_sdg`'s
/// per-member box.
type Folded = (f32, (f32, f32), (f32, f32));

fn box_arc(b: [f32; 4], radius: f32, f: (f32, f32)) -> Folded {
    let (hx, hy) = (b[2] * 0.5, b[3] * 0.5);
    let r = radius.min(hx.min(hy)).max(0.0);
    let (px, py) = (f.0 - (b[0] + hx), f.1 - (b[1] + hy));
    let qx = px.abs() - hx + r;
    let qy = py.abs() - hy + r;
    let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
    let arc = (
        f.0.max(b[0] + r).min(b[0] + b[2] - r),
        f.1.max(b[1] + r).min(b[1] + b[3] - r),
    );
    let (sx, sy) = (
        if px < 0.0 { -1.0 } else { 1.0 },
        if py < 0.0 { -1.0 } else { 1.0 },
    );
    let g = if qx > 0.0 && qy > 0.0 {
        let n = qx.hypot(qy);
        (qx / n, qy / n)
    } else if qx > qy {
        (1.0, 0.0)
    } else {
        (0.0, 1.0)
    };
    (d, arc, (g.0 * sx, g.1 * sy))
}

/// How much of the fillet's bite two outlines get from the way they face:
/// 1 where they meet across each other (the concave corner, normals
/// perpendicular), 0 where they run the same way (above a panel tucked under
/// the pill's edge: the member is overlap there, and a bite would swell the
/// pill's own edge). Mirrors the factor in the shader's `join_member`.
pub fn fillet_across(ga: (f32, f32), gb: (f32, f32)) -> f32 {
    let dot = ga.0 * gb.0 + ga.1 * gb.1;
    let t = ((dot - 0.1) / 0.35).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// `blur::join` at one member's own fillet and corner radius: the joined
/// shader's `join_member`, distance only.
fn smooth_join(a: Folded, b: Folded, fillet: f32, radius: f32) -> Folded {
    let m = if b.0 < a.0 { b } else { a };
    if fillet <= 0.0 {
        return m;
    }
    let h = (fillet - (a.0 - b.0).abs()).max(0.0) / fillet;
    let gap = ((a.1 .0 - b.1 .0).hypot(a.1 .1 - b.1 .1) / radius.max(1.0)).min(1.0) * fillet_across(a.2, b.2);
    let k = gap * h * 0.5;
    let (own, other) = if b.0 < a.0 { (b.2, a.2) } else { (a.2, b.2) };
    let g = (own.0 + k * (other.0 - own.0), own.1 + k * (other.1 - own.1));
    (m.0 - gap * h * h * fillet * 0.25, m.1, g)
}

/// The share of a joined member's look (strength, bevel, lift, shade, smoke,
/// rim) that a fragment takes from the member it is folded into rather than
/// from the shape so far. `delta` is the shape-so-far distance minus the
/// member's own (positive where the member is the nearer). The share eases in
/// over `fillet`, the width of the smooth-min that bends the join, so the look
/// is continuous around the concave round instead of stepping at the
/// bisector. With no fillet it is the hard switch at equal distance. Mirrors
/// the joined shader's `w` in `shape_sdg`, which passes `fillet *
/// fillet_across(..)` so the share is a hard switch where the outlines run
/// the same way (the bar's top edge over a tucked panel).
pub fn member_blend(delta: f32, fillet: f32) -> f32 {
    if fillet <= 0.0 {
        return if delta >= 0.0 { 1.0 } else { 0.0 };
    }
    let t = ((delta + fillet) / (2.0 * fillet)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The signed distance of a joined element at `f` (ADR 0130): the members
/// folded in order, each smooth-min'd into the shape so far at its own fillet.
/// Mirrors the joined shader; with every fillet 0 it is the plain union.
pub fn joined_distance(members: &[MemberBox], f: (f32, f32)) -> f32 {
    let mut acc: Option<Folded> = None;
    for &(b, radius, fillet) in members {
        let c = box_arc(b, radius, f);
        acc = Some(match acc {
            None => c,
            Some(a) => smooth_join(a, c, fillet, radius),
        });
    }
    acc.map_or(f32::INFINITY, |a| a.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects;

    fn record(f: [u32; 9]) -> Vec<u8> {
        f.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    fn rec(x: i32, y: i32, w: i32, h: i32, tone: u32, state: u32, alpha: u32) -> Vec<u8> {
        record([x as u32, y as u32, w as u32, h as u32, 8, 0, tone, state, alpha])
    }

    /// ADR 0141: a surface that never sends `set_bevel_scale` has scale 1.0,
    /// so its lens bevel is the global one, unchanged.
    #[test]
    fn an_old_client_is_drawn_with_the_global_bevel() {
        let set = parse_panes(&rec(0, 0, 40, 40, 0, 0, 255)).unwrap();
        assert_eq!(set.bevel_scale(), BEVEL_SCALE_DEFAULT);
        assert_eq!(set.bevel_scale(), 1.0);
        for (global, short) in [(40.0_f32, 100.0_f32), (40.0, 30.0), (6.0, 200.0)] {
            let before = effects::lens_bevel(global, short);
            let after = effects::lens_bevel(scaled_lens_bevel(global, set.bevel_scale()), short);
            assert_eq!(before, after, "global {global}, short {short}");
        }
    }

    /// The effective band is the global width times the surface scale.
    #[test]
    fn the_scaled_bevel_is_the_global_times_the_scale() {
        assert_eq!(scaled_lens_bevel(40.0, 1.0), 40.0);
        assert_eq!(scaled_lens_bevel(40.0, 0.5), 20.0);
        assert_eq!(scaled_lens_bevel(40.0, 2.0), 80.0);
        assert_eq!(scaled_lens_bevel(40.0, 0.0), 0.0);
        // The global width itself is never changed by a surface.
        let mut set = parse_panes(&rec(0, 0, 40, 40, 0, 0, 255)).unwrap();
        set.set_bevel_scale(2.0);
        assert_eq!(scaled_lens_bevel(40.0, set.bevel_scale()), 80.0);
    }

    /// The existing lens caps still apply after the scale: a wide scale on a
    /// small pane is held to 40% of its shorter side, and a narrow one is
    /// left alone.
    #[test]
    fn the_scale_is_capped_by_the_lens_rules_after() {
        // Short side 100 px: the cap is 40 px.
        assert_eq!(effects::lens_bevel(scaled_lens_bevel(40.0, 4.0), 100.0), 40.0);
        assert_eq!(effects::lens_bevel(scaled_lens_bevel(40.0, 2.0), 100.0), 40.0);
        assert_eq!(effects::lens_bevel(scaled_lens_bevel(40.0, 0.5), 100.0), 20.0);
        // Short side 30 px: the cap is 12 px whatever the scale.
        assert_eq!(effects::lens_bevel(scaled_lens_bevel(40.0, 4.0), 30.0), 12.0);
        assert_eq!(effects::lens_bevel(scaled_lens_bevel(40.0, 0.25), 30.0), 10.0);
    }

    /// The scale is clamped to 0..=4 and a non-finite request is 1.0, before
    /// the renderer ever sees it.
    #[test]
    fn set_bevel_scale_clamps_before_the_renderer_sees_it() {
        let mut set = PaneSet::default();
        assert_eq!(set.bevel_scale(), 1.0);
        set.set_bevel_scale(9.0);
        assert_eq!(set.bevel_scale(), 4.0);
        set.set_bevel_scale(-3.0);
        assert_eq!(set.bevel_scale(), 0.0);
        set.set_bevel_scale(0.75);
        assert_eq!(set.bevel_scale(), 0.75);
        set.set_bevel_scale(f64::NAN);
        assert_eq!(set.bevel_scale(), 1.0);
        set.set_bevel_scale(f64::INFINITY);
        assert_eq!(set.bevel_scale(), 1.0);
    }

    /// ADR 0141: a scale of 0.0 on a pane that takes the global width is a
    /// flat edge. The band is zero, the lens caps keep it zero (they do not
    /// floor it), and no bend is drawn at full strength; a positive band keeps
    /// its bend.
    #[test]
    fn a_zero_scale_is_a_flat_edge() {
        let mut set = parse_panes(&rec(0, 0, 40, 40, 0, 0, 255)).unwrap();
        set.set_bevel_scale(0.0);
        assert_eq!(set.bevel_scale(), 0.0);
        let band = scaled_lens_bevel(40.0, set.bevel_scale());
        assert_eq!(band, 0.0);
        assert_eq!(effects::lens_bevel(band, 100.0), 0.0);
        assert_eq!(effects::lens_bevel(band, 30.0), 0.0);
        assert_eq!(flat_bevel_bend(0.8, band), (0.0, 0.0));
        assert_eq!(flat_bevel_bend(0.8, 20.0), (0.8, 20.0));
    }

    /// ADR 0141: a layer's lens with no object draws the global width.
    #[test]
    fn a_layer_lens_defaults_to_the_global_width() {
        assert_eq!(LayerLensState::default().bevel_scale, 1.0);
    }

    /// The scale is part of a set's identity, so a change of scale alone is
    /// seen as a change.
    #[test]
    fn the_scale_takes_part_in_equality() {
        let a = PaneSet::default();
        let mut b = PaneSet::default();
        assert_eq!(a, b);
        b.set_bevel_scale(2.0);
        assert_ne!(a, b);
    }

    #[test]
    fn parses_records_in_order() {
        let mut b = rec(1, 2, 30, 20, 0, 0, 255);
        b.extend(rec(40, 2, 30, 20, 1, 1, 128));
        let set = parse_panes(&b).unwrap();
        assert_eq!(set.len(), 2);
        let p = set.as_slice();
        assert_eq!((p[0].x, p[0].y, p[0].w, p[0].h, p[0].radius), (1, 2, 30, 20, 8));
        assert_eq!(p[1].tone, Tone::Focused);
        assert_eq!(p[1].state, HOVERED);
        assert_eq!(p[1].alpha, 128);
    }

    #[test]
    fn member_blend_is_continuous_and_monotone() {
        let mut last = 0.0;
        for i in -40..=40 {
            let w = member_blend(i as f32 * 0.5, 12.0);
            assert!((0.0..=1.0).contains(&w));
            assert!(w >= last - 1e-6, "monotone");
            assert!(w - last < 0.1, "no step at {i}");
            last = w;
        }
        assert_eq!(member_blend(-12.0, 12.0), 0.0);
        assert_eq!(member_blend(12.0, 12.0), 1.0);
        assert!((member_blend(0.0, 12.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn member_blend_without_a_fillet_is_a_hard_switch() {
        assert_eq!(member_blend(-0.01, 0.0), 0.0);
        assert_eq!(member_blend(0.0, 0.0), 1.0);
        assert_eq!(member_blend(3.0, 0.0), 1.0);
    }

    #[test]
    fn empty_array_is_no_panes() {
        assert!(parse_panes(&[]).unwrap().is_empty());
    }

    #[test]
    fn bad_records_are_bad_pane() {
        assert!(matches!(parse_panes(&[0u8; 35]), Err(ParseError::BadPane)));
        assert!(matches!(parse_panes(&[0u8; 37]), Err(ParseError::BadPane)));
        assert!(matches!(
            parse_panes(&rec(0, 0, 1, 1, 4, 0, 0)),
            Err(ParseError::BadPane)
        ));
        assert!(matches!(
            parse_panes(&rec(0, 0, -1, 1, 0, 0, 0)),
            Err(ParseError::BadPane)
        ));
        assert!(matches!(
            parse_panes(&rec(0, 0, 1, -1, 0, 0, 0)),
            Err(ParseError::BadPane)
        ));
        assert!(matches!(
            parse_panes(&rec(0, 0, 1, 1, 0, 0, 256)),
            Err(ParseError::BadPane)
        ));
    }

    #[test]
    fn the_cap_is_64() {
        let one = rec(0, 0, 4, 4, 0, 0, 255);
        let ok: Vec<u8> = one.iter().copied().cycle().take(RECORD_BYTES * 64).collect();
        assert_eq!(parse_panes(&ok).unwrap().len(), 64);
        let over: Vec<u8> = one.iter().copied().cycle().take(RECORD_BYTES * 65).collect();
        assert!(matches!(parse_panes(&over), Err(ParseError::TooManyPanes)));
    }

    #[test]
    fn the_union_ignores_inner_changes() {
        let size = (200, 40).into();
        let a =
            parse_panes(&[rec(10, 4, 30, 20, 0, 0, 255), rec(100, 4, 50, 20, 0, 0, 255)].concat()).unwrap();
        // The inner chip grew and a pane reordered, inside the same bounds.
        let b =
            parse_panes(&[rec(10, 4, 60, 20, 1, 1, 200), rec(100, 4, 50, 20, 0, 0, 255)].concat()).unwrap();
        assert_ne!(a, b);
        assert_eq!(a.union(size), b.union(size));
        let u = a.union(size).unwrap();
        assert_eq!((u.loc.x, u.loc.y, u.size.w, u.size.h), (10, 4, 140, 20));
    }

    #[test]
    fn the_union_is_clipped_to_the_surface() {
        let set = parse_panes(&rec(-10, -10, 50, 30, 0, 0, 255)).unwrap();
        let u = set.union((100, 100).into()).unwrap();
        assert_eq!((u.loc.x, u.loc.y, u.size.w, u.size.h), (0, 0, 40, 20));
        assert!(parse_panes(&rec(500, 500, 5, 5, 0, 0, 255))
            .unwrap()
            .union((100, 100).into())
            .is_none());
    }

    fn join_rec(a: u32, b: u32, radius: u32) -> Vec<u8> {
        JoinRecord { a, b, radius }.to_bytes().to_vec()
    }

    /// ADR 0130: valid joins parse in order; the radius is capped at 64; an
    /// empty array is no joins.
    #[test]
    fn parses_joins_and_caps_the_radius() {
        let set = parse_joins(&[join_rec(0, 1, 16), join_rec(2, 1, 900)].concat(), 3).unwrap();
        assert_eq!(
            set.as_slice(),
            &[
                Join {
                    a: 0,
                    b: 1,
                    radius: 16
                },
                Join {
                    a: 2,
                    b: 1,
                    radius: MAX_JOIN_RADIUS
                },
            ]
        );
        assert!(parse_joins(&[], 3).unwrap().is_empty());
    }

    /// `bad_join`: a length that is not whole records, an index at or past the
    /// pane count, and a pane joined to itself. `too_many_joins` past 64.
    #[test]
    fn bad_joins_are_refused_and_the_cap_is_64() {
        assert_eq!(parse_joins(&[0u8; 11], 4), Err(JoinError::BadJoin));
        assert_eq!(parse_joins(&join_rec(0, 4, 8), 4), Err(JoinError::BadJoin));
        assert_eq!(parse_joins(&join_rec(4, 0, 8), 4), Err(JoinError::BadJoin));
        assert_eq!(parse_joins(&join_rec(1, 1, 8), 4), Err(JoinError::BadJoin));
        assert_eq!(parse_joins(&join_rec(0, 1, 8), 0), Err(JoinError::BadJoin));
        assert_eq!(
            parse_joins(&join_rec(0, 0xffff_ffff, 8), 64),
            Err(JoinError::BadJoin)
        );
        let ok: Vec<u8> = join_rec(0, 1, 8).into_iter().cycle().take(12 * 64).collect();
        assert_eq!(parse_joins(&ok, 2).unwrap().len(), 64);
        let over: Vec<u8> = join_rec(0, 1, 8).into_iter().cycle().take(12 * 65).collect();
        assert_eq!(parse_joins(&over, 2), Err(JoinError::TooManyJoins));
    }

    /// Joins belong to the pane list they were sent with: they are part of
    /// the set's identity, and a fresh set has none.
    #[test]
    fn a_pane_set_carries_its_joins() {
        let mut set =
            parse_panes(&[rec(0, 0, 10, 10, 0, 0, 255), rec(10, 0, 10, 10, 0, 0, 255)].concat()).unwrap();
        assert!(set.joins().is_empty());
        let plain = set.clone();
        set.set_joins(parse_joins(&join_rec(0, 1, 12), set.len()).unwrap());
        assert_eq!(
            set.joins(),
            &[Join {
                a: 0,
                b: 1,
                radius: 12
            }]
        );
        assert_ne!(set, plain, "joins are part of the set's identity");
    }

    fn pane(tone: Tone, state: u32, alpha: u8) -> Pane {
        Pane {
            tone,
            state,
            alpha,
            w: 10,
            h: 10,
            ..Pane::default()
        }
    }

    #[test]
    fn nesting_is_a_cell_inside_a_larger_early_card() {
        let card = Pane {
            x: 0,
            y: 0,
            w: 400,
            h: 300,
            ..pane(Tone::Plain, 0, 255)
        };
        let field = Pane {
            x: 20,
            y: 20,
            w: 360,
            h: 40,
            ..pane(Tone::Plain, 0, 255)
        };
        let row = Pane {
            x: 20,
            y: 80,
            w: 360,
            h: 36,
            ..pane(Tone::Focused, 0, 255)
        };
        let sibling = Pane {
            x: 380,
            y: 0,
            w: 300,
            h: 300,
            ..pane(Tone::Plain, 0, 255)
        };
        let sticks_out = Pane {
            x: 300,
            y: 20,
            w: 200,
            h: 40,
            ..pane(Tone::Plain, 0, 255)
        };
        let small_card = Pane {
            x: 700,
            y: 0,
            w: 120,
            h: 40,
            ..pane(Tone::Plain, 0, 255)
        };
        let in_small = Pane {
            x: 710,
            y: 5,
            w: 30,
            h: 30,
            ..pane(Tone::Plain, 0, 255)
        };
        let set = [card, field, row, sibling, sticks_out, small_card, in_small];
        assert_eq!(cell_parent(&set, 0), None, "the card itself");
        assert_eq!(cell_parent(&set, 1), Some(0));
        assert_eq!(cell_parent(&set, 2), Some(0));
        assert_eq!(cell_parent(&set, 3), None, "a stack-peek sibling is no cell");
        assert_eq!(cell_parent(&set, 4), None, "partial overlap");
        assert_eq!(cell_parent(&set, 5), None, "a pane outside every card");
        assert_eq!(cell_parent(&set, 6), None, "its container is under 56 px");
        assert_eq!(cell_parent(&set, 99), None);
    }

    #[test]
    fn a_container_must_come_first_and_be_larger() {
        let a = Pane {
            x: 0,
            y: 0,
            w: 300,
            h: 100,
            ..pane(Tone::Plain, 0, 255)
        };
        let b = Pane {
            x: 10,
            y: 10,
            w: 100,
            h: 60,
            ..pane(Tone::Plain, 0, 255)
        };
        // The container after the contained one is not a parent (z order).
        assert_eq!(cell_parent(&[b, a], 0), None);
        assert_eq!(cell_parent(&[b, a], 1), None);
        assert_eq!(cell_parent(&[a, b], 1), Some(0));
        // The same box is not a cell of itself or of an equal pane.
        assert_eq!(cell_parent(&[a, a], 1), None);
        // The threshold is on the shorter side: 56 qualifies, 55 does not.
        let slim = |h| Pane {
            x: 0,
            y: 0,
            w: 300,
            h,
            ..pane(Tone::Plain, 0, 255)
        };
        let inner = Pane {
            x: 5,
            y: 5,
            w: 20,
            h: 20,
            ..pane(Tone::Plain, 0, 255)
        };
        assert_eq!(cell_parent(&[slim(56), inner], 1), Some(0));
        assert_eq!(cell_parent(&[slim(55), inner], 1), None);
    }

    #[test]
    fn a_cell_fills_less_than_it_would_glass_and_never_beyond_its_card() {
        let plain = Pane {
            w: 100,
            h: 30,
            ..pane(Tone::Plain, 0, 255)
        };
        let sel = Pane {
            tone: Tone::Focused,
            ..plain
        };
        for light in [false, true] {
            let (p, f) = (cell_look(&plain, light).unwrap(), cell_look(&sel, light).unwrap());
            assert!(p.fill > 0.0 && p.fill < 0.3, "faint");
            assert!(f.rim > p.rim, "the selected row has the crisper rim");
            if light {
                assert!(f.fill < p.fill, "light: the selected row is the lift, less ink");
            } else {
                assert!(f.fill > p.fill, "dark: the selected row is the clearer fill");
            }
        }
        assert_eq!(cell_look(&Pane { alpha: 0, ..plain }, false), None);
        let card = Pane {
            x: 0,
            y: 0,
            w: 400,
            h: 300,
            ..plain
        };
        let near = Pane {
            x: 2,
            y: 100,
            w: 50,
            h: 30,
            ..plain
        };
        let far = Pane {
            x: 100,
            y: 100,
            w: 50,
            h: 30,
            ..plain
        };
        assert_eq!(cell_shadow_margin(&near, &card), 2);
        assert_eq!(cell_shadow_margin(&far, &card), CELL_SHADOW_REACH);
    }

    /// A light card (launcher, toast) lifts to the near-white slab; a control
    /// cell and the dark scheme keep their lift.
    #[test]
    fn a_light_card_is_a_slab_and_a_cell_is_not() {
        let card = Pane {
            w: 440,
            h: 110,
            ..pane(Tone::Plain, 0, 255)
        };
        let cell = Pane {
            w: 120,
            h: 36,
            ..pane(Tone::Plain, 0, 255)
        };
        assert!((slab_lift(&card, true, 0.0) - SLAB_LIFT_LIGHT).abs() < 1e-6);
        assert_eq!(slab_lift(&cell, true, 0.01), 0.01);
        assert_eq!(slab_lift(&card, false, 0.0), 0.0);
        // A faint-fill card is still a slab (its alpha is the fill, not the card), a transparent
        // one draws nothing, and a larger lift is never lowered.
        let faint = Pane { alpha: 60, ..card };
        assert!((slab_lift(&faint, true, 0.0) - SLAB_LIFT_LIGHT).abs() < 1e-6);
        assert_eq!(slab_lift(&Pane { alpha: 0, ..card }, true, 0.0), 0.0);
        assert_eq!(slab_lift(&card, true, 0.95), 0.95);
    }

    /// The shader's two mixes for one channel, in its order: white lift, then
    /// the ink shade (`effects::GLASS_BODY`). A CPU mirror for the look tests.
    fn over(backdrop: f32, look: Look) -> f32 {
        const INK: f32 = 0.102; // `LIFT_L`, the ink's red channel
        let lifted = backdrop + (1.0 - backdrop) * look.lift;
        lifted * (1.0 - look.shade) + INK * look.shade
    }

    #[test]
    fn tone_and_state_map_to_rim_and_lift() {
        let plain = look(&pane(Tone::Plain, 0, 255), false).unwrap();
        let focus = look(&pane(Tone::Focused, 0, 255), false).unwrap();
        let away = look(&pane(Tone::Away, 0, 255), false).unwrap();
        let hover = look(&pane(Tone::Plain, HOVERED, 255), false).unwrap();
        let press = look(&pane(Tone::Plain, PRESSED, 255), false).unwrap();
        assert!(focus.rim > hover.rim && hover.rim > plain.rim && plain.rim > away.rim);
        assert_eq!(away.lift, 0.0);
        assert_eq!(plain.lift, 0.0);
        assert!(press.lift > hover.lift && hover.lift > 0.0);
        // Dark has no ink step at all: its look is what it was before.
        for l in [plain, focus, away, hover, press] {
            assert_eq!(l.shade, 0.0);
        }
        assert!((focus.rim / plain.rim - 2.5).abs() < 1e-6);
        assert!(look(&pane(Tone::Latent, 0, 255), false).is_none());
        assert_eq!(look(&pane(Tone::Latent, HOVERED, 255), false), Some(hover));
    }

    /// A bar-sized light pane of a shaped layer thins only its smoke weight;
    /// every other pane (dark, unshaped, or a card) keeps its look exactly.
    #[test]
    fn sheet_look_thins_only_bar_sized_light_sheet_panes() {
        // The pill spans the bar, so it is far longer than a cell.
        let bar = Pane {
            w: 1200,
            h: 40,
            ..pane(Tone::Plain, 0, 255)
        };
        let l = look(&bar, true).unwrap();
        let thin = sheet_look(l, &bar, true, true);
        assert!((thin.smoke - SHEET_SMOKE_LIGHT * l.smoke).abs() < 1e-6);
        assert_eq!((thin.rim, thin.lift, thin.shade), (l.rim, l.lift, l.shade));
        assert_eq!(sheet_look(l, &bar, true, false), l);
        assert_eq!(sheet_look(l, &bar, false, true), l);

        // A taskbar cell: thinner smoke and the cell frost lift, nothing else.
        let cell = Pane {
            w: 120,
            h: 40,
            ..pane(Tone::Plain, 0, 165)
        };
        let k = look(&cell, true).unwrap();
        let frost = sheet_look(k, &cell, true, true);
        assert!((frost.smoke - SHEET_SMOKE_LIGHT * k.smoke).abs() < 1e-6);
        assert!(frost.lift >= SHEET_CELL_LIFT_LIGHT);
        assert_eq!((frost.rim, frost.shade), (k.rim, k.shade));
        assert_eq!(sheet_look(k, &cell, false, true), k);

        let card = Pane {
            w: 400,
            h: 300,
            ..pane(Tone::Plain, 0, 255)
        };
        let c = look(&card, true).unwrap();
        assert_eq!(sheet_look(c, &card, true, true), c);
    }

    #[test]
    fn a_focused_day_marker_on_a_sheet_has_no_parent() {
        let card = Pane {
            w: 540,
            h: 300,
            ..pane(Tone::Plain, 0, 255)
        };
        let day = Pane {
            x: 10,
            y: 10,
            w: 32,
            h: 32,
            ..pane(Tone::Focused, 0, 255)
        };
        let row = Pane {
            x: 10,
            y: 60,
            w: 120,
            h: 24,
            ..pane(Tone::Focused, 0, 255)
        };
        let plain = Pane {
            x: 10,
            y: 100,
            w: 32,
            h: 32,
            ..pane(Tone::Plain, 0, 255)
        };
        let set = [card, day, row, plain];
        assert_eq!(cell_parent_on(&set, 1, true), None);
        assert_eq!(drop_neutral(&day, true).tone, Tone::Plain);
        assert_eq!(drop_neutral(&day, false), day);
        assert_eq!(drop_neutral(&row, true), row);
        assert_eq!(
            cell_parent_on(&set, 1, false),
            Some(0),
            "off a sheet: a cell as before"
        );
        assert_eq!(cell_parent_on(&set, 2, true), Some(0), "a wide row stays a cell");
        assert_eq!(
            cell_parent_on(&set, 3, true),
            Some(0),
            "an unfocused cell stays a cell"
        );
    }

    #[test]
    fn a_panel_joined_to_a_pill_takes_no_slab_lift() {
        let panel = Pane {
            w: 400,
            h: 300,
            ..pane(Tone::Plain, 0, 255)
        };
        assert_eq!(joined_lift(&panel, true, 0.0, true), 0.0);
        assert!((joined_lift(&panel, true, 0.0, false) - SLAB_LIFT_LIGHT).abs() < 1e-6);
        assert_eq!(joined_lift(&panel, false, 0.0, false), 0.0);
    }

    #[test]
    fn a_joined_panel_takes_its_pills_look() {
        let pill = Pane {
            w: 1200,
            h: 40,
            ..pane(Tone::Plain, 0, 255)
        };
        let panel = Pane {
            w: 400,
            h: 300,
            ..pane(Tone::Plain, 0, 255)
        };
        // Light: the pill's smoke is thinned as a sheet member, the panel's is not.
        let pl = sheet_look(look(&pill, true).unwrap(), &pill, true, true);
        let own = look(&panel, true).unwrap();
        assert_ne!(pl.smoke, own.smoke, "fixture must differ to mean anything");
        let got = size_class_look(own, &panel, Some(pl));
        assert_eq!(
            (got.rim, got.lift, got.shade, got.smoke),
            (pl.rim, pl.lift, pl.shade, pl.smoke)
        );
        // Nothing to take from: the panel keeps its own look.
        assert_eq!(size_class_look(own, &panel, None), own);
        // A bar-sized member keeps its own look, even with a pill present.
        assert_eq!(size_class_look(pl, &pill, Some(pl)), pl);
    }

    #[test]
    fn alpha_scales_everything() {
        for light in [false, true] {
            let full = look(&pane(Tone::Focused, HOVERED, 255), light).unwrap();
            let half = look(&pane(Tone::Focused, HOVERED, 51), light).unwrap();
            assert!((half.rim - full.rim * 0.2).abs() < 1e-5);
            assert!((half.lift - full.lift * 0.2).abs() < 1e-6);
            assert!((half.shade - full.shade * 0.2).abs() < 1e-6);
            assert!(look(&pane(Tone::Plain, 0, 0), light).is_none());
        }
    }

    #[test]
    fn light_rest_hover_press_step_toward_the_ink() {
        let rest = look(&pane(Tone::Plain, 0, 255), true).unwrap();
        let hover = look(&pane(Tone::Plain, HOVERED, 255), true).unwrap();
        let press = look(&pane(Tone::Plain, PRESSED, 255), true).unwrap();
        assert!((rest.shade - 0.065).abs() < 1e-6);
        assert!((hover.shade - 0.105).abs() < 1e-6);
        assert!((press.shade - 0.145).abs() < 1e-6);
        // Rest < hover < press, and each is a darker step than the last.
        assert!(rest.shade < hover.shade && hover.shade < press.shade);
        // No white on a plain light pane: white over frost lifts it off its column.
        assert_eq!(rest.lift, 0.0);
        assert_eq!(hover.lift, 0.0);
        assert_eq!(press.lift, 0.0);
        // The hairline: .12 at rest, .18 hovered, all in units of the base lobe
        // (rim * LINE_BASE at the default glass.rim 0.5 is the alpha).
        assert!((rest.rim * 0.05 * 2.0 * 0.5 - 0.12).abs() < 1e-5);
        assert!((hover.rim * 0.05 * 2.0 * 0.5 - 0.18).abs() < 1e-5);
        assert_eq!(press.rim, hover.rim);
    }

    #[test]
    fn light_focus_is_the_one_lift_and_takes_no_ink() {
        let plain = look(&pane(Tone::Plain, 0, 255), true).unwrap();
        for state in [0, HOVERED, PRESSED] {
            let focus = look(&pane(Tone::Focused, state, 255), true).unwrap();
            assert_eq!(focus.shade, 0.0);
            assert!(focus.lift > 0.0);
            // Lifted: brighter than a plain rest pane on the same backdrop.
            assert!(over(0.97, focus) > over(0.97, plain));
        }
        // The focused rest hairline is the cell's .18, and it is above the plain one.
        let focus = look(&pane(Tone::Focused, 0, 255), true).unwrap();
        assert!((focus.rim * 0.05 - 0.18).abs() < 1e-5);
        assert!(focus.rim > plain.rim);
    }

    #[test]
    fn light_look_darkens_its_backdrop_and_orders_rest_hover_press() {
        for backdrop in [0.93f32, 0.97, 0.99] {
            let rest = over(backdrop, look(&pane(Tone::Plain, 0, 255), true).unwrap());
            let hover = over(backdrop, look(&pane(Tone::Plain, HOVERED, 255), true).unwrap());
            let press = over(backdrop, look(&pane(Tone::Plain, PRESSED, 255), true).unwrap());
            assert!(rest < backdrop, "rest fill must darken {backdrop}");
            assert!(
                hover < rest && press < hover,
                "rest > hover > press darkness order"
            );
        }
        // An away (minimized) chip has no fill at rest: it sits on the backdrop.
        let away = over(0.97, look(&pane(Tone::Away, 0, 255), true).unwrap());
        assert_eq!(away, 0.97);
    }

    #[test]
    fn dark_is_unchanged_by_the_light_table() {
        // A dark pane's shade is zero, so the ink mix is the identity and the
        // white lift is the only thing the shader adds: a dark pane lightens.
        for (tone, state) in [(Tone::Plain, 0), (Tone::Plain, HOVERED), (Tone::Focused, PRESSED)] {
            let l = look(&pane(tone, state, 255), false).unwrap();
            assert_eq!(l.shade, 0.0);
            assert!(over(0.2, l) >= 0.2);
        }
        assert_eq!(over(0.2, look(&pane(Tone::Plain, 0, 255), false).unwrap()), 0.2);
    }

    #[test]
    fn rects_are_physical_and_clipped() {
        let p = Pane {
            x: 10,
            y: 4,
            w: 300,
            h: 20,
            ..Pane::default()
        };
        let r = pane_rect(
            &p,
            (100, 40).into(),
            (1000, 0).into(),
            smithay::utils::Scale::from(2.0),
        )
        .unwrap();
        assert_eq!((r.loc.x, r.loc.y, r.size.w, r.size.h), (1020, 8, 180, 40));
        assert_eq!(band(&p, r, 2.0), 12.0);
    }

    #[test]
    fn cells_cast_the_shell_cell_shadow() {
        // Plain and focused cells cast one at rest; minimized and latent ones
        // only when lit, as the shell's cell does.
        assert!(casts_shadow(&pane(Tone::Plain, 0, 255)));
        assert!(casts_shadow(&pane(Tone::Focused, 0, 255)));
        assert!(!casts_shadow(&pane(Tone::Away, 0, 255)));
        assert!(!casts_shadow(&pane(Tone::Latent, 0, 255)));
        assert!(casts_shadow(&pane(Tone::Away, HOVERED, 255)));
        assert!(casts_shadow(&pane(Tone::Latent, HOVERED, 255)));
        assert!(casts_shadow(&pane(Tone::Plain, HOVERED, 255)));
        // Pressed casts none, whatever the tone; so does a transparent pane.
        for tone in [Tone::Plain, Tone::Focused, Tone::Away, Tone::Latent] {
            assert!(!casts_shadow(&pane(tone, PRESSED, 255)));
            assert!(!casts_shadow(&pane(tone, HOVERED | PRESSED, 255)));
        }
        assert!(!casts_shadow(&pane(Tone::Plain, 0, 0)));
    }

    #[test]
    fn the_shadow_hugs_the_cell_and_drops_a_pixel() {
        let cell = Rectangle::<i32, Logical>::new((20, 10).into(), (80, 30).into());
        let area = shadow_area(cell, false);
        // Ten px out on the left, right and top; twelve at the bottom: two px down.
        assert_eq!((area.loc.x, area.loc.y), (10, 0));
        assert_eq!((area.size.w, area.size.h), (100, 52));
        assert_eq!(area.loc.x + area.size.w, cell.loc.x + cell.size.w + SHADOW_RANGE);
        assert_eq!(
            area.loc.y + area.size.h,
            cell.loc.y + cell.size.h + SHADOW_RANGE + SHADOW_DROP
        );
        // Nothing reaches further than the range and drop, whatever the cell.
        let tiny = Rectangle::<i32, Logical>::new((0, 0).into(), (1, 1).into());
        let a = shadow_area(tiny, false);
        assert!(a.loc.x >= -SHADOW_RANGE && a.loc.y >= -SHADOW_RANGE);
        assert_eq!(a.size.w - tiny.size.w, 2 * SHADOW_RANGE);
        assert_eq!(a.size.h - tiny.size.h, 2 * SHADOW_RANGE + SHADOW_DROP);
        assert_eq!(shadow_params(8.0, false), [10.0, 8.0, 2.0]);
        assert_eq!(shadow_params(8.0, true), [26.0, 8.0, 6.0]);
        let l = shadow_area(cell, true);
        assert_eq!((l.size.w, l.size.h), (80 + 52, 30 + 52 + 6));
    }

    #[test]
    fn light_casts_warm_ink_and_dark_casts_black() {
        // The colour is the window shadow's, passed in by the caller.
        let light = ec_abyss_config::Appearance {
            scheme: ec_theme::Scheme::Light,
            ..Default::default()
        };
        let [r, g, b] = light.shadow_rgb();
        assert!(r > g && g > b && r < 0.3, "{:?}", [r, g, b]);
        assert_eq!(ec_abyss_config::Appearance::default().shadow_rgb(), [0.0; 3]);
    }

    #[test]
    fn stacked_glass_keeps_the_rim_and_thins_the_smoke() {
        for light in [false, true] {
            let p = pane(Tone::Plain, 0, 255);
            let flat = look_on(&p, light, false).unwrap();
            assert_eq!(flat, look(&p, light).unwrap());
            assert_eq!(flat.smoke, 1.0);
            let st = look_on(&p, light, true).unwrap();
            assert!(st.smoke < 0.6 && st.smoke > 0.0, "weaker, not gone");
            assert!(st.rim > flat.rim, "the rim separates the two layers");
            assert_eq!(st.shade, flat.shade);
            assert_eq!(st.lift > flat.lift, !light, "white lift on dark only");
        }
    }

    #[test]
    fn stacked_look_follows_alpha_and_never_draws_latent_panes() {
        let half = pane(Tone::Plain, 0, 128);
        let a = look_on(&half, false, true).unwrap();
        let full = look_on(&pane(Tone::Plain, 0, 255), false, true).unwrap();
        assert!(a.lift < full.lift && a.lift > 0.0);
        assert_eq!(look_on(&pane(Tone::Latent, 0, 255), false, true), None);
        assert_eq!(look_on(&pane(Tone::Plain, 0, 0), false, true), None);
    }

    #[test]
    fn a_wide_bezel_opts_a_big_pane_into_a_lens_sheet() {
        let big = |bezel: u32| Pane {
            w: 1500,
            h: 1000,
            bezel,
            ..Pane::default()
        };
        assert!((lens_scale(&big(0)) - LENS_FLOOR).abs() < 1e-3);
        assert!((lens_scale(&big(SHEET_LENS_BEZEL - 1)) - LENS_FLOOR).abs() < 1e-3);
        assert!((lens_scale(&big(SHEET_LENS_BEZEL)) - SHEET_LENS_FLOOR).abs() < 1e-3);
    }

    #[test]
    fn big_panes_are_barely_lensed_and_small_ones_keep_theirs() {
        let sized = |w: i32, h: i32| Pane {
            w,
            h,
            ..Pane::default()
        };
        // The largest bend any pane gets is the 4 px cap times this share.
        let px = |p: &Pane| 4.0 * lens_scale(p);
        assert!(px(&sized(32, 32)) > 3.5, "a key cap keeps its lens");
        assert!(px(&sized(300, 36)) > 3.2, "a row is as tall as a control");
        assert!(px(&sized(120, 100)) < 1.4, "a toast card is bent about a pixel");
        assert!(px(&sized(540, 374)) <= 0.7, "a sheet is bent under a pixel");
        assert!(px(&sized(4000, 3000)) >= 4.0 * LENS_FLOOR - 1e-4);
        // Smooth and non-increasing in size.
        let mut last = f32::MAX;
        for s in 1..800 {
            let v = lens_scale(&sized(s, s));
            assert!(v <= last + 1e-6);
            last = v;
        }
    }

    /// A plain, drawn box at (x, y) of size w x h.
    fn boxed(x: i32, y: i32, w: i32, h: i32) -> Pane {
        Pane {
            x,
            y,
            w,
            h,
            ..pane(Tone::Plain, 0, 255)
        }
    }

    fn join(a: u8, b: u8, radius: u32) -> Join {
        Join { a, b, radius }
    }

    fn shapes_of(panes: &[Pane], joins: &[Join]) -> Shapes {
        let mut out = Shapes::default();
        find_shapes(panes, joins, false, |_| true, &mut out);
        out
    }

    #[test]
    fn a_chain_is_one_shape_in_attachment_order() {
        // Three boxes in a row, each touching the next (shared edges).
        let panes = [boxed(0, 0, 10, 10), boxed(10, 0, 10, 10), boxed(20, 0, 10, 10)];
        let out = shapes_of(&panes, &[join(1, 2, 8), join(0, 1, 4)]);
        assert_eq!(out.list.len(), 1);
        let shape = out.list[0];
        assert_eq!(shape.members(), &[0, 1, 2]);
        // The fillet is the radius of the join each member was reached by.
        assert_eq!(&shape.fillet[..3], &[0, 4, 8]);
        assert_eq!(out.of[0], 0);
        assert_eq!(out.of[2], 0);
        assert_eq!(out.of[3], ALONE);
    }

    #[test]
    fn a_cycle_is_one_shape_with_each_member_once() {
        let panes = [boxed(0, 0, 10, 10), boxed(10, 0, 10, 10), boxed(0, 10, 10, 10)];
        let out = shapes_of(&panes, &[join(0, 1, 8), join(1, 2, 8), join(2, 0, 8)]);
        assert_eq!(out.list.len(), 1);
        assert_eq!(out.list[0].len, 3);
        let mut m = out.list[0].members().to_vec();
        m.sort_unstable();
        assert_eq!(m, vec![0, 1, 2]);
    }

    #[test]
    fn panes_that_do_not_touch_are_not_joined() {
        let panes = [boxed(0, 0, 10, 10), boxed(11, 0, 10, 10)];
        let out = shapes_of(&panes, &[join(0, 1, 8)]);
        assert!(out.list.is_empty());
        assert_eq!(out.of[0], ALONE);
        assert_eq!(out.of[1], ALONE);
    }

    #[test]
    fn touching_at_a_corner_counts() {
        let panes = [boxed(0, 0, 10, 10), boxed(10, 10, 10, 10)];
        let out = shapes_of(&panes, &[join(0, 1, 8)]);
        assert_eq!(out.list.len(), 1);
    }

    #[test]
    fn duplicate_self_and_out_of_range_joins_are_harmless() {
        let panes = [boxed(0, 0, 10, 10), boxed(10, 0, 10, 10)];
        let joins = [join(0, 1, 8), join(1, 0, 8), join(0, 0, 8), join(0, 9, 8)];
        let out = shapes_of(&panes, &joins);
        assert_eq!(out.list.len(), 1);
        assert_eq!(out.list[0].members(), &[0, 1]);
    }

    #[test]
    fn an_undrawn_pane_breaks_the_chain() {
        let panes = [boxed(0, 0, 10, 10), boxed(10, 0, 10, 10), boxed(20, 0, 10, 10)];
        let mut out = Shapes::default();
        find_shapes(
            &panes,
            &[join(0, 1, 8), join(1, 2, 8)],
            false,
            |i| i != 1,
            &mut out,
        );
        assert!(out.list.is_empty());
    }

    #[test]
    fn a_card_cut_by_the_surface_or_the_clip_is_still_a_cell_of_its_panel() {
        // The drawer: a panel ending at the surface's bottom edge, a full card
        // on it and one scrolled half out past the edge.
        let surface = Size::<i32, Logical>::from((300, 200));
        let cut = Some(Cut { surface, clip: None });
        let panel = boxed(0, 0, 300, 200);
        let whole = boxed(10, 20, 100, 100);
        let peeked = boxed(10, 150, 100, 100);
        let set = [panel, whole, peeked];
        assert_eq!(cell_parent_cut(&set, 1, cut), Some(0));
        assert_eq!(cell_parent_cut(&set, 2, cut), Some(0), "judged on the part drawn");
        assert_eq!(cell_parent(&set, 2), None, "judged whole it would stick out");
        // A card that sticks out sideways past the panel but inside the
        // surface is still no cell.
        let narrow = boxed(0, 0, 200, 200);
        let wide = boxed(150, 20, 100, 100);
        assert_eq!(cell_parent_cut(&[narrow, wide], 1, cut), None);
        // The same under `set_clip`: only a `CLIPPED` pane is cut by it.
        let big = Size::<i32, Logical>::from((300, 400));
        let clip = Rectangle::<i32, Logical>::new((0, 0).into(), (300, 200).into());
        let cut = Some(Cut {
            surface: big,
            clip: Some(clip),
        });
        let clipped = Pane {
            state: CLIPPED,
            ..peeked
        };
        assert_eq!(cell_parent_cut(&[panel, clipped], 1, cut), Some(0));
        assert_eq!(cell_parent_cut(&[panel, peeked], 1, cut), None);
        // A card wholly outside what is drawn is nothing, so no cell either.
        let gone = boxed(10, 400, 100, 100);
        assert_eq!(
            cell_parent_cut(&[panel, gone], 1, Some(Cut { surface, clip: None })),
            None
        );
    }

    #[test]
    fn a_clipped_pane_is_not_joined() {
        let panes = [
            boxed(0, 0, 10, 10),
            Pane {
                state: CLIPPED,
                ..boxed(10, 0, 10, 10)
            },
        ];
        let mut out = Shapes::default();
        find_shapes(&panes, &[join(0, 1, 8)], true, |_| true, &mut out);
        assert!(out.list.is_empty());
        // Without a clip in force the same state is an ordinary pane.
        find_shapes(&panes, &[join(0, 1, 8)], false, |_| true, &mut out);
        assert_eq!(out.list.len(), 1);
    }

    #[test]
    fn a_zero_area_pane_is_not_joined() {
        let panes = [boxed(0, 0, 10, 10), boxed(10, 0, 0, 10)];
        let out = shapes_of(&panes, &[join(0, 1, 8)]);
        assert!(out.list.is_empty());
    }

    #[test]
    fn seventeen_members_keep_the_lowest_sixteen() {
        let panes: Vec<Pane> = (0..17).map(|i| boxed(i * 10, 0, 10, 10)).collect();
        let joins: Vec<Join> = (0..16).map(|i| join(i, i + 1, 8)).collect();
        let out = shapes_of(&panes, &joins);
        assert_eq!(out.list.len(), 1);
        assert_eq!(out.list[0].len, MAX_SHAPE_PANES);
        let expect: Vec<u8> = (0..16).collect();
        assert_eq!(out.list[0].members(), expect.as_slice());
        assert_eq!(out.of[15], 0);
        assert_eq!(out.of[16], ALONE);
    }

    #[test]
    fn find_shapes_reuses_its_output() {
        let panes = [boxed(0, 0, 10, 10), boxed(10, 0, 10, 10)];
        let mut out = Shapes::default();
        find_shapes(&panes, &[join(0, 1, 8)], false, |_| true, &mut out);
        find_shapes(&panes, &[], false, |_| true, &mut out);
        assert!(out.list.is_empty());
        assert_eq!(out.of[0], ALONE);
    }

    /// The pill and drawer of the headless probe (gl px): the pill across the
    /// top, the drawer hanging from its bottom-right, touching it.
    fn pill_and_drawer(fillet: f32) -> [MemberBox; 2] {
        [
            ([40.0, 40.0, 300.0, 40.0], 12.0, 0.0),
            ([290.0, 80.0, 50.0, 160.0], 12.0, fillet),
        ]
    }

    #[test]
    fn a_zero_fillet_is_the_plain_union() {
        let [a, b] = pill_and_drawer(0.0);
        for &p in &[(287.0, 83.0), (300.0, 100.0), (5.0, 5.0), (330.0, 230.0)] {
            let plain = box_arc(a.0, a.1, p).0.min(box_arc(b.0, b.1, p).0);
            assert_eq!(joined_distance(&[a, b], p), plain, "at {p:?}");
        }
    }

    #[test]
    fn far_from_the_join_the_union_is_the_plain_minimum() {
        // Far from both boxes the two distances differ by more than the fillet,
        // so the bite is zero and the joined distance is the plain minimum.
        let [a, b] = pill_and_drawer(16.0);
        for &p in &[(5.0, 5.0), (400.0, 20.0), (20.0, 300.0)] {
            let da = box_arc(a.0, a.1, p).0;
            let db = box_arc(b.0, b.1, p).0;
            assert!((da - db).abs() >= 16.0, "probe {p:?} is near the join");
            assert_eq!(joined_distance(&[a, b], p), da.min(db), "at {p:?}");
        }
    }

    #[test]
    fn the_inside_corner_fills_outside_both_boxes() {
        // The fillet puts glass in the concave corner: somewhere outside both
        // boxes the joined distance is negative (inside the shape), where the
        // plain union is positive. Search the corner's neighbourhood.
        let [a, b] = pill_and_drawer(16.0);
        let mut found = 0;
        let mut y = 80.0;
        while y <= 92.0 {
            let mut x = 284.0;
            while x <= 296.0 {
                let p = (x, y);
                let ua = box_arc(a.0, a.1, p).0;
                let ub = box_arc(b.0, b.1, p).0;
                let j = joined_distance(&[a, b], p);
                if ua > 0.0 && ub > 0.0 && j < 0.0 {
                    found += 1;
                }
                // The bite only ever lowers the union.
                assert!(j <= ua.min(ub) + 1e-4, "at {p:?}");
                x += 0.5;
            }
            y += 0.5;
        }
        assert!(found > 0, "no concave-corner point is inside the joined shape");
    }

    /// The bar over its tucked drawer panel (gl px, as the live bar lays it
    /// out): the pill is the capsule across the top; the panel starts
    /// half-way down it, so the panel's top edge is inside the pill.
    fn tucked_bar() -> [MemberBox; 2] {
        [
            ([0.0, 0.0, 2880.0, 56.0], 28.0, 0.0),
            ([1537.0, 28.0, 420.0, 400.0], 28.0, 61.0),
        ]
    }

    #[test]
    fn the_bars_top_edge_over_a_tucked_panel_keeps_the_pills_own_distance() {
        let [pill, panel] = tucked_bar();
        // Across the panel's span and the ramp either side of it, a little
        // above and inside the edge: no bite, the pill's distance exactly.
        let mut x = 1480.0;
        while x <= 2010.0 {
            for &y in &[-6.0f32, -2.0, 0.0, 3.0, 8.0] {
                let own = box_arc(pill.0, pill.1, (x, y)).0;
                let j = joined_distance(&[pill, panel], (x, y));
                assert!((j - own).abs() < 0.2, "at ({x}, {y}): {j} vs the pill's {own}");
            }
            x += 7.0;
        }
    }

    #[test]
    fn the_concave_corner_still_gets_its_full_bite() {
        let [pill, panel] = tucked_bar();
        // Just under the pill, beside the panel's left wall: the fillet.
        let p = (1537.0 - 6.0, 56.0 + 4.0);
        let plain = box_arc(pill.0, pill.1, p).0.min(box_arc(panel.0, panel.1, p).0);
        let j = joined_distance(&[pill, panel], p);
        assert!(plain > 0.0 && j < plain - 3.0, "bite {plain} -> {j}");
    }

    #[test]
    fn the_members_look_does_not_ease_in_over_a_tucked_panel() {
        // Above the panel the pill is the nearer member: the panel's share is
        // zero, though the two distances differ by less than the fillet.
        let (a, b) = ((0.0, 0.0, (0.0, -1.0)), (14.0, 0.0, (0.0, -1.0)));
        let w = member_blend(a.0 - b.0, 61.0 * fillet_across(a.2, b.2));
        assert_eq!(w, 0.0);
        // At the concave corner the same distances do ease in.
        let w = member_blend(a.0 - b.0, 61.0 * fillet_across((0.0, 1.0), (1.0, 0.0)));
        assert!(w > 0.0 && w < 0.5, "{w}");
    }

    #[test]
    fn the_fillet_gate_is_open_across_and_shut_along() {
        assert_eq!(fillet_across((0.0, 1.0), (1.0, 0.0)), 1.0);
        assert_eq!(fillet_across((0.0, -1.0), (0.0, -1.0)), 0.0);
        let mut last = 0.0;
        for i in 0..=20 {
            let a = i as f32 * std::f32::consts::FRAC_PI_2 / 20.0;
            let g = fillet_across((0.0, 1.0), (a.sin(), a.cos()));
            assert!(g >= last - 1e-6, "opens as the outlines turn across");
            last = g;
        }
    }

    #[test]
    fn the_smooth_min_is_symmetric_at_one_fillet() {
        // The fillet belongs to the member joined in, so the order matters only
        // through it: with one fillet on both, swapping the members changes nothing.
        let [a, _] = pill_and_drawer(16.0);
        let b = ([290.0, 80.0, 50.0, 160.0], 12.0, 16.0);
        let a = (a.0, a.1, 16.0);
        for &p in &[(287.0, 83.0), (292.0, 86.0), (330.0, 200.0), (5.0, 60.0)] {
            let ab = joined_distance(&[a, b], p);
            let ba = joined_distance(&[b, a], p);
            assert!((ab - ba).abs() < 1e-4, "at {p:?}: {ab} vs {ba}");
        }
    }
}
