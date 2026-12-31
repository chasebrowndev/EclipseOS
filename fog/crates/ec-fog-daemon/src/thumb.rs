// SPDX-License-Identifier: AGPL-3.0-only

//! Thumbnails (FOG §Performance model, Thumbnails): a bounded pool of worker
//! threads decodes source images into the freedesktop thumbnail cache, and
//! replies carry the cached PNG's path, never its pixels.
//!
//! A client has one batch at a time (like search). A new batch cancels the
//! previous one: its queued work is skipped, its in-flight decodes finish
//! and are not sent. A disconnect cancels the client's batch.

pub mod decode;
pub mod store;

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use ec_fog_proto::{Reply, ThumbFailure, ThumbSize, MAX_THUMBNAILS};
use rustix::io::Errno;
use tokio::sync::mpsc;

use crate::preview;
use crate::watch::Peer;
use crate::{deliver, Daemon};

pub use store::Store;

/// Worker threads the config's `thumbnail-workers "auto"` picks: CPU cores
/// minus one, and at least one.
pub fn auto_workers() -> usize {
    thread::available_parallelism()
        .map_or(1, |n| n.get().saturating_sub(1))
        .max(1)
}

/// The batch a client currently has running, keyed by peer in [`Daemon`].
pub(crate) struct Active {
    pub id: u64,
    pub cancel: Arc<AtomicBool>,
}

/// One client's batch as the workers see it.
struct Batch {
    id: u64,
    size: ThumbSize,
    cancel: Arc<AtomicBool>,
    /// Paths not yet answered or skipped. The one that takes it to zero
    /// sends [`Reply::ThumbnailsDone`].
    left: AtomicUsize,
    tx: mpsc::Sender<Vec<u8>>,
}

struct Job {
    batch: Arc<Batch>,
    path: Vec<u8>,
}

/// One unit of pool work: a thumbnail, or a Quick Look preview, which shares
/// the workers (and their bound) with thumbnails.
enum Task {
    Thumb(Job),
    Preview(preview::Job),
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Task>,
    /// Live worker threads.
    workers: usize,
    /// Most worker threads that may run.
    limit: usize,
    closed: bool,
}

struct Shared {
    store: Store,
    previews: preview::Store,
    q: Mutex<Queue>,
    ready: Condvar,
}

/// The bounded decode pool. Threads start on demand and exit when the limit
/// drops below their count or the pool is dropped.
pub struct Pool {
    shared: Arc<Shared>,
}

fn lock(q: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    q.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pool {
    pub fn new(store: Store, previews: preview::Store, limit: usize) -> Self {
        Self {
            shared: Arc::new(Shared {
                store,
                previews,
                q: Mutex::new(Queue {
                    limit: limit.max(1),
                    ..Queue::default()
                }),
                ready: Condvar::new(),
            }),
        }
    }

    pub fn store(&self) -> &Store {
        &self.shared.store
    }

    /// The private preview cache the pool's Quick Look work writes to.
    pub fn previews(&self) -> &preview::Store {
        &self.shared.previews
    }

    pub fn limit(&self) -> usize {
        lock(&self.shared.q).limit
    }

    /// Set the most worker threads. Idle surplus threads exit at once; busy
    /// ones exit after their current decode.
    pub fn set_limit(&self, n: usize) {
        let mut q = lock(&self.shared.q);
        q.limit = n.max(1);
        self.shared.ready.notify_all();
        top_up(&mut q, &self.shared);
    }

    fn submit(&self, batch: &Arc<Batch>, paths: Vec<Vec<u8>>) {
        let mut q = lock(&self.shared.q);
        q.jobs.extend(paths.into_iter().map(|path| {
            Task::Thumb(Job {
                batch: batch.clone(),
                path,
            })
        }));
        top_up(&mut q, &self.shared);
        self.shared.ready.notify_all();
    }

    /// Queue a Quick Look preview ahead of any queued thumbnails: Space should
    /// not wait behind a scroll's batch.
    pub(crate) fn submit_preview(&self, job: preview::Job) {
        let mut q = lock(&self.shared.q);
        q.jobs.push_front(Task::Preview(job));
        top_up(&mut q, &self.shared);
        self.shared.ready.notify_all();
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        lock(&self.shared.q).closed = true;
        self.shared.ready.notify_all();
    }
}

/// Start threads for queued work, up to the limit.
fn top_up(q: &mut Queue, shared: &Arc<Shared>) {
    let want = q.limit.min(q.jobs.len());
    while q.workers < want && !q.closed {
        let s = shared.clone();
        match thread::Builder::new()
            .name("fog-thumb".into())
            .spawn(move || worker(s))
        {
            Ok(_) => q.workers += 1,
            Err(e) => {
                tracing::warn!(error = %e, "thumbnail worker not started");
                break;
            }
        }
    }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut q = lock(&shared.q);
            loop {
                if q.closed || q.workers > q.limit {
                    q.workers -= 1;
                    return;
                }
                if let Some(j) = q.jobs.pop_front() {
                    break j;
                }
                q = shared.ready.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
        };
        match job {
            Task::Thumb(job) => run(job, &shared.store),
            Task::Preview(job) => preview::run(job, &shared.previews),
        }
    }
}

