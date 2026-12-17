// SPDX-License-Identifier: AGPL-3.0-only
//! The group drawer's geometry, in pure functions (`mode "de"`): how a group of
//! windows lays out as cards, where each card's thumbnail slot is in the
//! compositor's global logical pixels, and where the keyboard goes in the grid.
//!
//! The view draws from [`Geom`] and the arithmetic that sizes the drawer and
//! places the compositor's thumbnails reads the same numbers, so they cannot
//! disagree. Nothing here touches a renderer or the compositor.

use ec_ui::tokens::{drawer, group_list, scrollbar};

/// A rectangle, logical px: x, y, width, height.
pub type Rect = (f32, f32, f32, f32);

/// A group's layout as cards.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geom {
    pub n: usize,
    pub cols: usize,
    pub rows: usize,
    pub card_w: f32,
    pub card_h: f32,
    pub slot_w: f32,
    pub slot_h: f32,
    /// The grid's width, rail excluded.
    pub grid_w: f32,
    /// The grid's visible height: every row, or [`group_list::VISIBLE_ROWS`]
    /// of them and a peek of the next.
    pub view_h: f32,
    /// Every row's height together.
    pub content_h: f32,
    /// More rows than fit: the grid scrolls and keeps a rail.
    pub scrolls: bool,
    /// The panel's width, and its height fully out.
    pub width: f32,
    pub height: u32,
}

/// The cards' layout for `n` windows in a panel that may be `avail_w` wide and
/// `avail_h` tall.
///
/// One to [`group_list::ONE_ROW_MAX`] windows are one horizontal row; more are
/// a grid of at most [`group_list::MAX_COLS`] columns. The columns shrink to
/// what the output's width holds (cards squeeze to [`group_list::CARD_W_MIN`]
/// first), and the rows shown shrink to what its height holds. Past
/// [`group_list::VISIBLE_ROWS`] the grid scrolls and leaves the next row
/// peeking.
pub fn geom(n: usize, avail_w: f32, avail_h: f32) -> Geom {
    let n = n.max(1);
    let pad = 2.0 * drawer::PAD;
    let gap = group_list::CARD_GAP;
    let wanted = if n <= group_list::ONE_ROW_MAX {
        n
    } else {
        group_list::MAX_COLS
    };
    let fit = ((avail_w - pad + gap) / (group_list::CARD_W_MIN + gap))
        .floor()
        .max(1.0) as usize;
    let cols = wanted.min(fit).max(1);
    let rows = n.div_ceil(cols);
    let card_w = ((avail_w - pad - gap * (cols as f32 - 1.0)) / cols as f32)
        .clamp(group_list::CARD_W_MIN.min(group_list::CARD_W), group_list::CARD_W);
    let slot_w = card_w - 2.0 * group_list::CARD_PAD;
    let slot_h = (slot_w / group_list::THUMB_ASPECT).round();
    let card_h = ec_ui::widget::window_card_height(slot_h);
    let row_step = card_h + gap;
    let content_h = rows as f32 * card_h + (rows as f32 - 1.0) * gap;
    // How many whole rows the height holds beside the head and the padding.
    let room = avail_h - group_list::HEAD_H - pad;
    let by_height = ((room + gap) / row_step).floor().max(1.0) as usize;
    let visible = group_list::VISIBLE_ROWS.min(by_height);
    let scrolls = rows > visible;
    let view_h = if scrolls {
        (visible as f32 + group_list::PEEK) * row_step - gap
    } else {
        content_h
    };
    let rail = if scrolls { scrollbar::CONTENT_GAP } else { 0.0 };
    let grid_w = cols as f32 * card_w + (cols as f32 - 1.0) * gap;
    Geom {
        n,
        cols,
        rows,
        card_w,
        card_h,
        slot_w,
        slot_h,
        grid_w,
        view_h,
        content_h,
        scrolls,
        width: grid_w + rail + pad,
        height: (group_list::HEAD_H + pad + view_h).ceil() as u32,
    }
}

impl Geom {
    /// The grid's rail: clear space kept at the right of the cards.
    pub fn rail(&self) -> f32 {
        if self.scrolls {
            scrollbar::CONTENT_GAP
        } else {
            0.0
        }
    }

    /// Where the grid begins in the panel: after the padding and the head.
    pub fn grid_origin(&self) -> (f32, f32) {
        (drawer::PAD, drawer::PAD + group_list::HEAD_H)
    }

    /// Card `i`'s column and row.
    pub fn cell(&self, i: usize) -> (usize, usize) {
        (i % self.cols, i / self.cols)
    }

    /// Card `i`'s top in the grid's own content space (scroll 0).
    pub fn card_top(&self, i: usize) -> f32 {
        self.cell(i).1 as f32 * (self.card_h + group_list::CARD_GAP)
    }

