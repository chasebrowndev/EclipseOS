// SPDX-License-Identifier: AGPL-3.0-only
//! Geometry specific to the portal dialogs.
//!
//! Colours, radii, type sizes and the shared spacing all come from
//! `ec_ui::tokens`. What is here is only the size of a dialog window and of
//! the few objects only these panes have (a source tile, its thumbnail), kept
//! in one place so no view carries a literal. If a second crate ever needs
//! one, it moves to `ec_ui::tokens`.

use ec_ui::tokens::space;

/// A dialog window, logical px. Fixed, so abyss floats it without a rule,
/// like `ec-secret-prompt`; the content centres in a larger tile and scrolls
/// in a smaller one. The heights are matched to the content.
pub const SHEET_W: f32 = 392.0;
pub const SHEET_H: f32 = 264.0;
pub const EMAIL_H: f32 = 290.0;
pub const ACCOUNT_H: f32 = 340.0;
pub const SHOT_W: f32 = 520.0;
pub const SHOT_H: f32 = 368.0;
pub const COLOR_W: f32 = 520.0;
pub const COLOR_H: f32 = 388.0;

/// Tiles per row in the source grid, one tile's width and a window tile's
/// height.
pub const GRID_COLS: usize = 3;
pub const TILE_W: f32 = 200.0;
/// Rows of tiles the chooser opens tall enough for; more scroll.
const GRID_ROWS: usize = 2;
const TILE_H: f32 = 164.0;
/// The chooser without its tiles, and what its tabs and its buttons' row
/// (audio, multi-select) add.
const CHOOSER_H: f32 = 228.0;
const TABS_H: f32 = 44.0;
const EXTRA_H: f32 = 42.0;

fn shown_rows(n: usize) -> usize {
    n.div_ceil(GRID_COLS).clamp(1, GRID_ROWS)
}

fn grid_h(rows: usize) -> f32 {
    rows as f32 * TILE_H + (rows - 1) as f32 * space::GRID_GAP
}

/// The height every tab's grid is given when there are tabs, so switching
/// does not move the tabs or the buttons. `None` for more rows than the
/// window opens with, which scroll.
pub fn tab_area_h(n: usize) -> Option<f32> {
    (n <= GRID_COLS * GRID_ROWS).then(|| grid_h(shown_rows(n)))
}

/// The chooser window for `n` tiles in its fullest tab.
pub fn chooser_size(n: usize, tabs: bool, extra: bool) -> (f32, f32) {
    let cols = n.clamp(1, GRID_COLS);
    let rows = shown_rows(n);
    let grid_w = cols as f32 * TILE_W + (cols - 1) as f32 * space::GRID_GAP;
    let h = CHOOSER_H
        + grid_h(rows)
        + if tabs { TABS_H } else { 0.0 }
        + if extra { EXTRA_H } else { 0.0 };
    ((grid_w + 2.0 * space::PANE_X).max(SHEET_W), h)
}

/// A tile's thumbnail well.
pub const THUMB_H: f32 = 108.0;
/// Padding inside a tile, around the well and the caption.
pub const TILE_PAD: f32 = 8.0;
/// Between a tile's well and its caption lines.
pub const TILE_GAP: f32 = 8.0;
/// The dot that says a tile is picked, besides its colour.
pub const DOT: f32 = 8.0;

/// The placeholder monitor and window drawn in a thumbnail well.
pub const GLYPH_SCREEN_H: f32 = 40.0;
/// Default and clamp for a placeholder screen's width over height.
pub const GLYPH_ASPECT: f32 = 16.0 / 10.0;
pub const GLYPH_ASPECT_MIN: f32 = 1.2;
pub const GLYPH_ASPECT_MAX: f32 = 2.4;
pub const GLYPH_WINDOW_W: f32 = 64.0;
pub const GLYPH_WINDOW_H: f32 = 44.0;
/// Body lines in the placeholder window.
pub const GLYPH_LINE_H: f32 = 3.0;
pub const GLYPH_LINE_GAP: f32 = 4.0;
pub const GLYPH_BAR_H: f32 = 5.0;
pub const GLYPH_STROKE: f32 = 1.5;
/// Air between the screen outline and the region drawn in it.
/// The region drawn inside the screen outline, as a fraction of it.
pub const GLYPH_REGION: f32 = 0.5;
pub const GLYPH_INSET: f32 = 6.0;

/// A screenshot mode card's well.
pub const MODE_WELL_H: f32 = 96.0;

/// The colour pane's live swatch.
pub const SWATCH_H: f32 = 88.0;
/// The hex field and swatch column.
pub const HEX_W: f32 = 160.0;

/// The most characters of requester-supplied text a dialog will lay out.
pub const MAX_NAME: usize = 28;
pub const MAX_DETAIL: usize = 280;
pub const MAX_TITLE: usize = 80;
pub const MAX_ADDRESS: usize = 44;
/// Addresses listed before "and N more".
pub const MAX_ADDRESSES: usize = 4;
/// Longest window title or output name in a tile caption.
pub const MAX_CAPTION: usize = 22;
