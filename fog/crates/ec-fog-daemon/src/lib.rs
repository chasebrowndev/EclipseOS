// SPDX-License-Identifier: AGPL-3.0-only

//! ec-fogd library: backends, cache and the socket server (FOG §Architecture,
//! §Filesystem backend, §Performance model).
//!
//! All filesystem I/O and sorting runs on tokio's blocking pool; the reactor
//! only moves frames.

pub mod activate;
pub mod backend;
pub mod cache;
pub mod config;
pub mod drives;
pub mod jobs;
pub mod journal;
mod list;
pub mod meta;
pub mod open;
pub mod ops;
pub mod places;
pub mod preview;
mod search;
pub mod sort;
pub mod thumb;
pub mod trash;
pub mod udisks;
pub mod watch;

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use std::collections::HashMap;

use ec_fog_proto::{JobSpec, Reply, Request, Sort};
use rustix::io::Errno;
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc};

pub use backend::{Backend, LocalBackend, BATCH};
pub use cache::{diff, Cache, Listing};
pub use jobs::{Dirs, DriveBackend, Jobs};

/// Frames queued per client before request handlers wait on the writer.
const CLIENT_QUEUE: usize = 64;

/// Daemon state shared by every connection.
pub struct Daemon {
    backend: Box<dyn Backend>,
    cache: Mutex<Cache>,
    next_dir: AtomicU64,
    /// Also carries every daemon-wide broadcast (see [`Daemon::broadcast`]).
    jobs: Jobs,
    hub: watch::Hub,
    sorts: Mutex<Sorts>,
    /// Each client's one running search, keyed by peer id.
    searches: Mutex<HashMap<u64, search::Active>>,
    /// Thumbnail decodes, and each client's one batch (see [`thumb`]).
    thumbs: thumb::Pool,
    thumb_batches: Mutex<HashMap<u64, thumb::Active>>,
    /// Each client's one Quick Look preview, keyed by peer id (see [`preview`]).
    previews: Mutex<HashMap<u64, preview::Active>>,
    /// Removable drives over udisks2 (see [`udisks`]). Shared with the drive
    /// jobs, which call it from the job workers.
    drives: Arc<udisks::Drives>,
}

/// Per-folder sort (FOG §Configuration: per-folder view state), kept for
/// the daemon's lifetime so it survives cache eviction. Folders never
/// sorted explicitly follow `view { sort … }`.
#[derive(Default)]
struct Sorts {
    default: Sort,
    folders: HashMap<Vec<u8>, Sort>,
}

impl Daemon {
    pub fn new(backend: Box<dyn Backend>, cache: Cache) -> Self {
        Self {
            backend,
            cache: Mutex::new(cache),
            next_dir: AtomicU64::new(1),
            jobs: Jobs::unconfigured(),
            hub: watch::Hub::default(),
            sorts: Mutex::default(),
            searches: Mutex::default(),
            thumbs: thumb::Pool::new(
                thumb::Store::disabled(),
                preview::Store::disabled(),
                thumb::auto_workers(),
            ),
            thumb_batches: Mutex::default(),
            previews: Mutex::default(),
            drives: Arc::new(udisks::Drives::disabled()),
        }
    }

    /// Removable drives over udisks2 on the system bus. The default is none.
    pub fn with_drives(mut self, drives: udisks::Drives) -> Self {
        self.drives = Arc::new(drives);
        self
    }

    /// Thumbnails go to the cache at `store` (see [`thumb::Store`]). The
    /// default is no cache: every thumbnail request is refused.
    pub fn with_thumbnails(mut self, store: thumb::Store) -> Self {
        self.thumbs = thumb::Pool::new(store, self.thumbs.previews().clone(), self.thumbs.limit());
        self
    }

