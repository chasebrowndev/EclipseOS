// SPDX-License-Identifier: AGPL-3.0-only

//! Recursive name search (FOG §UI and navigation/Search, §Performance model).
//!
//! A walk of one directory tree on the blocking pool, streaming matches as
//! [`Reply::SearchBatch`]es. It is bounded three ways: by hits, by entries
//! visited, and by depth; a cancel flag is checked on every entry. A client
//! has at most one search: a new `Search` cancels the previous one, and a
//! client that disconnects cancels its own.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ec_fog_proto::{fuzzy_match, Kind, Reply, SearchHit, MAX_QUERY};
use ignore::{DirEntry, WalkBuilder};
use rustix::io::Errno;

use crate::{abs, error, Daemon};

/// Hits sent per [`Reply::SearchBatch`] at most.
const BATCH: usize = 256;

/// A partial batch is flushed once this long has passed since the last one.
const FLUSH_EVERY: Duration = Duration::from_millis(100);

/// Deeper than this is not walked: bounds the open directory handles.
const MAX_DEPTH: usize = 64;

/// Bounds of one search (see [`Reply::SearchDone`]'s `truncated`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub max_hits: usize,
    pub max_visited: u64,
    pub batch: usize,
}

/// The bounds `ec-fogd` applies to every search.
pub(crate) const LIMITS: Limits = Limits {
    max_hits: 10_000,
    max_visited: 1_000_000,
    batch: BATCH,
};

/// How a walk ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub truncated: bool,
    pub cancelled: bool,
}

/// The search a client currently has running, keyed by peer in
/// [`Daemon`].
pub(crate) struct Active {
    pub id: u64,
    pub cancel: Arc<AtomicBool>,
}

/// Walk `root` for names matching `query`, handing each batch to `emit`.
/// `emit` returns false when the client is gone, which stops the walk.
/// Blocks: call from a blocking thread.
pub(crate) fn run(
    root: &Path,
    query: &str,
    show_hidden: bool,
    limits: &Limits,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(Vec<SearchHit>) -> bool,
) -> Outcome {
    let mut wb = WalkBuilder::new(root);
    // `.gitignore`, `.ignore`, git globals and excludes; `parents(false)`
    // keeps the rules to the tree below `root`, and `require_git(false)`
    // applies them outside repositories too.
    wb.standard_filters(true)
        .hidden(!show_hidden)
        .parents(false)
        .require_git(false)
        .follow_links(false)
        .same_file_system(true)
        .max_depth(Some(MAX_DEPTH))
        .filter_entry(|e| !is_cache_dir(e));
    let walk = wb.build();

    let mut out = Outcome {
        truncated: false,
        cancelled: false,
    };
    let mut batch: Vec<SearchHit> = Vec::with_capacity(limits.batch);
    let mut hits = 0usize;
    let mut visited = 0u64;
    let mut last = Instant::now();
    for ent in walk {
        if cancel.load(Ordering::Relaxed) {
            out.cancelled = true;
            return out;
        }
        // Unreadable directories and vanished entries are skipped.
        let Ok(ent) = ent else { continue };
        if ent.depth() == 0 {
            continue;
        }
        visited += 1;
        if visited > limits.max_visited {
            out.truncated = true;
            break;
        }
        if !fuzzy_match(query, ent.file_name().as_bytes()) {
            continue;
        }
        let Ok(rel) = ent.path().strip_prefix(root) else {
            continue;
        };
        // Only matches are stat'ed, so the cost is bounded by the hit cap.
        let (size, mtime_ns) = match ent.metadata() {
            Ok(m) => (
                Some(m.len()),
                Some(i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())),
            ),
            Err(_) => (None, None),
        };
        batch.push(SearchHit {
            path: rel.as_os_str().as_bytes().to_vec(),
            kind: kind_of(&ent),
            size,
            mtime_ns,
        });
        hits += 1;
        if hits >= limits.max_hits {
            out.truncated = true;
            break;
        }
        if batch.len() >= limits.batch || last.elapsed() >= FLUSH_EVERY {
            let full = std::mem::replace(&mut batch, Vec::with_capacity(limits.batch));
            if !emit(full) {
                out.cancelled = true;
                return out;
            }
            last = Instant::now();
        }
    }
    // A cancelled walk drops its partial batch; a gone client is not sent it.
    if cancel.load(Ordering::Relaxed) || (!batch.is_empty() && !emit(batch)) {
        out.cancelled = true;
    }
    out
}

