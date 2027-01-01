// SPDX-License-Identifier: AGPL-3.0-only

//! End-to-end over a real Unix socket.

use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ec_fog_daemon::preview;
use ec_fog_daemon::thumb::Store;
use ec_fog_daemon::udisks::Drives;
use ec_fog_daemon::DriveBackend;
use ec_fog_daemon::{bind, serve, sort, Cache, Daemon, Dirs, Jobs, LocalBackend, BATCH};
use ec_fog_proto::{
    apply_diff, read_frame, write_frame, ConflictPolicy, DriveFailure, DriveOp, Entry, JobSpec,
    JobStatus, Kind, PreviewContent, PreviewFailure, Reply, Request, Sort, SortKey, ThumbFailure,
    ThumbSize,
};
use tokio::net::UnixStream;

struct Harness {
    sock: std::path::PathBuf,
    _dir: tempfile::TempDir,
    stream: UnixStream,
}

async fn start() -> Harness {
    start_with(|_| None).await
}

/// [`start`], with `drives` as the daemon's removable-drive source.
async fn start_drives(drives: Drives) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("run/fog/fogd.sock");
    let listener = bind(&sock).unwrap();
    let jobs = Jobs::new(&Dirs {
        data_home: dir.path().join("data"),
        state_home: dir.path().join("state"),
    });
    tokio::spawn(serve(
        listener,
        Arc::new(
            Daemon::new(Box::new(LocalBackend), Cache::default())
                .with_jobs(jobs)
                .with_drives(drives),
        ),
    ));
    let stream = UnixStream::connect(&sock).await.unwrap();
    Harness {
        sock,
        _dir: dir,
        stream,
    }
}

/// [`start`], with thumbnails cached under the path `thumbs` names (none
/// means no cache: thumbnails are refused).
async fn start_with(thumbs: impl FnOnce(&Path) -> Option<PathBuf>) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let store = thumbs(dir.path()).map_or_else(Store::disabled, Store::at);
    let sock = dir.path().join("run/fog/fogd.sock");
    let listener = bind(&sock).unwrap();
    assert_eq!(
        fs::metadata(&sock).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(sock.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    // Trash and journal under the test's own XDG dirs, never the real ones.
    let jobs = Jobs::new(&Dirs {
        data_home: dir.path().join("data"),
        state_home: dir.path().join("state"),
    });
    tokio::spawn(serve(
        listener,
        Arc::new(
            Daemon::new(Box::new(LocalBackend), Cache::default())
                .with_jobs(jobs)
                .with_thumbnails(store),
        ),
    ));
    let stream = UnixStream::connect(&sock).await.unwrap();
    Harness {
        sock,
        _dir: dir,
        stream,
    }
}

/// [`start`], with Quick Look renders cached under the test's own directory
/// (see [`preview::Store`]); thumbnails are refused.
async fn start_previews() -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("run/fog/fogd.sock");
    let listener = bind(&sock).unwrap();
    let jobs = Jobs::new(&Dirs {
        data_home: dir.path().join("data"),
        state_home: dir.path().join("state"),
    });
    tokio::spawn(serve(
        listener,
        Arc::new(
            Daemon::new(Box::new(LocalBackend), Cache::default())
                .with_jobs(jobs)
                .with_previews(preview::Store::at(dir.path().join("previews"))),
        ),
    ));
    let stream = UnixStream::connect(&sock).await.unwrap();
    Harness {
        sock,
        _dir: dir,
        stream,
    }
}

impl Harness {
    async fn send(&mut self, req: Request) {
        write_frame(&mut self.stream, &req).await.unwrap();
    }

    async fn recv(&mut self) -> Reply {
        read_frame(&mut self.stream).await.unwrap().unwrap()
    }

    async fn list(&mut self, path: &Path) {
        self.send(Request::ListDir {
            path: path.as_os_str().as_bytes().to_vec(),
        })
        .await;
    }

    /// Apply replies to `v` until `done` holds; fails after 5 s.
    async fn until(&mut self, v: &mut View, done: impl Fn(&View) -> bool) {
        let t = tokio::time::timeout(Duration::from_secs(5), async {
            while !done(v) {
                v.apply(self.recv().await);
            }
        })
        .await;
        assert!(t.is_ok(), "timed out; have {:?}", v.names());
    }

