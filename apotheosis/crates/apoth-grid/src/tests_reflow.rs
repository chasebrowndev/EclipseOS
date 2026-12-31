// SPDX-License-Identifier: AGPL-3.0-only
//! M12 tests: reflow, selection, extraction and search against a naive model (a list of
//! logical lines). Fixed-seed xorshift, so failures reproduce from the seed alone.

#![allow(clippy::needless_range_loop)]

use super::*;
use crate::screen::{fast_rows_taken, kept_pages_taken, set_fast_path_off, set_keep_off};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n.max(1)
    }
}

fn width_of(ch: char) -> u8 {
    if ch as u32 >= 0x3000 { 2 } else { 1 }
}

/// A tiny terminal: prints with autowrap, scrolls the full screen into history.
struct Mini {
    s: Screen,
    cur: (usize, usize),
    /// Style of every printed cell.
    style: Style,
}

impl Mini {
    fn new(rows: usize, cols: usize, cap: Option<u16>) -> Mini {
        Mini {
            s: Screen::with_page_cap(rows, cols, ScreenConfig::default(), cap),
            cur: (0, 0),
            style: Style::DEFAULT,
        }
    }

    fn linefeed(&mut self) {
        let (rows, cols) = (self.s.rows(), self.s.cols());
        if self.cur.0 + 1 == rows {
            self.s
                .scroll_up(Region::full(rows, cols), 1, Color::Default);
        } else {
            self.cur.0 += 1;
        }
        self.cur.1 = 0;
    }

    fn put(&mut self, ch: char) {
        let w = width_of(ch);
        let cols = self.s.cols();
        if self.cur.1 + usize::from(w) > cols {
            if w == 2 && self.cur.1 + 1 == cols {
                self.s.set_spacer_head(self.cur.0);
            }
            self.s.set_row_flag(self.cur.0, flags::WRAPPED, true);
            self.linefeed();
            self.s.set_row_flag(self.cur.0, flags::WRAP_CONT, true);
        }
        let g = [Glyph {
            cp: ch as u32,
            width: w,
        }];
        let n = self.s.print_run(
            self.cur.0,
            self.cur.1,
            &g,
            &CellAttrs {
                style: self.style,
                ..CellAttrs::default()
            },
        );
        assert_eq!(n, 1);
        self.cur.1 += usize::from(w);
    }

    fn text(&mut self, t: &str) {
        for ch in t.chars() {
            self.put(ch);
        }
    }

    fn line(&mut self, t: &str) {
        self.text(t);
        self.linefeed();
    }

    fn resize(&mut self, rows: usize, cols: usize) {
        let r = self
            .s
            .resize_reflow(rows, cols, self.cur, ReflowOpts::default());
        self.cur = r.cursor;
        self.s.check_invariants().unwrap();
        wide_ok(&self.s);
    }
}

fn all_text(s: &Screen) -> String {
    let total = s.history_rows() + s.rows();
    let r = SelRange {
        start: (0, 0),
        end: (total - 1, s.cols() - 1),
        block: false,
    };
    let mut out = String::new();
    assert!(s.extract(&r, &ExtractOpts::default(), &mut out));
    out.trim_end_matches('\n').to_string()
}

fn wide_ok(s: &Screen) {
    let total = s.history_rows() + s.rows();
    let cols = s.cols();
    let mut row = SnapRow::default();
    for a in 0..total {
        assert!(s.copy_abs_row(a, &mut row));
        for x in 0..cols {
            let w = row.cells[x].wide;
            match w {
                Wide::Wide => {
                    assert!(x + 1 < cols, "wide at last column");
                    assert_eq!(row.cells[x + 1].wide, Wide::SpacerTail);
                }
                Wide::SpacerTail => {
                    assert!(x > 0 && row.cells[x - 1].wide == Wide::Wide, "orphan tail");
                }
                Wide::SpacerHead => {
                    assert_eq!(x, cols - 1);
                    assert!(row.wrapped, "spacer head on unwrapped row");
                }
                Wide::Narrow => {}
            }
        }
    }
}

fn random_line(r: &mut Rng) -> String {
    let n = r.below(40);
    let mut s = String::new();
    for i in 0..n {
        let k = r.below(10);
        if k == 0 && i > 0 && i + 1 < n {
            s.push(' ');
        } else if k == 1 {
            s.push(char::from_u32(0x3042 + r.below(20) as u32).unwrap());
        } else {
            s.push((b'a' + r.below(26) as u8) as char);
        }
    }
    s.trim_end().to_string()
}

fn build(seed: u64, cap: Option<u16>) -> (Mini, String) {
    let mut r = Rng::new(seed);
    let mut m = Mini::new(6, 20 + r.below(20), cap);
    let mut model = Vec::new();
    for _ in 0..(10 + r.below(40)) {
        let l = random_line(&mut r);
        m.line(&l);
        model.push(l);
    }
    (m, model.join("\n"))
}

#[test]
fn reflow_roundtrip_is_lossless() {
    for seed in 1..60u64 {
        for cap in [None, Some(7u16)] {
            let (mut m, model) = build(seed, cap);
            let want = model.trim_end_matches('\n').to_string();
            assert_eq!(all_text(&m.s), want, "seed {seed} initial");
            let mut r = Rng::new(seed ^ 0xABCD);
            let orig_cols = m.s.cols();
            for _ in 0..6 {
                let c = 2 + r.below(60);
                let rows = 3 + r.below(10);
                m.resize(rows, c);
                assert_eq!(all_text(&m.s), want, "seed {seed} cols {c}");
            }
            m.resize(6, orig_cols);
            assert_eq!(all_text(&m.s), want, "seed {seed} back");
        }
    }
}

