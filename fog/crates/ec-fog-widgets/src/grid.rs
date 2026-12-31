// SPDX-License-Identifier: AGPL-3.0-only

//! Tile geometry for the grid view (FOG §UI and navigation, Views: Grid).
//!
//! Items sit left to right, row by row, in reading order: item `i` is in row
//! `i / cols`, column `i % cols`. Every tile is the same size; the columns
//! are what the width holds ([`Grid::columns`]), so the grid reflows as the
//! window changes width and the tile never stretches.
//!
//! The grid is pure arithmetic on content coordinates (y = 0 at the first
//! row, x = 0 at the left edge, the padding included), so the same numbers
//! drive the virtual list that draws it ([`crate::virtual_list::Tiles`]), the
//! rubber band that selects in it ([`Items`]) and the keyboard. Hit tests
//! are exact: a point in the gap between two tiles is ground, not a tile.

use std::ops::Range;

use iced::{Point, Rectangle, Size};

use crate::rubber::{Covered, Items};

/// `v > 0`, false for NaN. (Written as a predicate so the NaN guards read as
/// "not positive", which is what they mean.)
fn positive(v: f32) -> bool {
    matches!(v.partial_cmp(&0.0), Some(std::cmp::Ordering::Greater))
}

/// `a > b`, false when either is NaN.
fn after(a: f32, b: f32) -> bool {
    matches!(a.partial_cmp(&b), Some(std::cmp::Ordering::Greater))
}

/// A grid of `len` equal tiles, `cols` to a row.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub len: usize,
    pub cols: usize,
    pub tile: Size,
    /// Between tiles, both across and down.
    pub gap: f32,
    /// Left margin of the first column.
    pub pad: f32,
    /// The scrollbar's width at the right edge: a press there is not ground.
    pub gutter: f32,
}

impl Grid {
    /// How many tiles of width `tile_w` (with `gap` between and `pad` at both
    /// ends) fit in `width`. Never fewer than one, so a narrow pane still
    /// shows its items one to a row. A width that is not finite is one
    /// column.
    pub fn columns(width: f32, tile_w: f32, gap: f32, pad: f32) -> usize {
        if !width.is_finite() || !positive(tile_w) || gap < 0.0 || pad < 0.0 {
            return 1;
        }
        let avail = width - 2.0 * pad + gap;
        if avail < tile_w + gap {
            return 1;
        }
        // `as usize` saturates; a pathological width is still a usize.
        ((avail / (tile_w + gap)).floor() as usize).max(1)
    }

    /// Rows needed for `len` items at `cols` to a row.
    pub fn rows_for(len: usize, cols: usize) -> usize {
        len.div_ceil(cols.max(1))
    }

    /// Height of one row: a tile and the gap under it.
    pub fn row_h(&self) -> f32 {
        self.tile.height + self.gap
    }

    /// Number of rows.
    pub fn rows(&self) -> usize {
        Self::rows_for(self.len, self.cols)
    }

    /// The whole content's height: every row, its gap included.
    pub fn content_h(&self) -> f32 {
        self.rows() as f32 * self.row_h()
    }

    /// The items of row `row`, clipped to the list.
    pub fn row_items(&self, row: usize) -> Range<usize> {
        let cols = self.cols.max(1);
        let start = row.saturating_mul(cols).min(self.len);
        let end = start.saturating_add(cols).min(self.len);
        start..end
    }

    /// The row an item sits in, and so the row to scroll to for it.
    pub fn row_of(&self, item: usize) -> usize {
        item / self.cols.max(1)
    }

    /// The rectangle of item `i`, in content coordinates.
    pub fn cell(&self, i: usize) -> Rectangle {
        let cols = self.cols.max(1);
        let (col, row) = (i % cols, i / cols);
        Rectangle::new(
            Point::new(
                self.pad + col as f32 * (self.tile.width + self.gap),
                row as f32 * self.row_h(),
            ),
            self.tile,
        )
    }

