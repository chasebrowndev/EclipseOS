// SPDX-License-Identifier: AGPL-3.0-only
//! The cell read-out the canvas draws from: one flat `u32` array per pane.
//!
//! ```text
//! words 0..HDR            header
//!   0 rows            1 cols
//!   2 cursor row      3 cursor col
//!   4 cursor flags    bit0 visible, bit1 wrap pending, bits4..5 shape (0 block,
//!                     1 underline, 2 bar), bit8 blinking
//!   5 pane flags      bit0 alternate screen, bit1 synchronized-output hold (keep the last
//!                     frame), bit2 read-only, bit3 synced, bit4 showing history
//!   6 history rows    primary-screen scrollback rows held
//!   7 view offset     rows scrolled back (0 = live), clamped to 0..=history rows
//!   8 cluster words   length of the cluster table
//!   9 default fg      0x00RRGGBB
//!  10 default bg      0x00RRGGBB
//!  11 cursor colour   0x00RRGGBB
//! words HDR..HDR+256  palette 0..255, 0x00RRGGBB (OSC 4 changes included)
//! then rows*cols cells of CELL_WORDS words, row-major:
//!   0 glyph    code point, 0 for an empty cell, or GLYPH_CLUSTER | word offset into the
//!              cluster table
//!   1 fg   2 bg   3 underline colour   colour words: 0 default,
//!              COLOR_PALETTE | index, COLOR_RGB | 0xRRGGBB
//!   4 flags    bits0..15 attrs (bold 1, faint 2, italic 4, blink 8, inverse 16,
//!              invisible 32, strike 64, overline 128), bits16..18 underline (0 none,
//!              1 single, 2 double, 3 curly, 4 dotted, 5 dashed), bits19..20 width
//!              (0 narrow, 1 wide, 2 spacer tail, 3 spacer head), bit21 hyperlink
//! then the cluster table: `len, cp...` entries
//! ```
//!
//! Colours are not resolved: the page applies inverse, faint and the palette so it can
//! theme and so a palette change needs no new read-out.

use apoth_grid::{Color, SnapRow, Underline, Wide};
use apoth_term::Term;

use crate::session::Pane;

/// Header words.
pub const HDR: usize = 12;
/// Palette words after the header.
pub const PALETTE_WORDS: usize = 256;
/// Words per cell.
pub const CELL_WORDS: usize = 5;
/// Glyph word: the low bits are a word offset into the cluster table.
pub const GLYPH_CLUSTER: u32 = 0x8000_0000;
/// Colour word tag: palette index in the low byte.
pub const COLOR_PALETTE: u32 = 0x0100_0000;
/// Colour word tag: 24-bit RGB in the low bits.
pub const COLOR_RGB: u32 = 0x0200_0000;

/// Pane flag bits (header word 5).
pub mod pane_flag {
    /// Alternate screen showing.
    pub const ALT: u32 = 1;
    /// Synchronized-output hold: keep the last frame.
    pub const HOLD: u32 = 1 << 1;
    /// The server granted read-only access.
    pub const READ_ONLY: u32 = 1 << 2;
    /// A snapshot completed and the stream has no gap.
    pub const SYNCED: u32 = 1 << 3;
    /// Rows from the scrollback are showing.
    pub const HISTORY: u32 = 1 << 4;
}

fn color_word(c: Color) -> u32 {
    match c {
        Color::Default => 0,
        Color::Palette(n) => COLOR_PALETTE | u32::from(n),
        Color::Rgb(r, g, b) => COLOR_RGB | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b),
    }
}

fn rgb(c: (u8, u8, u8)) -> u32 {
    u32::from(c.0) << 16 | u32::from(c.1) << 8 | u32::from(c.2)
}

fn underline_code(u: Underline) -> u32 {
    match u {
        Underline::None => 0,
        Underline::Single => 1,
        Underline::Double => 2,
        Underline::Curly => 3,
        Underline::Dotted => 4,
        Underline::Dashed => 5,
    }
}

fn wide_code(w: Wide) -> u32 {
    match w {
        Wide::Narrow => 0,
        Wide::Wide => 1,
        Wide::SpacerTail => 2,
        Wide::SpacerHead => 3,
    }
}

/// Rows of scrollback the pane can show (0 on the alternate screen).
#[must_use]
pub fn history_rows(term: &Term) -> usize {
    if term.on_alternate() {
        0
    } else {
        term.primary().history_rows()
    }
}