#[test]
fn rejoin_and_rewrap_rows() {
    let mut m = Mini::new(4, 10, Some(8));
    m.line("0123456789abcdef");
    m.resize(4, 20);
    // The logical line is one row again.
    let mut row = SnapRow::default();
    let total = m.s.history_rows() + m.s.rows();
    let mut found = false;
    for a in 0..total {
        m.s.copy_abs_row(a, &mut row);
        if row.cells[0].cp == u32::from('0') {
            assert_eq!(row.cells[15].cp, u32::from('f'));
            assert!(!row.wrapped);
            found = true;
        }
    }
    assert!(found);
    m.resize(4, 5);
    m.s.copy_abs_row(m.s.history_rows(), &mut row);
    assert_eq!(all_text(&m.s), "0123456789abcdef");
}

#[test]
fn pins_follow_content() {
    for seed in 1..40u64 {
        let mut m = Mini::new(5, 17, Some(6));
        let mut cps = Vec::new();
        // Unique code points so a pin identifies its cell.
        let mut next = 0x4E00u32;
        for _ in 0..6 {
            let mut l = String::new();
            for _ in 0..30 {
                let ch = char::from_u32(next).unwrap();
                next += 1;
                cps.push(ch);
                l.push(ch);
            }
            m.line(&l);
        }
        let mut r = Rng::new(seed);
        let mut pins = Vec::new();
        for _ in 0..8 {
            let i = r.below(cps.len());
            // Find the cell holding cps[i] right now.
            let total = m.s.history_rows() + m.s.rows();
            let mut row = SnapRow::default();
            'o: for a in 0..total {
                m.s.copy_abs_row(a, &mut row);
                for x in 0..m.s.cols() {
                    if row.cells[x].cp == cps[i] as u32 {
                        let id = m.s.track_abs(a, x, PinKind::Bookmark).unwrap();
                        pins.push((id, cps[i]));
                        break 'o;
                    }
                }
            }
        }
        for _ in 0..8 {
            m.resize(3 + r.below(8), 3 + r.below(50));
            let mut row = SnapRow::default();
            for &(id, ch) in &pins {
                let (a, x) = m.s.pin_pos(id).expect("pin dangles");
                m.s.copy_abs_row(a, &mut row);
                assert_eq!(row.cells[x].cp, ch as u32, "pin moved off its cell");
            }
        }
    }
}

#[test]
fn cursor_follows_text() {
    let mut m = Mini::new(5, 12, Some(8));
    m.line("first");
    m.text("hello world, this is long");
    for c in [7, 30, 12, 4, 26] {
        m.resize(5, c);
        let (y, x) = m.cur;
        // The cell before the cursor holds the last typed char.
        let (py, px) = if x > 0 { (y, x - 1) } else { (y - 1, c - 1) };
        let mut row = SnapRow::default();
        m.s.copy_row(py, &mut row);
        let mut cp = row.cells[px].cp;
        if row.cells[px].wide == Wide::SpacerHead {
            cp = 0;
        }
        assert!(
            cp == u32::from('g') || x == 0 || cp == 0,
            "cursor at {y},{x} cols {c} cp {cp}"
        );
    }
}

#[test]
fn wide_cells_never_split() {
    let mut m = Mini::new(4, 9, Some(5));
    m.line("あいうえおかきくけこさしすせそ");
    m.line("a あ b い");
    for c in [9, 4, 3, 2, 5, 7, 8, 20, 1] {
        m.resize(4, c);
        if c >= 2 {
            let t = all_text(&m.s);
            assert!(t.starts_with("あいうえお"), "cols {c}: {t}");
        }
    }
}

#[test]
fn alt_screen_never_reflows() {
    let cfg = ScreenConfig {
        history: false,
        ..ScreenConfig::default()
    };
    let mut s = Screen::new(3, 10, cfg);
    let g: Vec<Glyph> = "abcdefghij"
        .chars()
        .map(|c| Glyph {
            cp: c as u32,
            width: 1,
        })
        .collect();
    s.print_run(0, 0, &g, &CellAttrs::default());
    s.set_row_flag(0, flags::WRAPPED, true);
    let r = s.resize_reflow(3, 5, (0, 0), ReflowOpts::default());
    assert!(!r.reflowed);
    assert_eq!(s.history_rows(), 0);
    assert_eq!(all_text(&s), "abcde");
}

#[test]
fn reflow_disabled_truncates() {
    let mut m = Mini::new(4, 10, Some(8));
    m.line("0123456789abcdef");
    let opts = ReflowOpts {
        reflow: false,
        protect_from: None,
    };
    let r = m.s.resize_reflow(4, 4, m.cur, opts);
    assert!(!r.reflowed);
    m.s.check_invariants().unwrap();
    assert!(all_text(&m.s).starts_with("0123"));
    assert!(!all_text(&m.s).contains('9') || all_text(&m.s).contains("4567"));
}

#[test]
fn protected_prompt_rows_are_not_rewrapped() {
    let mut m = Mini::new(5, 20, Some(8));
    m.line("output line one two three");
    m.text("$ prompt text here ok");
    let prompt_y = m.cur.0 - 1;
    let pin = m.s.track_active(prompt_y, 0, PinKind::Mark).unwrap();
    let opts = ReflowOpts {
        reflow: true,
        protect_from: Some(pin),
    };
    let r = m.s.resize_reflow(5, 10, m.cur, opts);
    assert!(r.reflowed);
    m.s.check_invariants().unwrap();
    let (a, _) = m.s.pin_pos(pin).unwrap();
    let total = m.s.history_rows() + m.s.rows();
    // The output line wrapped into 3 rows; the protected rows stayed 1:1 (truncated).
    let mut row = SnapRow::default();
    m.s.copy_abs_row(a, &mut row);
    assert_eq!(row.cells[0].cp, u32::from('$'));
    assert!(!row.wrapped || a + 1 < total);
    let mut t = String::new();
    let rr = SelRange {
        start: (a, 0),
        end: (a, 9),
        block: false,
    };
    m.s.extract(&rr, &ExtractOpts::default(), &mut t);
    assert_eq!(t, "$ prompt t");
}