    /// Quick Look renders go to the private cache at `store` (see
    /// [`preview::Store`]). The default is no cache: image previews are
    /// refused.
    pub fn with_previews(mut self, store: preview::Store) -> Self {
        self.thumbs = thumb::Pool::new(self.thumbs.store().clone(), store, self.thumbs.limit());
        self
    }

    /// Replace the job queue, e.g. with one on test directories.
    pub fn with_jobs(mut self, jobs: Jobs) -> Self {
        self.jobs = jobs;
        self
    }

    /// The job queue, undo journal and trash.
    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    fn sorts(&self) -> MutexGuard<'_, Sorts> {
        self.sorts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The sort for the folder `raw`.
    pub fn sort_of(&self, raw: &[u8]) -> Sort {
        let s = self.sorts();
        s.folders.get(raw).copied().unwrap_or(s.default)
    }

    /// The sort for folders that were never sorted explicitly.
    pub fn set_default_sort(&self, sort: Sort) {
        self.sorts().default = sort;
    }

    /// Remember `sort` for `raw`; the next publish orders by it.
    fn remember_sort(&self, raw: &[u8], sort: Sort) {
        self.sorts().folders.insert(raw.to_vec(), sort);
    }

    /// [`LocalBackend`] with the default cache bounds, and the job queue on
    /// the XDG trash and journal. [`Daemon::new`] alone refuses jobs.
    pub fn local() -> Self {
        Self::new(Box::new(LocalBackend), Cache::default())
            .with_jobs(Jobs::from_env())
            .with_thumbnails(thumb::Store::from_env())
            .with_previews(preview::Store::from_env())
            .with_drives(udisks::Drives::system())
    }

