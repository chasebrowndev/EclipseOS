// SPDX-License-Identifier: AGPL-3.0-only
//! The view side of a mux stream: records in, one terminal per pane out (ADR 0123).
//!
//! Plain Rust with no pointers, so everything here is tested natively. The sync rules are
//! the native view's (`apotheosis/src/attach.rs`): `SnapBegin`..`SnapEnd` build a
//! [`TermImage`] that [`Term::restore`] turns into the pane's terminal; from then on `Tee`
//! and `Resized` records must arrive with consecutive sequence numbers. A gap, or a record
//! for a pane that is not synced, is answered with one `Resync` and the stream of that
//! pane is ignored until its next snapshot completes.

use apoth_proto::mux::{
    Decoded, MUX_MAJOR, MUX_MINOR, PaneEntry, RecordDecoder, ServerMsg, ViewMsg,
};
use apoth_term::clock::Instant;
use apoth_term::snapshot::SNAP_PAGES_MAX;
use apoth_term::{Term, TermConfig, TermImage, deny};
use std::collections::BTreeMap;

/// `feed_mux` result bit: some pane's screen changed.
pub const ST_DIRTY: u32 = 1;
/// `Welcome` arrived.
pub const ST_WELCOME: u32 = 1 << 1;
/// The pane set changed (a pane synced or exited, or a `Panes` list arrived).
pub const ST_PANES: u32 = 1 << 2;
/// The server refused the stream; [`Session::refusal`] says why. Nothing more is decoded.
pub const ST_REFUSED: u32 = 1 << 3;
/// The stream is unusable (bad length or malformed record). Nothing more is decoded.
pub const ST_FATAL: u32 = 1 << 4;
/// A pane's process exited.
pub const ST_EXITED: u32 = 1 << 5;
/// A `Lease` or `LeaseDenied` arrived.
pub const ST_LEASE: u32 = 1 << 6;
/// Records are waiting in the outbox ([`Session::take_out`]).
pub const ST_OUT: u32 = 1 << 7;
/// A pane was asked to resync (gap in its stream).
pub const ST_RESYNC: u32 = 1 << 8;

/// Most snapshot pages buffered for one pane (the native view's cap).
const MAX_SNAP_PAGES: usize = 2 * SNAP_PAGES_MAX;
/// Most snapshot bytes buffered across the panes being built.
const MAX_BUILD_BYTES: usize = 192 << 20;
/// Most panes held.
const MAX_PANES: usize = 256;

/// A point on the host's monotonic clock.
#[cfg(target_arch = "wasm32")]
pub fn at(ms: u64) -> Instant {
    Instant::from_millis(ms)
}

/// A point on the host's monotonic clock (native: milliseconds past a process epoch).
#[cfg(not(target_arch = "wasm32"))]
pub fn at(ms: u64) -> Instant {
    use std::sync::OnceLock;
    use std::time::Duration;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now) + Duration::from_millis(ms)
}

/// One pane's terminal and its stream state.
#[derive(Debug)]
pub struct Pane {
    pub(crate) term: Term,
    /// Sequence number of the next `Tee`/`Resized` record.
    next: u64,
    /// A snapshot completed and no gap has been seen since.
    pub(crate) synced: bool,
    /// The server granted `read-content` only.
    pub(crate) read_only: bool,
    /// The screen changed since the last read-out.
    pub(crate) dirty: bool,
    /// Bells since the last [`Session::take_bell`].
    bell: u32,
    /// A probe pane keeps its replies and events queued for the caller, untouched.
    pub(crate) probe: bool,
}

impl Pane {
    fn new(term: Term, probe: bool) -> Pane {
        Pane {
            term,
            next: 0,
            synced: false,
            read_only: false,
            dirty: true,
            bell: 0,
            probe,
        }
    }

    /// After any change to the terminal: drop what the local side must not act on, keep
    /// what the page shows. The server's terminal answers replies; the page does not
    /// raise clipboard, notification or file-consent events from a mirror.
    fn settle(&mut self, now: Instant) {
        if self.probe {
            return;
        }
        if self.term.blocked() {
            // A file-media consent cannot be given by a mirror: refuse it.
            if let Some(tok) = self.term.events().graphics_file.take() {
                let _ = self.term.graphics_file_decision(tok, false, now);
            }
        }
        self.term.replies().take_all();
        let ev = self.term.events();
        self.bell = self.bell.saturating_add(ev.bell);
        ev.clear();
    }
}