    /// The items whose rows meet the vertical span `top..top + height`:
    /// what a viewport at that offset shows. Whole rows, so an item partly
    /// on screen is included.
    pub fn items_in(&self, top: f32, height: f32) -> Range<usize> {
        let row_h = self.row_h();
        if self.len == 0 || !positive(row_h) || !positive(height) || top.is_nan() {
            return 0..0;
        }
        let rows = self.rows();
        let first = ((top.max(0.0) / row_h).floor() as usize).min(rows);
        let last = (((top.max(0.0) + height) / row_h).ceil() as usize).min(rows);
        if last <= first {
            return 0..0;
        }
        self.row_items(first).start..self.row_items(last - 1).end
    }

    /// The tile under `p`, if the point is on one (not in a gap).
    pub fn item_at(&self, p: Point) -> Option<usize> {
        if p.x.is_nan() || p.y.is_nan() || p.x < 0.0 || p.y < 0.0 {
            return None;
        }
        let x = p.x - self.pad;
        if x < 0.0 {
            return None;
        }
        let stride_x = self.tile.width + self.gap;
        let stride_y = self.row_h();
        if !positive(stride_x) || !positive(stride_y) {
            return None;
        }
        let col = (x / stride_x).floor() as usize;
        let row = (p.y / stride_y).floor() as usize;
        if col >= self.cols.max(1) || x - col as f32 * stride_x >= self.tile.width {
            return None;
        }
        if p.y - row as f32 * stride_y >= self.tile.height {
            return None;
        }
        let i = row.saturating_mul(self.cols.max(1)).saturating_add(col);
        (i < self.len).then_some(i)
    }
}

impl Items for Grid {
    /// One run per row the band crosses: the cells of that row the band
    /// overlaps, adjacent rows' runs merged. Overlap is strict, so a band
    /// that only touches a tile's edge does not cover it.
    fn covered(&self, band: Rectangle) -> Covered {
        let mut runs: Covered = Vec::new();
        if self.len == 0 || band.width.is_nan() || band.height.is_nan() {
            return runs;
        }
        let (bx0, bx1) = (band.x, band.x + band.width);
        let (by0, by1) = (band.y, band.y + band.height);
        if !after(bx1, bx0) || !after(by1, by0) {
            return runs;
        }
        let cols = self.cols.max(1);
        let stride_x = self.tile.width + self.gap;
        let row_h = self.row_h();
        if !positive(stride_x) || !positive(row_h) {
            return runs;
        }
        // Columns the band overlaps: a contiguous range, found once per band.
        let hit_x = |c: usize| {
            let l = self.pad + c as f32 * stride_x;
            l < bx1 && l + self.tile.width > bx0
        };
        let mut first_col = None;
        let mut last_col = 0;
        for c in 0..cols {
            if hit_x(c) {
                if first_col.is_none() {
                    first_col = Some(c);
                }
                last_col = c;
            }
        }
        let Some(first_col) = first_col else {
            return runs;
        };
        // Rows the band overlaps, with a row of slack either side for float
        // rounding; each is then checked exactly.
        let rows = self.rows();
        let r0 = ((by0 / row_h).floor().max(0.0) as usize)
            .saturating_sub(1)
            .min(rows);
        let r1 = ((by1 / row_h).ceil() as usize + 1).min(rows);
        for row in r0..r1 {
            let top = row as f32 * row_h;
            if !(top < by1 && top + self.tile.height > by0) {
                continue;
            }
            let base = row * cols;
            let start = (base + first_col).min(self.len);
            let end = (base + last_col + 1).min(self.len);
            if start >= end {
                continue;
            }
            match runs.last_mut() {
                Some(prev) if prev.end == start => prev.end = end,
                _ => runs.push(start..end),
            }
        }
        runs
    }

    fn item_at(&self, p: Point) -> Option<usize> {
        Grid::item_at(self, p)
    }