fn run(job: Job, store: &Store) {
    let b = &job.batch;
    if !b.cancel.load(Ordering::Relaxed) {
        let reply = reply_for(store, b.id, job.path, b.size);
        if !b.cancel.load(Ordering::Relaxed) {
            deliver(&b.tx, &reply);
        }
    }
    if b.left.fetch_sub(1, Ordering::AcqRel) == 1 {
        deliver(
            &b.tx,
            &Reply::ThumbnailsDone {
                id: b.id,
                cancelled: b.cancel.load(Ordering::Relaxed),
            },
        );
    }
}

/// The reply for one path of batch `id`.
fn reply_for(store: &Store, id: u64, path: Vec<u8>, size: ThumbSize) -> Reply {
    match resolve(store, &path, size) {
        Ok(cached) => Reply::Thumbnail { id, path, cached },
        Err(reason) => Reply::ThumbnailFailed { id, path, reason },
    }
}

/// Serve a batch without a peer (the in-process [`Daemon::handle`] path):
/// one path at a time on the calling thread.
pub(crate) fn inline(
    store: &Store,
    id: u64,
    size: ThumbSize,
    paths: Vec<Vec<u8>>,
    out: &mut dyn FnMut(Reply),
) {
    for path in paths {
        out(reply_for(store, id, path, size));
    }
    out(Reply::ThumbnailsDone {
        id,
        cancelled: false,
    });
}

/// Produce the cached PNG for `raw` (an absolute path), returning its path.
/// Checks, in order: the cache is configured; the path is absolute and not
/// inside the cache; it is a regular file; a current thumbnail exists; a
/// recorded failure exists; otherwise decode, then write atomically.
pub(crate) fn resolve(store: &Store, raw: &[u8], size: ThumbSize) -> Result<Vec<u8>, ThumbFailure> {
    let root = store.root().ok_or(ThumbFailure::Refused)?;
    let src = Path::new(std::ffi::OsStr::from_bytes(raw));
    if !src.is_absolute() || src.starts_with(root) {
        return Err(ThumbFailure::Refused);
    }
    let meta = fs::metadata(src).map_err(io_failure)?;
    if !meta.is_file() {
        return Err(ThumbFailure::NotAFile);
    }
    // A symlink into the cache is still inside it.
    if let (Ok(c), Ok(r)) = (fs::canonicalize(src), fs::canonicalize(root)) {
        if c.starts_with(&r) {
            return Err(ThumbFailure::Refused);
        }
    }
    if meta.len() > decode::MAX_SOURCE {
        return Err(ThumbFailure::TooLarge);
    }
    let uri = store::file_uri(raw);
    let name = format!("{}.png", store::md5_hex(&uri));
    let mtime = store::mtime_secs(&meta);
    let dir = store::size_dir(root, size);
    let cached = dir.join(&name);
    if store::is_current(&cached, &uri, mtime).map_err(io_failure)? {
        return Ok(store::path_bytes(cached));
    }
    let fail = store::fail_dir(root).join(&name);
    if let Some(reason) = store::recorded_failure(&fail, &uri, mtime).map_err(io_failure)? {
        return Err(reason);
    }
    let edge = match size {
        ThumbSize::Normal => 128,
        ThumbSize::Large => 256,
    };
    let texts = [
        ("Thumb::URI", uri.clone()),
        ("Thumb::MTime", mtime.to_string()),
        ("Thumb::Size", meta.len().to_string()),
        ("Thumb::Software", "ec-fogd".to_string()),
    ];
    match decode::thumbnail(src, edge, decode::limits())
        .and_then(|img| decode::encode_png(&img, &texts))
    {
        Ok(png) => store::write_atomic(&dir, &name, &png)
            .map(store::path_bytes)
            .map_err(io_failure),
        Err(reason) => {
            // A property of the file: remember it so it is not decoded again.
            if let Some(name_of) = store::failure_name(reason) {
                let texts = [
                    ("Thumb::URI", uri.clone()),
                    ("Thumb::MTime", mtime.to_string()),
                    ("Thumb::Software", "ec-fogd".to_string()),
                    ("Fog::Failure", name_of.to_string()),
                ];
                if let Ok(png) = decode::encode_png(&blank(), &texts) {
                    let _ = store::write_atomic(&store::fail_dir(root), &name, &png);
                }
            }
            Err(reason)
        }
    }
}

