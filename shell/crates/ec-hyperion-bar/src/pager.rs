// SPDX-License-Identifier: AGPL-3.0-only
//! The pager as the desktop grid under `mode "de"` (COMP-05 §7.1): the pure
//! half.
//!
//! `get_desktop_grid` says how many `rows` × `columns` of desktops there are
//! and which is active on each output. Desktops are numbered row-major from 1,
//! and that number is what `switch_workspace` takes. Tiles that fit one line keep
//! the pager's full square size whatever the grid's rows; only when the drawn
//! desktops wrap onto more lines are those lines packed as narrower, shorter
//! tiles into the height of one task chip, so the pill never grows.
//!
//! [`Grid`] is the one place the geometry lives: the view lays tiles out from
//! it and [`Grid::index_at`] reads the same numbers back, so what is drawn
//! and what is hit cannot disagree.
//!
//! The bar does not draw every desktop. [`shown`] picks the occupied ones and
//! the active one of this bar's output; [`Grid::size_shown`] is the width the
//! bar reserves for those survivors, and `slot_rect` places them, wrapping at
//! `columns`, so the drawn pager and the room the task strip is given agree.

use ec_ui::tokens::bar;

/// The desktops a bar draws from its grid: `active` (the one its output is on)
/// and every desktop `occupied` reports, in number order. Empty desktops that
/// are not active are left out; they are reached by the wheel or the keyboard,
/// and the grid is a pager, not a ruler of ten.
pub fn shown(count: usize, active: Option<usize>, occupied: impl Fn(usize) -> bool) -> Vec<usize> {
    (1..=count)
        .filter(|&index| active == Some(index) || occupied(index))
        .collect()
}

/// The grid's shape and the tile it is drawn with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub rows: usize,
    pub columns: usize,
}

impl Grid {
    /// A grid of at least one desktop.
    pub fn new(rows: usize, columns: usize) -> Grid {
        Grid {
            rows: rows.max(1),
            columns: columns.max(1),
        }
    }

    pub fn of(g: &ec_ipc::desktop::DesktopGrid) -> Grid {
        Grid::new(g.rows, g.columns)
    }

    /// How many desktops.
    pub fn count(&self) -> usize {
        self.rows * self.columns
    }

    /// How many lines `shown` drawn tiles wrap into: at least one.
    pub fn rows_for(&self, shown: usize) -> usize {
        shown.div_ceil(self.columns).clamp(1, self.rows.max(1))
    }

    /// The air between two tiles: across, then down. Depends on how many tiles
    /// are drawn, not on the grid's configured rows: a single drawn line is the
    /// plain pager.
    pub fn gap(&self, shown: usize) -> (f32, f32) {
        if self.rows_for(shown) == 1 {
            (bar::GAP, 0.0)
        } else {
            (bar::PAGER_GRID_GAP, bar::PAGER_GRID_GAP)
        }
    }

    /// One tile's width and height when `shown` tiles are drawn. One line uses
    /// the full single-row tile even on a many-row grid; only a wrap packs
    /// the rows actually needed into the height of one task chip.
    pub fn tile(&self, shown: usize) -> (f32, f32) {
        let rows = self.rows_for(shown);
        if rows == 1 {
            return (bar::PAGER_W, bar::PAGER_H);
        }
        let rows = rows as f32;
        let h = (bar::TASK_H - self.gap(shown).1 * (rows - 1.0)) / rows;
        (bar::PAGER_GRID_W, h.floor())
    }

    /// The whole grid's width and height with every desktop drawn.
    pub fn size(&self) -> (f32, f32) {
        self.size_shown(self.count())
    }

    /// The desktop (1-based, row-major) drawn at `row`, `col`.
    pub fn index_of(&self, row: usize, col: usize) -> usize {
        row * self.columns + col + 1
    }

    /// The width and height of the pager drawing `shown` tiles, in the wrapped
    /// layout `slot_rect` places them: `min(shown, columns)` across, as many
    /// rows down as that needs. Zero tiles is zero air.
    pub fn size_shown(&self, shown: usize) -> (f32, f32) {
        if shown == 0 {
            return (0.0, 0.0);
        }
        let ((w, h), (gx, gy)) = (self.tile(shown), self.gap(shown));
        let cols = shown.min(self.columns) as f32;
        let rows = self.rows_for(shown) as f32;
        (cols * w + (cols - 1.0) * gx, rows * h + (rows - 1.0) * gy)
    }