    /// Card `i`'s box in the panel, with the grid `scroll` px down.
    pub fn card(&self, i: usize, scroll: f32) -> Rect {
        let (ox, oy) = self.grid_origin();
        let (col, _) = self.cell(i);
        (
            ox + col as f32 * (self.card_w + group_list::CARD_GAP),
            oy + self.card_top(i) - scroll,
            self.card_w,
            self.card_h,
        )
    }

    /// Card `i`'s thumbnail slot in the panel: inside the padding, under the header.
    pub fn slot(&self, i: usize, scroll: f32) -> Rect {
        let (x, y, _, _) = self.card(i, scroll);
        (
            x + group_list::CARD_PAD,
            y + group_list::CARD_PAD + group_list::HEADER_H + group_list::HEADER_GAP,
            self.slot_w,
            self.slot_h,
        )
    }

    /// The grid's visible window in the panel: where a thumbnail must be cut.
    pub fn viewport(&self) -> Rect {
        let (ox, oy) = self.grid_origin();
        (ox, oy, self.grid_w, self.view_h)
    }

    /// Whether any of card `i` shows with the grid `scroll` px down.
    pub fn shows(&self, i: usize, scroll: f32) -> bool {
        let top = self.card_top(i) - scroll;
        top < self.view_h && top + self.card_h > 0.0
    }

    /// The most the grid scrolls.
    pub fn max_scroll(&self) -> f32 {
        (self.content_h - self.view_h).max(0.0)
    }
}

/// `r` moved by `(dx, dy)`.
pub fn shift(r: Rect, (dx, dy): (f32, f32)) -> Rect {
    (r.0 + dx, r.1 + dy, r.2, r.3)
}

/// One thumbnail the compositor is asked to draw: a window and its slot, in
/// global logical px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thumb {
    pub handle: u64,
    pub rect: Rect,
    /// How far the compositor darkens the picture, `0.0..=1.0`; a window put
    /// away is dimmed ([`group_list::THUMB_DIM_AWAY`]), the rest are not.
    pub dim: f32,
}

/// What a `show_window_thumbs` carries: the cards that show, and the clip that
/// cuts a half-scrolled card at the grid's edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Thumbs {
    pub cards: Vec<Thumb>,
    pub clip: Rect,
}

/// The thumbnails for `windows` (handle and whether it is put away, in card order) with the panel's top-left at
/// `origin` in global logical px and the grid `scroll` px down. Only cards that
/// show are sent, at most [`group_list::MAX_THUMBS`], and the rects are whole
/// px (the compositor takes integers).
pub fn thumbs(g: &Geom, windows: &[(u64, bool)], scroll: f32, origin: (f32, f32)) -> Thumbs {
    let snap = |r: Rect| (r.0.round(), r.1.round(), r.2.round(), r.3.round());
    let cards = windows
        .iter()
        .enumerate()
        .filter(|(i, _)| g.shows(*i, scroll))
        .take(group_list::MAX_THUMBS)
        .map(|(i, &(handle, away))| Thumb {
            handle,
            rect: snap(shift(g.slot(i, scroll), origin)),
            dim: if away { group_list::THUMB_DIM_AWAY } else { 0.0 },
        })
        .collect();
    Thumbs {
        cards,
        clip: snap(shift(g.viewport(), origin)),
    }
}

/// The panel's top-left in global logical px, fully revealed: `local_x` is
/// the panel's left edge on the bar's surface, `air` the layer margin, `frame`
/// the output's global top-left and logical height, `surface_h` the bar
/// surface's height, `pill_h` the pill's. A top bar's panel hangs under the
/// pill; a bottom bar's sits on top of it, `height` tall.
pub fn panel_origin(
    top: bool,
    air: (f32, f32),
    frame: (f32, f32, f32),
    surface_h: f32,
    pill_h: f32,
    local_x: f32,
    height: f32,
) -> (f32, f32) {
    let x = frame.0 + air.0 + local_x;
    let y = if top {
        frame.1 + air.1 + pill_h
    } else {
        frame.1 + frame.2 - air.1 - surface_h + (surface_h - pill_h - height)
    };
    (x, y)
}

/// A key in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Left,
    Right,
    Up,
    Down,
}