/// The 1x1 transparent image a failure record carries.
fn blank() -> image::RgbaImage {
    image::RgbaImage::new(1, 1)
}

fn io_failure(e: std::io::Error) -> ThumbFailure {
    ThumbFailure::Io {
        errno: e.raw_os_error().unwrap_or(Errno::IO.raw_os_error()),
    }
}

impl Daemon {
    fn thumb_batches(&self) -> MutexGuard<'_, HashMap<u64, Active>> {
        self.thumb_batches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Set the decode pool's size (FOG §Configuration `thumbnail-workers`).
    pub fn set_thumbnail_workers(&self, n: usize) {
        self.thumbs.set_limit(n);
    }

    /// Serve `Thumbnails` from `peer`: replace its previous batch, then queue
    /// the paths in order.
    pub(crate) fn request_thumbnails(
        &self,
        peer: &Peer,
        id: u64,
        size: ThumbSize,
        paths: Vec<Vec<u8>>,
    ) {
        if paths.len() > MAX_THUMBNAILS {
            deliver(
                &peer.tx,
                &Reply::Error {
                    path: Vec::new(),
                    errno: Errno::INVAL.raw_os_error(),
                },
            );
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let prev = self.thumb_batches().insert(
            peer.id,
            Active {
                id,
                cancel: cancel.clone(),
            },
        );
        if let Some(prev) = prev {
            prev.cancel.store(true, Ordering::Relaxed);
        }
        if paths.is_empty() {
            deliver(
                &peer.tx,
                &Reply::ThumbnailsDone {
                    id,
                    cancelled: false,
                },
            );
            return;
        }
        let batch = Arc::new(Batch {
            id,
            size,
            cancel,
            left: AtomicUsize::new(paths.len()),
            tx: peer.tx.clone(),
        });
        self.thumbs.submit(&batch, paths);
    }

    /// `CancelThumbnails` from `peer`: only its current batch, and only if
    /// the id matches.
    pub(crate) fn cancel_thumbnails(&self, peer: u64, id: u64) {
        if let Some(a) = self.thumb_batches().get(&peer) {
            if a.id == id {
                a.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// A client went away: stop its thumbnail batch.
    pub(crate) fn cancel_peer_thumbs(&self, peer: u64) {
        if let Some(a) = self.thumb_batches().remove(&peer) {
            a.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::Hub;
    use ec_fog_proto::Request;
    use std::time::Duration;

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        decode::encode_png(
            &image::RgbaImage::from_pixel(w, h, image::Rgba([9, 9, 9, 255])),
            &[],
        )
        .unwrap()
    }

    /// Collect replies until `ThumbnailsDone` for `id`.
    fn until_done(rx: &mut mpsc::Receiver<Vec<u8>>, id: u64) -> Vec<Reply> {
        let mut out = Vec::new();
        loop {
            let frame = rx
                .blocking_recv()
                .expect("connection closed before ThumbnailsDone");
            let r: Reply = ec_fog_proto::decode(&frame).unwrap();
            let done = matches!(r, Reply::ThumbnailsDone { id: i, .. } if i == id);
            out.push(r);
            if done {
                return out;
            }
        }
    }

    fn daemon_with(root: &Path) -> Daemon {
        Daemon::new(Box::new(crate::LocalBackend), crate::Cache::default())
            .with_thumbnails(Store::at(root))
    }

    #[test]
    fn inline_thumbnails_then_cache_hit() {
        let d = tempfile::tempdir().unwrap();
        let cache = d.path().join("cache");
        let src = d.path().join("pic.png");
        fs::write(&src, png_of(400, 200)).unwrap();
        let store = Store::at(&cache);
        let p = src.as_os_str().as_bytes().to_vec();
        let mut out = Vec::new();
        inline(&store, 5, ThumbSize::Normal, vec![p.clone()], &mut |r| {
            out.push(r)
        });
        let Reply::Thumbnail { id, cached, .. } = &out[0] else {
            panic!("expected a thumbnail, got {out:?}");
        };
        assert_eq!(*id, 5);
        let cached = Path::new(std::ffi::OsStr::from_bytes(cached));
        assert!(cached.starts_with(cache.join("normal")));
        let dec = image::open(cached).unwrap();
        assert_eq!((dec.width(), dec.height()), (128, 64));
        // Second request: the same file, not rewritten.
        let before = fs::metadata(cached).unwrap().modified().unwrap();
        thread::sleep(Duration::from_millis(20));
        let again = resolve(&store, &p, ThumbSize::Normal).unwrap();
        assert_eq!(Path::new(std::ffi::OsStr::from_bytes(&again)), cached);
        assert_eq!(fs::metadata(cached).unwrap().modified().unwrap(), before);
        assert!(matches!(
            out.last(),
            Some(Reply::ThumbnailsDone {
                cancelled: false,
                ..
            })
        ));
    }

    #[test]
    fn stale_thumbnail_is_regenerated_when_the_file_changes() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let src = d.path().join("pic.png");
        fs::write(&src, png_of(64, 64)).unwrap();
        let raw = src.as_os_str().as_bytes().to_vec();
        let first = resolve(&store, &raw, ThumbSize::Normal).unwrap();
        // A different mtime (in whole seconds) makes the cached PNG stale.
        let t = std::time::SystemTime::now() + Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&src)
            .unwrap()
            .set_modified(t)
            .unwrap();
        let name = Path::new(std::ffi::OsStr::from_bytes(&first));
        let meta_before = fs::read(name).unwrap();
        let second = resolve(&store, &raw, ThumbSize::Normal).unwrap();
        assert_eq!(second, first);
        assert_ne!(fs::read(name).unwrap(), meta_before, "not regenerated");
    }

    #[test]
    fn large_is_a_separate_directory_and_size() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let src = d.path().join("pic.png");
        fs::write(&src, png_of(600, 600)).unwrap();
        let raw = src.as_os_str().as_bytes().to_vec();
        let p = resolve(&store, &raw, ThumbSize::Large).unwrap();
        let img = image::open(Path::new(std::ffi::OsStr::from_bytes(&p))).unwrap();
        assert_eq!((img.width(), img.height()), (256, 256));
        assert!(Path::new(std::ffi::OsStr::from_bytes(&p)).starts_with(d.path().join("c/large")));
    }

    #[test]
    fn failures_are_recorded_and_not_retried() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("c");
        let store = Store::at(&root);
        let src = d.path().join("broken.png");
        fs::write(&src, b"\x89PNG\r\n\x1a\n\0\0").unwrap();
        let raw = src.as_os_str().as_bytes().to_vec();
        assert_eq!(
            resolve(&store, &raw, ThumbSize::Normal).unwrap_err(),
            ThumbFailure::Corrupt
        );
        let rec = fs::read_dir(root.join("fail/ec-fogd")).unwrap().count();
        assert_eq!(rec, 1, "failure not recorded");
        // The record answers the next request, even with the decoder gone.
        assert_eq!(
            resolve(&store, &raw, ThumbSize::Normal).unwrap_err(),
            ThumbFailure::Corrupt
        );
    }

    #[test]
    fn refusals_need_no_cache_and_write_nothing() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("c");
        let store = Store::at(&root);
        // Relative, a directory, missing, and inside the cache itself.
        assert_eq!(
            resolve(&store, b"rel.png", ThumbSize::Normal).unwrap_err(),
            ThumbFailure::Refused
        );
        assert_eq!(
            resolve(&store, d.path().as_os_str().as_bytes(), ThumbSize::Normal).unwrap_err(),
            ThumbFailure::NotAFile
        );
        assert!(matches!(
            resolve(&store, b"/no/such/file.png", ThumbSize::Normal),
            Err(ThumbFailure::Io { .. })
        ));
        fs::create_dir_all(root.join("normal")).unwrap();
        let inside = root.join("normal/x.png");
        fs::write(&inside, png_of(8, 8)).unwrap();
        assert_eq!(
            resolve(&store, inside.as_os_str().as_bytes(), ThumbSize::Normal).unwrap_err(),
            ThumbFailure::Refused
        );
        // A symlink from outside into the cache is still inside it.
        let link = d.path().join("link.png");
        std::os::unix::fs::symlink(&inside, &link).unwrap();
        assert_eq!(
            resolve(&store, link.as_os_str().as_bytes(), ThumbSize::Normal).unwrap_err(),
            ThumbFailure::Refused
        );
        // Without a cache directory, nothing is thumbnailed.
        assert_eq!(
            resolve(
                &Store::disabled(),
                inside.as_os_str().as_bytes(),
                ThumbSize::Normal
            )
            .unwrap_err(),
            ThumbFailure::Refused
        );
        // Nothing was recorded for any of these.
        assert!(!root.join("fail").exists());
    }

