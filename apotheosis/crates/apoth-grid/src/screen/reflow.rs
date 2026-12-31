// SPDX-License-Identifier: AGPL-3.0-only
//! Reflow on column resize (T-02 §3, SCROLLBACKSEARCH-22, VTCORE-07/08).
//!
//! The primary screen re-wraps soft-wrapped runs as logical lines at the new width. Pins,
//! the cursor, block ids, semantic bits, hyperlinks and prompt marks are carried; wide cells
//! never split (a wide cell that does not fit the last column leaves a `SpacerHead` and
//! wraps, the wrap flag preserved); every rewritten row gets a fresh change sequence and the
//! next snapshot is `Full`. The alternate screen never reflows.
//!
//! The conversion is eager and runs in the same call under the caller's lock. Three paths:
//!
//! - A history page that holds only single, unwrapped lines with no wide character, and that
//!   is no wider than the new width, moves into the new screen whole (`page_keepable`). Its
//!   lines convert to themselves, so no cell is copied. Its own column count stays with it:
//!   every reader treats a column past a page's width as blank ([`Page::cell`] and the
//!   snapshot fill do), and the page never takes a new row (`open_row` opens a fresh page at
//!   the screen width). Pins and rows map one to one.
//! - A logical line whose cells are all plain (narrow scalars, no style, link or cluster)
//!   is placed as raw words: unit `o` of the line goes to row `o / cols`, column `o % cols`,
//!   so each new row is one or two runs copied from the source rows (`plain_line`,
//!   `place_plain`). A single row that fits the new width is the one-row case of this.
//! - Every other line takes the general unit path.
//!
//! Old pages are handed back to the pool as the walk passes their last row, and a new page
//! takes any recycled buffer (`PagePool::acquire`), so the new width reuses the old width's
//! memory instead of first-touching fresh pages.
//!
//! The paths produce the same readable state; `tests_reflow` compares them with
//! `set_keep_off` and `set_fast_path_off`. The lazy, page-by-page conversion of T-02 §3
//! (wrap_width tag, slices of <= 1 page or 200 us) and LZ4 cold-page compression (T-02 §4,
//! needs `lz4_flex`, which the orchestrator must add) are SPEC DEVIATIONS owed to a later
//! milestone: a converted-on-idle page would need every `&self` reader of history
//! (`copy_abs_row`, `cell_abs`, search, selection, `apoth-term` snapshots) to convert first,
//! which the current signatures do not allow. The budget `RESIZE` (T-23, 50 ms) is the
//! acceptance criterion; it is measured by `tests_reflow::resize_narrow_100k_lines_measured`,
//! `tests_reflow::resize_reflow_100k_lines_measured` and `apoth-bench` (T-23 RESIZE,
//! RESIZE-NARROW).
//! The per-row loop allocates nothing once the scratch vectors are warm.

use super::*;

/// Reflow options (config-ready: `scrollback.reflow`, `reflow.protect-prompt`).
#[derive(Clone, Copy, Debug)]
pub struct ReflowOpts {
    /// `false` truncates/pads instead of re-wrapping (`scrollback.reflow #false`).
    pub reflow: bool,
    /// A pin at the start of the live prompt: rows from its row down are truncated or
    /// padded, never re-wrapped (the shell redraws them; SHELLINTEGRATION-10).
    pub protect_from: Option<PinId>,
}

impl Default for ReflowOpts {
    fn default() -> Self {
        ReflowOpts {
            reflow: true,
            protect_from: None,
        }
    }
}

/// What [`Screen::resize_reflow`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reflowed {
    /// Visible rows after the (clamped) resize.
    pub rows: usize,
    /// Columns after the (clamped) resize.
    pub cols: usize,
    /// New cursor position `(row, col)` in the active area.
    pub cursor: (usize, usize),
    /// Rows pushed from the top of the old view into scrollback (net).
    pub pushed: usize,
    /// Whether rows were actually re-wrapped.
    pub reflowed: bool,
}