#[test]
fn reflow_stamps_fresh_sequence_numbers() {
    let mut m = Mini::new(4, 10, Some(8));
    m.line("0123456789abcdef");
    let mut row = SnapRow::default();
    m.s.copy_row(0, &mut row);
    let before = row.seq;
    m.resize(4, 7);
    let mut seen = SeenSet::new(4);
    let mut snap = RowSnapshot::default();
    let _ = m.s.snapshot_since(&mut snap, &mut seen);
    for y in 0..4 {
        m.s.copy_row(y, &mut row);
        assert!(row.seq > before);
    }
    let mut fs = FrameSnapshot::new();
    assert_eq!(m.s.snapshot_dirty(&mut fs), Damage::Full);
}

#[test]
fn styles_and_links_survive_reflow() {
    let mut s = Screen::with_page_cap(3, 8, ScreenConfig::default(), Some(6));
    let st = Style {
        fg: Color::Rgb(1, 2, 3),
        ..Style::DEFAULT
    };
    let attrs = CellAttrs {
        style: st,
        link: Some(("id", "https://x.example/")),
        ..CellAttrs::default()
    };
    let g: Vec<Glyph> = "abcdefgh"
        .chars()
        .map(|c| Glyph {
            cp: c as u32,
            width: 1,
        })
        .collect();
    s.print_run(0, 0, &g, &attrs);
    s.set_row_flag(0, flags::WRAPPED, true);
    s.set_row_block(0, 7);
    s.print_run(1, 0, &g[..2], &attrs);
    s.set_row_flag(1, flags::WRAP_CONT, true);
    let r = s.resize_reflow(3, 20, (1, 2), ReflowOpts::default());
    s.check_invariants().unwrap();
    assert_eq!(r.cursor.1, 10);
    let y = r.cursor.0;
    let mut row = SnapRow::default();
    s.copy_row(y, &mut row);
    assert_eq!(row.cells[9].cp, u32::from('b'));
    assert_eq!(row.cells[9].style, st);
    assert!(row.cells[9].link);
    assert_eq!(row.block, 7);
    assert_eq!(s.link_at(y, 9).unwrap().1, "https://x.example/");
}

// ---- selection ----------------------------------------------------------------------

fn find(s: &Screen, ch: char) -> (usize, usize) {
    let total = s.history_rows() + s.rows();
    let mut row = SnapRow::default();
    for a in 0..total {
        s.copy_abs_row(a, &mut row);
        for x in 0..s.cols() {
            if row.cells[x].cp == ch as u32 {
                return (a, x);
            }
        }
    }
    panic!("char not found");
}

#[test]
fn selection_text_survives_reflow() {
    for seed in 1..40u64 {
        let mut m = Mini::new(6, 23, Some(6));
        let mut next = 0x4E00u32;
        let mut chars = Vec::new();
        for l in 0..5 {
            let mut t = String::new();
            for i in 0..(10 + 7 * l) {
                if i % 6 == 5 {
                    t.push(' ');
                } else {
                    let ch = char::from_u32(next).unwrap();
                    next += 1;
                    chars.push(ch);
                    t.push(ch);
                }
            }
            m.line(t.trim_end());
        }
        let mut r = Rng::new(seed);
        let (i, j) = (r.below(chars.len()), r.below(chars.len()));
        let (pa, pb) = (find(&m.s, chars[i]), find(&m.s, chars[j]));
        let kinds = [SelKind::Simple, SelKind::Word, SelKind::Line];
        let kind = kinds[r.below(3)];
        let sides = [Side::Left, Side::Right];
        let mut sel =
            m.s.selection_begin(kind, pa.0, pa.1, sides[r.below(2)])
                .unwrap();
        m.s.selection_extend(&mut sel, pb.0, pb.1, sides[r.below(2)]);
        let wc = WordChars::default();
        let mut before = String::new();
        let had =
            m.s.selection_text(&sel, &wc, &ExtractOpts::default(), &mut before);
        for _ in 0..5 {
            m.resize(4 + r.below(6), 4 + r.below(50));
            let mut after = String::new();
            let has =
                m.s.selection_text(&sel, &wc, &ExtractOpts::default(), &mut after);
            assert_eq!(had, has, "seed {seed} kind {kind:?}");
            if had {
                assert_eq!(before, after, "seed {seed} kind {kind:?}");
            }
        }
    }
}

#[test]
fn word_chars_forward_extends_only_to_the_right() {
    let mut m = Mini::new(3, 10, None);
    m.line("a/b c");
    let o = ExtractOpts::default();
    let wc = WordChars::new("").with_forward("/");
    let mut t = String::new();
    // Extending forward from 'a' takes the forward-set '/' and 'b'.
    let (a, x) = find(&m.s, 'a');
    let sel =
        m.s.selection_begin(SelKind::Word, a, x, Side::Left)
            .unwrap();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "a/b");
    m.s.selection_clear(sel);
    // Starting on 'b' stops at '/' on the left, which is not a word character.
    let (a, x) = find(&m.s, 'b');
    let sel =
        m.s.selection_begin(SelKind::Word, a, x, Side::Left)
            .unwrap();
    t.clear();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "b");
    m.s.selection_clear(sel);
    // A '/' anchor is not a word character, so neither side extends into the word.
    let (a, x) = find(&m.s, '/');
    let sel =
        m.s.selection_begin(SelKind::Word, a, x, Side::Left)
            .unwrap();
    t.clear();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "/");
    m.s.selection_clear(sel);
    // Without the forward set the same click on 'a' stops at '/'.
    let (a, x) = find(&m.s, 'a');
    let sel =
        m.s.selection_begin(SelKind::Word, a, x, Side::Left)
            .unwrap();
    t.clear();
    m.s.selection_text(&sel, &WordChars::new(""), &o, &mut t);
    assert_eq!(t, "a");
    m.s.selection_clear(sel);
}