/// A snapshot being received.
#[derive(Debug)]
struct Building {
    seq: u64,
    read_only: bool,
    state: Vec<u8>,
    pages: [Vec<Vec<u8>>; 2],
    bytes: usize,
}

/// The view side of one mux stream.
#[derive(Debug)]
pub struct Session {
    dec: RecordDecoder,
    panes: BTreeMap<u32, Pane>,
    building: BTreeMap<u32, Building>,
    build_bytes: usize,
    listed: Vec<PaneEntry>,
    out: Vec<u8>,
    dead: bool,
    welcome: Option<(u16, u16, String, u64)>,
    refusal: Option<String>,
    lease: Option<(bool, u32)>,
    lease_denied: Option<String>,
    last_exit: Option<(u64, Option<i32>)>,
    cfg: TermConfig,
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

impl Session {
    /// A session with no panes and nothing to send.
    #[must_use]
    pub fn new() -> Session {
        Session {
            dec: RecordDecoder::new(),
            panes: BTreeMap::new(),
            building: BTreeMap::new(),
            build_bytes: 0,
            listed: Vec::new(),
            out: Vec::new(),
            dead: false,
            welcome: None,
            refusal: None,
            lease: None,
            lease_denied: None,
            last_exit: None,
            cfg: TermConfig::default(),
        }
    }

    // ---- inbound ------------------------------------------------------------------------

    /// Raw bytes from the WebSocket: any chunking of the record stream. Returns `ST_*` bits
    /// for what happened during this call.
    pub fn feed_mux(&mut self, bytes: &[u8], now_ms: u64) -> u32 {
        if self.dead {
            return 0;
        }
        let now = at(now_ms);
        let mut st = 0u32;
        self.dec.feed(bytes);
        loop {
            let msg = match self.dec.next_record() {
                None => break,
                Some(Err(_)) => {
                    st |= ST_FATAL;
                    self.dead = true;
                    break;
                }
                Some(Ok(rec)) => ServerMsg::decode(rec),
            };
            match msg {
                Err(_) => {
                    st |= ST_FATAL;
                    self.dead = true;
                    break;
                }
                // A record kind of a later minor: skipped whole (T-21 §4).
                Ok(Decoded::Skipped(_)) => {}
                Ok(Decoded::Msg(m)) => {
                    st |= self.on_msg(m, now);
                    if self.dead {
                        break;
                    }
                }
            }
        }
        if !self.out.is_empty() {
            st |= ST_OUT;
        }
        st
    }

    fn on_msg(&mut self, m: ServerMsg, now: Instant) -> u32 {
        match m {
            ServerMsg::Welcome {
                major,
                minor,
                session,
                view,
                ..
            } => {
                self.welcome = Some((major, minor, session, view));
                ST_WELCOME
            }
            ServerMsg::Refused { reason } => {
                self.refusal = Some(reason);
                self.dead = true;
                ST_REFUSED
            }
            ServerMsg::Panes(list) => {
                self.listed = list;
                ST_PANES
            }
            ServerMsg::SnapBegin {
                pane,
                seq,
                read_only,
                state,
            } => {
                let Some(p) = pane32(pane) else { return 0 };
                self.drop_building(p);
                if self.build_bytes + state.len() > MAX_BUILD_BYTES {
                    return 0;
                }
                self.build_bytes += state.len();
                let bytes = state.len();
                self.building.insert(
                    p,
                    Building {
                        seq,
                        read_only,
                        state,
                        pages: [Vec::new(), Vec::new()],
                        bytes,
                    },
                );
                0
            }
            ServerMsg::SnapPage {
                pane,
                screen,
                bytes,
            } => {
                let Some(p) = pane32(pane) else { return 0 };
                let Some(b) = self.building.get_mut(&p) else {
                    return 0;
                };
                if b.pages[0].len() + b.pages[1].len() >= MAX_SNAP_PAGES
                    || screen > 1
                    || self.build_bytes + bytes.len() > MAX_BUILD_BYTES
                {
                    self.drop_building(p);
                    return 0;
                }
                self.build_bytes += bytes.len();
                b.bytes += bytes.len();
                b.pages[usize::from(screen)].push(bytes);
                0
            }
            ServerMsg::SnapEnd { pane } => {
                let Some(p) = pane32(pane) else { return 0 };
                let Some(b) = self.building.remove(&p) else {
                    return 0;
                };
                self.build_bytes = self.build_bytes.saturating_sub(b.bytes);
                self.install(p, b, now)
            }
            ServerMsg::Tee { pane, seq, bytes } => {
                let Some(p) = pane32(pane) else { return 0 };
                self.stream(p, seq, now, |pane| {
                    pane.term.feed(&bytes, now);
                })
            }
            ServerMsg::Resized {
                pane,
                seq,
                rows,
                cols,
            } => {
                let Some(p) = pane32(pane) else { return 0 };
                self.stream(p, seq, now, |pane| {
                    let _ = pane.term.resize(usize::from(rows), usize::from(cols));
                })
            }
            ServerMsg::Exited { pane, status } => {
                self.last_exit = Some((pane, status));
                if let Some(p) = pane32(pane) {
                    self.drop_building(p);
                    self.panes.remove(&p);
                }
                ST_EXITED | ST_PANES
            }
            ServerMsg::Lease {
                shared,
                remaining_s,
            } => {
                self.lease = Some((shared, remaining_s));
                self.lease_denied = None;
                ST_LEASE
            }
            ServerMsg::LeaseDenied { reason } => {
                self.lease_denied = Some(reason);
                ST_LEASE
            }
            // `Spawned` is for whoever spawned; the page does not (yet).
            _ => 0,
        }
    }