    /// The listing cache. Never hold the guard across an `.await`.
    pub fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Send `r` to every connected client, e.g. [`Reply::ConfigError`].
    /// Shares the job queue's channel, so one relay per client carries both.
    pub fn broadcast(&self, r: Reply) {
        self.jobs.broadcast(r);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Reply> {
        self.jobs.subscribe()
    }

    /// Serve one request from a connected `peer`: subscriptions need its
    /// push channel, everything else goes to [`Self::handle`].
    pub fn dispatch(&self, peer: &watch::Peer, req: Request) {
        match req {
            Request::Subscribe { path } => {
                self.open_dir(path, Some(peer), &mut |r| send(&peer.tx, &r))
            }
            Request::Unsubscribe { dir } => self.unsubscribe(peer.id, dir),
            Request::SetSort { dir, sort } => {
                self.set_sort(dir, sort, Some(peer.id), &mut |r| send(&peer.tx, &r))
            }
            Request::Search {
                id,
                root,
                query,
                show_hidden,
            } => self.search(Some(peer.id), id, root, query, show_hidden, &mut |r| {
                deliver(&peer.tx, &r)
            }),
            Request::CancelSearch { id } => self.cancel_search(peer.id, id),
            Request::Thumbnails { id, size, paths } => {
                self.request_thumbnails(peer, id, size, paths)
            }
            Request::CancelThumbnails { id } => self.cancel_thumbnails(peer.id, id),
            Request::Preview { id, path, max_edge } => {
                self.request_preview(peer, id, path, max_edge)
            }
            Request::CancelPreview { id } => self.cancel_preview(peer.id, id),
            Request::SubscribeDrives => {
                self.drives.subscribe(peer.id, peer.tx.clone());
                send(&peer.tx, &drives_reply(self));
            }
            Request::UnsubscribeDrives => self.drives.unsubscribe(peer.id),
            req => self.handle(req, &mut |r| send(&peer.tx, &r)),
        }
    }

    /// Serve one request synchronously, emitting replies in order through
    /// `out`. Blocks on I/O: call from a blocking thread.
    pub fn handle(&self, req: Request, out: &mut dyn FnMut(Reply)) {
        match req {
            // Without a peer to push to, a subscription is a listing; the
            // connection loop routes real ones to `dispatch`.
            Request::ListDir { path } | Request::Subscribe { path } => {
                self.open_dir(path, None, out)
            }
            Request::Stat { path } => {
                let reply = match abs(&path) {
                    Ok(p) => match self.backend.stat(p) {
                        Ok(st) => Reply::Stat(st),
                        Err(e) => error(&path, &e),
                    },
                    Err(e) => error(&path, &e),
                };
                out(reply);
            }
            Request::Open { path, app } => out(open_file(path, app.as_deref())),
            Request::Places => out(Reply::PlacesList(places::current())),
            Request::SetSort { dir, sort } => self.set_sort(dir, sort, None, out),
            Request::FsInfo { path } => out(fs_info(path)),
            Request::Preview { id, path, max_edge } => {
                out(preview::inline(self.thumbs.previews(), id, path, max_edge))
            }
            Request::Unsubscribe { .. }
            | Request::CancelSearch { .. }
            | Request::CancelThumbnails { .. }
            | Request::CancelPreview { .. } => {}
            Request::Thumbnails { id, size, paths } => {
                if paths.len() > ec_fog_proto::MAX_THUMBNAILS {
                    out(Reply::Error {
                        path: Vec::new(),
                        errno: Errno::INVAL.raw_os_error(),
                    });
                } else {
                    thumb::inline(self.thumbs.store(), id, size, paths, out);
                }
            }
            Request::Search {
                id,
                root,
                query,
                show_hidden,
            } => self.search(None, id, root, query, show_hidden, &mut |r| {
                out(r);
                true
            }),
            Request::Job(spec) => self.submit(spec, out),
            Request::JobControl { id, action } => self.jobs.control(id, action, out),
            Request::Undo => self.jobs.undo(out),
            Request::ListTrash => self.jobs.list_trash(out),
            Request::OpenApps { paths } => out(open_apps(&paths)),
            Request::OpenWith { paths, app } => open_apps_with(&paths, &app, out),
            Request::InstalledApps => out(Reply::InstalledApps {
                apps: open::installed(&open::Xdg::from_env()),
            }),
            Request::Drives | Request::SubscribeDrives => out(drives_reply(self)),
            Request::UnsubscribeDrives => {}
        }
    }

    /// A job: drive jobs go to udisks2 through the drive source, the rest to
    /// the queue.
    fn submit(&self, spec: JobSpec, out: &mut dyn FnMut(Reply)) {
        match spec {
            JobSpec::Drive { id, op } => {
                let backend: Arc<dyn DriveBackend> = self.drives.clone();
                self.jobs.submit_drive(id, op, backend, out)
            }
            spec => self.jobs.submit(spec, out),
        }
    }
}

/// The current removable drives, for [`Request::Drives`].
fn drives_reply(d: &Daemon) -> Reply {
    Reply::Drives {
        drives: d.drives.list(),
    }
}

/// Directories are refused (`EISDIR`): the UI navigates into them.
fn open_file(raw: Vec<u8>, app: Option<&str>) -> Reply {
    let res = abs(&raw).and_then(|p| {
        if fs::metadata(p)?.is_dir() {
            return Err(Errno::ISDIR.into());
        }
        open::open(&open::Xdg::from_env(), p, app)
    });
    match res {
        Ok(()) => Reply::Opened { path: raw },
        Err(e) => error(&raw, &e),
    }
}

/// `statvfs` on `raw`: what the status line's free-space figure reads.
fn fs_info(raw: Vec<u8>) -> Reply {
    let res = abs(&raw).and_then(|p| Ok(rustix::fs::statvfs(p)?));
    match res {
        Ok(st) => Reply::FsInfo {
            path: raw,
            free: st.f_bavail.saturating_mul(st.f_frsize),
            total: st.f_blocks.saturating_mul(st.f_frsize),
        },
        Err(e) => error(&raw, &e),
    }
}

/// The paths of an Open-with request: a non-empty, bounded list of absolute
/// non-directories. The first refusal is the reply: its path and errno.
fn open_paths(raw: &[Vec<u8>]) -> Result<Vec<&Path>, (Vec<u8>, i32)> {
    if raw.is_empty() || raw.len() > ec_fog_proto::MAX_OPEN_PATHS {
        return Err((Vec::new(), Errno::INVAL.raw_os_error()));
    }
    raw.iter()
        .map(|r| {
            abs(r)
                .and_then(|p| open::check_file(p).map(|()| p))
                .map_err(|e| {
                    (
                        r.clone(),
                        e.raw_os_error().unwrap_or(Errno::IO.raw_os_error()),
                    )
                })
        })
        .collect()
}

fn refusal((path, errno): (Vec<u8>, i32)) -> Reply {
    Reply::Error { path, errno }
}

fn open_apps(raw: &[Vec<u8>]) -> Reply {
    match open_paths(raw) {
        Ok(paths) => Reply::OpenApps {
            apps: open::apps_for(&open::Xdg::from_env(), &paths),
        },
        Err(e) => refusal(e),
    }
}

/// Launch `app` on `raw`, one `Opened` or `Error` per path, in order.
fn open_apps_with(raw: &[Vec<u8>], app: &str, out: &mut dyn FnMut(Reply)) {
    let paths = match open_paths(raw) {
        Ok(p) => p,
        Err(e) => return out(refusal(e)),
    };
    match open::open_with(&open::Xdg::from_env(), &paths, app) {
        Ok(results) => {
            for (path, res) in raw.iter().zip(results) {
                out(match res {
                    Ok(()) => Reply::Opened { path: path.clone() },
                    Err(errno) => Reply::Error {
                        path: path.clone(),
                        errno,
                    },
                });
            }
        }
        Err(errno) => {
            for path in raw {
                out(Reply::Error {
                    path: path.clone(),
                    errno: errno.raw_os_error(),
                });
            }
        }
    }
}

fn abs(raw: &[u8]) -> io::Result<&Path> {
    let p = Path::new(OsStr::from_bytes(raw));
    if p.is_absolute() {
        Ok(p)
    } else {
        Err(Errno::INVAL.into())
    }
}

fn error(path: &[u8], e: &io::Error) -> Reply {
    Reply::Error {
        path: path.to_vec(),
        errno: e.raw_os_error().unwrap_or(Errno::IO.raw_os_error()),
    }
}

fn snapshot(raw: &[u8], l: &Listing, complete: bool) -> Reply {
    Reply::DirSnapshot {
        path: raw.to_vec(),
        dir: l.dir,
        generation: l.generation,
        entries: l.entries.clone(),
        order: l.order.clone(),
        complete,
    }
}

/// `$XDG_RUNTIME_DIR/fog/fogd.sock`.
pub fn socket_path() -> io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
    Ok(PathBuf::from(dir).join("fog").join("fogd.sock"))
}

