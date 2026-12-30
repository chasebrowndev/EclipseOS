// SPDX-License-Identifier: AGPL-3.0-only

//! Quick Look (FOG §Performance model, Quick Look): the preview Space shows
//! for the selected file. Images are downscaled into a private cache, UTF-8
//! text is read as a bounded prefix, a directory is counted, and anything
//! else is reported by its facts alone.
//!
//! Nothing that is not a regular file is ever opened: a FIFO, device or
//! socket is answered from its metadata. A symlink is followed only to a
//! regular file. Previews run on the thumbnail pool (see [`crate::thumb`]),
//! never on the reactor. A client has one preview in flight: a new
//! `Preview` cancels its predecessor, which is still answered.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use ec_fog_proto::{
    Kind, PreviewContent, PreviewFailure, Reply, ThumbFailure, MAX_PREVIEW_ITEMS,
    MAX_PREVIEW_LINES, MAX_PREVIEW_TEXT, PREVIEW_EDGE_MAX, PREVIEW_EDGE_MIN,
};
use rustix::io::Errno;
use tokio::sync::mpsc;

use crate::thumb::{decode, store};
use crate::watch::Peer;
use crate::{deliver, Daemon};

/// Bytes the preview cache may hold before its least recently used files go.
pub const CACHE_BYTES: u64 = 64 << 20;

/// The private preview cache, `$XDG_CACHE_HOME/fog/preview`: an owner-only
/// directory of owner-only files. Without a root, image previews are refused;
/// text, directories and facts need no cache.
#[derive(Debug, Clone, Default)]
pub struct Store {
    root: Option<PathBuf>,
    /// Serialises writes and eviction across the pool's workers.
    gate: Arc<Mutex<()>>,
}

impl Store {
    pub fn from_env() -> Self {
        Self {
            root: store::cache_home().map(|c| c.join("fog").join("preview")),
            gate: Arc::default(),
        }
    }

    /// A cache rooted at `root` (tests, or an explicit configuration).
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            gate: Arc::default(),
        }
    }

    /// No cache: image previews are refused.
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }
}

/// A client's preview as the daemon tracks it: its request, and the flag a
/// newer request or a cancel sets.
pub(crate) struct Active {
    pub id: u64,
    pub cancel: Arc<AtomicBool>,
}

/// One queued preview (see [`crate::thumb::Pool::submit_preview`]).
pub(crate) struct Job {
    pub id: u64,
    pub path: Vec<u8>,
    pub max_edge: u32,
    pub cancel: Arc<AtomicBool>,
    pub tx: mpsc::Sender<Vec<u8>>,
}

/// What a preview found: the file's size and mtime, and the content.
type Found = (u64, i128, PreviewContent);

/// Run a queued preview and send its one reply.
pub(crate) fn run(job: Job, store: &Store) {
    let reply = reply_for(store, job.id, job.path, job.max_edge, &job.cancel);
    deliver(&job.tx, &reply);
}

/// A preview served without a peer (the in-process [`Daemon::handle`] path).
pub(crate) fn inline(store: &Store, id: u64, path: Vec<u8>, max_edge: u32) -> Reply {
    reply_for(store, id, path, max_edge, &AtomicBool::new(false))
}

/// The one reply for request `id`. A preview that finishes after its cancel
/// is not sent as a preview: the client has moved on.
fn reply_for(store: &Store, id: u64, path: Vec<u8>, max_edge: u32, cancel: &AtomicBool) -> Reply {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let res = if cancelled() {
        Err(PreviewFailure::Cancelled)
    } else {
        preview(
            store,
            &path,
            max_edge.clamp(PREVIEW_EDGE_MIN, PREVIEW_EDGE_MAX),
        )
    };
    let res = if cancelled() {
        Err(PreviewFailure::Cancelled)
    } else {
        res
    };
    match res {
        Ok((size, mtime_ns, content)) => Reply::Preview {
            id,
            path,
            size,
            mtime_ns,
            content,
        },
        Err(reason) => Reply::PreviewFailed { id, path, reason },
    }
}