/// Fill `out` with the read-out of `pane`, scrolled `back` rows into history (clamped).
/// Clears the pane's dirty flag.
pub fn read_out(pane: &mut Pane, back: usize, out: &mut Vec<u32>) {
    pane.dirty = false;
    let term = &pane.term;
    let hist = history_rows(term);
    let back = back.min(hist);
    let screen = term.grid();
    let (rows, cols) = (screen.rows(), screen.cols());
    let cur = term.cursor();
    out.clear();
    out.reserve(HDR + PALETTE_WORDS + rows * cols * CELL_WORDS);
    let mut flags = 0;
    if term.on_alternate() {
        flags |= pane_flag::ALT;
    }
    if term.presentation_hold() {
        flags |= pane_flag::HOLD;
    }
    if pane.read_only {
        flags |= pane_flag::READ_ONLY;
    }
    if pane.synced {
        flags |= pane_flag::SYNCED;
    }
    if back > 0 {
        flags |= pane_flag::HISTORY;
    }
    let (fg, bg, cc) = term.colors();
    out.extend_from_slice(&[
        rows as u32,
        cols as u32,
        cur.y as u32,
        cur.x as u32,
        u32::from(cur.visible)
            | u32::from(cur.wrap_pending) << 1
            | u32::from(cur.style.shape) << 4
            | u32::from(cur.style.blink) << 8,
        flags,
        hist as u32,
        back as u32,
        0, // cluster words, patched below
        rgb(fg),
        rgb(bg),
        rgb(cc),
    ]);
    for i in 0..=255u8 {
        out.push(rgb(term.palette(i)));
    }
    let mut clusters: Vec<u32> = Vec::new();
    let mut row = SnapRow::default();
    for y in 0..rows {
        if back == 0 {
            screen.copy_row(y, &mut row);
        } else {
            let primary = term.primary();
            if !primary.copy_abs_row(hist - back + y, &mut row) {
                // Past the live screen's first row: the live rows follow the history.
                screen.copy_row(y.saturating_sub(back), &mut row);
            }
        }
        for x in 0..cols {
            let Some(c) = row.cells.get(x) else {
                out.extend_from_slice(&[0; CELL_WORDS]);
                continue;
            };
            let glyph = if c.cluster_len > 0 {
                let off = clusters.len() as u32;
                clusters.push(u32::from(c.cluster_len));
                clusters.extend_from_slice(row.cluster(c));
                GLYPH_CLUSTER | off
            } else {
                c.cp
            };
            out.extend_from_slice(&[
                glyph,
                color_word(c.style.fg),
                color_word(c.style.bg),
                color_word(c.style.ul_color),
                u32::from(c.style.attrs.0)
                    | underline_code(c.style.underline) << 16
                    | wide_code(c.wide) << 19
                    | u32::from(c.link) << 21,
            ]);
        }
    }
    out[8] = clusters.len() as u32;
    out.extend_from_slice(&clusters);
}

/// The hyperlink URI at `(row, col)` of the read-out `back` rows into history.
#[must_use]
pub fn link_at(pane: &Pane, back: usize, row: usize, col: usize) -> Option<String> {
    let term = &pane.term;
    let hist = history_rows(term);
    let back = back.min(hist);
    if back == 0 {
        return term.grid().link_at(row, col).map(|(_, uri)| uri);
    }
    term.primary()
        .link_at_abs(hist - back + row, col)
        .map(|(_, uri)| uri)
}

/// Drain the event slot into the fixture vocabulary (tests/differential.rs compares these
/// with the native driver's, which `apoth-testkit/src/adapter.rs` produces the same way).
#[cfg(feature = "probe")]
pub fn drain_events(term: &mut Term, out: &mut Vec<String>) {
    let ev = term.events();
    if let Some(t) = ev.title.take() {
        out.push(format!("title:{t}"));
    }
    if let Some(c) = ev.cwd.take() {
        out.push(format!("cwd:{c}"));
    }
    if let Some(p) = ev.progress.take() {
        out.push(format!("progress:{}:{}", p.state, p.value));
    }
    for _ in 0..std::mem::take(&mut ev.bell) {
        out.push("bell".to_string());
    }
    for m in ev.marks.drain(..) {
        match m.exit {
            Some(e) => out.push(format!("mark:{};{e}", m.kind)),
            None => out.push(format!("mark:{}", m.kind)),
        }
    }
    for n in ev.notifications.drain(..) {
        out.push(format!("notify:{}", n.text));
    }
    for c in ev.clipboard.drain(..) {
        out.push(format!("clipboard-set:{}:{}", c.selection, c.data.len()));
    }
    if let Some(sel) = ev.clip_read.take() {
        out.push(format!("clipboard-read:{sel}"));
    }
    for u in ev.vars.drain(..) {
        match u.value {
            Some(val) => out.push(format!("var:{}={val}", u.name)),
            None => out.push(format!("var:{}", u.name)),
        }
    }
    for c in ev.commands.drain(..) {
        out.push(
            if c.finished {
                "command:finished"
            } else {
                "command:started"
            }
            .to_string(),
        );
    }
    ev.colors_changed = false;
}

/// One line per image placement of the active screen, as the native driver reports them.
#[cfg(feature = "probe")]
#[must_use]
pub fn placements(term: &Term) -> Vec<String> {
    term.placements()
        .iter()
        .map(|p| {
            format!(
                "{} row={} col={} cols={} rows={} z={}",
                if p.sixel { "sixel" } else { "kitty" },
                p.row,
                p.col,
                p.cols,
                p.rows,
                p.z
            )
        })
        .collect()
}

/// Text of scrollback row `i` of the primary screen, as the native driver reports it:
/// spacer cells skipped, empty cells as spaces, trailing spaces trimmed.
#[cfg(feature = "probe")]
#[must_use]
pub fn primary_history_text(term: &Term, i: usize) -> Option<String> {
    let primary = term.primary();
    let mut row = SnapRow::default();
    if i >= primary.history_rows() || !primary.copy_abs_row(i, &mut row) {
        return None;
    }
    let mut s = String::new();
    for c in &row.cells {
        if matches!(c.wide, Wide::SpacerTail | Wide::SpacerHead) {
            continue;
        }
        let t: String = if c.cluster_len > 0 {
            row.cluster(c)
                .iter()
                .filter_map(|&u| char::from_u32(u))
                .collect()
        } else if c.cp != 0 {
            char::from_u32(c.cp).map(String::from).unwrap_or_default()
        } else {
            String::new()
        };
        if t.is_empty() {
            s.push(' ');
        } else {
            s.push_str(&t);
        }
    }
    s.truncate(s.trim_end_matches(' ').len());
    Some(s)
}