/// Bind the socket: parent directory 0700, a stale socket replaced (a live
/// one is `AddrInUse`), socket 0600. Call inside a tokio runtime.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if let Some(parent) = path.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        fs::set_permissions(parent, Permissions::from_mode(0o700))?;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_socket() => {
            if std::os::unix::net::UnixStream::connect(path).is_ok() {
                return Err(io::ErrorKind::AddrInUse.into());
            }
            fs::remove_file(path)?;
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "socket path exists and is not a socket",
            ))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Accept clients forever. Peers whose `SO_PEERCRED` uid differs from ours
/// are dropped.
pub async fn serve(listener: UnixListener, daemon: Arc<Daemon>) -> io::Result<()> {
    let me = rustix::process::geteuid().as_raw();
    watch::spawn(&daemon);
    udisks::spawn(&daemon);
    loop {
        let stream = match listener.accept().await {
            Ok((s, _)) => s,
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        match stream.peer_cred() {
            Ok(c) if c.uid() == me => {
                tokio::spawn(client(stream, daemon.clone()));
            }
            Ok(c) => tracing::warn!(uid = c.uid(), "refused peer with foreign uid"),
            Err(e) => tracing::warn!(error = %e, "SO_PEERCRED failed; peer refused"),
        }
    }
}

/// One connection: a reader loop dispatching each request to the blocking
/// pool, and a writer task draining encoded frames.
async fn client(stream: UnixStream, daemon: Arc<Daemon>) {
    let (mut rd, mut wr) = stream.into_split();
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(CLIENT_QUEUE);
    let peer = daemon.hub.peer(tx.clone());
    let writer = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            if wr.write_all(&frame).await.is_err() {
                break;
            }
        }
    });
    let events = tokio::spawn(forward(daemon.subscribe(), tx.clone()));
    loop {
        match ec_fog_proto::read_frame::<_, Request>(&mut rd).await {
            Ok(Some(req)) => {
                let d = daemon.clone();
                let peer = peer.clone();
                // Requests that supersede or cancel one another take effect
                // in the order sent; the rest run concurrently.
                match req {
                    Request::Search {
                        id,
                        root,
                        query,
                        show_hidden,
                    } => {
                        let cancel = d.register_search(Some(peer.id), id);
                        tokio::task::spawn_blocking(move || {
                            let mut sink = |r| deliver(&peer.tx, &r);
                            d.search_registered(
                                Some(peer.id),
                                cancel,
                                id,
                                root,
                                query,
                                show_hidden,
                                &mut sink,
                            );
                        });
                    }
                    req @ (Request::CancelSearch { .. }
                    | Request::Thumbnails { .. }
                    | Request::CancelThumbnails { .. }
                    | Request::Preview { .. }
                    | Request::CancelPreview { .. }) => {
                        // Each only records and queues, so waiting is short.
                        let _ = tokio::task::spawn_blocking(move || d.dispatch(&peer, req)).await;
                    }
                    req => {
                        tokio::task::spawn_blocking(move || d.dispatch(&peer, req));
                    }
                }
            }
            Ok(None) => break,
            Err(e) => {
                tracing::debug!(error = %e, "client dropped");
                break;
            }
        }
    }
    events.abort();
    daemon.drop_peer(peer.id);
    drop(peer);
    drop(tx);
    let _ = writer.await;
}