#[test]
fn word_line_block_selection() {
    let mut m = Mini::new(5, 10, Some(8));
    m.line("foo bar_baz");
    m.line("x.y");
    let wc = WordChars::default();
    let o = ExtractOpts::default();
    // word: "bar_baz" spans the wrap; clicking inside selects all of it
    let (a, x) = find(&m.s, 'z');
    let sel =
        m.s.selection_begin(SelKind::Word, a, x, Side::Left)
            .unwrap();
    let mut t = String::new();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "bar_baz");
    m.s.selection_clear(sel);
    // line: both rows of the wrapped line, no newline between them
    let (a, x) = find(&m.s, 'f');
    let sel =
        m.s.selection_begin(SelKind::Line, a, x, Side::Left)
            .unwrap();
    t.clear();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "foo bar_baz");
    m.s.selection_clear(sel);
    // custom word chars: '.' joins "x.y"
    let (a, x) = find(&m.s, 'x');
    let sel =
        m.s.selection_begin(SelKind::Word, a, x, Side::Left)
            .unwrap();
    t.clear();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "x");
    t.clear();
    m.s.selection_text(&sel, &WordChars::new("."), &o, &mut t);
    assert_eq!(t, "x.y");
    m.s.selection_clear(sel);
    // block: columns 0..=1 of the two rows after the wrap
    let (a, _) = find(&m.s, 'x');
    let mut sel =
        m.s.selection_begin(SelKind::Block, a - 1, 0, Side::Left)
            .unwrap();
    m.s.selection_extend(&mut sel, a, 1, Side::Right);
    t.clear();
    m.s.selection_text(&sel, &wc, &o, &mut t);
    assert_eq!(t, "z\nx.");
}

#[test]
fn simple_selection_sides_and_trim() {
    let mut m = Mini::new(3, 12, Some(8));
    m.line("ab  ");
    m.line("cd");
    let wc = WordChars::default();
    let (a, _) = find(&m.s, 'a');
    let mut sel =
        m.s.selection_begin(SelKind::Simple, a, 0, Side::Left)
            .unwrap();
    m.s.selection_extend(&mut sel, a + 1, 1, Side::Right);
    let mut t = String::new();
    m.s.selection_text(&sel, &wc, &ExtractOpts::default(), &mut t);
    assert_eq!(t, "ab\ncd");
    t.clear();
    m.s.selection_text(
        &sel,
        &wc,
        &ExtractOpts {
            trim_trailing: false,
        },
        &mut t,
    );
    assert_eq!(t, "ab          \ncd");
    // Right side of the anchor and Left side of the end exclude both end cells.
    let mut sel =
        m.s.selection_begin(SelKind::Simple, a, 0, Side::Right)
            .unwrap();
    m.s.selection_extend(&mut sel, a + 1, 1, Side::Left);
    t.clear();
    m.s.selection_text(&sel, &wc, &ExtractOpts::default(), &mut t);
    assert_eq!(t, "b\nc");
    // A click (same cell, both Left) selects nothing.
    let sel =
        m.s.selection_begin(SelKind::Simple, a, 0, Side::Left)
            .unwrap();
    assert!(m.s.selection_range(&sel, &wc).is_none());
}

#[test]
fn semantic_zone_selection() {
    let mut s = Screen::with_page_cap(4, 10, ScreenConfig::default(), Some(8));
    let prompt = CellAttrs {
        semantic: Semantic::Prompt,
        ..CellAttrs::default()
    };
    let g = |t: &str| -> Vec<Glyph> {
        t.chars()
            .map(|c| Glyph {
                cp: c as u32,
                width: 1,
            })
            .collect()
    };
    s.print_run(0, 0, &g("$ "), &prompt);
    s.print_run(
        0,
        2,
        &g("ls"),
        &CellAttrs {
            semantic: Semantic::Input,
            ..CellAttrs::default()
        },
    );
    s.print_run(1, 0, &g("out1"), &CellAttrs::default());
    let base = s.history_rows();
    let sel = s
        .selection_begin(SelKind::Semantic, base, 2, Side::Left)
        .unwrap();
    let mut t = String::new();
    s.selection_text(&sel, &WordChars::default(), &ExtractOpts::default(), &mut t);
    assert_eq!(t, "ls");
}

#[test]
fn selection_survives_scroll_and_reports_eviction() {
    let mut m = Mini::new(3, 8, Some(4));
    m.line("keep");
    let (a, _) = find(&m.s, 'k');
    let sel =
        m.s.selection_begin(SelKind::Simple, a, 0, Side::Left)
            .unwrap();
    for i in 0..5 {
        m.line(&format!("l{i}"));
    }
    assert!(m.s.pin_pos(sel.start).is_some());
    m.s.set_limits(Limits {
        bytes: 1,
        lines: Some(0),
    });
    for i in 0..30 {
        m.line(&format!("m{i}"));
    }
    let mut g = Vec::new();
    m.s.take_garbage(&mut g);
    assert!(g.iter().any(|(_, k)| *k == PinKind::SelectionStart));
    assert!(m.s.selection_range(&sel, &WordChars::default()).is_none());
}

// ---- search -------------------------------------------------------------------------

fn pin_cell(s: &Screen, p: &Pin) -> (usize, usize) {
    s.pin_abs(p).unwrap()
}