/// A directory holding `CACHEDIR.TAG` is a cache (the freedesktop cache
/// directory spec): skipped with everything below it.
fn is_cache_dir(e: &DirEntry) -> bool {
    e.depth() > 0
        && e.file_type().is_some_and(|t| t.is_dir())
        && fs::symlink_metadata(e.path().join("CACHEDIR.TAG")).is_ok_and(|m| m.is_file())
}

fn kind_of(e: &DirEntry) -> Kind {
    match e.file_type() {
        Some(t) if t.is_file() => Kind::File,
        Some(t) if t.is_dir() => Kind::Dir,
        Some(t) if t.is_symlink() => Kind::Symlink,
        Some(_) => Kind::Other,
        None => Kind::Unknown,
    }
}

/// Validate a `Search` request's root and query.
fn check<'a>(raw: &'a [u8], query: &str) -> io::Result<&'a Path> {
    if query.is_empty() || query.len() > MAX_QUERY {
        return Err(Errno::INVAL.into());
    }
    let p = abs(raw)?;
    if !fs::metadata(p)?.is_dir() {
        return Err(Errno::NOTDIR.into());
    }
    Ok(p)
}

impl Daemon {
    fn searches(&self) -> MutexGuard<'_, HashMap<u64, Active>> {
        self.searches.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `Search`: replace `peer`'s previous search (if any), walk, then send
    /// `SearchDone`. `peer` is `None` for the in-process [`Daemon::handle`]
    /// path, which has no registry entry to replace or cancel. `sink`
    /// returns false once the client is gone.
    pub(crate) fn search(
        &self,
        peer: Option<u64>,
        id: u64,
        raw_root: Vec<u8>,
        query: String,
        show_hidden: bool,
        sink: &mut dyn FnMut(Reply) -> bool,
    ) {
        let cancel = self.register_search(peer, id);
        self.search_registered(peer, cancel, id, raw_root, query, show_hidden, sink);
    }