    /// Assert nothing arrives for a while.
    async fn quiet(&mut self) {
        if let Ok(r) = tokio::time::timeout(Duration::from_millis(300), self.recv()).await {
            panic!("unexpected {r:?}");
        }
    }
}

fn raw(p: &Path) -> Vec<u8> {
    p.as_os_str().as_bytes().to_vec()
}

/// Client-side view: entries + order, as the UI would hold them.
#[derive(Default)]
struct View {
    dir: u64,
    generation: u64,
    entries: Vec<Entry>,
    order: Vec<u32>,
    complete: bool,
    sort: Option<Sort>,
}

impl View {
    fn apply(&mut self, r: Reply) {
        match r {
            Reply::DirSnapshot {
                dir,
                generation,
                entries,
                order,
                complete,
                ..
            } => {
                *self = View {
                    dir,
                    generation,
                    entries,
                    order,
                    complete,
                    sort: None,
                }
            }
            Reply::DirDiff {
                dir,
                generation,
                removed,
                added,
                changed,
                order,
                complete,
            } => {
                assert_eq!(dir, self.dir);
                assert!(generation > self.generation);
                apply_diff(&mut self.entries, &removed, &added, &changed);
                self.generation = generation;
                self.order = order;
                self.complete = complete;
            }
            Reply::Sorted { dir, sort } => {
                assert_eq!(dir, self.dir);
                self.sort = Some(sort);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn meta_done(&self) -> bool {
        self.complete && self.entries.iter().all(|e| e.mode.is_some())
    }

    fn get(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name.as_bytes())
    }

    fn names(&self) -> Vec<String> {
        assert_eq!(self.order.len(), self.entries.len());
        self.order
            .iter()
            .map(|&i| self.entries[i as usize].display().into_owned())
            .collect()
    }
}

fn expected(dir: &Path) -> Vec<String> {
    let entries: Vec<Entry> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            Entry::new(
                e.file_name().as_bytes().to_vec(),
                if e.file_type().unwrap().is_dir() {
                    Kind::Dir
                } else {
                    Kind::File
                },
            )
        })
        .collect();
    sort::order(&entries)
        .into_iter()
        .map(|i| entries[i as usize].display().into_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn uncached_then_cached_with_diff() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    for n in ["file10", "file2", "gone"] {
        fs::write(d.path().join(n), b"").unwrap();
    }
    fs::create_dir(d.path().join("zdir")).unwrap();

    h.list(d.path()).await;
    let mut v = View::default();
    v.apply(h.recv().await);
    assert!(v.complete);
    assert_eq!(v.generation, 0);
    assert_eq!(v.names(), ["zdir", "file2", "file10", "gone"]);
    // Phase 2 follows as metadata-only diffs.
    h.until(&mut v, View::meta_done).await;
    assert!(v.generation >= 1);
    let dir = v.dir;

    fs::write(d.path().join("file1"), b"").unwrap();
    fs::remove_file(d.path().join("gone")).unwrap();
    // A kind change: zdir becomes a file.
    fs::remove_dir(d.path().join("zdir")).unwrap();
    fs::write(d.path().join("zdir"), b"").unwrap();

    // Cached snapshot first (the watcher may already have refreshed it),
    // then whatever diff the mtime check finds.
    h.list(d.path()).await;
    let mut v2 = View::default();
    v2.apply(h.recv().await);
    assert!(v2.complete);
    assert_eq!(v2.dir, dir);
    let want = expected(d.path());
    h.until(&mut v2, |v| v.names() == want && v.meta_done())
        .await;
    assert_eq!(v2.names(), ["file1", "file2", "file10", "zdir"]);

    // Unchanged: the cached snapshot, metadata kept, and nothing else.
    h.list(d.path()).await;
    let mut v3 = View::default();
    v3.apply(h.recv().await);
    v3.apply(h.recv().await);
    assert_eq!(v3.sort, Some(Sort::default()));
    assert_eq!(v3.generation, v2.generation);
    assert_eq!(v3.names(), v2.names());
    assert!(v3.meta_done());
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn phase2_metadata() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("f"), b"hello").unwrap();
    fs::create_dir(d.path().join("sub")).unwrap();
    std::os::unix::fs::symlink("f", d.path().join("l")).unwrap();

