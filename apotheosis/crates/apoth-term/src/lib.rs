// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic terminal: feed(bytes) -> grid state, PTY replies and events.
//!
//! Governing spec: T-03 (`docs/ECLIPSEOS_SPECS_APOTHEOSIS.md`).
//!
//! `Term::feed` does no I/O and reads no clock: the caller passes `now`. The same bytes
//! in any chunking, with the same `now` sequence, give the same state, replies and events.
//!
//! Decisions that fill spec gaps (reported to the orchestrator):
//! * `Wake` is a plain struct of four flags; the events are the typed [`EventSlot`], which
//!   `Term` owns and the io thread drains; `Term` also creates the `InputMirror` and hands
//!   out an `Arc` of it ([`Term::input_mirror`]).
//! * Configuration arrives in [`TermConfig`] at construction.
//! * The title stack is 10 deep and ignores a push when full.
//! * OSC 52 read (query) never replies from the term: it raises `EventSlot::clip_read` and
//!   main answers under the sequence policy (T-18 §3).
//! * XTGETTCAP (`DCS + q`), DECRQCRA outside `esctest` and XTSAVE are consumed.
//! * OSC 777 `notify;title;body` and OSC 99 (`p=title|body` payloads, optional `e=1` base64) push
//!   a notification event; other OSC 99 payload kinds and chunked assembly are consumed.
//! * A wide character at the last column blanks that cell and wraps (the grid has no
//!   `SpacerHead` writer); with autowrap off it is dropped.
//! * Hyperlinks are not carried across `ED 3` (grid has no history-clear call yet).
#![forbid(unsafe_code)]

pub mod clock;
mod color;
pub mod config;
mod csi;
pub mod events;
// Fuzz bodies read the host clock (`Instant::now`), which wasm32-unknown-unknown lacks.
#[cfg(not(target_arch = "wasm32"))]
pub mod fuzz;
pub mod graphics;
mod machine;
pub mod media;
pub mod modes;
mod osc;
mod sgr;
pub mod shell;
pub mod snapshot;
#[cfg(test)]
mod tests_batch;

use crate::clock::Instant;
use std::sync::Arc;

use apoth_grid::{Screen, SnapRow, Tag, Wide};
use apoth_input::InputMirror;
use apoth_vt::Parser;

pub use color::XTERM_ANSI16;

/// OSC 1337 user variables per pane (T-11 §9): names, name bytes, value bytes.
pub const USER_VARS_MAX: usize = 64;
pub const USER_VAR_NAME_MAX: usize = 64;
pub const USER_VAR_VALUE_MAX: usize = 1024;
/// The image crate this terminal speaks (decode jobs, store types).
pub use apoth_image;
pub use config::{CursorStyle, Rgb, TermConfig, deny};
pub use events::{
    ClipboardSet, CommandEvent, EventSlot, Mark, Notification, Occasion, Progress, ReplyQueue,
    UserVar,
};
pub use graphics::{GraphicsConfig, ImageDraw, PlacementInfo};
pub use media::{
    MediaConfig, MediaCtl, MediaEvent, MediaPlacement, MediaPlay, MediaRequest, MediaSource,
};
pub use modes::{Access, ModeDef, ModeState};
pub use snapshot::{SNAPSHOT_VERSION, SnapError, TermImage};

/// What `feed` tells the io thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wake {
    /// The grid may have changed.
    pub dirty: bool,
    /// Replies are pending.
    pub replies: bool,
    /// Events are pending.
    pub events: bool,
    /// A synchronized-output presentation hold is in force.
    pub hold: bool,
    /// Image decode jobs are waiting for [`Term::take_image_jobs`].
    pub jobs: bool,
    /// Media requests are waiting for [`Term::take_media_requests`].
    pub media: bool,
}

/// Cursor state for the renderer and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorInfo {
    /// Active-area row.
    pub y: usize,
    /// Column.
    pub x: usize,
    /// A wrap is pending (the cursor sits after the last column).
    pub wrap_pending: bool,
    /// DECTCEM.
    pub visible: bool,
    /// Shape and blink.
    pub style: CursorStyle,
}