    #[test]
    fn fifo_in_a_batch_is_answered_not_blocked() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let fifo = d.path().join("pipe.png");
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let mut out = Vec::new();
        inline(
            &store,
            1,
            ThumbSize::Normal,
            vec![fifo.as_os_str().as_bytes().to_vec()],
            &mut |r| out.push(r),
        );
        assert!(matches!(
            out[0],
            Reply::ThumbnailFailed {
                reason: ThumbFailure::NotAFile,
                ..
            }
        ));
    }

    #[test]
    fn batch_over_a_socket_channel_answers_each_path_then_done() {
        let d = tempfile::tempdir().unwrap();
        let dm = daemon_with(d.path().join("c").as_path());
        let good = d.path().join("good.png");
        fs::write(&good, png_of(20, 20)).unwrap();
        let bad = d.path().join("bad.bin");
        fs::write(&bad, b"nope").unwrap();
        let (tx, mut rx) = mpsc::channel(64);
        let peer = Hub::default().peer(tx);
        let paths = vec![
            good.as_os_str().as_bytes().to_vec(),
            bad.as_os_str().as_bytes().to_vec(),
        ];
        dm.dispatch(
            &peer,
            Request::Thumbnails {
                id: 11,
                size: ThumbSize::Normal,
                paths,
            },
        );
        let replies = until_done(&mut rx, 11);
        let thumbs = replies
            .iter()
            .filter(|r| matches!(r, Reply::Thumbnail { id: 11, .. }))
            .count();
        let fails = replies
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    Reply::ThumbnailFailed {
                        id: 11,
                        reason: ThumbFailure::Unsupported,
                        ..
                    }
                )
            })
            .count();
        assert_eq!((thumbs, fails), (1, 1), "{replies:?}");
        assert!(matches!(
            replies.last(),
            Some(Reply::ThumbnailsDone {
                id: 11,
                cancelled: false
            })
        ));
    }

    #[test]
    fn new_batch_cancels_the_previous_one() {
        let d = tempfile::tempdir().unwrap();
        let dm = daemon_with(d.path().join("c").as_path());
        dm.set_thumbnail_workers(1);
        let mut paths = Vec::new();
        for i in 0..200 {
            let p = d.path().join(format!("p{i:03}.png"));
            fs::write(&p, png_of(300, 300)).unwrap();
            paths.push(p.as_os_str().as_bytes().to_vec());
        }
        let (tx, mut rx) = mpsc::channel(1024);
        let peer = Hub::default().peer(tx);
        dm.dispatch(
            &peer,
            Request::Thumbnails {
                id: 1,
                size: ThumbSize::Normal,
                paths: paths.clone(),
            },
        );
        // Replace it at once: most of batch 1 is still queued.
        dm.dispatch(
            &peer,
            Request::Thumbnails {
                id: 2,
                size: ThumbSize::Normal,
                paths: vec![paths[0].clone()],
            },
        );
        let first = until_done(&mut rx, 1);
        let answered_1 = first
            .iter()
            .filter(|r| matches!(r, Reply::Thumbnail { .. } | Reply::ThumbnailFailed { .. }))
            .count();
        assert!(answered_1 < 200, "every queued path ran despite the cancel");
        assert!(matches!(
            first.last(),
            Some(Reply::ThumbnailsDone {
                id: 1,
                cancelled: true
            })
        ));
        let second = until_done(&mut rx, 2);
        assert!(matches!(
            second.last(),
            Some(Reply::ThumbnailsDone {
                id: 2,
                cancelled: false
            })
        ));
    }

    #[test]
    fn cancel_and_disconnect_stop_a_batch() {
        let d = tempfile::tempdir().unwrap();
        let dm = daemon_with(d.path().join("c").as_path());
        dm.set_thumbnail_workers(1);
        let mut paths = Vec::new();
        for i in 0..100 {
            let p = d.path().join(format!("q{i:03}.png"));
            fs::write(&p, png_of(300, 300)).unwrap();
            paths.push(p.as_os_str().as_bytes().to_vec());
        }
        let (tx, mut rx) = mpsc::channel(1024);
        let peer = Hub::default().peer(tx);
        dm.dispatch(
            &peer,
            Request::Thumbnails {
                id: 4,
                size: ThumbSize::Normal,
                paths,
            },
        );
        // A stale id is ignored; the matching one stops the batch.
        dm.dispatch(&peer, Request::CancelThumbnails { id: 99 });
        dm.dispatch(&peer, Request::CancelThumbnails { id: 4 });
        let got = until_done(&mut rx, 4);
        assert!(matches!(
            got.last(),
            Some(Reply::ThumbnailsDone {
                id: 4,
                cancelled: true
            })
        ));
        assert!(got.len() < 101);
        // Disconnect: the registry entry goes and nothing is left running.
        dm.dispatch(
            &peer,
            Request::Thumbnails {
                id: 5,
                size: ThumbSize::Normal,
                paths: vec![],
            },
        );
        let _ = until_done(&mut rx, 5);
        dm.drop_peer(peer.id);
        assert!(dm.thumb_batches().is_empty());
    }

    #[test]
    fn oversized_batch_is_refused_with_no_replies() {
        let d = tempfile::tempdir().unwrap();
        let dm = daemon_with(d.path());
        let (tx, mut rx) = mpsc::channel(8);
        let peer = Hub::default().peer(tx);
        let paths = vec![b"/x".to_vec(); MAX_THUMBNAILS + 1];
        dm.dispatch(
            &peer,
            Request::Thumbnails {
                id: 8,
                size: ThumbSize::Normal,
                paths,
            },
        );
        let frame = rx.blocking_recv().unwrap();
        let r: Reply = ec_fog_proto::decode(&frame).unwrap();
        assert!(matches!(r, Reply::Error { errno, .. } if errno == Errno::INVAL.raw_os_error()));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn pool_limit_is_applied_and_at_least_one() {
        let pool = Pool::new(Store::disabled(), preview::Store::disabled(), 0);
        assert_eq!(pool.limit(), 1);
        pool.set_limit(3);
        assert_eq!(pool.limit(), 3);
        assert!(auto_workers() >= 1);
    }
}