    h.list(d.path()).await;
    let mut v = View::default();
    v.apply(h.recv().await);
    assert!(
        v.entries.iter().all(|e| e.mode.is_none()),
        "phase 1 has no stat"
    );
    h.until(&mut v, View::meta_done).await;
    for name in ["f", "sub", "l"] {
        let e = v.get(name).unwrap();
        let m = fs::symlink_metadata(d.path().join(name)).unwrap();
        assert_eq!(e.mode, Some(m.mode()), "{name}");
        assert_eq!(e.size, Some(m.size()), "{name}");
        assert_eq!(
            e.mtime_ns,
            Some(i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())),
            "{name}"
        );
    }
    assert_eq!(v.get("f").unwrap().size, Some(5));
    assert_eq!(v.get("l").unwrap().mode.unwrap() & 0o170000, 0o120000);
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribe_pushes_diffs() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("a"), b"").unwrap();

    h.send(Request::Subscribe {
        path: raw(d.path()),
    })
    .await;
    let mut v = View::default();
    h.until(&mut v, View::meta_done).await;
    assert_eq!(v.names(), ["a"]);

    // Create: an added entry, stat'ed before it is pushed.
    fs::write(d.path().join("b"), b"xy").unwrap();
    h.until(&mut v, |v| v.get("b").is_some_and(|e| e.size == Some(2)))
        .await;
    assert_eq!(v.names(), ["a", "b"]);

    // Rename: removed + added.
    fs::rename(d.path().join("b"), d.path().join("c")).unwrap();
    h.until(&mut v, |v| v.names() == ["a", "c"]).await;
    assert_eq!(v.get("c").unwrap().size, Some(2));

    // Content change: metadata only.
    fs::write(d.path().join("c"), b"four").unwrap();
    h.until(&mut v, |v| v.get("c").unwrap().size == Some(4))
        .await;

    // Delete.
    fs::remove_file(d.path().join("a")).unwrap();
    h.until(&mut v, |v| v.names() == ["c"]).await;
    assert_eq!(v.names(), expected(d.path()));

    // Unsubscribed: changes are no longer pushed.
    h.send(Request::Unsubscribe { dir: v.dir }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    fs::write(d.path().join("z"), b"").unwrap();
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribed_dir_removed_reports_error() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    let sub = d.path().join("sub");
    fs::create_dir(&sub).unwrap();
    h.send(Request::Subscribe { path: raw(&sub) }).await;
    let mut v = View::default();
    v.apply(h.recv().await);
    assert!(v.complete && v.entries.is_empty());
    v.apply(h.recv().await);
    assert!(v.sort.is_some());
    fs::remove_dir(&sub).unwrap();
    let r = tokio::time::timeout(Duration::from_secs(5), h.recv())
        .await
        .unwrap();
    assert_eq!(
        r,
        Reply::Error {
            path: raw(&sub),
            errno: 2
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn large_dir_streams() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    let n = 2 * BATCH + 123;
    for i in 0..n {
        fs::write(d.path().join(format!("f{i}")), b"").unwrap();
    }
    h.list(d.path()).await;
    let first = h.recv().await;
    let mut v = View::default();
    match &first {
        Reply::DirSnapshot {
            complete, entries, ..
        } => {
            assert!(!complete);
            assert_eq!(entries.len(), BATCH);
        }
        other => panic!("unexpected {other:?}"),
    }
    v.apply(first);
    v.apply(h.recv().await);
    assert!(v.sort.is_some());
    let partial = v.names();
    assert!(partial
        .windows(2)
        .all(|w| sort::natural(w[0].as_bytes(), w[1].as_bytes()).is_lt()));

    let r = h.recv().await;
    match &r {
        Reply::DirDiff {
            complete,
            removed,
            added,
            ..
        } => {
            assert!(complete);
            assert!(removed.is_empty());
            assert_eq!(added.len(), n - BATCH);
        }
        other => panic!("unexpected {other:?}"),
    }
    v.apply(r);
    let want: Vec<String> = (0..n).map(|i| format!("f{i}")).collect();
    assert_eq!(v.names(), want);
    // Phase 2 fills every entry, in batches.
    h.until(&mut v, View::meta_done).await;
    assert!(v.generation >= 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn errors() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("nope").as_os_str().as_bytes().to_vec();
    h.send(Request::ListDir {
        path: missing.clone(),
    })
    .await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: missing.clone(),
            errno: 2
        }
    );
    h.send(Request::Stat {
        path: missing.clone(),
    })
    .await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: missing,
            errno: 2
        }
    );
    h.send(Request::ListDir {
        path: b"relative/dir".to_vec(),
    })
    .await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: b"relative/dir".to_vec(),
            errno: 22
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn set_sort_reorders_every_generation() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("a"), b"xxxxxxxxx").unwrap();
    fs::write(d.path().join("b"), b"x").unwrap();
    fs::write(d.path().join("c"), b"xxxxx").unwrap();
    fs::create_dir(d.path().join("sub")).unwrap();
    h.send(Request::Subscribe {
        path: raw(d.path()),
    })
    .await;
    let mut v = View::default();
    h.until(&mut v, |v| v.meta_done() && v.sort.is_some()).await;
    assert_eq!(v.sort, Some(Sort::default()));
    assert_eq!(v.names(), ["sub", "a", "b", "c"]);

    let by_size = Sort {
        key: SortKey::Size,
        reverse: true,
        dirs_first: true,
    };
    h.send(Request::SetSort {
        dir: v.dir,
        sort: by_size,
    })
    .await;
    let gen = v.generation;
    h.until(&mut v, |v| v.sort == Some(by_size)).await;
    assert_eq!(v.generation, gen + 1, "the new order is one generation");
    assert_eq!(v.names(), ["sub", "a", "c", "b"]);

    // The folder keeps its sort: a new entry lands by size, and a fresh
    // listing is announced with it.
    fs::write(d.path().join("d"), b"xxx").unwrap();
    h.until(&mut v, |v| v.get("d").is_some_and(|e| e.size == Some(3)))
        .await;
    assert_eq!(v.names(), ["sub", "a", "c", "d", "b"]);
    h.list(d.path()).await;
    let mut again = View::default();
    again.apply(h.recv().await);
    again.apply(h.recv().await);
    assert_eq!(again.sort, Some(by_size));
    assert_eq!(again.names(), v.names());

    h.send(Request::SetSort {
        dir: 9999,
        sort: by_size,
    })
    .await;
    // Pushes for our subscription may interleave; the error is for no path.
    let t = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Reply::Error { path, errno } = h.recv().await {
                break (path, errno);
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(t, (vec![], 2));
}

