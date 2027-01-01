// SPDX-License-Identifier: AGPL-3.0-only
//! Column resize through the terminal (T-02 §3, SHELLINTEGRATION-10): the primary screen
//! re-wraps, the alternate screen does not, and everything that names a row (cursor, pins,
//! block marks, graphics anchors) follows its cell. `scrollback.reflow #false` truncates.

use std::time::Instant;

use apoth_grid::PinKind;
use apoth_term::{Term, TermConfig, abs_row_text};

fn term(rows: usize, cols: usize) -> Term {
    Term::new(TermConfig {
        rows,
        cols,
        ..TermConfig::default()
    })
}

/// Text of active row `y`, trailing blanks dropped.
fn row(t: &Term, y: usize) -> String {
    t.row_text(y).trim_end().to_string()
}

const LINE30: &str = "0123456789ABCDEFGHIJKLMNOPQRST";

#[test]
fn wrap_unwrap_round_trip_restores_rows_and_cursor() {
    let mut t = term(10, 10);
    t.feed(LINE30.as_bytes(), Instant::now());
    assert_eq!(
        (row(&t, 0), row(&t, 1), row(&t, 2)),
        (
            "0123456789".into(),
            "ABCDEFGHIJ".into(),
            "KLMNOPQRST".into()
        )
    );
    // Pending wrap on the last glyph of row 2.
    let c = t.cursor();
    assert_eq!((c.y, c.x, c.wrap_pending), (2, 9, true));

    t.resize(10, 20);
    assert_eq!(row(&t, 0), "0123456789ABCDEFGHIJ");
    assert_eq!(row(&t, 1), "KLMNOPQRST");
    assert_eq!(row(&t, 2), "");
    // The cursor sits after the last glyph, not on it.
    let c = t.cursor();
    assert_eq!((c.y, c.x, c.wrap_pending), (1, 10, false));

    t.resize(10, 10);
    assert_eq!(
        (row(&t, 0), row(&t, 1), row(&t, 2)),
        (
            "0123456789".into(),
            "ABCDEFGHIJ".into(),
            "KLMNOPQRST".into()
        )
    );
    // Logical position 30 (after the last glyph) is row 3 at 10 columns, not pending.
    let c = t.cursor();
    assert_eq!((c.y, c.x, c.wrap_pending), (3, 0, false));
}

#[test]
fn typing_after_a_widening_resize_appends_to_the_line() {
    let mut t = term(10, 10);
    t.feed(LINE30.as_bytes(), Instant::now());
    t.resize(10, 20);
    t.feed(b"U", Instant::now());
    assert_eq!(row(&t, 1), "KLMNOPQRSTU");
}

#[test]
fn narrowing_rewraps_and_keeps_the_cursor_on_its_glyph() {
    let mut t = term(10, 10);
    t.feed(b"0123456789ABCDEF", Instant::now());
    t.resize(10, 5);
    assert_eq!(row(&t, 0), "01234");
    assert_eq!(row(&t, 1), "56789");
    assert_eq!(row(&t, 2), "ABCDE");
    assert_eq!(row(&t, 3), "F");
    let c = t.cursor();
    assert_eq!((c.y, c.x), (3, 1));
}

#[test]
fn tracked_pins_follow_their_cells_through_reflow() {
    let mut t = term(10, 10);
    t.feed(LINE30.as_bytes(), Instant::now());
    // The 'K' at the start of row 2.
    let k = t
        .grid_mut()
        .track_abs(2, 0, PinKind::SelectionStart)
        .expect("row 2 exists");
    let z = t
        .grid_mut()
        .track_abs(2, 9, PinKind::SelectionEnd)
        .expect("row 2 exists");
    t.resize(10, 20);
    assert_eq!(t.grid().pin_pos(k), Some((1, 0)));
    assert_eq!(t.grid().pin_pos(z), Some((1, 9)));
    assert!(row(&t, 1).starts_with('K'));
    t.resize(10, 10);
    assert_eq!(t.grid().pin_pos(k), Some((2, 0)));
    assert_eq!(t.grid().pin_pos(z), Some((2, 9)));
}