/// One source unit: a cell, or a wide cell with its tail (`w == 2`).
#[derive(Clone, Copy)]
struct Unit {
    /// Offset of the unit's first cell within the logical line.
    off: u32,
    /// Index into the line's row table.
    rm: u32,
    /// Column in the source row.
    x: u16,
    /// Columns (1 or 2).
    w: u8,
    /// Nothing to copy.
    blank: bool,
}

#[derive(Clone, Copy)]
struct RowMeta {
    pi: u32,
    pos: u32,
    prefix: u32,
    len: u32,
    flags: u16,
    block: u32,
}

#[derive(Clone, Copy)]
struct PinIn {
    abs: usize,
    col: u16,
    idx: usize,
}

struct Builder<'a> {
    fresh: Vec<Page>,
    pool: &'a mut PagePool,
    spec: PageSpec,
    ceil: Ceil,
    serial: u64,
    nc: usize,
    seq: u64,
    degraded: u64,
    rows: usize,
}

impl Builder<'_> {
    /// Open a blank row; returns `(page index, position)`.
    fn new_row(&mut self, flags: u16, block: u32) -> (usize, usize) {
        let pos = open_row(
            &mut self.fresh,
            self.pool,
            self.spec,
            &mut self.serial,
            self.nc as u16,
        );
        let di = self.fresh.len() - 1;
        let p = &mut self.fresh[di];
        p.touch(pos, self.seq);
        p.or_row_flags(pos, flags);
        p.set_row_block(pos, block);
        self.rows += 1;
        (di, pos)
    }

    fn copy(&mut self, di: usize, dpos: usize, dc: usize, src: &Page, spos: usize, sc: usize) {
        let mut lossy = false;
        loop {
            match self.fresh[di].import_cell(dpos, dc, src, spos, sc, lossy) {
                Ok(()) => return,
                Err(w) => match self.fresh[di].grown_with(w, &self.ceil) {
                    Some(n) => self.fresh[di] = n,
                    None => {
                        lossy = true;
                        self.degraded += 1;
                    }
                },
            }
        }
    }
}

fn old_at(starts: &[usize], abs: usize) -> (usize, usize) {
    let pi = starts.partition_point(|&s| s <= abs) - 1;
    (pi, abs - starts[pi])
}

/// [`old_at`] for a walk: the rows come in order, so the page of the previous lookup (`hint`)
/// is tried first.
fn old_at_hint(starts: &[usize], hint: &mut usize, abs: usize) -> (usize, usize) {
    let cached = *hint;
    let pi = if starts[cached] <= abs && abs < starts[cached + 1] {
        cached
    } else {
        starts.partition_point(|&s| s <= abs) - 1
    };
    *hint = pi;
    (pi, abs - starts[pi])
}