/// Relay daemon-wide broadcasts into one client's queue.
async fn forward(mut events: broadcast::Receiver<Reply>, tx: mpsc::Sender<Vec<u8>>) {
    loop {
        match events.recv().await {
            Ok(r) => match ec_fog_proto::encode(&r) {
                Ok(f) => {
                    if tx.send(f).await.is_err() {
                        return;
                    }
                }
                Err(e) => tracing::warn!(error = %e, "broadcast not encodable"),
            },
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::debug!(n, "client lagged; broadcasts dropped");
            }
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Encode and queue a reply from a blocking thread. A client that went away
/// is ignored.
fn send(tx: &mpsc::Sender<Vec<u8>>, r: &Reply) {
    deliver(tx, r);
}

/// [`send`], reporting whether the client is still connected. A reply that
/// cannot be encoded is dropped and counts as delivered.
pub(crate) fn deliver(tx: &mpsc::Sender<Vec<u8>>, r: &Reply) -> bool {
    let frame = match ec_fog_proto::encode(r) {
        Ok(f) => f,
        Err(e) => {
            tracing::warn!(error = %e, "reply not encodable");
            let fallback = Reply::Error {
                path: match r {
                    Reply::DirSnapshot { path, .. } => path.clone(),
                    _ => Vec::new(),
                },
                errno: Errno::FBIG.raw_os_error(),
            };
            match ec_fog_proto::encode(&fallback) {
                Ok(f) => f,
                Err(_) => return true,
            }
        }
    };
    tx.blocking_send(frame).is_ok()
}