#[tokio::test(flavor = "multi_thread")]
async fn fs_info_reads_statvfs() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    h.send(Request::FsInfo {
        path: raw(d.path()),
    })
    .await;
    match h.recv().await {
        Reply::FsInfo { path, free, total } => {
            assert_eq!(path, raw(d.path()));
            assert!(total > 0 && free <= total, "{free} / {total}");
        }
        r => panic!("unexpected {r:?}"),
    }
    let gone = raw(&d.path().join("nope"));
    h.send(Request::FsInfo { path: gone.clone() }).await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: gone,
            errno: 2
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn live_socket_is_not_stolen() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("fog/fogd.sock");
    let l = bind(&sock).unwrap();
    assert_eq!(
        bind(&sock).unwrap_err().kind(),
        std::io::ErrorKind::AddrInUse
    );
    drop(l);
    // Now stale: replaced.
    bind(&sock).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn job_states_reach_every_client() {
    let mut h = start().await;
    let other = UnixStream::connect(&h.sock).await.unwrap();
    let mut o = Harness {
        sock: h.sock.clone(),
        _dir: tempfile::tempdir().unwrap(),
        stream: other,
    };
    let work = tempfile::tempdir().unwrap();
    let path = work.path().join("new");
    // Round trips so both clients are subscribed before the job runs.
    h.send(Request::Places).await;
    h.recv().await;
    o.send(Request::Places).await;
    o.recv().await;
    h.send(Request::Job(JobSpec::Mkdir {
        path: path.as_os_str().as_bytes().to_vec(),
        on_conflict: ConflictPolicy::Fail,
    }))
    .await;
    let Reply::JobAccepted { id } = h.recv().await else {
        panic!("JobAccepted first");
    };
    for c in [&mut h, &mut o] {
        loop {
            match c.recv().await {
                Reply::JobState {
                    id: i,
                    state: JobStatus::Done,
                } if i == id => break,
                Reply::JobState { id: i, state } => {
                    assert_eq!(i, id);
                    assert!(matches!(state, JobStatus::Queued | JobStatus::Running));
                }
                Reply::JobProgress { id: i, .. } => assert_eq!(i, id),
                // The mkdir is journaled, and undoable, before it is Done.
                Reply::Journaled { id: i, undoable } => {
                    assert_eq!((i, undoable), (id, true));
                }
                r => panic!("unexpected {r:?}"),
            }
        }
    }
    assert!(path.is_dir());
    // Undo is broadcast like a job; its result goes to the asker.
    h.send(Request::Undo).await;
    loop {
        match h.recv().await {
            Reply::UndoResult { ok, reason } => {
                assert!(ok, "{reason:?}");
                break;
            }
            Reply::JobState { .. } | Reply::JobProgress { .. } => {}
            r => panic!("unexpected {r:?}"),
        }
    }
    assert!(!path.exists());
    let mut states = Vec::new();
    while states.last() != Some(&JobStatus::Done) {
        match o.recv().await {
            Reply::JobState { state, .. } => states.push(state),
            Reply::JobProgress { .. } => {}
            r => panic!("unexpected {r:?}"),
        }
    }
    assert_eq!(
        states,
        vec![JobStatus::Queued, JobStatus::Running, JobStatus::Done]
    );
}