/// The terminal.
pub struct Term {
    parser: Parser,
    m: machine::Machine,
    /// Bytes that arrived while an image decode or consent held the stream.
    held: Vec<u8>,
}

impl std::fmt::Debug for Term {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Term")
            .field("rows", &self.m.rows)
            .field("cols", &self.m.cols)
            .finish_non_exhaustive()
    }
}

impl Term {
    /// A blank terminal.
    pub fn new(cfg: TermConfig) -> Term {
        let mirror = Arc::new(InputMirror::default());
        Term {
            parser: Parser::new(),
            m: machine::Machine::new(cfg, mirror),
            held: Vec::new(),
        }
    }

    /// Apply `bytes` to the screens. `now` is the caller's clock reading.
    ///
    /// While an image decode or a file-media consent is outstanding ([`Term::blocked`]) the
    /// bytes are held, unparsed, and run when [`Term::image_done`] or
    /// [`Term::graphics_file_decision`] releases the stream; the caller should stop reading
    /// the PTY meanwhile.
    pub fn feed(&mut self, bytes: &[u8], now: Instant) -> Wake {
        self.m.now = Some(now);
        self.m.expire_sync(now);
        if self.m.gfx.blocked() {
            self.held.extend_from_slice(bytes);
            return self.wake(false);
        }
        self.advance(bytes);
        self.m.gfx_collect();
        self.wake(!bytes.is_empty())
    }

    /// Parse `bytes`, stopping after the string terminator that raised an image barrier and
    /// holding the rest.
    fn advance(&mut self, bytes: &[u8]) {
        let n = self
            .parser
            .advance_until(bytes, &mut self.m, |m| m.gfx.blocked());
        if n < bytes.len() {
            self.held.extend_from_slice(&bytes[n..]);
        }
    }

    /// Run held bytes until the stream blocks again or they are gone.
    fn release(&mut self) {
        while !self.m.gfx.blocked() && !self.held.is_empty() {
            let held = std::mem::take(&mut self.held);
            self.advance(&held);
        }
        self.m.gfx_collect();
    }

    /// Timer check without bytes (the sync-output timeout, stale chunked transfers).
    pub fn tick(&mut self, now: Instant) -> Wake {
        self.m.now = Some(now);
        let before = self.m.sync.is_some();
        self.m.expire_sync(now);
        self.m.expire_gfx(now);
        self.wake(before && self.m.sync.is_none())
    }

    fn wake(&self, dirty: bool) -> Wake {
        Wake {
            dirty,
            replies: !self.m.replies.is_empty(),
            events: !self.m.events.is_empty(),
            hold: self.m.sync.is_some(),
            jobs: self.m.gfx.has_jobs(),
            media: self.m.gfx.media.has_requests(),
        }
    }