    fn drop_building(&mut self, p: u32) {
        if let Some(b) = self.building.remove(&p) {
            self.build_bytes = self.build_bytes.saturating_sub(b.bytes);
        }
    }

    fn install(&mut self, p: u32, b: Building, now: Instant) -> u32 {
        if !self.panes.contains_key(&p) && self.panes.len() >= MAX_PANES {
            return 0;
        }
        let image = TermImage {
            state: b.state,
            pages: b.pages,
        };
        let Ok(mut term) = Term::restore(self.cfg.clone(), image, now) else {
            // A snapshot we cannot read: ask again once, then the pane stays unsynced.
            return self.resync(p);
        };
        // A mirror cannot answer a file-media consent, and the file is on the server.
        let bits = (term.deny_bits() | deny::GRAPHICS_FILE) & !deny::GRAPHICS_FILE_ASK;
        term.set_deny(bits);
        let probe = self.panes.get(&p).is_some_and(|x| x.probe);
        let mut pane = Pane::new(term, probe);
        pane.next = b.seq;
        pane.synced = true;
        pane.read_only = b.read_only;
        let new = !self.panes.contains_key(&p);
        pane.settle(now);
        self.panes.insert(p, pane);
        ST_DIRTY | if new { ST_PANES } else { 0 }
    }

    /// A stream record for `p` with sequence `seq`.
    fn stream(&mut self, p: u32, seq: u64, now: Instant, apply: impl FnOnce(&mut Pane)) -> u32 {
        let Some(pane) = self.panes.get_mut(&p) else {
            return 0;
        };
        if !pane.synced {
            return 0;
        }
        if seq != pane.next {
            return self.resync(p);
        }
        pane.next += 1;
        apply(pane);
        pane.settle(now);
        pane.dirty = true;
        ST_DIRTY
    }

    fn resync(&mut self, p: u32) -> u32 {
        if let Some(pane) = self.panes.get_mut(&p) {
            pane.synced = false;
        }
        self.out
            .extend(ViewMsg::Resync { pane: u64::from(p) }.encode());
        ST_RESYNC
    }

    // ---- outbound -----------------------------------------------------------------------

    /// The `Hello` record (this crate's mux version, no capabilities).
    #[must_use]
    pub fn encode_hello(client: &str) -> Vec<u8> {
        ViewMsg::Hello {
            major: MUX_MAJOR,
            minor: MUX_MINOR,
            caps: Vec::new(),
            client: client.chars().take(64).collect(),
        }
        .encode()
    }

    /// The `Attach` record.
    #[must_use]
    pub fn encode_attach() -> Vec<u8> {
        ViewMsg::Attach.encode()
    }

    /// The `Detach` record.
    #[must_use]
    pub fn encode_detach() -> Vec<u8> {
        ViewMsg::Detach.encode()
    }