    /// Make `id` the current search of `peer`, cancelling the previous one.
    /// Never blocks on I/O, so the connection loop can call it in the order
    /// requests arrived.
    pub(crate) fn register_search(&self, peer: Option<u64>, id: u64) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(peer) = peer {
            let prev = self.searches().insert(
                peer,
                Active {
                    id,
                    cancel: cancel.clone(),
                },
            );
            if let Some(prev) = prev {
                prev.cancel.store(true, Ordering::Relaxed);
            }
        }
        cancel
    }

    /// Drop `peer`'s registry entry if it is still this search's.
    fn forget_search(&self, peer: Option<u64>, cancel: &Arc<AtomicBool>) {
        if let Some(peer) = peer {
            let mut s = self.searches();
            if s.get(&peer).is_some_and(|a| Arc::ptr_eq(&a.cancel, cancel)) {
                s.remove(&peer);
            }
        }
    }

    /// The walk for a search [`Self::register_search`] already recorded.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn search_registered(
        &self,
        peer: Option<u64>,
        cancel: Arc<AtomicBool>,
        id: u64,
        raw_root: Vec<u8>,
        query: String,
        show_hidden: bool,
        sink: &mut dyn FnMut(Reply) -> bool,
    ) {
        let root = match check(&raw_root, &query) {
            Ok(p) => p,
            Err(e) => {
                self.forget_search(peer, &cancel);
                sink(error(&raw_root, &e));
                return;
            }
        };
        let outcome = run(root, &query, show_hidden, &LIMITS, &cancel, &mut |hits| {
            sink(Reply::SearchBatch { id, hits })
        });
        self.forget_search(peer, &cancel);
        sink(Reply::SearchDone {
            id,
            truncated: outcome.truncated,
            cancelled: outcome.cancelled,
        });
    }

    /// `CancelSearch` from `peer`: only its current search, and only if the
    /// id matches.
    pub(crate) fn cancel_search(&self, peer: u64, id: u64) {
        if let Some(a) = self.searches().get(&peer) {
            if a.id == id {
                a.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// A client went away: stop its search.
    pub(crate) fn cancel_peer_search(&self, peer: u64) {
        if let Some(a) = self.searches().remove(&peer) {
            a.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::symlink;

    const SMALL: Limits = Limits {
        max_hits: 10_000,
        max_visited: 1_000_000,
        batch: BATCH,
    };

    /// Run a walk and return (sorted relative names, outcome, batch count).
    fn walk(
        root: &Path,
        q: &str,
        show_hidden: bool,
        lim: &Limits,
    ) -> (Vec<Vec<u8>>, Outcome, usize) {
        let cancel = AtomicBool::new(false);
        let mut got = Vec::new();
        let mut batches = 0;
        let out = run(root, q, show_hidden, lim, &cancel, &mut |b| {
            batches += 1;
            got.extend(b.into_iter().map(|h| h.path));
            true
        });
        got.sort();
        (got, out, batches)
    }

    fn names(v: &[&str]) -> Vec<Vec<u8>> {
        v.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn recursive_case_insensitive_relative_paths() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("a/B")).unwrap();
        fs::write(d.path().join("a/B/Report.txt"), b"x").unwrap();
        fs::write(d.path().join("report.md"), b"x").unwrap();
        fs::write(d.path().join("other"), b"x").unwrap();
        let (got, out, _) = walk(d.path(), "REP", false, &SMALL);
        assert_eq!(got, names(&["a/B/Report.txt", "report.md"]));
        assert_eq!(
            out,
            Outcome {
                truncated: false,
                cancelled: false
            }
        );
    }

    #[test]
    fn hits_carry_kind_size_and_mtime() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("data.bin"), b"12345").unwrap();
        fs::create_dir(d.path().join("data.d")).unwrap();
        let cancel = AtomicBool::new(false);
        let mut hits = Vec::new();
        run(d.path(), "data", false, &SMALL, &cancel, &mut |b| {
            hits.extend(b);
            true
        });
        assert_eq!(hits.len(), 2);
        let by = |n: &[u8]| hits.iter().find(|h| h.path == n).unwrap().clone();
        let f = by(b"data.bin");
        assert_eq!(f.kind, Kind::File);
        assert_eq!(f.size, Some(5));
        assert!(f.mtime_ns.is_some_and(|t| t > 0));
        assert_eq!(by(b"data.d").kind, Kind::Dir);
    }

    #[test]
    fn hidden_entries_follow_show_hidden() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join(".hid")).unwrap();
        fs::write(d.path().join(".hid/inner"), b"").unwrap();
        fs::write(d.path().join(".dotfile"), b"").unwrap();
        assert!(walk(d.path(), "inner", false, &SMALL).0.is_empty());
        assert!(walk(d.path(), "dot", false, &SMALL).0.is_empty());
        assert_eq!(
            walk(d.path(), "inner", true, &SMALL).0,
            names(&[".hid/inner"])
        );
        assert_eq!(walk(d.path(), "dot", true, &SMALL).0, names(&[".dotfile"]));
    }

    #[test]
    fn gitignore_and_ignore_files_are_respected() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(".gitignore"), "secret*\n").unwrap();
        fs::write(d.path().join(".ignore"), "skipme*\n").unwrap();
        fs::write(d.path().join("secret.txt"), b"").unwrap();
        fs::write(d.path().join("skipme.txt"), b"").unwrap();
        fs::write(d.path().join("keep.txt"), b"").unwrap();
        let (got, _, _) = walk(d.path(), "txt", false, &SMALL);
        assert_eq!(got, names(&["keep.txt"]));
        assert!(walk(d.path(), "skipme", true, &SMALL).0.is_empty());
    }

    #[test]
    fn cache_directories_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let c = d.path().join("cache");
        fs::create_dir(&c).unwrap();
        fs::write(
            c.join("CACHEDIR.TAG"),
            b"Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        fs::write(c.join("needle"), b"").unwrap();
        fs::write(d.path().join("needle"), b"").unwrap();
        assert_eq!(
            walk(d.path(), "needle", false, &SMALL).0,
            names(&["needle"])
        );
    }

    #[test]
    fn symlinks_are_reported_but_never_followed() {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("hidden_target"), b"").unwrap();
        let d = tempfile::tempdir().unwrap();
        symlink(outside.path(), d.path().join("linkdir")).unwrap();
        symlink(
            outside.path().join("hidden_target"),
            d.path().join("linkfile"),
        )
        .unwrap();
        let (got, _, _) = walk(d.path(), "target", false, &SMALL);
        assert!(got.is_empty(), "walked through a symlink: {got:?}");
        let cancel = AtomicBool::new(false);
        let mut hits = Vec::new();
        run(d.path(), "link", false, &SMALL, &cancel, &mut |b| {
            hits.extend(b);
            true
        });
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|h| h.kind == Kind::Symlink));
    }

    #[test]
    fn non_utf8_names_match_and_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let raw = std::ffi::OsString::from_vec(b"dir\xff".to_vec());
        fs::create_dir(d.path().join(&raw)).unwrap();
        fs::write(
            d.path().join(&raw).join(OsStr::from_bytes(b"re\xfeport")),
            b"",
        )
        .unwrap();
        let (got, _, _) = walk(d.path(), "port", false, &SMALL);
        assert_eq!(got, vec![b"dir\xff/re\xfeport".to_vec()]);
    }

    #[test]
    fn hit_cap_truncates() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..10 {
            fs::write(d.path().join(format!("m{i}")), b"").unwrap();
        }
        let lim = Limits {
            max_hits: 4,
            ..SMALL
        };
        let (got, out, _) = walk(d.path(), "m", false, &lim);
        assert_eq!(got.len(), 4);
        assert!(out.truncated && !out.cancelled);
    }

    #[test]
    fn visit_cap_truncates() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..10 {
            fs::write(d.path().join(format!("x{i}")), b"").unwrap();
        }
        let lim = Limits {
            max_visited: 3,
            ..SMALL
        };
        let (_, out, _) = walk(d.path(), "zzz", false, &lim);
        assert!(out.truncated && !out.cancelled);
    }

    #[test]
    fn batches_are_bounded() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..25 {
            fs::write(d.path().join(format!("b{i:02}")), b"").unwrap();
        }
        let lim = Limits { batch: 10, ..SMALL };
        let cancel = AtomicBool::new(false);
        let mut sizes = Vec::new();
        let out = run(d.path(), "b", false, &lim, &cancel, &mut |b| {
            sizes.push(b.len());
            true
        });
        // Time-based flushes may cut batches shorter, never longer.
        assert_eq!(sizes.iter().sum::<usize>(), 25);
        assert!(sizes.iter().all(|&n| (1..=10).contains(&n)));
        assert!(sizes.len() >= 3);
        assert!(!out.truncated);
    }

    #[test]
    fn cancel_flag_stops_the_walk() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("n"), b"").unwrap();
        let cancel = AtomicBool::new(true);
        let mut calls = 0;
        let out = run(d.path(), "n", false, &SMALL, &cancel, &mut |_| {
            calls += 1;
            true
        });
        assert_eq!(calls, 0);
        assert!(out.cancelled);
    }

    #[test]
    fn gone_client_stops_the_walk() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..5 {
            fs::write(d.path().join(format!("g{i}")), b"").unwrap();
        }
        let lim = Limits { batch: 1, ..SMALL };
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        let out = run(d.path(), "g", false, &lim, &cancel, &mut |_| {
            calls += 1;
            false
        });
        assert_eq!(calls, 1);
        assert!(out.cancelled);
    }

    fn daemon() -> Daemon {
        Daemon::new(Box::new(crate::LocalBackend), crate::Cache::default())
    }

    /// Collect what `search` sends for `id`.
    fn drive(
        d: &Daemon,
        peer: Option<u64>,
        id: u64,
        root: &Path,
        q: &str,
        before_each: &mut dyn FnMut(&Reply),
    ) -> (Vec<SearchHit>, Option<(bool, bool)>, Vec<Reply>) {
        let mut seen = Vec::new();
        let mut hits = Vec::new();
        let mut done = None;
        d.search(
            peer,
            id,
            root.as_os_str().as_bytes().to_vec(),
            q.to_string(),
            false,
            &mut |r| {
                before_each(&r);
                match &r {
                    Reply::SearchBatch { hits: h, .. } => hits.extend(h.iter().cloned()),
                    Reply::SearchDone {
                        truncated,
                        cancelled,
                        ..
                    } => done = Some((*truncated, *cancelled)),
                    _ => {}
                }
                seen.push(r);
                true
            },
        );
        (hits, done, seen)
    }

    #[test]
    fn search_refuses_bad_roots_and_queries() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("f"), b"").unwrap();
        let dm = daemon();
        let mut replies = Vec::new();
        let mut sink = |r: Reply| {
            replies.push(r);
            true
        };
        dm.search(
            None,
            1,
            d.path().as_os_str().as_bytes().to_vec(),
            String::new(),
            false,
            &mut sink,
        );
        dm.search(None, 1, b"relative".to_vec(), "x".into(), false, &mut sink);
        dm.search(
            None,
            1,
            d.path().join("f").as_os_str().as_bytes().to_vec(),
            "x".into(),
            false,
            &mut sink,
        );
        dm.search(
            None,
            1,
            d.path().join("nope").as_os_str().as_bytes().to_vec(),
            "x".into(),
            false,
            &mut sink,
        );
        dm.search(
            None,
            1,
            d.path().as_os_str().as_bytes().to_vec(),
            "q".repeat(MAX_QUERY + 1),
            false,
            &mut sink,
        );
        let errnos: Vec<i32> = replies
            .iter()
            .map(|r| match r {
                Reply::Error { errno, .. } => *errno,
                other => panic!("expected Error, got {other:?}"),
            })
            .collect();
        assert_eq!(
            errnos,
            vec![
                Errno::INVAL.raw_os_error(),
                Errno::INVAL.raw_os_error(),
                Errno::NOTDIR.raw_os_error(),
                Errno::NOENT.raw_os_error(),
                Errno::INVAL.raw_os_error(),
            ]
        );
    }

    #[test]
    fn search_sends_batches_then_done() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("findme"), b"").unwrap();
        let dm = daemon();
        let (hits, done, seen) = drive(&dm, Some(3), 7, d.path(), "find", &mut |_| {});
        assert_eq!(hits.len(), 1);
        assert_eq!(done, Some((false, false)));
        assert!(matches!(seen.last(), Some(Reply::SearchDone { id: 7, .. })));
        // The registry entry is gone once the search has ended.
        assert!(dm.searches().is_empty());
    }

    #[test]
    fn client_disconnect_cancels_mid_walk() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..(BATCH + 50) {
            fs::write(d.path().join(format!("hit{i:04}")), b"").unwrap();
        }
        let dm = daemon();
        // The first batch arrives, then the client "goes away".
        let (hits, done, _) = drive(&dm, Some(5), 1, d.path(), "hit", &mut |r| {
            if matches!(r, Reply::SearchBatch { .. }) {
                dm.cancel_peer_search(5);
            }
        });
        assert_eq!(done, Some((false, true)));
        // Whatever arrived before the cancel, and nothing after it.
        assert!(!hits.is_empty() && hits.len() < BATCH + 50);
    }

    #[test]
    fn new_search_replaces_the_old_one() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..(BATCH + 50) {
            fs::write(d.path().join(format!("old{i:04}")), b"").unwrap();
        }
        let dm = daemon();
        // Start a second search for the same peer after the first batch of
        // the first one; the first must end cancelled.
        let mut second_done = None;
        let (hits, done, _) = drive(&dm, Some(9), 1, d.path(), "old", &mut |r| {
            if matches!(r, Reply::SearchBatch { .. }) {
                let mut inner = Vec::new();
                dm.search(
                    Some(9),
                    2,
                    d.path().as_os_str().as_bytes().to_vec(),
                    "old0000".into(),
                    false,
                    &mut |r| {
                        inner.push(r);
                        true
                    },
                );
                second_done = Some(inner);
            }
        });
        assert_eq!(done, Some((false, true)));
        assert!(!hits.is_empty() && hits.len() < BATCH + 50);
        let inner = second_done.unwrap();
        assert!(matches!(
            inner.last(),
            Some(Reply::SearchDone {
                id: 2,
                cancelled: false,
                ..
            })
        ));
        // Cancelling a stale id is a no-op on the current search.
        dm.cancel_search(9, 1);
        assert!(dm.searches().is_empty());
    }

    #[test]
    fn cancel_search_matches_id() {
        let dm = daemon();
        let cancel = Arc::new(AtomicBool::new(false));
        dm.searches().insert(
            4,
            Active {
                id: 10,
                cancel: cancel.clone(),
            },
        );
        dm.cancel_search(4, 11);
        assert!(!cancel.load(Ordering::Relaxed));
        dm.cancel_search(4, 10);
        assert!(cancel.load(Ordering::Relaxed));
    }
}