#[test]
fn literal_search_across_wraps_and_seams() {
    let mut m = Mini::new(4, 10, Some(3));
    m.line("alpha beta gamma delta");
    m.line("beta again BETA");
    m.line("end");
    let mut sc = LineScratch::default();
    let mut found = Vec::new();
    let mut from = None;
    while let Some((a, b)) = m.s.find_literal("beta", Dir::Forward, from, false, &mut sc) {
        found.push((pin_cell(&m.s, &a), pin_cell(&m.s, &b)));
        from = Some(a);
    }
    assert_eq!(found.len(), 2);
    // First match "beta" at logical offset 6 wraps no rows at width 10: row 0 cols 6..=9.
    let (a0, a1) = found[0];
    assert_eq!(a0.1, 6);
    assert_eq!(a1.1, 9);
    // A match that wraps: "gamma delta" spans a row boundary.
    let (a, b) =
        m.s.find_literal("ma delt", Dir::Forward, None, false, &mut sc)
            .unwrap();
    assert!(pin_cell(&m.s, &b).0 > pin_cell(&m.s, &a).0);
    // Backward enumerates in reverse.
    let mut back = Vec::new();
    let mut from = None;
    while let Some((a, b)) = m.s.find_literal("beta", Dir::Backward, from, true, &mut sc) {
        back.push((pin_cell(&m.s, &a), pin_cell(&m.s, &b)));
        from = Some(a);
    }
    assert_eq!(back.len(), 3);
    assert_eq!(back[2].0, found[0].0);
    assert!(
        m.s.find_literal("zzz", Dir::Forward, None, false, &mut sc)
            .is_none()
    );
    assert!(
        m.s.find_literal("", Dir::Forward, None, false, &mut sc)
            .is_none()
    );
}

#[test]
fn search_matches_model_under_reflow() {
    for seed in 1..30u64 {
        let (mut m, model) = build(seed, Some(5));
        let mut r = Rng::new(seed);
        let want: usize = model
            .lines()
            .map(|l| {
                let mut n = 0;
                let mut i = 0;
                while let Some(k) = l[i..].find("ab") {
                    n += 1;
                    i += k + 1;
                }
                n
            })
            .sum();
        for _ in 0..4 {
            m.resize(4 + r.below(6), 6 + r.below(40));
            let mut sc = LineScratch::default();
            let mut n = 0;
            let mut from = None;
            while let Some((a, _)) = m.s.find_literal("ab", Dir::Forward, from, false, &mut sc) {
                n += 1;
                from = Some(a);
            }
            // A non-ASCII line never contains "ab" differently; counts must match.
            assert_eq!(n, want, "seed {seed}");
        }
    }
}

#[test]
fn custom_matcher_gets_whole_logical_lines() {
    let mut m = Mini::new(4, 6, Some(4));
    m.line("0123456789");
    let mut sc = LineScratch::default();
    let mut seen = String::new();
    let hit = m.s.search(Dir::Forward, None, false, &mut sc, |t, out| {
        seen = t.to_string();
        if let Some(i) = t.find("5678") {
            out.push((i, i + 4));
        }
    });
    assert!(hit.is_some());
    assert_eq!(seen, "0123456789");
}

/// T-23 RESIZE measurement for the eager reflow: 100 000 history lines, 80 -> 100 columns.
/// Reflow is eager (lazy history conversion is owed to a later milestone), so this prints the
/// real cost for the budget decision instead of asserting one. Run with
/// `cargo test -p apoth-grid --release resize_reflow_100k -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; run on request"]
fn resize_reflow_100k_lines_measured() {
    let mut m = Mini::new(40, 80, None);
    m.s = Screen::with_page_cap(
        40,
        80,
        ScreenConfig {
            history: true,
            limits: Limits {
                bytes: 1 << 30,
                lines: Some(100_000),
            },
        },
        None,
    );
    for i in 0..100_000 {
        m.line(&format!(
            "line {i} the quick brown fox jumps over the lazy dog"
        ));
    }
    let t = std::time::Instant::now();
    let _ = m.s.resize_reflow(40, 100, m.cur, ReflowOpts::default());
    eprintln!(
        "RESIZE eager reflow, {} history rows: {:?}",
        m.s.history_rows(),
        t.elapsed()
    );
}

#[test]
#[ignore = "measurement; run on request"]
fn resize_narrow_100k_lines_measured() {
    // Worst case for the whole-page keep: every page is wider than the new width, so
    // every history line goes through the general path.
    let mut m = Mini::new(40, 100, None);
    m.s = Screen::with_page_cap(
        40,
        100,
        ScreenConfig {
            history: true,
            limits: Limits {
                bytes: 1 << 30,
                lines: Some(100_000),
            },
        },
        None,
    );
    // 95-column lines: every one wraps at 60 columns, so no line takes the fast path.
    for i in 0..100_000 {
        m.line(&format!("{i:0>95}"));
    }
    let t = std::time::Instant::now();
    let _ = m.s.resize_reflow(40, 60, m.cur, ReflowOpts::default());
    eprintln!(
        "RESIZE-NARROW eager reflow, {} history rows: {:?}",
        m.s.history_rows(),
        t.elapsed()
    );
}

// ---- lazy-versus-eager equivalence (T-02 §3 deviation, see reflow.rs) -------------------

/// Everything a reader sees of a screen: every row with its metadata, links, the sizes and
/// every pin's position. Two screens with equal dumps are indistinguishable to readers.
fn screen_dump(s: &Screen, pins: &[PinId]) -> Vec<String> {
    let mut out = vec![format!(
        "rows {} cols {} hist {}",
        s.rows(),
        s.cols(),
        s.history_rows()
    )];
    let mut row = SnapRow::default();
    for a in 0..s.history_rows() + s.rows() {
        assert!(s.copy_abs_row(a, &mut row));
        let links: Vec<Option<String>> = (0..s.cols())
            .map(|x| s.link_at_abs(a, x).map(|l| l.1))
            .collect();
        out.push(format!(
            "{a} {row:?} flags {:?} links {links:?}",
            s.row_flags_abs(a)
        ));
    }
    for &p in pins {
        out.push(format!("pin {:?}", s.pin_pos(p)));
    }
    out
}