    /// The earliest timer: the end of the sync-output hold, or a half-received chunked
    /// image going stale.
    pub fn next_deadline(&self) -> Option<Instant> {
        let sync = self.m.sync.map(|s| s + self.m.cfg.sync_timeout_clamped());
        match (sync, self.m.gfx.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    // ---- images (T-15) ------------------------------------------------------------------

    /// The stream is held for an image decode or a file-media consent.
    pub fn blocked(&self) -> bool {
        self.m.gfx.blocked()
    }

    /// Decode jobs for the worker pool (never run them on the io thread).
    pub fn take_image_jobs(&mut self) -> Vec<apoth_image::kitty::DecodeJob> {
        self.m.gfx.take_jobs()
    }

    /// A worker's answer: store and place the image, reply, then run the held bytes.
    pub fn image_done(&mut self, done: apoth_image::kitty::DecodeDone, now: Instant) -> Wake {
        self.m.now = Some(now);
        self.m.gfx_done(done);
        self.release();
        self.wake(true)
    }

    /// Main's answer to [`EventSlot::graphics_file`]; `allow` false has no effect and no
    /// reply. The held bytes run afterwards.
    pub fn graphics_file_decision(&mut self, token: u64, allow: bool, now: Instant) -> Wake {
        self.m.now = Some(now);
        self.m.gfx_decision(token, allow);
        self.release();
        self.wake(true)
    }

    /// Image quads of the current screen for a viewport whose top is absolute row
    /// `top_abs` (counted from the oldest retained row), `rows` tall, bottom to top, showing
    /// the animation frames current at `now`. Returns when an animation frame is due next
    /// (hand it to the frame scheduler; nothing else wakes for it).
    pub fn image_draws(
        &self,
        top_abs: usize,
        rows: usize,
        now: Instant,
        out: &mut Vec<ImageDraw>,
    ) -> Option<Instant> {
        self.m.gfx_draws(top_abs, rows, now, out)
    }

    /// Any `apoth icat` session is open (T-16 §1.1): the caller then compares the pty's
    /// foreground process group after each feed and calls [`Term::bind_image_sessions`].
    pub fn has_image_sessions(&self) -> bool {
        !self.m.gfx.sessions_empty()
    }

    /// Sessions opened with `p=<pid>` since the last call (T-16 §1.1): the caller watches
    /// each pid for exit and calls [`Term::end_image_session`] when it goes, or
    /// [`Term::unwatch_image_session`] when it cannot watch it.
    pub fn take_image_session_pids(&mut self) -> Vec<(u64, i32)> {
        self.m.gfx.take_session_pids()
    }

    /// The pid of session `id` cannot be watched: the foreground process group rule of
    /// [`Term::bind_image_sessions`] applies to it instead.
    pub fn unwatch_image_session(&mut self, id: u64) {
        self.m.gfx.unwatch_session(id);
    }

    /// Session `id` is still open.
    pub fn has_image_session(&self, id: u64) -> bool {
        self.m.gfx.has_session(id)
    }

    /// An open session relies on the process group rule: the caller re-checks it on a
    /// timer while this holds, so a killed command is noticed without further output.
    pub fn has_group_image_sessions(&self) -> bool {
        self.m.gfx.has_group_sessions()
    }

    /// The process of session `id` exited without `a=e`: delete every placement it made.
    /// Returns true when the session was open.
    pub fn end_image_session(&mut self, id: u64) -> bool {
        if !self.m.gfx.has_session(id) {
            return false;
        }
        self.m.session_end(id, true);
        true
    }

    /// Bind sessions opened since the last call to the foreground process group `fg`, and
    /// end (removing every placement) the bound sessions whose group is no longer `fg`.
    /// Returns true when a placement went (redraw).
    pub fn bind_image_sessions(&mut self, fg: i32) -> bool {
        let unbound: Vec<u64> = self.m.gfx.unbound_sessions().collect();
        for id in unbound {
            self.m.gfx.bind_session(id, fg);
        }
        let gone: Vec<u64> = self.m.gfx.sessions_not_in(fg).collect();
        let any = !gone.is_empty();
        for id in gone {
            self.m.session_end(id, true);
        }
        any
    }

    // ---- media (T-16 §2) ----------------------------------------------------------------

    /// Media commands for the caller to carry out (open players, control, close).
    pub fn take_media_requests(&mut self) -> Vec<MediaRequest> {
        self.m.gfx.media.take_requests()
    }

    /// A player's report for placement `key`: frames, ready/ended/error replies.
    pub fn media_event(&mut self, key: u64, ev: MediaEvent, now: Instant) -> Wake {
        self.m.now = Some(now);
        // A new frame redraws; a position or state change too (progress, hover controls).
        let frame = !matches!(ev, MediaEvent::AudioUnavailable);
        self.m.media_event(key, ev);
        self.wake(frame)
    }

    /// Placement `key` takes control `ctl` as if its client had sent it with `a=c` (no reply
    /// is sent): the interface's play/pause click. `Play` on an ended placement restarts
    /// it. An unknown `key` (the placement just went) does nothing. `Wake::media` says a
    /// request waits for [`Term::take_media_requests`].
    pub fn media_control(&mut self, key: u64, ctl: MediaCtl) -> Wake {
        let found = self.m.media_control(key, ctl);
        self.wake(found)
    }

    /// The media placements of the current screen in creation order, for the interface
    /// (hover hit-testing, play/pause, progress). Deterministic: a function of the fed
    /// bytes and the media events only.
    pub fn media_placements(&self) -> Vec<MediaPlacement> {
        self.m.media_placements()
    }

    /// Any media placement exists.
    pub fn has_media(&self) -> bool {
        self.m.gfx.media.has_places()
    }

    /// Any image or media placement is on either screen.
    pub fn has_images(&self) -> bool {
        self.m.gfx.has_places() || self.m.gfx.media.has_places()
    }

    /// Placements of the current screen, oldest first (tests, fixtures).
    pub fn placements(&self) -> Vec<PlacementInfo> {
        self.m.gfx_placements()
    }

    /// The pane's image store (quota tests).
    pub fn image_store(&self) -> &apoth_image::store::ImageStore {
        self.m.gfx.store()
    }

    /// The graphics caps and quotas in force (fuzz invariants).
    pub fn image_store_limits(&self) -> &apoth_image::Limits {
        &self.m.cfg.graphics.limits
    }

    /// True while the renderer should keep the last completed frame (mode 2026).
    pub fn presentation_hold(&self) -> bool {
        self.m.sync.is_some()
    }

    /// Bumped on every size change. Positions a view took before a change (search hits, hint
    /// labels) are stale once it moves.
    pub fn layout_epoch(&self) -> u64 {
        self.m.layout
    }

    /// `scrollback.reflow`, live: applies to the next resize.
    pub fn set_reflow(&mut self, on: bool) {
        self.m.cfg.reflow = on;
    }

    /// Resize; returns the (clamped) size now in force.
    pub fn resize(&mut self, rows: usize, cols: usize) -> (usize, usize) {
        self.m.resize(rows, cols)
    }

    /// Resize to `rows` x `cols` with a new physical cell size `cell_px`. Mode 2048 gets one
    /// report, carrying the new size and cell (REMOTE-24); [`Term::set_cell_px`] followed by
    /// [`Term::resize`] would report the old size first.
    pub fn resize_with_cell(
        &mut self,
        rows: usize,
        cols: usize,
        cell_px: (u32, u32),
    ) -> (usize, usize) {
        self.m.cfg.cell_px = cell_px;
        self.m.resize(rows, cols)
    }

    /// New physical cell size; reports mode 2048 when set, even if rows/cols are unchanged.
    pub fn set_cell_px(&mut self, w: u32, h: u32) {
        self.m.cfg.cell_px = (w, h);
        if self.m.mode_on(false, 2048) {
            self.m.size_report();
        }
    }

    /// Publish input modes to `mirror` from now on (a view swapping in a restored term keeps
    /// the mirror its main thread already reads, T-21 §3).
    pub fn set_input_mirror(&mut self, mirror: Arc<InputMirror>) {
        mirror.store(self.m.published);
        self.m.mirror = mirror;
    }

    /// Apply a reloaded `unicode.*`, `font.cell-width-override`, `keyboard.backspace`,
    /// `keyboard.alt-sends-escape` and `mouse.alternate-scroll-mode`. New widths affect text
    /// printed from now on. A changed key sets its mode now (1036, 1007); a program's own
    /// DECSET still wins until the next change or RIS.
    pub fn set_input_config(
        &mut self,
        widths: apoth_unicode::Widths,
        backspace_bs: bool,
        alt_sends_escape: bool,
        alt_scroll: bool,
    ) {
        let m = &mut self.m;
        if m.cfg.widths.method != widths.method {
            // A new width method ends a program's `?2027` override (UNICODE-04).
            m.set_mode(false, 2027, false);
            m.wide_mode = false;
        }
        m.cfg.widths = widths;
        if m.cfg.backspace_bs != backspace_bs {
            m.cfg.backspace_bs = backspace_bs;
            m.set_mode(false, 67, backspace_bs);
            m.publish();
        }
        if m.cfg.alt_sends_escape != alt_sends_escape {
            m.cfg.alt_sends_escape = alt_sends_escape;
            m.set_mode(false, 1036, alt_sends_escape);
            m.publish();
        }
        if m.cfg.alt_scroll != alt_scroll {
            m.cfg.alt_scroll = alt_scroll;
            m.set_mode(false, 1007, alt_scroll);
            m.publish();
        }
    }

    /// Apply a reloaded `scrollback.snap-on-output`. A changed key sets mode 1010 now; a
    /// program's own DECSET wins until then or RIS.
    pub fn set_snap_on_output(&mut self, on: bool) {
        let m = &mut self.m;
        if m.cfg.snap_on_output != on {
            m.cfg.snap_on_output = on;
            m.set_mode(false, 1010, on);
        }
    }

    /// Live `graphics.kitty`, `graphics.sixel` and `graphics.iterm2` for a running pane
    /// (GRAPHICS-27). The gates read the config at use, so the next APC, sixel or OSC 1337
    /// obeys the new value and DA1 reports it. Stored images are kept.
    pub fn set_graphics_toggles(&mut self, kitty: bool, sixel: bool, iterm2: bool) {
        let g = &mut self.m.cfg.graphics;
        g.kitty = kitty;
        g.sixel = sixel;
        g.iterm2 = iterm2;
    }

    /// Live `shell-integration.enabled` for a running pane (SHELLINTEGRATION-01). Off: OSC 7 and
    /// OSC 133/633 are ignored from the next sequence on; blocks already recorded are kept.
    pub fn set_shell_integration(&mut self, on: bool) {
        self.m.cfg.shell_integration = on;
    }

    /// Live `scrollback.lines` and `scrollback.bytes` for a running pane (SCROLLBACKSEARCH-03).
    /// Both screens take them now: history over a new bound is evicted at once, and later output
    /// obeys it. The stored config keeps them for a screen made later.
    pub fn set_scrollback_limits(&mut self, limits: apoth_grid::Limits) {
        self.m.cfg.scrollback = limits;
        for p in &mut self.m.panes {
            p.grid.set_limits(limits);
        }
    }

    /// Full reset (RIS).
    pub fn reset(&mut self) {
        self.m.ris();
        self.parser = Parser::new();
    }

    /// Host-side `pane.clear-screen`: the effect of `CSI 2 J` and `CSI H`, scrollback kept.
    pub fn clear_screen(&mut self) -> Wake {
        self.m.clear_screen();
        self.wake(true)
    }

    /// Host-side `scrollback.clear`: the effect of `CSI 3 J`.
    pub fn clear_scrollback(&mut self) -> Wake {
        self.m.clear_scrollback();
        self.wake(true)
    }

    /// Host-side `graphics.delete`: one image of the active screen by id, or all of them.
    pub fn graphics_delete(&mut self, id: Option<u32>) -> Wake {
        self.m.graphics_delete(id);
        self.wake(true)
    }

    /// Host-side `pane.reset`: [`Term::reset`] and a redraw wake.
    pub fn reset_wake(&mut self) -> Wake {
        self.reset();
        self.wake(true)
    }

    /// Visible rows.
    pub fn rows(&self) -> usize {
        self.m.rows
    }

    /// Columns.
    pub fn cols(&self) -> usize {
        self.m.cols
    }

    /// The active screen.
    pub fn grid(&self) -> &Screen {
        &self.m.panes[self.m.cur].grid
    }

    /// The active screen, mutably (renderer snapshots).
    pub fn grid_mut(&mut self) -> &mut Screen {
        let c = self.m.cur;
        &mut self.m.panes[c].grid
    }

    /// The primary screen.
    pub fn primary(&self) -> &Screen {
        &self.m.panes[0].grid
    }

    /// The alternate screen.
    pub fn alternate(&self) -> &Screen {
        &self.m.panes[1].grid
    }

    /// True while the alternate screen is shown.
    pub fn on_alternate(&self) -> bool {
        self.m.cur == 1
    }

    /// Cursor position and style.
    pub fn cursor(&self) -> CursorInfo {
        CursorInfo {
            y: self.m.y,
            x: self.m.x,
            wrap_pending: self.m.wrap,
            visible: self.m.mode_on(false, 25),
            style: self.m.cursor_style,
        }
    }

    /// DECRQM state of a mode.
    pub fn mode_state(&self, ansi: bool, num: u16) -> ModeState {
        self.m.mode_state(ansi, num)
    }

    /// Reply queue (main moves units out in arrival order).
    pub fn replies(&mut self) -> &mut ReplyQueue {
        &mut self.m.replies
    }

    /// Event slot.
    pub fn events(&mut self) -> &mut EventSlot {
        &mut self.m.events
    }

    /// Event slot, read-only.
    pub fn events_ref(&self) -> &EventSlot {
        &self.m.events
    }

    /// The lock-free mirror main loads with `Acquire` (T-00 §4.2).
    pub fn input_mirror(&self) -> Arc<InputMirror> {
        self.m.mirror.clone()
    }

    /// Command blocks of the primary screen (T-14 §1).
    pub fn blocks(&self) -> &shell::Blocks {
        &self.m.blocks
    }

    /// The cursor is in an OSC 133 prompt or input zone (T-18 §4 (a), (e)).
    pub fn at_prompt(&self) -> bool {
        self.m.blocks.at_prompt()
    }

    /// Bracketed paste is set and counts as in force: a primary prompt mark has been seen
    /// since it was last set (T-18 §4).
    pub fn bracketed_in_force(&self) -> bool {
        self.m.mode_on(false, 2004) && self.m.bp_prompted
    }

    /// Install the denied sequence classes ([`deny`] bits, T-18 §3). Called between feeds.
    /// Denying `input-modes` also turns off whatever a program had already turned on.
    pub fn set_deny(&mut self, bits: u32) {
        let denied_now = bits & !self.m.cfg.deny;
        self.m.cfg.deny = bits;
        if denied_now & deny::INPUT_MODES != 0 {
            self.m.revoke_input_modes();
        }
    }

    /// The `TERM` the child was started with; XTGETTCAP answers `TN` with it (T-19 §4).
    pub fn set_term_name(&mut self, name: &str) {
        name.clone_into(&mut self.m.cfg.term_name);
    }

    /// Denied sequence classes now in force.
    pub fn deny_bits(&self) -> u32 {
        self.m.cfg.deny
    }

    /// Current title (sanitised).
    pub fn title(&self) -> &str {
        &self.m.title
    }

    /// Palette entry.
    pub fn palette(&self, i: u8) -> Rgb {
        self.m.palette[usize::from(i)]
    }

    /// Change the default colours (a theme change, T-17 §2). A colour the running program
    /// has not changed (it still equals the old default) follows; one it set (OSC 4/10-12)
    /// keeps its value. When the light/dark class changes and mode 2031 is set, the
    /// `CSI ? 997 ; 1|2 n` report is queued (T-10 §7).
    pub fn set_default_colors(
        &mut self,
        fg: Rgb,
        bg: Rgb,
        cursor: Rgb,
        ansi: [Rgb; 16],
        dark: bool,
    ) {
        let m = &mut self.m;
        let c = &m.cfg;
        if (c.fg, c.bg, c.cursor_color, c.ansi, c.dark) == (fg, bg, cursor, ansi, dark) {
            return;
        }
        let follow = |cur: &mut Rgb, old: Rgb, new: Rgb| {
            if *cur == old {
                *cur = new;
            }
        };
        follow(&mut m.fg, m.cfg.fg, fg);
        follow(&mut m.bg, m.cfg.bg, bg);
        follow(&mut m.cursor_color, m.cfg.cursor_color, cursor);
        for (i, new) in ansi.iter().enumerate() {
            follow(&mut m.palette[i], m.cfg.ansi[i], *new);
        }
        let flipped = m.cfg.dark != dark;
        m.cfg.fg = fg;
        m.cfg.bg = bg;
        m.cfg.cursor_color = cursor;
        m.cfg.ansi = ansi;
        m.cfg.dark = dark;
        m.colors_moved();
        if flipped && m.mode_on(false, 2031) {
            let v = if dark { 1 } else { 2 };
            m.reply_str(format!("\x1b[?997;{v}n"));
        }
    }

    /// Default foreground, background and cursor colours now in force.
    pub fn colors(&self) -> (Rgb, Rgb, Rgb) {
        (self.m.fg, self.m.bg, self.m.cursor_color)
    }

    /// OSC 1337 user variables, by name.
    pub fn user_vars(&self) -> &std::collections::BTreeMap<String, String> {
        &self.m.user_vars
    }

    /// Kitty keyboard flags of the active screen.
    pub fn kitty_flags(&self) -> u32 {
        self.m.kitty.current()
    }

    /// Text of visible row `y` (spacer cells skipped, blanks as spaces, not trimmed).
    pub fn row_text(&self, y: usize) -> String {
        row_text(self.grid(), y)
    }
}

/// Text of row `y` of `g`.
pub fn row_text(g: &Screen, y: usize) -> String {
    let mut s = String::new();
    let mut cps = Vec::new();
    for x in 0..g.cols() {
        let c = g.cell(y, x);
        match c.wide() {
            Wide::SpacerTail => continue,
            Wide::SpacerHead => {
                s.push(' ');
                continue;
            }
            _ => {}
        }
        match c.tag() {
            Tag::Scalar | Tag::Cluster => {
                g.cell_text(y, x, &mut cps);
                for &cp in &cps {
                    s.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                }
            }
            _ => s.push(' '),
        }
    }
    s
}

/// Text of row `abs` counted from the oldest retained row (scrollback excerpts).
pub fn abs_row_text(g: &Screen, abs: usize) -> Option<String> {
    let mut row = SnapRow::default();
    if !g.copy_abs_row(abs, &mut row) {
        return None;
    }
    let mut s = String::new();
    for c in &row.cells {
        match c.wide {
            Wide::SpacerTail => continue,
            Wide::SpacerHead => {
                s.push(' ');
                continue;
            }
            _ => {}
        }
        if c.cluster_len > 0 {
            for &cp in row.cluster(c) {
                s.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
            }
        } else if c.cp == 0 {
            s.push(' ');
        } else {
            s.push(char::from_u32(c.cp).unwrap_or('\u{fffd}'));
        }
    }
    Some(s)
}

#[cfg(test)]
mod input_config_tests {
    use super::*;

    /// SCROLLBACKSEARCH-03: a live `scrollback.lines` change reaches a running pane's history.
    /// Eviction is by whole pages (T-02 §4), so the history falls to about one page rather than
    /// to the exact line count; the test feeds enough output for several pages.
    #[test]
    fn a_live_scrollback_limit_applies_to_the_running_screen() {
        let now = Instant::now();
        let mut t = Term::new(TermConfig {
            rows: 5,
            cols: 20,
            ..TermConfig::default()
        });
        let mut text = Vec::new();
        for i in 0..20_000 {
            text.extend_from_slice(format!("line {i}\r\n").as_bytes());
        }
        t.feed(&text, now);
        let before = t.grid().history_rows();
        assert!(before > 10_000, "history before the change: {before}");
        t.set_scrollback_limits(apoth_grid::Limits {
            bytes: 64 << 20,
            lines: Some(10),
        });
        let after = t.grid().history_rows();
        assert!(
            after < before / 2,
            "the new bound evicts at once: {before} -> {after}"
        );
        t.feed(&text, now);
        assert!(
            t.grid().history_rows() < before / 2,
            "later output obeys the bound too"
        );
        // The limit is part of the stored config: a screen made later (a history clear) takes it.
        assert_eq!(t.m.cfg.scrollback.lines, Some(10));
    }

    /// CONFIG-31: `set_graphics_toggles` reaches a running pane both ways: DA1 names sixel only
    /// while it is on, and a kitty APC is answered only while kitty graphics are on.
    #[test]
    fn live_graphics_toggles_change_da1_and_kitty_both_ways() {
        let now = Instant::now();
        let mut t = Term::new(TermConfig::default());
        let da1 = |t: &mut Term| {
            t.feed(b"\x1b[c", now);
            String::from_utf8(t.replies().take_all()).unwrap()
        };
        assert_eq!(da1(&mut t), "\x1b[?62;4;22c");
        t.set_graphics_toggles(true, false, true);
        assert_eq!(da1(&mut t), "\x1b[?62;22c", "sixel off");
        t.set_graphics_toggles(true, true, true);
        assert_eq!(da1(&mut t), "\x1b[?62;4;22c", "sixel back on");
        // A kitty query (`a=q`, 1x1 RGB, no data) is answered with OK only while kitty is on.
        let query = b"\x1b_Gi=31,s=1,v=1,a=q,f=24;AAAA\x1b\\";
        t.set_graphics_toggles(false, true, true);
        t.feed(query, now);
        assert!(
            t.replies().take_all().is_empty(),
            "kitty off answers nothing"
        );
        t.set_graphics_toggles(true, true, true);
        t.feed(query, now);
        let r = String::from_utf8(t.replies().take_all()).unwrap();
        assert!(r.contains("OK"), "kitty back on: {r:?}");
    }

    #[test]
    fn backspace_bs_starts_set_survives_reset_and_reloads() {
        let mut t = Term::new(TermConfig {
            backspace_bs: true,
            ..TermConfig::default()
        });
        let mirror = Arc::new(InputMirror::default());
        t.set_input_mirror(mirror.clone());
        let bs = |m: &InputMirror| m.load().raw().0 & apoth_input::modes::bit::DECBKM != 0;
        assert!(bs(&mirror));
        t.reset();
        assert!(bs(&mirror), "RIS returns to the configured key");
        t.set_input_config(apoth_unicode::Widths::default(), false, true, true);
        assert!(!bs(&mirror));
    }

    #[test]
    fn mode_1010_starts_from_config_and_reloads() {
        let mut t = Term::new(TermConfig {
            snap_on_output: true,
            ..TermConfig::default()
        });
        assert_eq!(t.mode_state(false, 1010), ModeState::Set);
        t.reset();
        assert_eq!(t.mode_state(false, 1010), ModeState::Set);
        t.set_snap_on_output(false);
        assert_eq!(t.mode_state(false, 1010), ModeState::Reset);
    }

    #[test]
    fn a_new_width_method_ends_the_2027_override() {
        let mut widths = apoth_unicode::Widths {
            method: apoth_unicode::WidthMethod::Wcswidth,
            ..apoth_unicode::Widths::default()
        };
        let mut t = Term::new(TermConfig {
            widths: widths.clone(),
            ..TermConfig::default()
        });
        t.feed(b"\x1b[?2027h", crate::clock::Instant::now());
        t.set_input_config(widths.clone(), false, true, true);
        assert_eq!(t.mode_state(false, 2027), ModeState::Set, "same method");
        widths.method = apoth_unicode::WidthMethod::Unicode;
        t.set_input_config(widths.clone(), false, true, true);
        widths.method = apoth_unicode::WidthMethod::Wcswidth;
        t.set_input_config(widths, false, true, true);
        assert_eq!(t.mode_state(false, 2027), ModeState::Reset);
    }

    #[test]
    fn alt_sends_escape_and_alt_scroll_start_from_config() {
        use apoth_input::modes::bit;
        let mut t = Term::new(TermConfig {
            alt_sends_escape: false,
            alt_scroll: false,
            ..TermConfig::default()
        });
        let mirror = Arc::new(InputMirror::default());
        t.set_input_mirror(mirror.clone());
        let raw = |m: &InputMirror| m.load().raw().0;
        let on = |m: &InputMirror, b: u64| raw(m) & b != 0;
        assert!(!on(&mirror, bit::ALT_ESC), "keyboard.alt-sends-escape off");
        assert!(
            !on(&mirror, bit::ALT_SCROLL_1007),
            "mouse.alternate-scroll-mode off"
        );
        // A program still owns the modes: DECSET 1036 and 1007 turn them on.
        t.feed(b"\x1b[?1036h\x1b[?1007h", crate::clock::Instant::now());
        assert!(on(&mirror, bit::ALT_ESC) && on(&mirror, bit::ALT_SCROLL_1007));
        t.reset();
        assert!(
            !on(&mirror, bit::ALT_ESC) && !on(&mirror, bit::ALT_SCROLL_1007),
            "RIS returns to the configured defaults"
        );
        t.set_input_config(apoth_unicode::Widths::default(), false, true, true);
        assert!(on(&mirror, bit::ALT_ESC) && on(&mirror, bit::ALT_SCROLL_1007));
        t.set_input_config(apoth_unicode::Widths::default(), false, false, false);
        assert!(!on(&mirror, bit::ALT_ESC) && !on(&mirror, bit::ALT_SCROLL_1007));
    }
}