    /// A `Resync` record for `pane`.
    #[must_use]
    pub fn encode_resync(pane: u32) -> Vec<u8> {
        ViewMsg::Resync {
            pane: u64::from(pane),
        }
        .encode()
    }

    /// An `Input` record carrying `bytes` for `pane`'s PTY, split into records of at most
    /// `MAX_CHUNK` bytes.
    #[must_use]
    pub fn encode_input(pane: u32, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len() + 16);
        for chunk in bytes.chunks(apoth_proto::mux::MAX_CHUNK) {
            out.extend(
                ViewMsg::Input {
                    pane: u64::from(pane),
                    bytes: chunk.to_vec(),
                }
                .encode(),
            );
        }
        out
    }

    /// A `Resize` record. `cell_w`/`cell_h` are CSS-independent device pixels, 0 if unknown.
    #[must_use]
    pub fn encode_resize(pane: u32, rows: u16, cols: u16, cell_w: u16, cell_h: u16) -> Vec<u8> {
        ViewMsg::Resize {
            pane: u64::from(pane),
            rows,
            cols,
            cell_w,
            cell_h,
        }
        .encode()
    }

    /// Records the session itself queued (resyncs), emptied by this call.
    pub fn take_out(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    // ---- state --------------------------------------------------------------------------

    /// Pane ids with a terminal, ascending.
    pub fn pane_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.panes.keys().copied()
    }

    /// The pane's terminal state.
    #[must_use]
    pub fn pane(&self, id: u32) -> Option<&Pane> {
        self.panes.get(&id)
    }

    /// The pane's terminal state, mutably.
    pub fn pane_mut(&mut self, id: u32) -> Option<&mut Pane> {
        self.panes.get_mut(&id)
    }

    /// The last `Panes` list.
    #[must_use]
    pub fn listed(&self) -> &[PaneEntry] {
        &self.listed
    }

    /// `(major, minor, session name, view id)` once `Welcome` arrived.
    #[must_use]
    pub fn welcome(&self) -> Option<&(u16, u16, String, u64)> {
        self.welcome.as_ref()
    }

    /// Why the server refused the stream.
    #[must_use]
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// `(shared, seconds left)` from the last `Lease`.
    #[must_use]
    pub fn lease(&self) -> Option<(bool, u32)> {
        self.lease
    }

    /// Why the last lease request was refused.
    #[must_use]
    pub fn lease_denied(&self) -> Option<&str> {
        self.lease_denied.as_deref()
    }

    /// `(pane id, status)` of the last `Exited`.
    #[must_use]
    pub fn last_exit(&self) -> Option<(u64, Option<i32>)> {
        self.last_exit
    }

    /// The stream is unusable (refused, bad record).
    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// Bells since the last call.
    pub fn take_bell(&mut self, id: u32) -> u32 {
        self.panes
            .get_mut(&id)
            .map_or(0, |p| std::mem::take(&mut p.bell))
    }

    /// The pane's modes for the input encoders.
    #[must_use]
    pub fn input_modes(&self, id: u32) -> Option<apoth_input::InputModes> {
        self.panes.get(&id).map(|p| p.term.input_mirror().load())
    }

    /// Advance timers (the synchronized-output timeout) for every pane.
    pub fn tick(&mut self, now_ms: u64) -> u32 {
        let now = at(now_ms);
        let mut st = 0;
        for p in self.panes.values_mut() {
            let w = p.term.tick(now);
            p.settle(now);
            if w.dirty {
                p.dirty = true;
                st |= ST_DIRTY;
            }
        }
        st
    }

    /// Open a standalone pane that no server feeds (the differential test): the default
    /// configuration, replies and events kept for the caller.
    pub fn open_probe(&mut self, id: u32, rows: usize, cols: usize, version: (u32, u32, u32)) {
        let term = Term::new(TermConfig {
            rows,
            cols,
            version,
            ..TermConfig::default()
        });
        let mut pane = Pane::new(term, true);
        pane.synced = true;
        self.panes.insert(id, pane);
    }

    /// Replies the probe pane's terminal queued since the last call.
    #[cfg(feature = "probe")]
    pub fn take_replies(&mut self, id: u32) -> Vec<u8> {
        self.panes
            .get_mut(&id)
            .map(|p| p.term.replies().take_all())
            .unwrap_or_default()
    }