fn preview(store: &Store, raw: &[u8], edge: u32) -> Result<Found, PreviewFailure> {
    let src = Path::new(OsStr::from_bytes(raw));
    if !src.is_absolute() {
        return Err(PreviewFailure::Refused);
    }
    let lmeta = fs::symlink_metadata(src).map_err(io_failure)?;
    let meta = if lmeta.file_type().is_symlink() {
        // A symlink is followed only to a regular file; anything else it
        // points at (or a dangling link) is reported as the link.
        match fs::metadata(src) {
            Ok(t) if t.is_file() => t,
            Ok(t) => return Ok(other(&t, Kind::Symlink)),
            Err(_) => return Ok(other(&lmeta, Kind::Symlink)),
        }
    } else {
        lmeta
    };
    let ft = meta.file_type();
    if ft.is_dir() {
        return directory(src, &meta);
    }
    if ft.is_file() {
        return file(store, src, &meta, edge);
    }
    // A FIFO, socket or device: its metadata, never an open.
    Ok(other(&meta, Kind::Other))
}

fn directory(src: &Path, meta: &Metadata) -> Result<Found, PreviewFailure> {
    let seen = fs::read_dir(src)
        .map_err(io_failure)?
        .take(MAX_PREVIEW_ITEMS as usize + 1)
        .count();
    let (items, truncated) = bounded_items(seen);
    let (size, mtime_ns) = facts(meta);
    Ok((
        size,
        mtime_ns,
        PreviewContent::Directory { items, truncated },
    ))
}

/// The count a directory preview shows for `seen` entries, which were read
/// at most one past [`MAX_PREVIEW_ITEMS`].
fn bounded_items(seen: usize) -> (u32, bool) {
    let max = MAX_PREVIEW_ITEMS as usize;
    (seen.min(max) as u32, seen > max)
}

fn file(store: &Store, src: &Path, meta: &Metadata, edge: u32) -> Result<Found, PreviewFailure> {
    // Opened only now. `open_file` refuses a path that became a FIFO or a
    // device since the check above.
    let (mut f, opened) = match decode::open_file(src) {
        Ok(x) => x,
        Err(ThumbFailure::NotAFile) => return Ok(other(meta, Kind::Other)),
        Err(e) => return Err(thumb_failure(e)),
    };
    let (size, mtime_ns) = facts(&opened);
    let head = read_head(&mut f).map_err(io_failure)?;
    if image::guess_format(&head).is_ok() {
        f.seek(SeekFrom::Start(0)).map_err(io_failure)?;
        match picture(store, src, f, &opened, edge) {
            Ok(content) => return Ok((size, mtime_ns, content)),
            // A text file can open with an image's magic (BMP's "BM"). Text
            // wins over a failed decode; a format the decoders lack is not
            // an image, so it is facts.
            Err(e) => match text_of(&head) {
                Some(content) => return Ok((size, mtime_ns, content)),
                None if e == ThumbFailure::Unsupported => {
                    return Ok((size, mtime_ns, PreviewContent::Other { kind: Kind::File }))
                }
                None => return Err(thumb_failure(e)),
            },
        }
    }
    if let Some(content) = text_of(&head) {
        return Ok((size, mtime_ns, content));
    }
    Ok((size, mtime_ns, PreviewContent::Other { kind: Kind::File }))
}

/// The first [`MAX_PREVIEW_TEXT`] + 1 bytes: one more than the text shows, so
/// the reader can tell the file is longer.
fn read_head(f: &mut File) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    f.by_ref()
        .take(MAX_PREVIEW_TEXT as u64 + 1)
        .read_to_end(&mut head)?;
    Ok(head)
}