/// A seeded script of prints (plain, wide, wrapped, styled, blank, long), tracked pins and a
/// sequence of resizes. Returns a dump after every step.
fn reflow_script(seed: u64, fast: bool) -> (Vec<String>, usize) {
    set_fast_path_off(!fast);
    let before = fast_rows_taken();
    let mut r = Rng::new(seed);
    let mut m = Mini::new(5, 12 + r.below(20), Some(9));
    let mut pins = Vec::new();
    let mut dumps = Vec::new();
    for i in 0..(20 + r.below(40)) {
        m.style = if r.below(4) == 0 {
            Style {
                fg: Color::Rgb(9, 8, 7),
                ..Style::DEFAULT
            }
        } else {
            Style::DEFAULT
        };
        let line = match r.below(6) {
            0 => String::new(),
            1 => random_line(&mut r),
            2 => (0..(30 + r.below(40)))
                .map(|k| (b'a' + (k % 26) as u8) as char)
                .collect(),
            _ => (0..r.below(20))
                .map(|k| (b'A' + (k % 26) as u8) as char)
                .collect(),
        };
        m.line(&line);
        if i % 5 == 2 {
            let (y, x) = (r.below(m.s.rows()), r.below(m.s.cols()));
            if let Some(id) = m.s.track_active(y, x, PinKind::SelectionStart) {
                pins.push(id);
            }
        }
    }
    m.style = Style::DEFAULT;
    dumps.extend(screen_dump(&m.s, &pins));
    for _ in 0..8 {
        let cols = 2 + r.below(60);
        let rows = 3 + r.below(10);
        m.resize(rows, cols);
        dumps.extend(screen_dump(&m.s, &pins));
    }
    set_fast_path_off(false);
    (dumps, fast_rows_taken() - before)
}

#[test]
fn reflow_fast_path_equals_general_path() {
    let mut fast_total = 0;
    for seed in 1..80u64 {
        let (fast, taken) = reflow_script(seed, true);
        let (general, none) = reflow_script(seed, false);
        assert_eq!(
            none, 0,
            "seed {seed}: general run must not use the fast path"
        );
        assert_eq!(fast, general, "seed {seed}");
        fast_total += taken;
    }
    assert!(fast_total > 1000, "fast path barely ran: {fast_total}");
}

#[test]
fn fast_path_is_exact_for_wrapped_and_protected_rows() {
    // A plain row that fits, a wrapped run, a protected row and a prompt row, widened and
    // narrowed: the fast path must give the same rows, flags and cursor as the general path.
    let build = |fast: bool| {
        set_fast_path_off(!fast);
        let mut m = Mini::new(4, 10, Some(8));
        m.line("short");
        m.line("0123456789abcdef");
        m.s.set_row_flag(0, flags::PROMPT_START, true);
        m.s.set_row_block(0, 5);
        let mut out = Vec::new();
        for &(rows, cols) in &[(4, 20), (4, 6), (6, 9), (3, 40)] {
            m.resize(rows, cols);
            out.extend(screen_dump(&m.s, &[]));
        }
        set_fast_path_off(false);
        out
    };
    assert_eq!(build(true), build(false));
}

#[test]
fn snapshot_rows_agree_with_cell_reads() {
    let mut s = Screen::new(4, 12, ScreenConfig::default());
    let styled = CellAttrs {
        style: Style {
            fg: Color::Rgb(1, 2, 3),
            ..Style::DEFAULT
        },
        ..CellAttrs::default()
    };
    let g: Vec<Glyph> = "abcdefgh"
        .chars()
        .map(|c| Glyph {
            cp: c as u32,
            width: 1,
        })
        .collect();
    s.print_run(0, 0, &g, &styled);
    s.print_run(1, 0, &g[..3], &CellAttrs::default());
    s.erase_cells(1, 5, 9, Color::Palette(3), false);
    assert!(s.print_cluster(2, 1, &[0x65, 0x301, 0x302], 1, &styled));
    s.print_run(
        3,
        0,
        &[Glyph {
            cp: 0x4e2d,
            width: 2,
        }],
        &styled,
    );
    let mut row = SnapRow::default();
    let mut text = Vec::new();
    for y in 0..s.rows() {
        s.copy_row(y, &mut row);
        assert_eq!(row.cells.len(), s.cols());
        for x in 0..s.cols() {
            let style = s.cell_abs(s.history_rows() + y, x, &mut text).unwrap();
            let c = row.cells[x];
            let cell = s.cell(y, x);
            if cell.tag() == Tag::BgOnly {
                assert_eq!(c.style.bg, Color::Palette(3), "bg at {y},{x}");
                continue;
            }
            // `cell_abs` reports the default style for empty-tag cells (a wide char's spacer
            // keeps its stored style in the snapshot), so those are compared elsewhere.
            if cell.tag() != Tag::Empty {
                assert_eq!(c.style, style, "style at {y},{x}");
            }
            assert_eq!(c.cp, text.first().copied().unwrap_or(0), "cp at {y},{x}");
            let from = c.cluster_start as usize;
            let got: Vec<u32> = row.clusters[from..][..usize::from(c.cluster_len)].to_vec();
            if cell.tag() == Tag::Cluster {
                assert_eq!(got, text, "cluster at {y},{x}");
            } else {
                assert!(got.is_empty());
            }
            assert_eq!(c.wide, cell.wide(), "wide at {y},{x}");
        }
    }
    // Reuse of the scratch row keeps the same answers.
    s.copy_row(2, &mut row);
    let again = row.cells.clone();
    s.copy_row(2, &mut row);
    assert_eq!(row.cells, again);
}