#[test]
fn reflow_false_truncates_and_does_not_join_rows() {
    let mut t = term(10, 10);
    t.set_reflow(false);
    t.feed(LINE30.as_bytes(), Instant::now());
    t.resize(10, 20);
    assert_eq!(row(&t, 0), "0123456789");
    assert_eq!(row(&t, 1), "ABCDEFGHIJ");
    assert_eq!(row(&t, 2), "KLMNOPQRST");
}

#[test]
fn live_prompt_rows_are_truncated_not_rewrapped() {
    let mut t = term(10, 10);
    t.feed(b"\x1b]133;A\x07", Instant::now());
    t.feed(b"0123456789ABCDEF", Instant::now());
    assert!(t.blocks().at_prompt());
    t.resize(10, 20);
    assert_eq!(row(&t, 0), "0123456789");
    assert_eq!(row(&t, 1), "ABCDEF");
}

#[test]
fn finished_output_above_a_prompt_rewraps_and_the_prompt_mark_follows() {
    let mut t = term(10, 10);
    t.feed(LINE30.as_bytes(), Instant::now());
    t.feed(b"\r\n\x1b]133;A\x07", Instant::now());
    let before = t
        .blocks()
        .last()
        .and_then(|b| b.prompt)
        .expect("prompt mark");
    assert_eq!(t.grid().pin_abs(&before), Some((3, 0)));

    t.resize(10, 20);
    let after = t
        .blocks()
        .last()
        .and_then(|b| b.prompt)
        .expect("prompt mark kept");
    assert_eq!(t.grid().pin_abs(&after), Some((2, 0)));
    assert_eq!(row(&t, 0), "0123456789ABCDEFGHIJ");
    assert_eq!(row(&t, 1), "KLMNOPQRST");
}

#[test]
fn alternate_screen_does_not_reflow_and_primary_does() {
    let mut t = term(10, 10);
    t.feed(b"0123456789ABCDEF", Instant::now());
    t.feed(b"\x1b[?1049h\x1b[H", Instant::now());
    assert!(t.on_alternate());
    t.feed(b"alt", Instant::now());
    t.resize(10, 20);
    assert!(t.on_alternate());
    assert_eq!(row(&t, 0), "alt");
    t.feed(b"\x1b[?1049l", Instant::now());
    assert_eq!(row(&t, 0), "0123456789ABCDEF");
    assert_eq!(row(&t, 1), "");
}

#[test]
fn primary_cursor_saved_on_alternate_follows_the_reflow() {
    let mut t = term(10, 10);
    t.feed(LINE30.as_bytes(), Instant::now());
    t.feed(b"\x1b[?1049h", Instant::now());
    t.resize(10, 20);
    t.feed(b"\x1b[?1049l", Instant::now());
    let c = t.cursor();
    assert_eq!((c.y, c.x, c.wrap_pending), (1, 10, false));
}

#[test]
fn image_anchor_survives_a_round_trip_through_reflow() {
    let mut t = term(6, 10);
    let rgb = "gICAgICA"; // 2x1 RGB, base64
    t.feed(
        format!("abc\x1b_Ga=T,f=24,s=2,v=1,i=1,C=1,q=1;{rgb}\x1b\\").as_bytes(),
        Instant::now(),
    );
    assert_eq!(
        t.placements()
            .iter()
            .map(|p| (p.row, p.col))
            .collect::<Vec<_>>(),
        vec![(0, 3)]
    );
    t.resize(6, 20);
    t.resize(6, 10);
    assert_eq!(
        t.placements()
            .iter()
            .map(|p| (p.row, p.col))
            .collect::<Vec<_>>(),
        vec![(0, 3)]
    );
}

#[test]
fn history_rows_reflow_and_scrollback_text_is_rewrapped() {
    let mut t = term(2, 10);
    t.feed(LINE30.as_bytes(), Instant::now());
    t.feed(b"\r\nzz", Instant::now());
    // Row 0 of history holds the first wrapped row; the logical line is rejoined on widen.
    t.resize(2, 20);
    assert_eq!(
        abs_row_text(t.grid(), 0).as_deref(),
        Some("0123456789ABCDEFGHIJ")
    );
}