/// Read until `SearchDone` for `id`; returns the hit paths and the done
/// reply's flags.
async fn search_until_done(h: &mut Harness, id: u64) -> (Vec<String>, bool, bool) {
    let mut paths = Vec::new();
    loop {
        match h.recv().await {
            Reply::SearchBatch { id: got, hits } if got == id => {
                paths.extend(
                    hits.into_iter()
                        .map(|x| String::from_utf8_lossy(&x.path).into_owned()),
                );
            }
            Reply::SearchDone {
                id: got,
                truncated,
                cancelled,
            } if got == id => return (paths, truncated, cancelled),
            Reply::SearchBatch { .. } | Reply::SearchDone { .. } => {}
            r => panic!("unexpected {r:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn search_streams_hits_then_done() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join("sub/Needle")).unwrap();
    fs::write(d.path().join("sub/Needle/needle.txt"), b"x").unwrap();
    fs::write(d.path().join("haystack"), b"x").unwrap();
    h.send(Request::Search {
        id: 7,
        root: raw(d.path()),
        query: "NEED".into(),
        show_hidden: false,
    })
    .await;
    let (mut paths, truncated, cancelled) = search_until_done(&mut h, 7).await;
    paths.sort();
    assert_eq!(paths, vec!["sub/Needle", "sub/Needle/needle.txt"]);
    assert!(!truncated && !cancelled);
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn search_refusals_are_errors_without_done() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    h.send(Request::Search {
        id: 1,
        root: raw(d.path()),
        query: String::new(),
        show_hidden: false,
    })
    .await;
    match h.recv().await {
        Reply::Error { path, errno } => {
            assert_eq!(path, raw(d.path()));
            assert_eq!(errno, libc::EINVAL);
        }
        r => panic!("unexpected {r:?}"),
    }
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn new_search_replaces_old_and_stray_cancel_is_ignored() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("alpha"), b"x").unwrap();
    fs::write(d.path().join("beta"), b"x").unwrap();
    h.send(Request::Search {
        id: 1,
        root: raw(d.path()),
        query: "zzz".into(),
        show_hidden: false,
    })
    .await;
    // Cancelling an id that is not the current search changes nothing.
    h.send(Request::CancelSearch { id: 99 }).await;
    h.send(Request::Search {
        id: 2,
        root: raw(d.path()),
        query: "a".into(),
        show_hidden: false,
    })
    .await;
    // Replies of both searches may interleave; wait for both to end.
    let mut paths = Vec::new();
    let (mut two_done, mut one_done) = (false, false);
    let t = tokio::time::timeout(Duration::from_secs(5), async {
        while !(two_done && one_done) {
            match h.recv().await {
                Reply::SearchBatch { id: 2, hits } => {
                    paths.extend(hits.into_iter().map(|x| x.path));
                }
                Reply::SearchDone {
                    id: 2, cancelled, ..
                } => {
                    assert!(!cancelled);
                    two_done = true;
                }
                Reply::SearchDone { id: 1, .. } => one_done = true,
                Reply::SearchBatch { id: 1, hits } => assert!(hits.is_empty()),
                r => panic!("unexpected {r:?}"),
            }
        }
    })
    .await;
    assert!(t.is_ok(), "searches did not both end");
    paths.sort();
    assert_eq!(paths, vec![b"alpha".to_vec(), b"beta".to_vec()]);
    h.quiet().await;
}

/// Read until `ThumbnailsDone` for `id`; returns every reply before it.
async fn thumbs_until_done(h: &mut Harness, id: u64) -> Vec<Reply> {
    let mut out = Vec::new();
    loop {
        let r = h.recv().await;
        let done = matches!(r, Reply::ThumbnailsDone { id: got, .. } if got == id);
        out.push(r);
        if done {
            return out;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn thumbnails_reply_with_cached_paths_then_done() {
    let mut h = start_with(|d| Some(d.join("thumbs"))).await;
    let d = tempfile::tempdir().unwrap();
    let good = d.path().join("photo.png");
    image::RgbaImage::from_pixel(500, 250, image::Rgba([1, 2, 3, 255]))
        .save_with_format(&good, image::ImageFormat::Png)
        .unwrap();
    let text = d.path().join("notes.txt");
    fs::write(&text, b"plain").unwrap();
    h.send(Request::Thumbnails {
        id: 21,
        size: ThumbSize::Normal,
        paths: vec![raw(&good), raw(&text)],
    })
    .await;
    let replies = thumbs_until_done(&mut h, 21).await;
    let cached: Vec<&Vec<u8>> = replies
        .iter()
        .filter_map(|r| match r {
            Reply::Thumbnail {
                id: 21,
                path,
                cached,
            } if *path == raw(&good) => Some(cached),
            _ => None,
        })
        .collect();
    assert_eq!(cached.len(), 1, "{replies:?}");
    assert!(replies.iter().any(|r| matches!(
        r,
        Reply::ThumbnailFailed {
            id: 21,
            reason: ThumbFailure::Unsupported,
            ..
        }
    )));
    assert!(matches!(
        replies.last(),
        Some(Reply::ThumbnailsDone {
            id: 21,
            cancelled: false
        })
    ));
    // The PNG is in the freedesktop cache, private, and decodes to 128 wide.
    let path = Path::new(std::ffi::OsStr::from_bytes(cached[0]));
    assert!(
        path.starts_with(h._dir.path().join("thumbs/normal")),
        "{path:?}"
    );
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(image::open(path).unwrap().width(), 128);
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn thumbnails_without_a_cache_are_refused() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    let good = d.path().join("photo.png");
    fs::write(&good, b"x").unwrap();
    h.send(Request::Thumbnails {
        id: 2,
        size: ThumbSize::Large,
        paths: vec![raw(&good)],
    })
    .await;
    let replies = thumbs_until_done(&mut h, 2).await;
    assert!(matches!(
        replies[0],
        Reply::ThumbnailFailed {
            reason: ThumbFailure::Refused,
            ..
        }
    ));
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_thumbnail_batch_is_an_error() {
    let mut h = start().await;
    h.send(Request::Thumbnails {
        id: 3,
        size: ThumbSize::Normal,
        paths: vec![b"/x".to_vec(); ec_fog_proto::MAX_THUMBNAILS + 1],
    })
    .await;
    match h.recv().await {
        Reply::Error { errno, .. } => assert_eq!(errno, libc::EINVAL),
        r => panic!("unexpected {r:?}"),
    }
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn open_with_refusals_name_the_path() {
    let mut h = start().await;
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("f.txt");
    fs::write(&f, b"x").unwrap();
    let file = f.as_os_str().as_bytes().to_vec();
    let dir = d.path().as_os_str().as_bytes().to_vec();
    let missing = d.path().join("nope").as_os_str().as_bytes().to_vec();

    // An empty or oversized list is refused with no path.
    for paths in [
        Vec::new(),
        vec![file.clone(); ec_fog_proto::MAX_OPEN_PATHS + 1],
    ] {
        h.send(Request::OpenApps {
            paths: paths.clone(),
        })
        .await;
        assert_eq!(
            h.recv().await,
            Reply::Error {
                path: Vec::new(),
                errno: libc::EINVAL
            }
        );
        h.send(Request::OpenWith {
            paths,
            app: "micro.desktop".into(),
        })
        .await;
        assert_eq!(
            h.recv().await,
            Reply::Error {
                path: Vec::new(),
                errno: libc::EINVAL
            }
        );
    }

    // A missing path or a directory is refused, naming that path.
    h.send(Request::OpenApps {
        paths: vec![file.clone(), missing.clone()],
    })
    .await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: missing,
            errno: libc::ENOENT
        }
    );
    h.send(Request::OpenApps {
        paths: vec![dir.clone()],
    })
    .await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: dir.clone(),
            errno: libc::EISDIR
        }
    );
    // A directory is refused before the application is looked at.
    h.send(Request::OpenWith {
        paths: vec![file.clone(), dir.clone()],
        app: "nope.desktop".into(),
    })
    .await;
    assert_eq!(
        h.recv().await,
        Reply::Error {
            path: dir,
            errno: libc::EISDIR
        }
    );
    // An application that does not resolve fails every path, launching none.
    h.send(Request::OpenWith {
        paths: vec![file.clone(), file.clone()],
        app: "nope.desktop".into(),
    })
    .await;
    for _ in 0..2 {
        assert_eq!(
            h.recv().await,
            Reply::Error {
                path: file.clone(),
                errno: libc::ENOEXEC
            }
        );
    }
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn drives_without_udisks_are_empty_and_refused() {
    // The default daemon has no drive source: no list, and every operation
    // is refused before anything could reach a bus.
    let mut h = start().await;
    h.send(Request::Drives).await;
    assert_eq!(h.recv().await, Reply::Drives { drives: Vec::new() });
    h.send(Request::SubscribeDrives).await;
    assert_eq!(h.recv().await, Reply::Drives { drives: Vec::new() });
    h.send(Request::UnsubscribeDrives).await;
    h.quiet().await;
    let id = "/org/freedesktop/UDisks2/block_devices/sdb1".to_string();
    // A drive job is accepted, then fails at once, with nothing queued.
    h.send(Request::Job(JobSpec::Drive {
        id: id.clone(),
        op: DriveOp::Mount,
    }))
    .await;
    assert!(matches!(h.recv().await, Reply::JobAccepted { .. }));
    assert_eq!(
        h.recv().await,
        Reply::DriveFailed {
            id,
            op: DriveOp::Mount,
            reason: DriveFailure::Unavailable,
        }
    );
    assert!(matches!(
        h.recv().await,
        Reply::JobState {
            state: JobStatus::Failed { .. },
            ..
        }
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn drives_listing_reads_the_live_bus_read_only() {
    // Read-only: the system bus's ObjectManager is queried, nothing is
    // mounted, ejected or powered off. Without a bus or udisks2 the answer
    // is an empty list, never an error.
    let mut h = start_drives(Drives::system()).await;
    h.send(Request::Drives).await;
    let Reply::Drives { drives } = h.recv().await else {
        panic!("Drives reply");
    };
    assert!(drives.len() <= ec_fog_proto::MAX_DRIVES);
    for d in &drives {
        assert!(d.id.starts_with("/org/freedesktop/UDisks2/"), "{}", d.id);
    }
    // An id the listing never offered is refused before any call is made.
    let id = "/org/freedesktop/UDisks2/block_devices/not_listed".to_string();
    // Only the read-only scope is asked: nothing is mounted or ejected.
    for op in [DriveOp::Mount, DriveOp::Unmount, DriveOp::Eject] {
        let Err(reason) = Drives::system().scope(&id, op) else {
            panic!("{op:?} on an unlisted id must fail");
        };
        // NotListed when udisks2 answered; Unavailable without a bus.
        assert!(
            matches!(reason, DriveFailure::NotListed | DriveFailure::Unavailable),
            "{op:?}: {reason:?}"
        );
        eprintln!("live bus: {op:?} on unlisted id -> {reason:?}");
    }
}

/// The one reply for preview `id`; other replies are skipped.
async fn preview_reply(h: &mut Harness, id: u64) -> Reply {
    loop {
        let r = h.recv().await;
        let got = match &r {
            Reply::Preview { id: i, .. } | Reply::PreviewFailed { id: i, .. } => *i,
            _ => continue,
        };
        if got == id {
            return r;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn previews_over_the_socket() {
    let mut h = start_previews().await;
    let d = tempfile::tempdir().unwrap();
    let pic = d.path().join("photo.png");
    image::RgbaImage::from_pixel(4000, 3000, image::Rgba([1, 2, 3, 255]))
        .save_with_format(&pic, image::ImageFormat::Png)
        .unwrap();
    h.send(Request::Preview {
        id: 1,
        path: raw(&pic),
        max_edge: 512,
    })
    .await;
    let Reply::Preview {
        id: 1,
        path,
        content:
            PreviewContent::Image {
                cached,
                width,
                height,
            },
        ..
    } = preview_reply(&mut h, 1).await
    else {
        panic!("expected an image preview");
    };
    assert_eq!(path, raw(&pic));
    assert_eq!((width, height), (4000, 3000));
    let cp = Path::new(std::ffi::OsStr::from_bytes(&cached));
    assert!(cp.starts_with(h._dir.path().join("previews")), "{cp:?}");
    assert_eq!(image::open(cp).unwrap().width(), 512);

    let txt = d.path().join("notes.txt");
    fs::write(&txt, "first\nsecond\n").unwrap();
    h.send(Request::Preview {
        id: 2,
        path: raw(&txt),
        max_edge: 512,
    })
    .await;
    assert!(matches!(
        preview_reply(&mut h, 2).await,
        Reply::Preview {
            size: 13,
            content: PreviewContent::Text { ref text, truncated: false },
            ..
        } if text == "first\nsecond\n"
    ));

    h.send(Request::Preview {
        id: 3,
        path: raw(d.path()),
        max_edge: 512,
    })
    .await;
    assert!(matches!(
        preview_reply(&mut h, 3).await,
        Reply::Preview {
            // photo.png and notes.txt; the FIFO comes later.
            content: PreviewContent::Directory {
                items: 2,
                truncated: false
            },
            ..
        }
    ));

    let fifo = d.path().join("pipe");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    h.send(Request::Preview {
        id: 4,
        path: raw(&fifo),
        max_edge: 512,
    })
    .await;
    assert!(matches!(
        preview_reply(&mut h, 4).await,
        Reply::Preview {
            content: PreviewContent::Other { kind: Kind::Other },
            ..
        }
    ));

    h.send(Request::Preview {
        id: 5,
        path: raw(&d.path().join("missing")),
        max_edge: 512,
    })
    .await;
    assert!(matches!(
        preview_reply(&mut h, 5).await,
        Reply::PreviewFailed {
            reason: PreviewFailure::Io { errno },
            ..
        } if errno == libc::ENOENT
    ));
    h.quiet().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_preview_answers_the_running_one() {
    let mut h = start_previews().await;
    let d = tempfile::tempdir().unwrap();
    let pic = d.path().join("photo.png");
    image::RgbaImage::from_pixel(2000, 2000, image::Rgba([1, 2, 3, 255]))
        .save_with_format(&pic, image::ImageFormat::Png)
        .unwrap();
    h.send(Request::Preview {
        id: 10,
        path: raw(&pic),
        max_edge: 256,
    })
    .await;
    h.send(Request::CancelPreview { id: 99 }).await;
    h.send(Request::CancelPreview { id: 10 }).await;
    // Cancelled or finished first: either way exactly one answer for id 10.
    let r = preview_reply(&mut h, 10).await;
    assert!(
        matches!(
            r,
            Reply::Preview { id: 10, .. }
                | Reply::PreviewFailed {
                    id: 10,
                    reason: PreviewFailure::Cancelled,
                    ..
                }
        ),
        "{r:?}"
    );
    h.quiet().await;
}