// ---- whole-page keep versus line-by-line conversion (reflow.rs, page_keepable) ---------

/// What a reader sees of a screen: every row's cells (code point, cluster, style, width,
/// hyperlink, protection, semantic zone), its wrap, prompt and block marks, its logical line
/// text, the first `"ab"` match and the pins. Change sequence numbers, the dirty hint and the
/// `HAS_*` hints are left out: the two conversions may leave them differently, and no reader
/// of history sees them.
fn reader_dump(s: &Screen, pins: &[PinId]) -> Vec<String> {
    let mut out = vec![format!(
        "rows {} cols {} hist {}",
        s.rows(),
        s.cols(),
        s.history_rows()
    )];
    let mut row = SnapRow::default();
    let mut scratch = LineScratch::default();
    for a in 0..s.history_rows() + s.rows() {
        assert!(s.copy_abs_row(a, &mut row));
        assert_eq!(row.cells.len(), s.cols(), "row {a} is not screen-wide");
        out.push(format!(
            "{a} wrap {} prompt {} block {}",
            row.wrapped, row.prompt_start, row.block
        ));
        for (x, c) in row.cells.iter().enumerate() {
            let text = &row.clusters[c.cluster_start as usize..][..usize::from(c.cluster_len)];
            let link = s.link_at_abs(a, x).map(|l| l.1);
            out.push(format!(
                "  {x} cp {} {text:?} style {:?} wide {:?} link {} {link:?} prot {} sem {:?}",
                c.cp, c.style, c.wide, c.link, c.protected, c.semantic
            ));
        }
        let _ = s.logical_line(a, false, &mut scratch);
        out.push(format!("  line {:?}", scratch.text));
    }
    let found = s.find_literal("ab", Dir::Forward, None, false, &mut scratch);
    out.push(format!(
        "first ab {:?}",
        found.map(|(a, b)| (pin_cell(s, &a), pin_cell(s, &b)))
    ));
    for &p in pins {
        out.push(format!("pin {:?}", s.pin_pos(p)));
    }
    out
}

/// A seeded script of output (plain, wide, styled, linked, long), prompt and block marks,
/// tracked pins and resizes, with and without reflow, some protecting a pin. Small pages, so
/// that history spans many of them. Returns the reader dump after every step and how many
/// pages moved whole.
fn keep_script(seed: u64, keep: bool) -> (Vec<String>, usize) {
    set_keep_off(!keep);
    let before = kept_pages_taken();
    let mut r = Rng::new(seed);
    let mut m = Mini::new(3 + r.below(5), 8 + r.below(30), Some(2 + r.below(5) as u16));
    let mut pins: Vec<PinId> = Vec::new();
    let mut dumps = Vec::new();
    for _ in 0..(30 + r.below(60)) {
        match r.below(20) {
            0..=10 => {
                m.style = if r.below(5) == 0 {
                    Style {
                        fg: Color::Rgb(9, 8, 7),
                        ..Style::DEFAULT
                    }
                } else {
                    Style::DEFAULT
                };
                let line = random_line(&mut r);
                m.line(&line);
            }
            11 => {
                let (y, x) = (r.below(m.s.rows()), r.below(m.s.cols()));
                let _ = m.s.print_run(
                    y,
                    x,
                    &[Glyph { cp: 0x4c, width: 1 }],
                    &CellAttrs {
                        link: Some(("id", "https://example.invalid/x")),
                        ..CellAttrs::default()
                    },
                );
            }
            12 | 13 => {
                let (y, x) = (r.below(m.s.rows()), r.below(m.s.cols()));
                if let Some(id) = m.s.track_active(y, x, PinKind::SelectionStart) {
                    pins.push(id);
                }
            }
            14 => {
                let y = r.below(m.s.rows());
                m.s.set_row_flag(y, flags::PROMPT_START, true);
                m.s.set_row_block(y, 1 + r.below(3) as u32);
            }
            _ => {
                let cols = 2 + r.below(50);
                let rows = 2 + r.below(8);
                let protect = if r.below(4) == 0 && !pins.is_empty() {
                    Some(pins[r.below(pins.len())])
                } else {
                    None
                };
                let opts = ReflowOpts {
                    reflow: r.below(6) != 0,
                    protect_from: protect,
                };
                let res = m.s.resize_reflow(rows, cols, m.cur, opts);
                m.cur = res.cursor;
                wide_ok(&m.s);
            }
        }
        m.s.check_invariants().unwrap();
        dumps.extend(reader_dump(&m.s, &pins));
    }
    set_keep_off(false);
    (dumps, kept_pages_taken() - before)
}

#[test]
fn whole_page_keep_equals_line_by_line_conversion() {
    let mut kept_total = 0;
    for seed in 1..=200u64 {
        let (keep, moved) = keep_script(seed, true);
        let (eager, none) = keep_script(seed, false);
        assert_eq!(
            none, 0,
            "seed {seed}: the line-by-line run moved a page whole"
        );
        assert_eq!(keep, eager, "seed {seed}");
        kept_total += moved;
    }
    assert!(kept_total > 100, "the keep path barely ran: {kept_total}");
}

#[test]
fn kept_history_survives_repeated_resizes_and_output() {
    fn run(keep: bool) -> (Vec<String>, usize) {
        set_keep_off(!keep);
        let before = kept_pages_taken();
        let mut m = Mini::new(6, 40, Some(4));
        for i in 0..120 {
            m.line(&format!("row {i} {}", "x".repeat(i % 37)));
        }
        let mut dumps = Vec::new();
        for &(rows, cols) in &[(6, 60), (4, 100), (6, 20), (8, 80), (6, 30), (6, 140)] {
            m.resize(rows, cols);
            dumps.extend(reader_dump(&m.s, &[]));
            for i in 0..15 {
                m.line(&format!("more {i}"));
            }
            m.s.check_invariants().unwrap();
            dumps.extend(reader_dump(&m.s, &[]));
        }
        set_keep_off(false);
        (dumps, kept_pages_taken() - before)
    }
    let (keep, moved) = run(true);
    let (eager, none) = run(false);
    assert_eq!(none, 0);
    assert!(moved > 0, "no page moved whole");
    assert_eq!(keep, eager);
}

