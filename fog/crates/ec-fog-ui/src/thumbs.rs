// SPDX-License-Identifier: AGPL-3.0-only

//! Thumbnails for the grid view (FOG §Performance model, Thumbnails).
//!
//! `ec-fogd` makes the thumbnails and caches them in the freedesktop cache;
//! this module decides what the grid asks for and keeps what comes back.
//!
//! - **What is asked.** The tiles on screen, in reading order, then one row
//!   of slack either side. The request is sent once the view has been still
//!   for [`DEBOUNCE`], so a fling asks once, when it settles.
//! - **One batch.** The daemon keeps one batch per client and a new one
//!   cancels the last, so a scroll re-sends what is now wanted. An unchanged
//!   want is not re-sent.
//! - **Off the UI thread.** A reply names a PNG in the cache; it is read and
//!   decoded on a thread of its own, and only the pixels come back.
//! - **Bounded.** Decoded thumbnails live in an LRU of [`CACHE_BYTES`]. A
//!   thumbnail the view asks for again is the most recent, so what is on
//!   screen is what stays.
//! - **Marks until then.** A tile with no thumbnail draws its file-type mark.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::hash::Hash;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::time::Duration;

use ec_fog_proto::{Request, ThumbSize, MAX_THUMBNAILS};
use ec_fog_widgets::Grid;
use iced::widget::image;

/// How long the view must be still before thumbnails are asked for.
pub const DEBOUNCE: Duration = Duration::from_millis(90);

/// The most decoded pixels the cache keeps: about 190 tiles at the normal
/// size's 120px box, with room for the rest of a screen.
pub const CACHE_BYTES: usize = 24 << 20;

/// A least-recently-used map bounded by the sum of its entries' costs.
///
/// `touch` and `insert` refresh recency; the entry with the oldest tick
/// leaves first. An entry costing more than the whole cache is not kept.
#[derive(Debug)]
pub struct Lru<K, V> {
    map: HashMap<K, Slot<V>>,
    order: BTreeMap<u64, K>,
    tick: u64,
    bytes: usize,
    cap: usize,
}

#[derive(Debug)]
struct Slot<V> {
    value: V,
    cost: usize,
    tick: u64,
}

impl<K: Clone + Eq + Hash + Ord, V> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: BTreeMap::new(),
            tick: 0,
            bytes: 0,
            cap,
        }
    }

    /// The value, without refreshing its recency (for drawing).
    pub fn peek<Q>(&self, k: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.get(k).map(|s| &s.value)
    }

    /// Whether `k` is held.
    pub fn contains<Q>(&self, k: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.map.contains_key(k)
    }

    /// Refresh `k`'s recency, as a view that wants it again does.
    pub fn touch<Q>(&mut self, k: &Q)
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.tick += 1;
        let tick = self.tick;
        if let Some(slot) = self.map.get_mut(k) {
            if let Some(key) = self.order.remove(&slot.tick) {
                self.order.insert(tick, key);
            }
            slot.tick = tick;
        }
    }

    /// Hold `k` at `cost` bytes, evicting the least recent until it fits.
    /// Returns whether it is held (it is not when it alone exceeds the cap).
    pub fn insert(&mut self, k: K, v: V, cost: usize) -> bool {
        if let Some(old) = self.map.remove(&k) {
            self.order.remove(&old.tick);
            self.bytes -= old.cost;
        }
        if cost > self.cap {
            return false;
        }
        while self.bytes + cost > self.cap {
            let Some((&tick, _)) = self.order.iter().next() else {
                break;
            };
            if let Some(victim) = self.order.remove(&tick) {
                if let Some(slot) = self.map.remove(&victim) {
                    self.bytes -= slot.cost;
                }
            }
        }
        self.tick += 1;
        self.order.insert(self.tick, k.clone());
        self.map.insert(
            k,
            Slot {
                value: v,
                cost,
                tick: self.tick,
            },
        );
        self.bytes += cost;
        true
    }

    /// Bytes held.
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Entries held.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// The batch the daemon holds for this client.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Batch {
    id: u64,
    paths: Vec<Vec<u8>>,
}