/// Where the keyboard goes from card `current` (`None`: nothing yet) in a grid
/// of `cols` columns and `n` cards. From nothing, Down and Right land on the
/// first card and Up and Left on the last. Left and Right read along the rows
/// and run on to the neighbouring row; Up and Down hold the column, and Down
/// from a column that has no card below it goes to the last card when a lower
/// row exists. Clamped at both ends: it never wraps under the hand.
pub fn navigate(current: Option<usize>, key: Nav, cols: usize, n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    let last = n - 1;
    let cols = cols.max(1);
    let Some(i) = current else {
        return Some(match key {
            Nav::Down | Nav::Right => 0,
            Nav::Up | Nav::Left => last,
        });
    };
    let i = i.min(last);
    Some(match key {
        Nav::Left => i.saturating_sub(1),
        Nav::Right => (i + 1).min(last),
        Nav::Up => {
            if i >= cols {
                i - cols
            } else {
                i
            }
        }
        Nav::Down => {
            if i + cols <= last {
                i + cols
            } else if i / cols < last / cols {
                last
            } else {
                i
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 1500.0;
    const TALL: f32 = 900.0;

    #[test]
    fn up_to_four_windows_are_one_row_and_more_are_a_grid_of_three() {
        for n in 1..=4 {
            let g = geom(n, WIDE, TALL);
            assert_eq!((g.cols, g.rows), (n, 1), "{n} windows are one row");
            assert!(!g.scrolls);
        }
        let five = geom(5, WIDE, TALL);
        assert_eq!((five.cols, five.rows), (3, 2));
        assert!(!five.scrolls, "two rows are shown whole");
        let nine = geom(9, WIDE, TALL);
        assert_eq!((nine.cols, nine.rows), (3, 3));
        assert!(nine.scrolls, "past two rows it scrolls");
    }

    #[test]
    fn a_scrolling_grid_leaves_the_next_row_peeking() {
        let g = geom(12, WIDE, TALL);
        let step = g.card_h + group_list::CARD_GAP;
        assert!(g.scrolls);
        assert!(g.view_h > 2.0 * step - group_list::CARD_GAP, "more than two rows");
        assert!(g.view_h < 3.0 * step - group_list::CARD_GAP, "less than three");
        assert!((g.max_scroll() - (g.content_h - g.view_h)).abs() < 0.01);
        assert_eq!(
            g.width,
            g.grid_w + scrollbar::CONTENT_GAP + 2.0 * drawer::PAD,
            "the rail is kept clear"
        );
    }

    #[test]
    fn the_slot_is_sixteen_by_ten_and_the_card_wraps_it() {
        let g = geom(2, WIDE, TALL);
        assert!((g.slot_w / g.slot_h - group_list::THUMB_ASPECT).abs() < 0.02);
        assert_eq!(g.slot_w, g.card_w - 2.0 * group_list::CARD_PAD);
        assert_eq!(g.card_h, ec_ui::widget::window_card_height(g.slot_h));
    }

    #[test]
    fn a_narrow_output_takes_fewer_columns_and_squeezes_cards_first() {
        // Four windows want one row of four cards (about 830px); 600px holds three at the floor.
        let g = geom(4, 600.0, TALL);
        assert_eq!(g.cols, 3);
        assert_eq!(g.rows, 2);
        assert!(g.card_w >= group_list::CARD_W_MIN);
        assert!(g.width <= 600.0 + 0.01, "the panel fits the output: {}", g.width);
        let tiny = geom(6, 200.0, TALL);
        assert_eq!(tiny.cols, 1, "never fewer than a column");
    }

    #[test]
    fn a_short_output_shows_fewer_rows_before_it_scrolls() {
        let step_room = |g: &Geom| 2.0 * drawer::PAD + group_list::HEAD_H + g.view_h;
        let g = geom(9, WIDE, 300.0);
        assert!(g.scrolls);
        assert!(step_room(&g) <= 300.0 + group_list::PEEK * (g.card_h + group_list::CARD_GAP));
        assert_eq!(g.height as f32, step_room(&g).ceil());
    }

    #[test]
    fn a_slot_rect_is_the_card_inside_its_padding_under_its_header() {
        let g = geom(5, WIDE, TALL);
        let (cx, cy, _, _) = g.card(4, 0.0); // second row, second column
        assert_eq!(g.cell(4), (1, 1));
        let (sx, sy, sw, sh) = g.slot(4, 0.0);
        assert_eq!(sx, cx + group_list::CARD_PAD);
        assert_eq!(
            sy,
            cy + group_list::CARD_PAD + group_list::HEADER_H + group_list::HEADER_GAP
        );
        assert_eq!((sw, sh), (g.slot_w, g.slot_h));
        let (_, y_scrolled, _, _) = g.slot(4, 30.0);
        assert_eq!(y_scrolled, sy - 30.0, "scroll moves the slot up one for one");
    }

    #[test]
    fn global_rects_carry_the_outputs_offset_and_the_bars_margin() {
        let g = geom(2, WIDE, TALL);
        // The second output, to the right of a 2880/1.898 = 1517px one, with a 14px margin.
        let frame = (1517.0, 0.0, 1012.0);
        let origin = panel_origin(true, (14.0, 6.0), frame, 400.0, 40.0, 220.0, g.height as f32);
        assert_eq!(
            origin,
            (1517.0 + 14.0 + 220.0, 6.0 + 40.0),
            "under the pill, in global px"
        );
        let t = thumbs(&g, &[(7, false), (9, false)], 0.0, origin);
        let local = g.slot(1, 0.0);
        assert_eq!(t.cards[1].handle, 9);
        assert_eq!(t.cards[1].rect.0, (origin.0 + local.0).round());
        assert_eq!(t.cards[1].rect.1, (origin.1 + local.1).round());
        assert_eq!(t.clip.0, (origin.0 + drawer::PAD).round());
        assert_eq!(t.clip.1, (origin.1 + drawer::PAD + group_list::HEAD_H).round());
        assert_eq!(t.clip.2, g.grid_w.round());
        assert_eq!(t.clip.3, g.view_h.round());
        // Whole pixels, as the compositor takes them.
        for c in &t.cards {
            assert_eq!(c.rect.0, c.rect.0.round());
            assert_eq!(c.rect.2, c.rect.2.round());
        }
    }

    #[test]
    fn a_bottom_bars_panel_sits_on_the_pill_and_its_origin_is_its_top() {
        // 1012 tall output, 14px margin, a surface 560 tall, the pill 40, a panel 300 tall.
        let o = panel_origin(false, (14.0, 6.0), (0.0, 0.0, 1012.0), 560.0, 40.0, 100.0, 300.0);
        // The surface's top is 1012 - 6 - 560; the panel's top is 300 + 40 above the surface's bottom.
        assert_eq!(o.1, 1012.0 - 6.0 - 40.0 - 300.0);
        assert_eq!(o.0, 114.0);
    }

    #[test]
    fn only_the_cards_that_show_are_sent_and_the_clip_cuts_the_rest() {
        let g = geom(12, WIDE, TALL);
        let handles: Vec<(u64, bool)> = (1..=12).map(|h| (h, false)).collect();
        let at_rest = thumbs(&g, &handles, 0.0, (0.0, 0.0));
        // Two rows and a peek: the third row (cards 7..9) shows its top, the fourth does not.
        let shown: Vec<u64> = at_rest.cards.iter().map(|c| c.handle).collect();
        assert_eq!(shown, (1..=9).collect::<Vec<u64>>());
        assert!(at_rest.cards.len() <= group_list::MAX_THUMBS);
        // Scrolled by a whole row, the first row is gone and the fourth appears.
        let step = g.card_h + group_list::CARD_GAP;
        let scrolled = thumbs(&g, &handles, step, (0.0, 0.0));
        let shown: Vec<u64> = scrolled.cards.iter().map(|c| c.handle).collect();
        assert_eq!(shown, (4..=12).collect::<Vec<u64>>());
        assert_eq!(
            scrolled.clip, at_rest.clip,
            "the clip is the viewport, not the scroll"
        );
        assert_ne!(
            scrolled.cards[0].rect.1,
            at_rest.cards[3].rect.1 + 1.0,
            "rects follow the scroll"
        );
    }

    #[test]
    fn the_keyboard_moves_in_the_grid_and_never_wraps() {
        // 3 columns, 8 cards: rows of 3, 3, 2.
        let go = |cur, key| navigate(cur, key, 3, 8);
        assert_eq!(go(None, Nav::Down), Some(0));
        assert_eq!(go(None, Nav::Right), Some(0));
        assert_eq!(go(None, Nav::Up), Some(7));
        assert_eq!(go(None, Nav::Left), Some(7));
        assert_eq!(go(Some(0), Nav::Right), Some(1));
        assert_eq!(go(Some(2), Nav::Right), Some(3), "Right runs on to the next row");
        assert_eq!(go(Some(3), Nav::Left), Some(2));
        assert_eq!(go(Some(0), Nav::Left), Some(0), "no wrap at the start");
        assert_eq!(go(Some(7), Nav::Right), Some(7), "no wrap at the end");
        assert_eq!(go(Some(1), Nav::Down), Some(4));
        assert_eq!(go(Some(4), Nav::Up), Some(1));
        assert_eq!(go(Some(1), Nav::Up), Some(1), "Up on the first row holds");
        assert_eq!(
            go(Some(5), Nav::Down),
            Some(7),
            "no card below column 2: the last card"
        );
        assert_eq!(go(Some(7), Nav::Down), Some(7));
        assert_eq!(go(Some(6), Nav::Down), Some(6), "already on the last row");
        assert_eq!(navigate(Some(0), Nav::Down, 3, 0), None);
        // One row (a row of four): Up and Down hold.
        assert_eq!(navigate(Some(2), Nav::Down, 4, 4), Some(2));
        assert_eq!(navigate(Some(2), Nav::Up, 4, 4), Some(2));
    }
}