    /// Where the `slot`th of `shown` drawn tiles (0-based, in the order
    /// [`shown`] gives) sits: `(x, y, width, height)` from the top-left,
    /// wrapping at `columns`.
    pub fn slot_rect(&self, slot: usize, shown: usize) -> (f32, f32, f32, f32) {
        let (row, col) = (slot / self.columns, slot % self.columns);
        let ((w, h), (gx, gy)) = (self.tile(shown), self.gap(shown));
        (col as f32 * (w + gx), row as f32 * (h + gy), w, h)
    }

    /// Where desktop `index` sits in the pager drawing the desktops `drawn`
    /// (the list [`shown`] gave): `None` when it is not drawn.
    pub fn rect_of(&self, index: usize, drawn: &[usize]) -> Option<(f32, f32, f32, f32)> {
        let slot = drawn.iter().position(|&d| d == index)?;
        Some(self.slot_rect(slot, drawn.len()))
    }

    /// The desktop under `(x, y)`, from the top-left of the pager drawing
    /// `drawn`. `None` in the air between tiles and outside the pager.
    pub fn index_at(&self, x: f32, y: f32, drawn: &[usize]) -> Option<usize> {
        let n = drawn.len();
        let ((w, h), (gx, gy)) = (self.tile(n), self.gap(n));
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (col, row) = ((x / (w + gx)).floor() as usize, (y / (h + gy)).floor() as usize);
        if col >= self.columns {
            return None;
        }
        let (in_x, in_y) = (x - col as f32 * (w + gx), y - row as f32 * (h + gy));
        if in_x >= w || in_y >= h {
            return None;
        }
        drawn.get(row * self.columns + col).copied()
    }
}