    /// The tile is the handle, so a press on it drags it. The scrollbar is
    /// passed on too. Between the tiles is ground.
    fn handle_at(&self, p: Point, width: f32) -> bool {
        p.x >= width - self.gutter || Grid::item_at(self, p).is_some()
    }
}

/// The items of `runs`, in order, as indices.
pub fn indices(runs: &[Range<usize>]) -> impl Iterator<Item = usize> + '_ {
    runs.iter().flat_map(|r| r.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TW: f32 = 100.0;
    const TH: f32 = 80.0;
    const GAP: f32 = 10.0;

    fn grid(len: usize, cols: usize) -> Grid {
        Grid {
            len,
            cols,
            tile: Size::new(TW, TH),
            gap: GAP,
            pad: 0.0,
            gutter: 0.0,
        }
    }

    #[test]
    fn columns_are_what_the_width_holds_and_never_zero() {
        // Three tiles and two gaps: 3*100 + 2*10 = 320.
        assert_eq!(Grid::columns(320.0, TW, GAP, 0.0), 3);
        assert_eq!(Grid::columns(319.0, TW, GAP, 0.0), 2);
        // Padding comes off both ends: 340 - 20 = 320 holds three.
        assert_eq!(Grid::columns(340.0, TW, GAP, 10.0), 3);
        // Narrower than one tile: one column, not none.
        assert_eq!(Grid::columns(20.0, TW, GAP, 0.0), 1);
        assert_eq!(Grid::columns(0.0, TW, GAP, 0.0), 1);
        // Degenerate input.
        assert_eq!(Grid::columns(f32::NAN, TW, GAP, 0.0), 1);
        assert_eq!(Grid::columns(f32::INFINITY, TW, GAP, 0.0), 1);
        assert_eq!(Grid::columns(500.0, 0.0, GAP, 0.0), 1);
    }

    #[test]
    fn rows_and_items_per_row() {
        let g = grid(10, 4);
        assert_eq!(g.rows(), 3);
        assert_eq!(g.row_items(0), 0..4);
        assert_eq!(g.row_items(2), 8..10);
        assert_eq!(g.row_items(3), 10..10);
        assert_eq!(g.row_of(9), 2);
        assert_eq!(g.content_h(), 3.0 * (TH + GAP));
        assert_eq!(grid(0, 4).rows(), 0);
    }

    #[test]
    fn cells_sit_on_the_stride() {
        let g = Grid {
            pad: 14.0,
            ..grid(10, 3)
        };
        assert_eq!(g.cell(0).x, 14.0);
        assert_eq!(g.cell(1).x, 14.0 + TW + GAP);
        assert_eq!(g.cell(3).y, TH + GAP);
        assert_eq!(g.cell(3).x, 14.0);
    }

    #[test]
    fn hit_test_is_the_tile_not_the_gap() {
        let g = grid(10, 3);
        assert_eq!(g.item_at(Point::new(5.0, 5.0)), Some(0));
        assert_eq!(g.item_at(Point::new(TW - 1.0, TH - 1.0)), Some(0));
        // In the gap between columns 0 and 1: ground.
        assert_eq!(g.item_at(Point::new(TW + 5.0, 5.0)), None);
        // In the gap under row 0: ground.
        assert_eq!(g.item_at(Point::new(5.0, TH + 2.0)), None);
        assert_eq!(
            g.item_at(Point::new(TW + GAP + 5.0, TH + GAP + 5.0)),
            Some(4)
        );
        // Row 3 of a 10-item, 3-column grid is item 9 only in column 0.
        assert_eq!(g.item_at(Point::new(5.0, 3.0 * (TH + GAP) + 5.0)), Some(9));
        assert_eq!(
            g.item_at(Point::new(TW + GAP + 5.0, 3.0 * (TH + GAP) + 5.0)),
            None
        );
        assert_eq!(g.item_at(Point::new(-1.0, 5.0)), None);
        assert_eq!(g.item_at(Point::new(f32::NAN, 5.0)), None);
    }

    #[test]
    fn band_over_one_row_covers_a_run_of_cells() {
        let g = grid(10, 3);
        // From the left edge of cell 0 to the right side of cell 1.
        let band = Rectangle::new(Point::new(1.0, 1.0), Size::new(TW + 20.0, 10.0));
        assert_eq!(g.covered(band), vec![0..2]);
        // Only the gap between two tiles: nothing.
        let gap = Rectangle::new(Point::new(TW + 2.0, 1.0), Size::new(GAP - 4.0, 10.0));
        assert!(g.covered(gap).is_empty());
    }

    #[test]
    fn band_across_rows_is_one_run_per_row_and_merges_full_rows() {
        let g = grid(10, 3);
        // Covers cell 1 in row 0 and cell 4 in row 1 (column 1 both times).
        let band = Rectangle::new(Point::new(TW + 5.0, 5.0), Size::new(10.0, TH + GAP + 10.0));
        assert_eq!(g.covered(band), vec![1..2, 4..5]);
        // Rows 0 and 1 wholly: adjacent runs merge into one.
        let whole = Rectangle::new(Point::new(0.0, 0.0), Size::new(400.0, 2.0 * (TH + GAP)));
        assert_eq!(g.covered(whole), vec![0..6]);
    }

    #[test]
    fn partial_last_row_is_clipped_to_the_list() {
        let g = grid(10, 3);
        let band = Rectangle::new(Point::new(0.0, 0.0), Size::new(400.0, 5000.0));
        assert_eq!(g.covered(band), vec![0..10]);
        let last = Rectangle::new(
            Point::new(0.0, 3.0 * (TH + GAP) - 2.0),
            Size::new(400.0, 40.0),
        );
        assert_eq!(g.covered(last), vec![9..10]);
    }

    #[test]
    fn covered_matches_a_brute_force_check_of_every_cell() {
        let g = grid(23, 4);
        let bands = [
            Rectangle::new(Point::new(3.0, 3.0), Size::new(250.0, 190.0)),
            Rectangle::new(Point::new(90.0, 85.0), Size::new(30.0, 200.0)),
            Rectangle::new(Point::new(-50.0, -50.0), Size::new(20.0, 20.0)),
            Rectangle::new(Point::new(120.0, 300.0), Size::new(500.0, 40.0)),
        ];
        for band in bands {
            let mut expect = Vec::new();
            for i in 0..g.len {
                let c = g.cell(i);
                let meets = c.x < band.x + band.width
                    && c.x + c.width > band.x
                    && c.y < band.y + band.height
                    && c.y + c.height > band.y;
                if meets {
                    expect.push(i);
                }
            }
            let got: Vec<usize> = indices(&g.covered(band)).collect();
            assert_eq!(got, expect, "band {band:?}");
        }
    }

    #[test]
    fn items_in_a_viewport_are_whole_rows() {
        let g = grid(100, 4);
        let row = TH + GAP;
        // A viewport showing rows 2 and 3, offset exactly on row 2.
        assert_eq!(g.items_in(2.0 * row, 2.0 * row - 1.0), 8..16);
        // Partly on screen counts: rows 0..=1 for a viewport of 1.5 rows.
        assert_eq!(g.items_in(0.0, 1.5 * row), 0..8);
        // Past the end clamps; an empty list shows nothing.
        assert_eq!(g.items_in(1e9, 500.0), 0..0);
        assert_eq!(grid(0, 4).items_in(0.0, 500.0), 0..0);
    }

    #[test]
    fn handle_is_the_tile_and_the_scrollbar() {
        let g = Grid {
            gutter: 10.0,
            ..grid(10, 3)
        };
        assert!(g.handle_at(Point::new(5.0, 5.0), 320.0));
        assert!(!g.handle_at(Point::new(TW + 5.0, 5.0), 320.0));
        assert!(g.handle_at(Point::new(315.0, 5.0), 320.0));
    }
}