/// The grid's thumbnail state. Lives in the app, beside the connection.
#[derive(Debug)]
pub struct Thumbs {
    /// The batch in flight, if any.
    batch: Option<Batch>,
    next_id: u64,
    /// The debounce generation: a timer only acts if it is still the latest.
    gen: u64,
    /// The viewport's top and height, in grid content coordinates.
    top: f32,
    height: f32,
    /// Decoded thumbnails, by path.
    ready: Lru<Vec<u8>, image::Handle>,
    /// Paths whose PNG is being read and decoded.
    decoding: BTreeSet<Vec<u8>>,
    /// Paths the daemon could not make, for the folder shown.
    failed: BTreeSet<Vec<u8>>,
}

/// What a reply asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// Read and decode this cached PNG for `path`.
    Decode { path: Vec<u8>, cached: Vec<u8> },
}

impl Default for Thumbs {
    fn default() -> Self {
        Self::new()
    }
}

impl Thumbs {
    pub fn new() -> Self {
        Self {
            batch: None,
            next_id: 1,
            gen: 0,
            top: 0.0,
            height: 0.0,
            ready: Lru::new(CACHE_BYTES),
            decoding: BTreeSet::new(),
            failed: BTreeSet::new(),
        }
    }

    /// The thumbnail of `path`, if it has arrived. Drawing only.
    pub fn handle(&self, path: &[u8]) -> Option<&image::Handle> {
        self.ready.peek(path)
    }

    /// The viewport moved: its top and height, in content coordinates.
    pub fn set_viewport(&mut self, top: f32, height: f32) {
        self.top = top.max(0.0);
        self.height = height.max(0.0);
    }

    /// A new debounce window starts. The returned generation is what the
    /// timer carries back to [`Thumbs::due`].
    pub fn schedule(&mut self) -> u64 {
        self.gen += 1;
        self.gen
    }