#[test]
fn kept_page_reads_are_blank_past_its_width() {
    let mut m = Mini::new(3, 10, Some(2));
    for i in 0..12 {
        m.line(&format!("ab{i}"));
    }
    let before = kept_pages_taken();
    m.resize(3, 24);
    assert!(kept_pages_taken() > before, "no page was kept");
    let mut row = SnapRow::default();
    let mut text = Vec::new();
    for a in 0..m.s.history_rows() {
        assert!(m.s.copy_abs_row(a, &mut row));
        assert_eq!(row.cells.len(), 24);
        for x in 10..24 {
            assert_eq!(row.cells[x].cp, 0, "row {a} col {x}");
            assert!(!row.cells[x].link);
            assert_eq!(row.cells[x].style, Style::DEFAULT);
            assert!(m.s.cell_abs(a, x, &mut text).is_some());
            assert!(text.is_empty(), "row {a} col {x} reads text past the page");
            assert!(m.s.link_at_abs(a, x).is_none());
        }
        assert!(
            row.cells[..2].iter().all(|c| c.cp != 0),
            "row {a} lost text"
        );
    }
    // Output after the resize lands on fresh pages at the new width.
    m.line("0123456789abcdefghijklmn");
    m.s.check_invariants().unwrap();
    assert_eq!(m.s.cols(), 24);
}

#[test]
fn image_round_trip_keeps_mixed_page_widths() {
    let mut m = Mini::new(3, 10, Some(2));
    for i in 0..10 {
        m.line(&format!("ab{i}"));
    }
    m.resize(3, 24);
    for i in 0..4 {
        m.line(&format!("x{i}"));
    }
    let before = reader_dump(&m.s, &[]);
    let meta = m.s.image_meta();
    let pages: Vec<Vec<u8>> = m.s.image_pages().map(|p| p.as_bytes().to_vec()).collect();
    let t = match Screen::from_image(meta, pages) {
        Ok(t) => t,
        Err(e) => panic!("image refused: {e}"),
    };
    t.check_invariants().unwrap();
    assert_eq!(reader_dump(&t, &[]), before);
}

/// Plain text against the general unit path (the raw path of `screen/reflow.rs`), over many
/// widths in both directions: prompt marks and block ids on random rows (also mid-line),
/// tracked pins, a history line limit that evicts whole pages, and the garbage notices.
/// Every row, flag, block, pin, the cursor, the history count and the eviction count must
/// agree with the general path after every resize.
fn plain_raw_script(seed: u64, raw: bool) -> (Vec<String>, usize) {
    set_fast_path_off(!raw);
    let before = fast_rows_taken();
    let mut r = Rng::new(seed);
    let (rows0, cols0) = (3 + r.below(5), 8 + r.below(40));
    let limit = 20 + r.below(80);
    let cap = Some(2 + r.below(7) as u16);
    let mut m = Mini::new(rows0, cols0, cap);
    m.s = Screen::with_page_cap(
        rows0,
        cols0,
        ScreenConfig {
            history: true,
            limits: Limits {
                bytes: 1 << 30,
                lines: Some(limit),
            },
        },
        cap,
    );
    let mut pins = Vec::new();
    let mut dumps = Vec::new();
    for i in 0..(30 + r.below(60)) {
        let len = match r.below(5) {
            0 => 0,
            1 => r.below(12),
            _ => r.below(3 * cols0 + 1),
        };
        let text: String = (0..len)
            .map(|k| (b'a' + ((k * 7 + i) % 26) as u8) as char)
            .collect();
        m.line(&text);
        let y = r.below(m.s.rows());
        match r.below(6) {
            0 => m.s.set_row_flag(y, flags::PROMPT_START, true),
            1 => m.s.set_row_block(y, 1 + r.below(4) as u32),
            _ => {}
        }
        if r.below(4) == 0 {
            let (y, x) = (r.below(m.s.rows()), r.below(m.s.cols()));
            if let Some(id) = m.s.track_active(y, x, PinKind::SelectionStart) {
                pins.push(id);
            }
        }
    }
    dumps.extend(screen_dump(&m.s, &pins));
    for _ in 0..12 {
        let cols = 1 + r.below(70);
        let rows = 2 + r.below(8);
        m.resize(rows, cols);
        let mut garbage = Vec::new();
        m.s.take_garbage(&mut garbage);
        dumps.push(format!("cur {:?} garbage {garbage:?}", m.cur));
        dumps.push(format!("evicted {}", m.s.stats().evicted_pages));
        dumps.extend(screen_dump(&m.s, &pins));
    }
    set_fast_path_off(false);
    (dumps, fast_rows_taken() - before)
}

#[test]
fn plain_raw_path_equals_general_path_over_widths() {
    let mut raw_total = 0;
    let mut evicted_any = false;
    for seed in 1..60u64 {
        let (raw, taken) = plain_raw_script(seed, true);
        let (general, none) = plain_raw_script(seed, false);
        assert_eq!(
            none, 0,
            "seed {seed}: general run must not take the raw path"
        );
        assert_eq!(raw, general, "seed {seed}");
        raw_total += taken;
        evicted_any |= raw
            .iter()
            .any(|l| l.starts_with("evicted ") && l != "evicted 0");
    }
    assert!(raw_total > 1000, "raw path barely ran: {raw_total}");
    assert!(evicted_any, "no script evicted a history page");
}