#[cfg(test)]
thread_local! {
    /// Tests turn the single-row fast path off to get the general path's result to compare.
    static FAST_PATH_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Rows the fast path moved on this thread (tests check that it ran).
    static FAST_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the single-row raw-copy fast path may run (always, outside tests).
#[cfg(test)]
#[inline]
fn fast_path_enabled() -> bool {
    !FAST_PATH_OFF.with(std::cell::Cell::get)
}

#[cfg(not(test))]
#[inline]
fn fast_path_enabled() -> bool {
    true
}

/// Count one row moved by the fast path (tests only).
#[cfg(test)]
fn note_fast_row() {
    FAST_ROWS.with(|c| c.set(c.get() + 1));
}

#[cfg(not(test))]
#[inline]
fn note_fast_row() {}

#[cfg(test)]
thread_local! {
    /// Tests turn the whole-page keep off to get the line-by-line result to compare.
    static KEEP_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Pages the keep path moved whole on this thread (tests check that it ran).
    static KEPT_PAGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether history pages may move whole (always, outside tests).
#[cfg(test)]
#[inline]
fn keep_enabled() -> bool {
    !KEEP_OFF.with(std::cell::Cell::get)
}

#[cfg(not(test))]
#[inline]
fn keep_enabled() -> bool {
    true
}

/// Count one page moved whole (tests only).
#[cfg(test)]
fn note_kept_page() {
    KEPT_PAGES.with(|c| c.set(c.get() + 1));
}

#[cfg(not(test))]
#[inline]
fn note_kept_page() {}

/// Test seam: turn the whole-page keep off on this thread.
#[cfg(test)]
pub(crate) fn set_keep_off(off: bool) {
    KEEP_OFF.with(|c| c.set(off));
}

/// Test seam: pages moved whole on this thread, since the start of the thread.
#[cfg(test)]
pub(crate) fn kept_pages_taken() -> usize {
    KEPT_PAGES.with(std::cell::Cell::get)
}

/// Test seam: turn the fast path off on this thread.
#[cfg(test)]
pub(crate) fn set_fast_path_off(off: bool) {
    FAST_PATH_OFF.with(|c| c.set(off));
}

/// Test seam: rows moved by the fast path on this thread, since the last reset.
#[cfg(test)]
pub(crate) fn fast_rows_taken() -> usize {
    FAST_ROWS.with(std::cell::Cell::get)
}

/// Whether history page `pg` may move into a screen `nc` columns wide as it is. Every row
/// must be one unwrapped line (no `WRAPPED`, no `WRAP_CONT`, and the previous row not
/// `WRAPPED`) with no wide character, and the page must be no wider than `nc`. Such a line
/// converts to itself: its cells, prompt mark and block carry over, and its flags come out as
/// the general path leaves them (the change sequence and the dirty hint are not reader state
/// for history rows, and the renderer's `Full` snapshot covers the active area).
fn page_keepable(pg: &Page, nc: usize, prev_wrapped: bool) -> bool {
    let n = pg.used_rows();
    if prev_wrapped || n == 0 || pg.cols() > nc {
        return false;
    }
    (0..n)
        .all(|r| pg.row_flags(r) & (flags::WRAPPED | flags::WRAP_CONT) == 0 && !pg.row_has_wide(r))
}

/// The page at index `pi` of the old page list. A kept page is taken out of the list when it
/// moves; no later row reads it, because every read is of a row at or after the row being
/// converted.
fn page_at(old: &[Option<Page>], pi: usize) -> &Page {
    old[pi]
        .as_ref()
        .expect("reflow reads a page it already moved")
}

/// Row metadata of the logical line `range` when every cell the general path would copy is
/// plain ([`Page::row_is_plain`]); `false` otherwise. Lengths follow the general path: a row
/// that is not the line's last is `oc` cells, the last row is trimmed of trailing blanks and
/// kept through the cursor (`cursor` is `(absolute row, column)`).
fn plain_line(
    old: &[Option<Page>],
    starts: &[usize],
    range: (usize, usize),
    oc: usize,
    cursor: (usize, usize),
    out: &mut Vec<RowMeta>,
    hint: &mut usize,
) -> bool {
    out.clear();
    let (abs, end) = range;
    let mut prefix = 0u32;
    for r in abs..end {
        let (pi, pos) = old_at_hint(starts, hint, r);
        let pg = page_at(old, pi);
        let mut len = oc;
        if r + 1 == end {
            len = len.min(pg.row_high_water(pos));
            while len > 0 && pg.cell(pos, len - 1) == Cell::EMPTY {
                len -= 1;
            }
            if r == cursor.0 {
                len = len.max(cursor.1 + 1);
            }
        }
        if !pg.row_is_plain(pos, len) {
            return false;
        }
        out.push(RowMeta {
            pi: pi as u32,
            pos: pos as u32,
            prefix,
            len: len as u32,
            flags: pg.row_flags(pos),
            block: pg.row_block(pos),
        });
        prefix += len as u32;
    }
    true
}

/// Place the plain logical line `meta` (`total` cells) as new rows of `b`. The general path's
/// result for such a line: every new row but the last is `WRAPPED`, every row after the first
/// is `WRAP_CONT` with the block of the source row its first cell came from, and a source row
/// (not the first) whose first cell starts a new row carries its `PROMPT_START`. Returns the
/// index of the last new row holding a non-blank cell.
fn place_plain(
    b: &mut Builder<'_>,
    old: &[Option<Page>],
    meta: &[RowMeta],
    total: usize,
) -> Option<usize> {
    let nc = b.nc;
    let rows_n = total.max(1).div_ceil(nc);
    let mut content = None;
    // The source row holding the current offset; the next source row whose start is unread.
    let mut rm = 0usize;
    let mut next_start = 0usize;
    for k in 0..rows_n {
        let (o0, o1) = (k * nc, (k * nc + nc).min(total));
        while rm + 1 < meta.len() && (meta[rm].prefix + meta[rm].len) as usize <= o0 {
            rm += 1;
        }
        let (flags_in, block) = if k == 0 {
            (0, meta[0].block)
        } else {
            (flags::WRAP_CONT, meta[rm].block)
        };
        let (di, dpos) = b.new_row(flags_in, block);
        if k + 1 < rows_n {
            b.fresh[di].or_row_flags(dpos, flags::WRAPPED);
        }
        if k == 0 && meta[0].flags & flags::PROMPT_START != 0 {
            b.fresh[di].or_row_flags(dpos, flags::PROMPT_START);
        }
        while next_start < meta.len() && (meta[next_start].prefix as usize) < o1 {
            let m = meta[next_start];
            if next_start != 0 && m.len > 0 && m.flags & flags::PROMPT_START != 0 {
                b.fresh[di].or_row_flags(dpos, flags::PROMPT_START);
            }
            next_start += 1;
        }
        let mut o = o0;
        let mut dc = 0usize;
        while o < o1 {
            while (meta[rm].prefix + meta[rm].len) as usize <= o {
                rm += 1;
            }
            let m = meta[rm];
            let sc = o - m.prefix as usize;
            let n = (m.len as usize - sc).min(o1 - o);
            let src = page_at(old, m.pi as usize);
            if b.fresh[di].copy_plain_span(dpos, dc, src, m.pos as usize, sc, n) {
                content = Some(k);
            }
            o += n;
            dc += n;
        }
    }
    content
}

/// Map a position of the plain line `meta` (`total` cells, `nc` columns) to `(row within the
/// line, column)`, as the general path's `map` does: a position past the last cell lands
/// after it, clamped to the last column.
fn plain_map(
    meta: &[RowMeta],
    total: usize,
    nc: usize,
    rm: usize,
    col: usize,
    force_prefix: bool,
) -> (usize, u16) {
    if total == 0 {
        return (0, col.min(nc - 1) as u16);
    }
    let m = meta[rm];
    let prefix = m.prefix as usize;
    let off = if force_prefix {
        prefix
    } else if rm + 1 == meta.len() {
        prefix + col
    } else {
        prefix + col.min(m.len as usize)
    };
    if off >= total {
        let last = total - 1;
        let c = (last % nc + 1 + (off - total)).min(nc - 1);
        return (last / nc, c as u16);
    }
    (off / nc, (off % nc) as u16)
}

impl Screen {
    /// Resize to `rows x cols`, re-wrapping the primary screen and its history when the
    /// width changes. `cursor` is the cursor's active-area position; the returned
    /// [`Reflowed::cursor`] is where it is afterwards. Tracked pins follow their content; pins
    /// on rows that no longer exist become garbage.
    ///
    /// Falls back to [`Screen::resize_keeping`] (truncate/pad, no re-wrap) on the alternate
    /// screen, when only the rows change, or when `opts.reflow` is false.
    pub fn resize_reflow(
        &mut self,
        rows: usize,
        cols: usize,
        cursor: (usize, usize),
        opts: ReflowOpts,
    ) -> Reflowed {
        let nc = cols.clamp(1, u16::MAX as usize);
        let mut nr = rows.clamp(1, u16::MAX as usize);
        if nr * nc > MAX_CELLS {
            nr = (MAX_CELLS / nc).max(1);
        }
        if !opts.reflow || !self.history || nc == self.cols {
            let r = self.resize_keeping(rows, cols, cursor.0);
            return Reflowed {
                rows: r.rows,
                cols: r.cols,
                cursor: (r.cursor_row, cursor.1.min(r.cols - 1)),
                pushed: r.pushed,
                reflowed: false,
            };
        }
        self.reflow_rebuild(nr, nc, cursor, opts)
    }

    fn reflow_rebuild(
        &mut self,
        nr: usize,
        nc: usize,
        cursor: (usize, usize),
        opts: ReflowOpts,
    ) -> Reflowed {
        // Rows hidden by `scrollback.lines` are not part of the walk: drop them first
        // (same geometry, nothing trimmed or appended; pins follow the rebuild).
        if self.head_off > 0 {
            self.rebuild(self.rows, self.cols, 0, 0, 0);
        }
        let (or, oc) = (self.rows, self.cols);
        let cy = cursor.0.min(or - 1);
        let cx = cursor.1.min(oc - 1);
        let total_old = self.total_rows;
        let old_top = total_old - or;
        let cursor_abs = old_top + cy;
        let prot_abs = opts
            .protect_from
            .and_then(|id| self.pin_pos(id))
            .map_or(usize::MAX, |(a, _)| a);

        // Gather pins (remap visits live pins in a stable order).
        let mut raw: Vec<Pin> = Vec::new();
        self.pins.remap(|p| {
            raw.push(*p);
            Some(*p)
        });

        let old = std::mem::take(&mut self.pages);
        let mut starts: Vec<usize> = Vec::with_capacity(old.len() + 1);
        let mut acc = 0;
        for p in &old {
            starts.push(acc);
            acc += p.used_rows();
        }
        starts.push(acc);

        let mut pins_in: Vec<PinIn> = Vec::with_capacity(raw.len());
        for (idx, p) in raw.iter().enumerate() {
            if let Some(pi) = old.iter().position(|pg| pg.serial() == p.serial)
                && let Some(pos) = old[pi].pos_of(p.slot)
            {
                pins_in.push(PinIn {
                    abs: starts[pi] + pos,
                    col: p.col,
                    idx,
                });
            }
        }
        pins_in.sort_by_key(|p| p.abs);
        let mut pin_out: Vec<Option<(usize, u16)>> = vec![None; raw.len()];

        // History pages that move whole: strictly before the cursor's row and the active top,
        // and before the protected rows (see `page_keepable`).
        let limit = old_top.min(prot_abs);
        let mut keep = vec![false; old.len()];
        let mut prev_wrapped = false;
        for (pi, pg) in old.iter().enumerate() {
            keep[pi] =
                keep_enabled() && starts[pi + 1] <= limit && page_keepable(pg, nc, prev_wrapped);
            if pg.used_rows() > 0 {
                prev_wrapped = pg.row_flags(pg.used_rows() - 1) & flags::WRAPPED != 0;
            }
        }
        let mut old: Vec<Option<Page>> = old.into_iter().map(Some).collect();

        let spec = match self.cap {
            Some(c) => PageSpec::with_rows(nc, usize::from(c)),
            None => PageSpec::standard(nc, PAGE_BYTES),
        };
        self.pool.free.clear();
        let seq = self.bump();
        let mut b = Builder {
            fresh: Vec::new(),
            pool: &mut self.pool,
            spec,
            ceil: self.ceil,
            serial: self.next_serial,
            nc,
            seq,
            degraded: 0,
            rows: 0,
        };

        let mut units: Vec<Unit> = Vec::new();
        let mut place: Vec<(u32, u16)> = Vec::new();
        let mut meta: Vec<RowMeta> = Vec::new();
        let mut pptr = 0;
        let mut cursor_new: (usize, u16) = (0, 0);
        let mut top_new = 0usize;
        let mut last_content = 0usize;
        let keep_flags = flags::WRAPPED | flags::WRAP_CONT;

        let mut abs = 0;
        let mut released = 0usize;
        let mut hint = 0usize;
        while abs < total_old {
            // An old page whose rows are all passed is read no more: its buffer feeds the new
            // pages (`PagePool::acquire`), so the new width needs little fresh memory.
            while released < old.len() && starts[released + 1] <= abs {
                if let Some(pg) = old[released].take() {
                    b.pool.free.push(pg.recycle());
                }
                released += 1;
            }
            // ---- whole page: a kept history page is its own converted form ----
            let (kpi, kpos) = old_at_hint(&starts, &mut hint, abs);
            if kpos == 0 && keep[kpi] {
                let pg = old[kpi].take().expect("reflow: page moved twice");
                let n = pg.used_rows();
                let end = abs + n;
                let base = b.rows;
                while pptr < pins_in.len() && pins_in[pptr].abs < end {
                    let p = pins_in[pptr];
                    pin_out[p.idx] = Some((base + (p.abs - abs), p.col.min((nc - 1) as u16)));
                    pptr += 1;
                }
                b.rows += n;
                b.fresh.push(pg);
                note_kept_page();
                abs = end;
                continue;
            }
            let protected = abs >= prot_abs;
            let mut end = abs + 1;
            if !protected {
                while end < total_old {
                    let (pi, pos) = old_at_hint(&starts, &mut hint, end - 1);
                    if page_at(&old, pi).row_flags(pos) & flags::WRAPPED == 0 {
                        break;
                    }
                    end += 1;
                }
            }
            // ---- fast path: one row that fits the new width and holds only plain cells ----
            // Its units would map column to column, so the row moves as raw words. The
            // result, pins and cursor are those of the general path below (tests compare).
            if end == abs + 1 && fast_path_enabled() {
                let (pi, pos) = old_at_hint(&starts, &mut hint, abs);
                let pg = page_at(&old, pi);
                let mut len = oc.min(pg.row_high_water(pos));
                while len > 0 && pg.cell(pos, len - 1) == Cell::EMPTY {
                    len -= 1;
                }
                if abs == cursor_abs {
                    len = len.max(cx + 1);
                }
                if len <= nc && pg.row_is_plain(pos, len) {
                    let first_flags = pg.row_flags(pos);
                    let block = pg.row_block(pos);
                    let line_start = b.rows;
                    let row_flags0 = if protected {
                        first_flags & keep_flags
                    } else {
                        0
                    };
                    let (di, dpos) = b.new_row(row_flags0, block);
                    if first_flags & flags::PROMPT_START != 0 {
                        b.fresh[di].or_row_flags(dpos, flags::PROMPT_START);
                    }
                    let has_content = b.fresh[di].copy_plain_row(dpos, pg, pos, len);
                    note_fast_row();
                    if has_content || block != 0 || first_flags & flags::PROMPT_START != 0 {
                        last_content = last_content.max(line_start);
                    }
                    let at = |col: usize| (line_start, col.min(nc - 1) as u16);
                    if abs == cursor_abs {
                        cursor_new = at(cx);
                    }
                    if abs == old_top {
                        top_new = line_start;
                    }
                    while pptr < pins_in.len() && pins_in[pptr].abs < end {
                        let p = pins_in[pptr];
                        pin_out[p.idx] = Some(at(usize::from(p.col)));
                        pptr += 1;
                    }
                    abs = end;
                    continue;
                }
            }

            // ---- raw path: a logical line of plain cells re-wraps by cell offset ----
            // Unit `o` of the line lands at row `o / nc`, column `o % nc`, so each new row is
            // a run of raw words taken from one or two source rows. Same result as the
            // general path below (tests compare them with `set_fast_path_off`).
            if !protected
                && fast_path_enabled()
                && plain_line(
                    &old,
                    &starts,
                    (abs, end),
                    oc,
                    (cursor_abs, cx),
                    &mut meta,
                    &mut hint,
                )
            {
                let total = meta.last().map_or(0, |m| (m.prefix + m.len) as usize);
                meta.iter().for_each(|_| note_fast_row());
                let line_start = b.rows;
                if let Some(cr) = place_plain(&mut b, &old, &meta, total) {
                    last_content = last_content.max(line_start + cr);
                } else if meta[0].flags & flags::PROMPT_START != 0 || meta[0].block != 0 {
                    last_content = last_content.max(line_start);
                }
                let at = |rm: usize, col: usize, force_prefix: bool| {
                    let (r, c) = plain_map(&meta, total, nc, rm, col, force_prefix);
                    (line_start + r, c)
                };
                if (abs..end).contains(&cursor_abs) {
                    cursor_new = at(cursor_abs - abs, cx, false);
                }
                if (abs..end).contains(&old_top) {
                    top_new = at(old_top - abs, 0, true).0;
                }
                while pptr < pins_in.len() && pins_in[pptr].abs < end {
                    let p = pins_in[pptr];
                    pin_out[p.idx] = Some(at(p.abs - abs, usize::from(p.col), false));
                    pptr += 1;
                }
                abs = end;
                continue;
            }

            // ---- gather units ----
            units.clear();
            meta.clear();
            let mut prefix = 0u32;
            for r in abs..end {
                let (pi, pos) = old_at(&starts, r);
                let pg = page_at(&old, pi);
                let last = r + 1 == end;
                let mut len = oc;
                if last {
                    len = len.min(pg.row_high_water(pos));
                    while len > 0 && pg.cell(pos, len - 1) == Cell::EMPTY {
                        len -= 1;
                    }
                    if r == cursor_abs {
                        len = len.max(cx + 1);
                    }
                } else {
                    let tail = pg.cell(pos, oc - 1);
                    let (ni, np) = old_at(&starts, r + 1);
                    let next_wide = page_at(&old, ni).cell(np, 0).wide() == Wide::Wide;
                    if tail.wide() == Wide::SpacerHead || (tail == Cell::EMPTY && next_wide) {
                        len = oc - 1;
                    }
                }
                let rm = meta.len() as u32;
                meta.push(RowMeta {
                    pi: pi as u32,
                    pos: pos as u32,
                    prefix,
                    len: len as u32,
                    flags: pg.row_flags(pos),
                    block: pg.row_block(pos),
                });
                let mut x = 0;
                while x < len {
                    let c = pg.cell(pos, x);
                    let wide = c.wide() == Wide::Wide
                        && x + 1 < oc
                        && pg.cell(pos, x + 1).wide() == Wide::SpacerTail;
                    let blank = c == Cell::EMPTY
                        || c.wide() == Wide::SpacerHead
                        || (c.wide() == Wide::SpacerTail)
                        || (c.wide() == Wide::Wide && !wide);
                    units.push(Unit {
                        off: prefix + x as u32,
                        rm,
                        x: x as u16,
                        w: if wide { 2 } else { 1 },
                        blank,
                    });
                    x += if wide { 2 } else { 1 };
                }
                prefix += len as u32;
            }
            let total_len = prefix;

            // ---- place units ----
            place.clear();
            let first = meta[0];
            let line_start = b.rows;
            let row_flags0 = if protected {
                first.flags & keep_flags
            } else {
                0
            };
            let (mut di, mut dpos) = b.new_row(row_flags0, first.block);
            let mut row_idx = 0u32;
            let mut col = 0usize;
            let mut content_row: Option<u32> = None;
            if first.flags & flags::PROMPT_START != 0 {
                b.fresh[di].or_row_flags(dpos, flags::PROMPT_START);
            }
            for u in &units {
                let (w, blank) = if usize::from(u.w) > nc {
                    (1usize, true)
                } else {
                    (usize::from(u.w), u.blank)
                };
                if col + w > nc {
                    if protected {
                        place.push((row_idx, (nc - 1) as u16));
                        continue;
                    }
                    if w == 2 && col + 1 == nc {
                        b.fresh[di].put(dpos, col, Cell::spacer_head(), None);
                    }
                    b.fresh[di].or_row_flags(dpos, flags::WRAPPED);
                    let blk = meta[u.rm as usize].block;
                    (di, dpos) = b.new_row(flags::WRAP_CONT, blk);
                    row_idx += 1;
                    col = 0;
                }
                let m = meta[u.rm as usize];
                if u.x == 0 && m.flags & flags::PROMPT_START != 0 && u.rm != 0 {
                    b.fresh[di].or_row_flags(dpos, flags::PROMPT_START);
                }
                place.push((row_idx, col as u16));
                if !blank {
                    let src = page_at(&old, m.pi as usize);
                    b.copy(di, dpos, col, src, m.pos as usize, usize::from(u.x));
                    if w == 2 {
                        b.copy(di, dpos, col + 1, src, m.pos as usize, usize::from(u.x) + 1);
                    }
                    content_row = Some(row_idx);
                }
                col += w;
            }
            if let Some(cr) = content_row {
                last_content = last_content.max(line_start + cr as usize);
            } else if first.flags & flags::PROMPT_START != 0 || first.block != 0 {
                last_content = last_content.max(line_start);
            }

            // ---- map cursor, active top and pins ----
            let map = |rm: usize, col: usize, force_prefix: bool| -> (usize, u16) {
                let m = meta[rm];
                let last = rm + 1 == meta.len();
                let off = if force_prefix {
                    m.prefix
                } else if last {
                    m.prefix + col as u32
                } else {
                    m.prefix + (col as u32).min(m.len)
                };
                if units.is_empty() {
                    return (line_start, col.min(nc - 1) as u16);
                }
                if off >= total_len {
                    let li = units.len() - 1;
                    let (r, c) = place[li];
                    let c =
                        (usize::from(c) + usize::from(units[li].w) + (off - total_len) as usize)
                            .min(nc - 1);
                    return (line_start + r as usize, c as u16);
                }
                let ui = units.partition_point(|u| u.off <= off) - 1;
                let u = units[ui];
                let (r, c) = place[ui];
                let c = (usize::from(c) + (off - u.off) as usize).min(nc - 1);
                (line_start + r as usize, c as u16)
            };
            if (abs..end).contains(&cursor_abs) {
                cursor_new = map(cursor_abs - abs, cx, false);
            }
            if (abs..end).contains(&old_top) {
                top_new = map(old_top - abs, 0, true).0;
            }
            while pptr < pins_in.len() && pins_in[pptr].abs < end {
                let p = pins_in[pptr];
                pin_out[p.idx] = Some({
                    let (r, c) = map(p.abs - abs, usize::from(p.col), false);
                    (r, c)
                });
                pptr += 1;
            }
            abs = end;
        }

        // ---- choose the active area ----
        let mut t = b.rows;
        let c_abs = cursor_new.0;
        let e = (c_abs + 1).max(last_content + 1);
        let s = e.saturating_sub(nr).max(top_new).min(c_abs);
        // Drop rows below the new active area (blank by construction), or pad.
        while t > s + nr {
            let drop_page = {
                let Some(p) = b.fresh.last_mut() else { break };
                debug_assert_eq!(p.cols(), nc, "trimming reached a kept page");
                p.pop_row();
                p.used_rows() == 0
            };
            if drop_page {
                b.fresh.pop();
            }
            t -= 1;
        }
        b.rows = t;
        while b.rows < s + nr {
            b.new_row(0, 0);
        }

        // ---- pins to their new homes ----
        let fresh = std::mem::take(&mut b.fresh);
        let (serial, degraded) = (b.serial, b.degraded);
        let mut fstarts: Vec<usize> = Vec::with_capacity(fresh.len());
        let mut acc = 0;
        for p in &fresh {
            fstarts.push(acc);
            acc += p.used_rows();
        }
        let mut k = 0;
        self.pins.remap(|_| {
            let r = pin_out.get(k).copied().flatten();
            k += 1;
            let (a, c) = r?;
            if a >= s + nr {
                return None;
            }
            let pi = fstarts.partition_point(|&st| st <= a) - 1;
            let q = &fresh[pi];
            Some(Pin {
                serial: q.serial(),
                slot: q.slot_at(a - fstarts[pi]),
                col: c,
                wrap_width: q.wrap_width(),
            })
        });
        self.next_serial = serial;
        self.stats.degraded += degraded;
        self.rows = nr;
        self.cols = nc;
        self.spec = spec;
        self.total_rows = acc;
        self.pages = fresh;
        self.bytes_total = self.pages.iter().map(|p| self.page_logical_bytes(p)).sum();
        drop(old);
        self.epoch += 1;
        self.force_full = true;
        self.pending = None;
        self.enforce_limits();
        Reflowed {
            rows: nr,
            cols: nc,
            cursor: (c_abs - s, cursor_new.1 as usize),
            pushed: s.saturating_sub(top_new),
            reflowed: true,
        }
    }
}