    /// Events the probe pane's terminal queued since the last call, as fixture text.
    #[cfg(feature = "probe")]
    pub fn take_events(&mut self, id: u32) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(p) = self.panes.get_mut(&id) {
            crate::render::drain_events(&mut p.term, &mut v);
            p.term.events().clear();
        }
        v
    }

    /// Feed raw terminal bytes to a pane directly (probe panes).
    pub fn feed_pane(&mut self, id: u32, bytes: &[u8], now_ms: u64) -> u32 {
        let now = at(now_ms);
        let Some(p) = self.panes.get_mut(&id) else {
            return 0;
        };
        let w = p.term.feed(bytes, now);
        p.settle(now);
        p.dirty |= w.dirty;
        if w.dirty { ST_DIRTY } else { 0 }
    }

    /// Resize a pane directly (probe panes).
    pub fn resize_pane(&mut self, id: u32, rows: usize, cols: usize) {
        if let Some(p) = self.panes.get_mut(&id) {
            let _ = p.term.resize(rows, cols);
            p.dirty = true;
        }
    }
}

fn pane32(id: u64) -> Option<u32> {
    u32::try_from(id).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_proto::mux::PaneEntry;

    /// A server-side terminal and the records that sync a view to it.
    struct Srv {
        term: Term,
        seq: u64,
    }

    impl Srv {
        fn new(rows: usize, cols: usize) -> Srv {
            Srv {
                term: Term::new(TermConfig {
                    rows,
                    cols,
                    ..TermConfig::default()
                }),
                seq: 0,
            }
        }

        fn out(&mut self, pane: u64, bytes: &[u8]) -> Vec<u8> {
            self.term.feed(bytes, at(0));
            self.term.replies().take_all();
            let r = ServerMsg::Tee {
                pane,
                seq: self.seq,
                bytes: bytes.to_vec(),
            }
            .encode();
            self.seq += 1;
            r
        }

        fn snapshot(&self, pane: u64) -> Vec<u8> {
            let img = self.term.snapshot(at(0)).unwrap();
            let mut v = ServerMsg::SnapBegin {
                pane,
                seq: self.seq,
                read_only: false,
                state: img.state,
            }
            .encode();
            for (i, pages) in img.pages.iter().enumerate() {
                for pg in pages {
                    v.extend(
                        ServerMsg::SnapPage {
                            pane,
                            screen: i as u8,
                            bytes: pg.clone(),
                        }
                        .encode(),
                    );
                }
            }
            v.extend(ServerMsg::SnapEnd { pane }.encode());
            v
        }
    }

    fn text(s: &Session, id: u32) -> Vec<String> {
        let t = &s.pane(id).unwrap().term;
        (0..t.rows()).map(|y| t.row_text(y)).collect()
    }

    fn welcome() -> Vec<u8> {
        let mut v = ServerMsg::Welcome {
            major: MUX_MAJOR,
            minor: MUX_MINOR,
            caps: vec![],
            session: "s".into(),
            view: 7,
        }
        .encode();
        v.extend(
            ServerMsg::Panes(vec![PaneEntry {
                pane: 1,
                rows: 4,
                cols: 20,
                alive: true,
                views: 1,
            }])
            .encode(),
        );
        v
    }

    #[test]
    fn snapshot_then_tee_matches_the_server_in_any_chunking() {
        let mut srv = Srv::new(4, 20);
        let mut stream = welcome();
        let _ = srv.out(1, b"before\r\n\x1b[31mred\x1b[0m");
        stream.extend(srv.snapshot(1));
        stream.extend(srv.out(1, b"\r\nafter \xe6\x97\xa5"));
        stream.extend(
            ServerMsg::Resized {
                pane: 1,
                seq: srv.seq,
                rows: 5,
                cols: 24,
            }
            .encode(),
        );
        srv.seq += 1;
        srv.term.resize(5, 24);
        stream.extend(srv.out(1, b"\x1b[1;1Hx"));

        for chunk in [stream.len(), 1, 7] {
            let mut s = Session::new();
            let mut st = 0;
            for c in stream.chunks(chunk) {
                st |= s.feed_mux(c, 5);
            }
            assert_eq!(st & (ST_FATAL | ST_REFUSED), 0);
            assert!(st & ST_WELCOME != 0 && st & ST_PANES != 0 && st & ST_DIRTY != 0);
            assert_eq!(s.welcome().unwrap().3, 7);
            assert_eq!(s.listed().len(), 1);
            let want: Vec<String> = (0..srv.term.rows()).map(|y| srv.term.row_text(y)).collect();
            assert_eq!(text(&s, 1), want, "chunk {chunk}");
            assert_eq!(s.pane_ids().collect::<Vec<_>>(), vec![1]);
        }
    }

    #[test]
    fn a_gap_asks_for_one_resync_and_the_next_snapshot_heals() {
        let mut srv = Srv::new(3, 10);
        let mut s = Session::new();
        s.feed_mux(&srv.snapshot(1), 0);
        let _lost = srv.out(1, b"lost");
        let late = srv.out(1, b"x");
        let st = s.feed_mux(&late, 1);
        assert!(st & ST_RESYNC != 0 && st & ST_OUT != 0);
        assert_eq!(s.take_out(), Session::encode_resync(1));
        // Ignored until the snapshot arrives, with no second resync.
        let more = srv.out(1, b"y");
        assert_eq!(s.feed_mux(&more, 2) & ST_RESYNC, 0);
        s.feed_mux(&srv.snapshot(1), 3);
        let want: Vec<String> = (0..3).map(|y| srv.term.row_text(y)).collect();
        assert_eq!(text(&s, 1), want);
        let next = srv.out(1, b"z");
        assert!(s.feed_mux(&next, 4) & ST_DIRTY != 0);
    }

    #[test]
    fn refusal_garbage_unknown_kinds_and_exit() {
        let mut s = Session::new();
        let st = s.feed_mux(
            &ServerMsg::Refused {
                reason: "version".into(),
            }
            .encode(),
            0,
        );
        assert!(st & ST_REFUSED != 0);
        assert_eq!(s.refusal(), Some("version"));
        assert_eq!(s.feed_mux(b"anything", 0), 0);

        let mut s = Session::new();
        assert!(s.feed_mux(&[0, 0, 0, 0], 0) & ST_FATAL != 0);
        assert!(s.is_dead());

        // An unknown record kind of a later minor is skipped whole.
        let mut s = Session::new();
        let mut v = vec![3, 0, 0, 0, 0xee, 1, 2];
        v.extend(welcome());
        let st = s.feed_mux(&v, 0);
        assert_eq!(st & ST_FATAL, 0);
        assert!(st & ST_WELCOME != 0);

        let mut srv = Srv::new(2, 5);
        let mut s = Session::new();
        s.feed_mux(&srv.snapshot(1), 0);
        let st = s.feed_mux(
            &ServerMsg::Exited {
                pane: 1,
                status: Some(3),
            }
            .encode(),
            0,
        );
        assert!(st & ST_EXITED != 0);
        assert!(s.pane(1).is_none());
        assert_eq!(s.last_exit(), Some((1, Some(3))));
        let _ = srv.out(1, b"");
    }

    #[test]
    fn lease_records_are_kept() {
        let mut s = Session::new();
        let st = s.feed_mux(
            &ServerMsg::Lease {
                shared: true,
                remaining_s: 900,
            }
            .encode(),
            0,
        );
        assert!(st & ST_LEASE != 0);
        assert_eq!(s.lease(), Some((true, 900)));
        s.feed_mux(
            &ServerMsg::LeaseDenied {
                reason: "no indicator".into(),
            }
            .encode(),
            0,
        );
        assert_eq!(s.lease_denied(), Some("no indicator"));
    }

    #[test]
    fn encoders_frame_like_the_wire() {
        let r = Session::encode_input(3, b"ls\r");
        assert_eq!(
            ViewMsg::decode(&r[4..]).unwrap(),
            Decoded::Msg(ViewMsg::Input {
                pane: 3,
                bytes: b"ls\r".to_vec()
            })
        );
        let big = vec![b'a'; apoth_proto::mux::MAX_CHUNK + 1];
        let mut dec = RecordDecoder::new();
        dec.feed(&Session::encode_input(1, &big));
        let mut sizes = Vec::new();
        while let Some(Ok(rec)) = dec.next_record() {
            let Ok(Decoded::Msg(ViewMsg::Input { bytes, .. })) = ViewMsg::decode(rec) else {
                panic!("not an input record");
            };
            sizes.push(bytes.len());
        }
        assert_eq!(sizes, vec![apoth_proto::mux::MAX_CHUNK, 1]);
        assert_eq!(&Session::encode_hello("apoth-web")[4..5], &[1]);
    }
}