/// The text preview of `head`, or `None` if it is not text. Text has no NUL
/// byte and is valid UTF-8 in the shown prefix. A character cut by the byte
/// limit is dropped whole; any other invalid byte makes the file binary.
/// Shown text is at most [`MAX_PREVIEW_TEXT`] bytes and [`MAX_PREVIEW_LINES`]
/// lines.
fn text_of(head: &[u8]) -> Option<PreviewContent> {
    let more = head.len() > MAX_PREVIEW_TEXT;
    let body = &head[..head.len().min(MAX_PREVIEW_TEXT)];
    if body.contains(&0) {
        return None;
    }
    let valid = match std::str::from_utf8(body) {
        Ok(s) => s,
        Err(e) if more && e.error_len().is_none() => {
            std::str::from_utf8(&body[..e.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    let end = valid
        .bytes()
        .enumerate()
        .filter(|(_, b)| *b == b'\n')
        .nth(MAX_PREVIEW_LINES - 1)
        .map_or(valid.len(), |(i, _)| i + 1);
    Some(PreviewContent::Text {
        text: valid[..end].to_owned(),
        truncated: more || end < valid.len(),
    })
}

/// Render the image in `f` (opened from `src`, with metadata `m`) for Quick
/// Look: found in the cache under its key, or downscaled into it.
fn picture(
    store: &Store,
    src: &Path,
    f: File,
    m: &Metadata,
    edge: u32,
) -> Result<PreviewContent, ThumbFailure> {
    let root = store.root().ok_or(ThumbFailure::Refused)?;
    if m.len() > decode::MAX_SOURCE {
        return Err(ThumbFailure::TooLarge);
    }
    // The key covers everything the output depends on: the file's identity
    // and version, and the edge. A changed file gets a new key.
    let key = format!(
        "{}|{}|{}|{}",
        store::file_uri(src.as_os_str().as_bytes()),
        m.len(),
        mtime_ns(m),
        edge
    );
    let name = format!("{}.png", store::md5_hex(&key));
    let cached_path = root.join(&name);
    if let Some((width, height)) = cached(&cached_path, &key).map_err(io_t)? {
        touch(&cached_path);
        return Ok(PreviewContent::Image {
            cached: store::path_bytes(cached_path),
            width,
            height,
        });
    }
    let (width, height, img) = decode::scaled(f, edge, decode::limits())?;
    let texts = [
        ("Fog::Preview", key),
        ("Fog::Original", format!("{width}x{height}")),
    ];
    let png = decode::encode_png(&img, &texts)?;
    let dst = {
        let _gate = store.gate.lock().unwrap_or_else(PoisonError::into_inner);
        let dst = store::write_atomic(root, &name, &png).map_err(io_t)?;
        evict(root, CACHE_BYTES);
        dst
    };
    Ok(PreviewContent::Image {
        cached: store::path_bytes(dst),
        width,
        height,
    })
}

/// The original dimensions recorded in the cached preview at `path`, if it
/// was made for `key`.
fn cached(path: &Path, key: &str) -> io::Result<Option<(u32, u32)>> {
    let chunks = store::text_chunks(path)?;
    let get = |k: &str| {
        chunks
            .iter()
            .find(|(c, _)| c == k.as_bytes())
            .map(|(_, v)| v.as_slice())
    };
    if get("Fog::Preview") != Some(key.as_bytes()) {
        return Ok(None);
    }
    let dims = get("Fog::Original")
        .and_then(|v| std::str::from_utf8(v).ok())
        .and_then(|s| s.split_once('x'))
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));
    Ok(dims)
}

/// Mark a cached preview as used now, so eviction keeps it longer.
fn touch(path: &Path) {
    if let Ok(f) = OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

/// Remove the least recently used `.png` files of `root` until they total at
/// most `budget` bytes. Temporary files (dot-prefixed) are left alone.
fn evict(root: &Path, budget: u64) {
    let Ok(rd) = fs::read_dir(root) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = rd
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().as_bytes().starts_with(b"."))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file()
                .then_some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= budget {
        return;
    }
    files.sort_by_key(|f| f.0);
    for (_, len, path) in files {
        if total <= budget {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

fn facts(m: &Metadata) -> (u64, i128) {
    (m.len(), mtime_ns(m))
}

fn mtime_ns(m: &Metadata) -> i128 {
    i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())
}

fn other(m: &Metadata, kind: Kind) -> Found {
    let (size, mtime_ns) = facts(m);
    (size, mtime_ns, PreviewContent::Other { kind })
}

fn io_failure(e: io::Error) -> PreviewFailure {
    PreviewFailure::Io {
        errno: e.raw_os_error().unwrap_or(Errno::IO.raw_os_error()),
    }
}

/// [`io_failure`] for the image path, which reports [`ThumbFailure`].
fn io_t(e: io::Error) -> ThumbFailure {
    ThumbFailure::Io {
        errno: e.raw_os_error().unwrap_or(Errno::IO.raw_os_error()),
    }
}

fn thumb_failure(e: ThumbFailure) -> PreviewFailure {
    match e {
        ThumbFailure::Refused => PreviewFailure::Refused,
        ThumbFailure::TooLarge => PreviewFailure::TooLarge,
        ThumbFailure::Corrupt | ThumbFailure::Unsupported => PreviewFailure::Corrupt,
        ThumbFailure::NotAFile => PreviewFailure::Io {
            errno: Errno::INVAL.raw_os_error(),
        },
        ThumbFailure::Io { errno } => PreviewFailure::Io { errno },
    }
}

impl Daemon {
    fn preview_active(&self) -> MutexGuard<'_, HashMap<u64, Active>> {
        self.previews.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Serve `Preview` from `peer`: replace its previous preview, then queue
    /// this one ahead of any thumbnail batch.
    pub(crate) fn request_preview(&self, peer: &Peer, id: u64, path: Vec<u8>, max_edge: u32) {
        let cancel = Arc::new(AtomicBool::new(false));
        let prev = self.preview_active().insert(
            peer.id,
            Active {
                id,
                cancel: cancel.clone(),
            },
        );
        if let Some(prev) = prev {
            prev.cancel.store(true, Ordering::Relaxed);
        }
        self.thumbs.submit_preview(Job {
            id,
            path,
            max_edge,
            cancel,
            tx: peer.tx.clone(),
        });
    }

    /// `CancelPreview` from `peer`: only its current preview, and only if the
    /// id matches.
    pub(crate) fn cancel_preview(&self, peer: u64, id: u64) {
        if let Some(a) = self.preview_active().get(&peer) {
            if a.id == id {
                a.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// A client went away: stop its preview.
    pub(crate) fn cancel_peer_preview(&self, peer: u64) {
        if let Some(a) = self.preview_active().remove(&peer) {
            a.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::Hub;
    use ec_fog_proto::Request;
    use image::{Rgba, RgbaImage};
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    fn png(w: u32, h: u32) -> Vec<u8> {
        decode::encode_png(&RgbaImage::from_pixel(w, h, Rgba([9, 9, 9, 255])), &[]).unwrap()
    }

    fn raw(p: &Path) -> Vec<u8> {
        p.as_os_str().as_bytes().to_vec()
    }

    fn look(store: &Store, p: &Path, edge: u32) -> Reply {
        inline(store, 1, raw(p), edge)
    }

    fn image_of(r: Reply) -> (PathBuf, u32, u32) {
        match r {
            Reply::Preview {
                content:
                    PreviewContent::Image {
                        cached,
                        width,
                        height,
                    },
                ..
            } => (PathBuf::from(OsStr::from_bytes(&cached)), width, height),
            other => panic!("expected an image, got {other:?}"),
        }
    }

    fn content_of(r: Reply) -> PreviewContent {
        match r {
            Reply::Preview { content, .. } => content,
            other => panic!("expected a preview, got {other:?}"),
        }
    }

    fn failure_of(r: Reply) -> PreviewFailure {
        match r {
            Reply::PreviewFailed { reason, .. } => reason,
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn image_is_downscaled_into_a_private_cache() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("cache/fog/preview"));
        let src = d.path().join("big.png");
        fs::write(&src, png(4000, 3000)).unwrap();
        let (cp, w, h) = image_of(look(&store, &src, 1024));
        assert_eq!((w, h), (4000, 3000), "original dimensions");
        let out = image::open(&cp).unwrap();
        assert_eq!((out.width(), out.height()), (1024, 768));
        assert!(cp.starts_with(store.root().unwrap()));
        let root = store.root().unwrap();
        assert_eq!(
            fs::metadata(root).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&cp).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn edge_is_clamped_and_images_are_never_enlarged() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let big = d.path().join("big.png");
        fs::write(&big, png(4000, 3000)).unwrap();
        // A request below the floor is raised to it.
        let (cp, _, _) = image_of(look(&store, &big, 10));
        let out = image::open(&cp).unwrap();
        assert_eq!(out.width().max(out.height()), PREVIEW_EDGE_MIN);
        // Above the ceiling it is lowered to it.
        let (cp, _, _) = image_of(look(&store, &big, u32::MAX));
        let out = image::open(&cp).unwrap();
        assert_eq!((out.width(), out.height()), (2048, 1536));
        // A small image is not scaled up.
        let small = d.path().join("small.png");
        fs::write(&small, png(100, 50)).unwrap();
        let (cp, w, h) = image_of(look(&store, &small, 2048));
        assert_eq!((w, h), (100, 50));
        let out = image::open(&cp).unwrap();
        assert_eq!((out.width(), out.height()), (100, 50));
    }

    #[test]
    fn second_request_is_a_cache_hit_and_not_rewritten() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let src = d.path().join("pic.png");
        fs::write(&src, png(600, 400)).unwrap();
        let (first, _, _) = image_of(look(&store, &src, 512));
        let before = fs::metadata(&first).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let (again, w, h) = image_of(look(&store, &src, 512));
        assert_eq!(again, first);
        assert_eq!((w, h), (600, 400));
        // The hit refreshes the file's recency, not its content.
        assert!(fs::metadata(&again).unwrap().modified().unwrap() > before);
    }

    #[test]
    fn a_changed_file_gets_a_new_preview() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let src = d.path().join("pic.png");
        fs::write(&src, png(64, 64)).unwrap();
        let (first, _, _) = image_of(look(&store, &src, 256));
        fs::write(&src, png(128, 32)).unwrap();
        let (second, w, h) = image_of(look(&store, &src, 256));
        assert_ne!(first, second);
        assert_eq!((w, h), (128, 32));
    }

    #[test]
    fn eviction_removes_the_least_recent_until_under_budget() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let now = SystemTime::now();
        for (i, age) in [30u64, 20, 10].iter().enumerate() {
            let p = root.join(format!("f{i}.png"));
            fs::write(&p, vec![0u8; 100]).unwrap();
            let t = now - Duration::from_secs(*age);
            fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        // 300 bytes against a 150-byte budget: the two oldest go.
        evict(root, 150);
        assert!(!root.join("f0.png").exists());
        assert!(!root.join("f1.png").exists());
        assert!(root.join("f2.png").exists());
    }

    #[test]
    fn text_is_bounded_to_lines() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::disabled();
        let src = d.path().join("notes.txt");
        let body: String = (0..3000).map(|i| format!("line {i}\n")).collect();
        fs::write(&src, &body).unwrap();
        match content_of(look(&store, &src, 512)) {
            PreviewContent::Text { text, truncated } => {
                assert!(truncated);
                assert_eq!(text.lines().count(), MAX_PREVIEW_LINES);
                assert!(text.ends_with("line 1999\n"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn text_is_bounded_to_bytes_and_cut_on_a_character_boundary() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::disabled();
        let src = d.path().join("wide.txt");
        // "a" then 60000 two-byte characters: byte 65536 falls inside one.
        let body = format!("a{}", "é".repeat(60_000));
        fs::write(&src, &body).unwrap();
        match content_of(look(&store, &src, 512)) {
            PreviewContent::Text { text, truncated } => {
                assert!(truncated);
                assert_eq!(text.len(), MAX_PREVIEW_TEXT - 1);
                assert!(text.chars().all(|c| c == 'a' || c == 'é'));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn short_text_is_whole_and_not_truncated() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("hi.txt");
        fs::write(&src, "héllo\nworld").unwrap();
        assert_eq!(
            content_of(look(&Store::disabled(), &src, 512)),
            PreviewContent::Text {
                text: "héllo\nworld".into(),
                truncated: false
            }
        );
    }

    #[test]
    fn binary_and_invalid_utf8_are_facts_not_text() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::disabled();
        let nul = d.path().join("a.bin");
        fs::write(&nul, b"abc\0def").unwrap();
        assert_eq!(
            content_of(look(&store, &nul, 512)),
            PreviewContent::Other { kind: Kind::File }
        );
        let bad = d.path().join("b.dat");
        fs::write(&bad, b"ok \xff\xfe bytes").unwrap();
        assert_eq!(
            content_of(look(&store, &bad, 512)),
            PreviewContent::Other { kind: Kind::File }
        );
    }

    #[test]
    fn text_that_looks_like_a_bmp_is_text() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("bm.txt");
        fs::write(&src, "BMW plans\n").unwrap();
        assert!(matches!(
            content_of(look(&Store::disabled(), &src, 512)),
            PreviewContent::Text { .. }
        ));
    }

    #[test]
    fn directory_is_counted() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("d");
        fs::create_dir(&dir).unwrap();
        for i in 0..3 {
            fs::write(dir.join(format!("{i}")), b"").unwrap();
        }
        assert_eq!(
            content_of(look(&Store::disabled(), &dir, 512)),
            PreviewContent::Directory {
                items: 3,
                truncated: false
            }
        );
        assert_eq!(
            bounded_items(MAX_PREVIEW_ITEMS as usize + 1),
            (MAX_PREVIEW_ITEMS, true)
        );
        assert_eq!(bounded_items(5), (5, false));
    }

    #[test]
    fn fifo_is_reported_from_its_metadata_and_never_opened() {
        let d = tempfile::tempdir().unwrap();
        let fifo = d.path().join("pipe");
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        // Returns at once: with no writer, a blocking open would hang.
        assert_eq!(
            content_of(look(&Store::at(d.path().join("c")), &fifo, 512)),
            PreviewContent::Other { kind: Kind::Other }
        );
    }

    #[test]
    fn symlinks_are_followed_only_to_regular_files() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::disabled();
        let text = d.path().join("t.txt");
        fs::write(&text, "target\n").unwrap();
        let link = d.path().join("link.txt");
        std::os::unix::fs::symlink(&text, &link).unwrap();
        assert!(matches!(
            content_of(look(&store, &link, 512)),
            PreviewContent::Text { .. }
        ));
        let fifo = d.path().join("pipe");
        let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let fifo_link = d.path().join("fifo-link");
        std::os::unix::fs::symlink(&fifo, &fifo_link).unwrap();
        assert_eq!(
            content_of(look(&store, &fifo_link, 512)),
            PreviewContent::Other {
                kind: Kind::Symlink
            }
        );
        let dangling = d.path().join("dangling");
        std::os::unix::fs::symlink(d.path().join("nowhere"), &dangling).unwrap();
        assert_eq!(
            content_of(look(&store, &dangling, 512)),
            PreviewContent::Other {
                kind: Kind::Symlink
            }
        );
    }

    #[test]
    fn refusals_and_errors() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::disabled();
        assert_eq!(
            failure_of(inline(&store, 1, b"rel.txt".to_vec(), 512)),
            PreviewFailure::Refused
        );
        assert_eq!(
            failure_of(look(&store, &d.path().join("missing"), 512)),
            PreviewFailure::Io {
                errno: libc::ENOENT
            }
        );
        // Images need the cache; a disabled cache refuses them, not text.
        let src = d.path().join("pic.png");
        fs::write(&src, png(8, 8)).unwrap();
        assert_eq!(failure_of(look(&store, &src, 512)), PreviewFailure::Refused);
    }

    #[test]
    fn corrupt_image_is_reported_as_corrupt() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("bad.png");
        fs::write(&src, b"\x89PNG\r\n\x1a\n\0\0\0\0").unwrap();
        assert_eq!(
            failure_of(look(&Store::at(d.path().join("c")), &src, 512)),
            PreviewFailure::Corrupt
        );
    }

    #[test]
    fn cancelled_preview_writes_nothing_and_says_so() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::at(d.path().join("c"));
        let src = d.path().join("pic.png");
        fs::write(&src, png(32, 32)).unwrap();
        let cancel = AtomicBool::new(true);
        let r = reply_for(&store, 7, raw(&src), 512, &cancel);
        assert!(matches!(
            r,
            Reply::PreviewFailed {
                id: 7,
                reason: PreviewFailure::Cancelled,
                ..
            }
        ));
        assert!(!d.path().join("c").exists());
    }

    #[test]
    fn each_preview_gets_one_reply_and_a_new_one_replaces_the_old() {
        let d = tempfile::tempdir().unwrap();
        let dm = Daemon::new(Box::new(crate::LocalBackend), crate::Cache::default())
            .with_previews(Store::at(d.path().join("c")));
        let src = d.path().join("pic.png");
        fs::write(&src, png(900, 900)).unwrap();
        let (tx, mut rx) = mpsc::channel(16);
        let peer = Hub::default().peer(tx);
        for id in [1u64, 2] {
            dm.dispatch(
                &peer,
                Request::Preview {
                    id,
                    path: raw(&src),
                    max_edge: 256,
                },
            );
        }
        let mut terminal = Vec::new();
        while terminal.len() < 2 {
            let frame = rx.blocking_recv().expect("connection closed early");
            let r: Reply = ec_fog_proto::decode(&frame).unwrap();
            match r {
                Reply::Preview { id, .. } | Reply::PreviewFailed { id, .. } => terminal.push(id),
                other => panic!("unexpected {other:?}"),
            }
        }
        terminal.sort_unstable();
        assert_eq!(terminal, vec![1, 2]);
        assert!(rx.try_recv().is_err(), "a preview answered twice");
    }

    #[test]
    fn cancel_of_an_unknown_id_is_ignored() {
        let dm = Daemon::new(Box::new(crate::LocalBackend), crate::Cache::default());
        let (tx, mut rx) = mpsc::channel(4);
        let peer = Hub::default().peer(tx);
        dm.dispatch(&peer, Request::CancelPreview { id: 99 });
        assert!(rx.try_recv().is_err());
    }
}