    /// The timer for `gen` fired. If it is still the latest, the items on
    /// screen (then one row of slack either side) that have no thumbnail are
    /// asked for. `path_of` names an item's file, or `None` for one that
    /// gets no thumbnail (a folder, say). Returns the request to send, if the
    /// want changed.
    pub fn due(
        &mut self,
        gen: u64,
        grid: &Grid,
        path_of: impl Fn(usize) -> Option<Vec<u8>>,
    ) -> Option<Request> {
        if gen != self.gen || grid.len == 0 {
            return None;
        }
        let row_h = grid.row_h();
        let visible = grid.items_in(self.top, self.height);
        let slack = grid.items_in(self.top - row_h, self.height + 2.0 * row_h);

        // Visible first, then the slack around it, each in reading order.
        let mut want: Vec<Vec<u8>> = Vec::new();
        let mut seen = BTreeSet::new();
        for i in visible.clone().chain(slack) {
            let Some(path) = path_of(i) else {
                continue;
            };
            if self.ready.contains(&path) || self.failed.contains(&path) {
                continue;
            }
            if seen.insert(path.clone()) {
                want.push(path);
            }
            if want.len() == MAX_THUMBNAILS {
                break;
            }
        }
        // The visible ones stay the most recent in the cache.
        for i in visible {
            if let Some(path) = path_of(i) {
                self.ready.touch(&path);
            }
        }

        if want.is_empty() {
            return self.cancel();
        }
        if self.batch.as_ref().is_some_and(|b| b.paths == want) {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.batch = Some(Batch {
            id,
            paths: want.clone(),
        });
        Some(Request::Thumbnails {
            id,
            size: ThumbSize::Normal,
            paths: want,
        })
    }

    /// Stop the batch in flight, if there is one.
    pub fn cancel(&mut self) -> Option<Request> {
        self.batch
            .take()
            .map(|b| Request::CancelThumbnails { id: b.id })
    }

    /// The folder shown changed: its failures are forgotten and its batch
    /// stops. Decoded thumbnails stay, keyed by their own path.
    pub fn folder_changed(&mut self) -> Option<Request> {
        self.failed.clear();
        self.top = 0.0;
        self.cancel()
    }

    /// The connection came back: the daemon holds no batch of ours any more.
    pub fn reconnected(&mut self) {
        self.batch = None;
    }

    /// A reply for thumbnail `id`. A PNG is to be decoded unless it is
    /// already held or on its way.
    pub fn on_thumbnail(&mut self, id: u64, path: Vec<u8>, cached: Vec<u8>) -> Option<Read> {
        if self.batch.as_ref().map(|b| b.id) != Some(id) {
            return None;
        }
        if self.ready.contains(&path) || !self.decoding.insert(path.clone()) {
            return None;
        }
        Some(Read::Decode { path, cached })
    }

    /// A reply for thumbnail `id` says there is none.
    pub fn on_failed(&mut self, id: u64, path: Vec<u8>) {
        if self.batch.as_ref().map(|b| b.id) == Some(id) {
            self.failed.insert(path);
        }
    }

    /// Batch `id` ended.
    pub fn on_done(&mut self, id: u64) {
        if self.batch.as_ref().map(|b| b.id) == Some(id) {
            // Nothing more is coming for this batch; a later want is a new one.
            self.batch = None;
        }
    }

    /// A decode finished: the pixels and their cost, or `None` if the PNG
    /// could not be read or decoded.
    pub fn decoded(&mut self, path: Vec<u8>, pixels: Option<(image::Handle, usize)>) {
        self.decoding.remove(&path);
        match pixels {
            Some((handle, cost)) => {
                self.ready.insert(path, handle, cost);
            }
            None => {
                self.failed.insert(path);
            }
        }
    }

    /// Whether the cache holds `path`.
    #[cfg(test)]
    pub fn holds(&self, path: &[u8]) -> bool {
        self.ready.contains(path)
    }
}

/// Reads and decodes a cached PNG. Runs on the decode thread, never the UI
/// thread. The pixels are RGBA; `cost` is their size in bytes.
pub fn decode(cached: Vec<u8>) -> Option<(image::Handle, usize)> {
    let path = PathBuf::from(OsString::from_vec(cached));
    let bytes = std::fs::read(path).ok()?;
    let rgba = ::image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = rgba.dimensions();
    let cost = w as usize * h as usize * 4;
    Some((image::Handle::from_rgba(w, h, rgba.into_raw()), cost))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Size;

    fn p(name: &str) -> Vec<u8> {
        name.as_bytes().to_vec()
    }

    fn handle() -> image::Handle {
        image::Handle::from_rgba(1, 1, vec![0, 0, 0, 255])
    }

    #[test]
    fn lru_evicts_the_least_recent_by_bytes() {
        let mut c: Lru<u32, u32> = Lru::new(100);
        assert!(c.insert(1, 10, 40));
        assert!(c.insert(2, 20, 40));
        // Touch 1 so 2 is the oldest.
        c.touch(&1);
        assert!(c.insert(3, 30, 40));
        assert!(c.contains(&1));
        assert!(!c.contains(&2), "the least recent leaves");
        assert!(c.contains(&3));
        assert_eq!(c.bytes(), 80);
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn lru_never_exceeds_its_cap_and_refuses_an_oversize_entry() {
        let mut c: Lru<u32, u32> = Lru::new(100);
        for i in 0..50 {
            c.insert(i, i, 30);
            assert!(c.bytes() <= 100);
        }
        assert!(!c.insert(999, 0, 101));
        assert!(!c.contains(&999));
        assert!(c.bytes() <= 100);
    }

    #[test]
    fn lru_reinsert_replaces_and_recounts() {
        let mut c: Lru<u32, u32> = Lru::new(100);
        c.insert(1, 1, 60);
        c.insert(1, 2, 20);
        assert_eq!(c.bytes(), 20);
        assert_eq!(c.peek(&1), Some(&2));
    }

    #[test]
    fn asks_for_the_visible_items_first_in_reading_order() {
        let mut t = Thumbs::new();
        let grid = Grid {
            len: 30,
            cols: 3,
            tile: Size::new(100.0, 80.0),
            gap: 10.0,
            pad: 0.0,
            gutter: 0.0,
        };
        // A viewport on row 2 showing one row: items 6..9 are visible.
        t.set_viewport(180.0, 90.0);
        let gen = t.schedule();
        let names = |i: usize| Some(p(&format!("f{i}")));
        let req = t.due(gen, &grid, names).expect("a first batch");
        let Request::Thumbnails { id, size, paths } = req else {
            panic!("wrong request");
        };
        assert_eq!(id, 1);
        assert_eq!(size, ThumbSize::Normal);
        assert_eq!(paths[0], p("f6"));
        assert_eq!(paths[2], p("f8"));
        // Then the slack rows, above and below.
        assert!(paths.contains(&p("f3")), "the row above is slack");
        assert!(paths.contains(&p("f11")), "the row below is slack");
        assert!(paths.len() <= MAX_THUMBNAILS);
    }

    #[test]
    fn a_stale_timer_does_nothing_and_an_unchanged_want_is_not_resent() {
        let mut t = Thumbs::new();
        let grid = Grid {
            len: 4,
            cols: 2,
            tile: Size::new(100.0, 80.0),
            gap: 10.0,
            pad: 0.0,
            gutter: 0.0,
        };
        t.set_viewport(0.0, 500.0);
        let old = t.schedule();
        let new = t.schedule();
        assert!(t.due(old, &grid, |i| Some(p(&format!("f{i}")))).is_none());
        let first = t.due(new, &grid, |i| Some(p(&format!("f{i}"))));
        assert!(first.is_some());
        let gen = t.schedule();
        assert!(
            t.due(gen, &grid, |i| Some(p(&format!("f{i}")))).is_none(),
            "the same want is already in flight"
        );
    }

    #[test]
    fn folders_and_failures_get_no_request_and_failures_are_remembered() {
        let mut t = Thumbs::new();
        let grid = Grid {
            len: 2,
            cols: 2,
            tile: Size::new(100.0, 80.0),
            gap: 10.0,
            pad: 0.0,
            gutter: 0.0,
        };
        t.set_viewport(0.0, 500.0);
        let gen = t.schedule();
        // Item 0 is a folder: no path, so only item 1 is asked for.
        let req = t.due(gen, &grid, |i| (i == 1).then(|| p("b.png")));
        assert_eq!(
            req,
            Some(Request::Thumbnails {
                id: 1,
                size: ThumbSize::Normal,
                paths: vec![p("b.png")],
            })
        );
        t.on_failed(1, p("b.png"));
        let gen = t.schedule();
        // Failed, so there is nothing left to ask for: the batch is cancelled.
        let req = t.due(gen, &grid, |i| (i == 1).then(|| p("b.png")));
        assert_eq!(req, Some(Request::CancelThumbnails { id: 1 }));
        // The folder changes: the failure is forgotten, and a new want is asked.
        t.folder_changed();
        let gen = t.schedule();
        let req = t.due(gen, &grid, |i| (i == 1).then(|| p("b.png")));
        assert!(matches!(req, Some(Request::Thumbnails { id: 2, .. })));
    }

    #[test]
    fn only_the_current_batch_is_read_and_each_path_decodes_once() {
        let mut t = Thumbs::new();
        let grid = Grid {
            len: 1,
            cols: 1,
            tile: Size::new(100.0, 80.0),
            gap: 10.0,
            pad: 0.0,
            gutter: 0.0,
        };
        t.set_viewport(0.0, 200.0);
        let gen = t.schedule();
        t.due(gen, &grid, |_| Some(p("a.png")));
        // A stale batch's reply is ignored.
        assert_eq!(t.on_thumbnail(99, p("a.png"), p("/c/a.png")), None);
        let read = t.on_thumbnail(1, p("a.png"), p("/c/a.png"));
        assert_eq!(
            read,
            Some(Read::Decode {
                path: p("a.png"),
                cached: p("/c/a.png"),
            })
        );
        // Already on its way: a second reply does not decode it again.
        assert_eq!(t.on_thumbnail(1, p("a.png"), p("/c/a.png")), None);
        t.decoded(p("a.png"), Some((handle(), 4)));
        assert!(t.holds(b"a.png"));
        assert!(t.handle(b"a.png").is_some());
        // Held: no further reply is needed.
        assert_eq!(t.on_thumbnail(1, p("a.png"), p("/c/a.png")), None);
    }

    #[test]
    fn a_failed_decode_is_a_failure_not_a_held_thumbnail() {
        let mut t = Thumbs::new();
        t.decoded(p("x.png"), None);
        assert!(!t.holds(b"x.png"));
        assert!(t.handle(b"x.png").is_none());
    }

    #[test]
    fn done_ends_the_batch_so_the_next_want_is_a_new_one() {
        let mut t = Thumbs::new();
        let grid = Grid {
            len: 1,
            cols: 1,
            tile: Size::new(100.0, 80.0),
            gap: 10.0,
            pad: 0.0,
            gutter: 0.0,
        };
        t.set_viewport(0.0, 200.0);
        let g = t.schedule();
        t.due(g, &grid, |_| Some(p("a.png")));
        t.on_done(1);
        let g = t.schedule();
        assert!(matches!(
            t.due(g, &grid, |_| Some(p("a.png"))),
            Some(Request::Thumbnails { id: 2, .. })
        ));
    }
}