/// The wheel over the pager: a notch up goes to the previous desktop, a notch
/// down to the next, in the order the numbers run. The compositor decides what
/// an edge does (`general.desktop-wrap`).
pub fn scroll_step(notches: i32) -> Option<ec_ipc::desktop::Direction> {
    use ec_ipc::desktop::Direction;
    match notches.signum() {
        1 => Some(Direction::Left),
        -1 => Some(Direction::Right),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(g: &Grid) -> Vec<usize> {
        (1..=g.count()).collect()
    }

    #[test]
    fn a_single_row_keeps_the_square_tiles() {
        let g = Grid::new(1, 4);
        assert_eq!(g.tile(4), (bar::PAGER_W, bar::PAGER_H));
        let (w, h) = g.size();
        assert_eq!(h, bar::PAGER_H);
        assert_eq!(w, 4.0 * bar::PAGER_W + 3.0 * bar::GAP);
    }

    #[test]
    fn two_rows_with_one_line_shown_use_the_full_tile() {
        let g = Grid::new(2, 5);
        for n in 1..=5 {
            assert_eq!(g.tile(n), (bar::PAGER_W, bar::PAGER_H), "n={n}");
            assert_eq!(g.gap(n), (bar::GAP, 0.0));
            assert_eq!(g.size_shown(n).1, bar::PAGER_H);
        }
    }

    #[test]
    fn more_than_columns_shown_packs_wrapped_rows() {
        let g = Grid::new(2, 5);
        for n in 6..=10 {
            let (w, h) = g.tile(n);
            assert_eq!(w, bar::PAGER_GRID_W);
            assert!(h < bar::PAGER_H, "n={n}");
            assert!(g.size_shown(n).1 <= bar::TASK_H, "n={n}");
        }
    }

    #[test]
    fn a_tall_grid_fits_the_height_of_one_task_chip() {
        for rows in 2..=4 {
            let (_, h) = Grid::new(rows, 5).size();
            assert!(h <= bar::TASK_H, "{rows} rows are {h}px tall");
        }
    }

    #[test]
    fn every_desktop_is_hit_at_the_middle_of_its_own_tile() {
        let g = Grid::new(2, 5);
        // Both a single line and a wrapped set of drawn desktops.
        for drawn in [vec![1, 4, 7], vec![2, 3], all(&g)] {
            for &i in &drawn {
                let (x, y, w, h) = g.rect_of(i, &drawn).expect("tile");
                assert_eq!(g.index_at(x + w / 2.0, y + h / 2.0, &drawn), Some(i));
                assert_eq!(g.index_at(x + 0.5, y + 0.5, &drawn), Some(i));
                assert_eq!(g.index_at(x + w - 0.5, y + h - 0.5, &drawn), Some(i));
            }
        }
    }

    #[test]
    fn the_drawn_tile_is_the_hit_tile() {
        let g = Grid::new(3, 4);
        let drawn = all(&g);
        for r in 0..g.rows {
            for c in 0..g.columns {
                let i = g.index_of(r, c);
                let (x, y, w, h) = g.rect_of(i, &drawn).expect("tile");
                assert_eq!(g.index_at(x + w / 2.0, y + h / 2.0, &drawn), Some(i));
                assert_eq!(x, c as f32 * (w + g.gap(drawn.len()).0));
                assert_eq!(y, r as f32 * (h + g.gap(drawn.len()).1));
            }
        }
    }

    #[test]
    fn desktops_run_along_the_row_then_down() {
        let g = Grid::new(2, 5);
        let drawn = all(&g);
        let (x, y, _, _) = g.rect_of(6, &drawn).expect("tile");
        assert_eq!(x, 0.0);
        assert!(y > 0.0);
        assert_eq!(g.rect_of(5, &drawn).map(|r| r.1), Some(0.0));
    }

    #[test]
    fn the_air_between_tiles_and_outside_the_grid_hits_nothing() {
        let g = Grid::new(2, 5);
        let drawn = all(&g);
        let (x, y, w, h) = g.rect_of(1, &drawn).expect("tile");
        assert_eq!(g.index_at(x + w + 0.5, y + 1.0, &drawn), None, "gap across");
        assert_eq!(g.index_at(x + 1.0, y + h + 0.5, &drawn), None, "gap down");
        assert_eq!(g.index_at(-1.0, 1.0, &drawn), None);
        let (gw, gh) = g.size();
        assert_eq!(g.index_at(gw + 1.0, 1.0, &drawn), None);
        assert_eq!(g.index_at(1.0, gh + 1.0, &drawn), None);
        assert_eq!(g.rect_of(0, &drawn), None);
        assert_eq!(g.rect_of(11, &drawn), None);
        // A tile not drawn is not hit, even where it would sit on the full grid.
        assert_eq!(g.index_at(x + w + bar::GAP + 1.0, 1.0, &[1]), None);
    }

    #[test]
    fn a_degenerate_grid_is_one_desktop() {
        let g = Grid::new(0, 0);
        assert_eq!(g.count(), 1);
        assert_eq!(g.index_at(1.0, 1.0, &[1]), Some(1));
    }

    #[test]
    fn the_wheel_steps_through_desktops() {
        use ec_ipc::desktop::Direction;
        assert_eq!(scroll_step(1), Some(Direction::Left));
        assert_eq!(scroll_step(-3), Some(Direction::Right));
        assert_eq!(scroll_step(0), None);
    }

    #[test]
    fn shown_keeps_the_active_and_the_occupied_in_number_order() {
        assert_eq!(shown(10, Some(4), |i| i == 2 || i == 9), vec![2, 4, 9]);
        assert_eq!(shown(10, None, |i| i == 1), vec![1]);
        assert_eq!(shown(10, Some(10), |_| false), vec![10]);
        assert!(shown(10, None, |_| false).is_empty());
    }

    /// The bar reserves `size_shown(n)` for `n` survivors, so that must be the
    /// box the first `n` wrapped slots actually cover, at every count.
    #[test]
    fn the_shown_grid_is_as_big_as_the_tiles_it_draws() {
        for (rows, columns) in [(1, 10), (2, 5), (3, 4)] {
            let g = Grid::new(rows, columns);
            assert_eq!(g.size_shown(g.count()), g.size(), "{rows}x{columns} full");
            assert_eq!(g.size_shown(0), (0.0, 0.0));
            for n in 1..=g.count() {
                let (mut right, mut bottom) = (0.0f32, 0.0f32);
                for slot in 0..n {
                    let (x, y, w, h) = g.slot_rect(slot, n);
                    right = right.max(x + w);
                    bottom = bottom.max(y + h);
                }
                let (w, h) = g.size_shown(n);
                assert!(
                    (w - right).abs() < 0.01,
                    "{rows}x{columns} n={n} width {w} vs {right}"
                );
                assert!(
                    (h - bottom).abs() < 0.01,
                    "{rows}x{columns} n={n} height {h} vs {bottom}"
                );
            }
        }
    }

    #[test]
    fn survivors_wrap_at_the_grids_columns() {
        let g = Grid::new(2, 5);
        let (x, y, _, _) = g.slot_rect(5, 6);
        assert_eq!(x, 0.0);
        assert!(y > 0.0);
        assert_eq!(g.size_shown(3).1, g.tile(3).1, "three survivors are one line");
    }
}
