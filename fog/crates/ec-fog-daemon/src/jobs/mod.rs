// SPDX-License-Identifier: AGPL-3.0-only

//! The job queue (FOG §File operations/Queue). Every file mutation is a job;
//! each finished job appends its effects to the undo journal. Drive mount,
//! unmount and eject are jobs too, without undo (FOG §Mounts).
//!
//! Jobs run on one worker per lane: a lane is a destination device (`st_dev`)
//! for file jobs, or one drive for drive jobs. A lane runs its jobs one at a
//! time in submission order; independent lanes run in parallel. State and
//! progress are broadcast to every connected client.
//!
//! Admission is checked against the [`gate`]: a pending unmount or eject
//! refuses new jobs on its drive, and waits for the jobs already on it.

mod drive;
mod gate;
mod run;
mod undo;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};

use ec_fog_proto::{
    DriveFailure, DriveOp, JobAction, JobId, JobSpec, JobStatus, Reply, Resolution,
};
use rustix::io::Errno;
use tokio::sync::broadcast;

pub use drive::DriveBackend;

use crate::journal::Journal;
use crate::ops;
use crate::trash::Trash;

use gate::{dev_of, Gate, Touch};

/// Broadcast backlog per client before old progress frames are dropped.
const HUB: usize = 1024;

/// Said to a file job refused because its drive is being ejected.
const REFUSED: &str = drive::EJECTING;

/// Where the trash and the journal live.
#[derive(Debug, Clone)]
pub struct Dirs {
    /// `$XDG_DATA_HOME`: the home trash is `Trash/` below it.
    pub data_home: PathBuf,
    /// `$XDG_STATE_HOME`: the journal is `fog/journal` below it.
    pub state_home: PathBuf,
}

impl Dirs {
    /// From `XDG_DATA_HOME`/`XDG_STATE_HOME`, else their `$HOME` defaults.
    pub fn from_env() -> io::Result<Self> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = var("HOME");
        let pick = |k: &str, def: &str| {
            var(k)
                .filter(|p| p.is_absolute())
                .or_else(|| home.as_ref().map(|h| h.join(def)))
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))
        };
        Ok(Self {
            data_home: pick("XDG_DATA_HOME", ".local/share")?,
            state_home: pick("XDG_STATE_HOME", ".local/state")?,
        })
    }
}

type Task = Box<dyn FnOnce() + Send>;

/// The worker a job runs on: jobs in one lane run in order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Lane {
    /// A device a file job is on.
    Dev(u64),
    /// One drive: its drive jobs, in order.
    Drive(String),
}

/// Pause/cancel/resolve signals for one job.
#[derive(Default)]
pub(crate) struct Ctl {
    st: Mutex<CtlState>,
    cv: Condvar,
}

#[derive(Default)]
struct CtlState {
    paused: bool,
    cancel: bool,
    asking: bool,
    answer: Option<(Resolution, bool)>,
}

impl Ctl {
    fn lock(&self) -> MutexGuard<'_, CtlState> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct Inner {
    hub: broadcast::Sender<Reply>,
    journal: Result<Mutex<Journal>, String>,
    trash: Trash,
    next_id: AtomicU64,
    ctls: Mutex<HashMap<JobId, Arc<Ctl>>>,
    lanes: Mutex<HashMap<Lane, VecDeque<Task>>>,
    /// Every job that has not ended, and what it touches. Its lock is also
    /// the one `gate_cv` waits under.
    gate: Mutex<Gate>,
    gate_cv: Condvar,
    /// Held from a drive job's admission to its enqueue, so one drive's lane
    /// runs in admission order.
    drive_order: Mutex<()>,
    /// Test hook: a job pauses itself after this many chunks (0: never).
    #[cfg(test)]
    pause_after_chunks: AtomicU64,
}

impl Inner {
    fn emit(&self, r: Reply) {
        let _ = self.hub.send(r);
    }

    fn journal(&self) -> Result<MutexGuard<'_, Journal>, String> {
        match &self.journal {
            Ok(j) => Ok(j.lock().unwrap_or_else(PoisonError::into_inner)),
            Err(e) => Err(e.clone()),
        }
    }

    fn gate(&self) -> MutexGuard<'_, Gate> {
        lock(&self.gate)
    }

    /// `id` ended: drop what it touches and wake the jobs waiting on it.
    fn release(&self, id: JobId) {
        self.gate().release(id);
        self.gate_cv.notify_all();
    }

    /// Wake the waiting jobs so each rechecks its cancel flag. Takes the
    /// gate's lock so a waiter between its check and its wait cannot miss it.
    fn wake(&self) {
        let _g = self.gate();
        self.gate_cv.notify_all();
    }
}

/// The queue, journal and trash, shared by every connection.
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Inner>,
}

impl Jobs {
    /// Open (and compact) the journal under `dirs`. A journal that cannot be
    /// opened makes every job fail: no mutation runs unjournaled.
    pub fn new(dirs: &Dirs) -> Self {
        let journal = Journal::open(&Journal::path_in(&dirs.state_home), crate::trash::now_s())
            .map(Mutex::new)
            .map_err(|e| format!("undo journal unavailable: {e}"));
        if let Err(e) = &journal {
            tracing::error!("{e}");
        }
        Self::with_journal(journal, Trash::new(&dirs.data_home))
    }

    fn with_journal(journal: Result<Mutex<Journal>, String>, trash: Trash) -> Self {
        Self {
            inner: Arc::new(Inner {
                hub: broadcast::channel(HUB).0,
                journal,
                trash,
                next_id: AtomicU64::new(1),
                ctls: Mutex::default(),
                lanes: Mutex::default(),
                gate: Mutex::default(),
                gate_cv: Condvar::new(),
                drive_order: Mutex::default(),
                #[cfg(test)]
                pause_after_chunks: AtomicU64::new(0),
            }),
        }
    }

    /// From the XDG environment.
    pub fn from_env() -> Self {
        match Dirs::from_env() {
            Ok(d) => Self::new(&d),
            Err(e) => Self::with_journal(
                Err(format!("undo journal unavailable: {e}")),
                Trash::new(Path::new("/nonexistent")),
            ),
        }
    }

    /// No journal: every job fails. For daemons that only list.
    pub fn unconfigured() -> Self {
        Self::with_journal(
            Err("no undo journal configured".into()),
            Trash::new(Path::new("/nonexistent")),
        )
    }

    /// Send `r` to every subscriber alongside job events.
    pub fn broadcast(&self, r: Reply) {
        self.inner.emit(r);
    }

    /// Job state and progress for every job, as they happen.
    pub fn subscribe(&self) -> broadcast::Receiver<Reply> {
        self.inner.hub.subscribe()
    }

    /// Queue `spec`. `out` gets `JobAccepted` before any broadcast about it.
    /// A [`JobSpec::Drive`] here has no udisks2 behind it and fails; the
    /// daemon submits those with [`Jobs::submit_drive`].
    pub fn submit(&self, spec: JobSpec, out: &mut dyn FnMut(Reply)) {
        if let JobSpec::Drive { id, op } = spec {
            return self.submit_drive(id, op, Arc::new(drive::NoDrives), out);
        }
        let inner = &self.inner;
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        let ctl = Arc::new(Ctl::default());
        lock(&inner.ctls).insert(id, ctl.clone());
        out(Reply::JobAccepted { id });
        // Read before the gate is locked; the check and the registration are
        // one step under the lock.
        let touch = spec_touch(inner, &spec);
        if inner.gate().admit(id, touch).is_err() {
            inner.emit(refused(id));
            lock(&inner.ctls).remove(&id);
            return;
        }
        inner.emit(Reply::JobState {
            id,
            state: JobStatus::Queued,
        });
        let lane = lane_of(&spec);
        let i = inner.clone();
        self.enqueue(
            lane,
            Box::new(move || {
                run::run_job(&i, id, &ctl, spec);
                i.release(id);
                lock(&i.ctls).remove(&id);
            }),
        );
    }

    /// Queue a mount, unmount or eject of drive `id` on `backend`. Its
    /// outcome is `DriveDone` or `DriveFailed`, then its end state. One that
    /// cannot run (an unknown drive, no udisks2) ends here, before queueing.
    pub fn submit_drive(
        &self,
        id: String,
        op: DriveOp,
        backend: Arc<dyn DriveBackend>,
        out: &mut dyn FnMut(Reply),
    ) {
        let inner = &self.inner;
        let jid = inner.next_id.fetch_add(1, Ordering::Relaxed);
        let ctl = Arc::new(Ctl::default());
        lock(&inner.ctls).insert(jid, ctl.clone());
        out(Reply::JobAccepted { id: jid });
        let scope = match backend.scope(&id, op) {
            Ok(s) => s,
            Err(reason) => {
                drive::finish(inner, jid, &id, op, Err(drive::End::Failed(reason)));
                lock(&inner.ctls).remove(&jid);
                return;
            }
        };
        let touch = drive::touch(&scope, op);
        let _order = lock(&inner.drive_order);
        if inner.gate().admit(jid, touch).is_err() {
            drive::finish(
                inner,
                jid,
                &id,
                op,
                Err(drive::End::Failed(DriveFailure::Ejecting)),
            );
            lock(&inner.ctls).remove(&jid);
            return;
        }
        inner.emit(Reply::JobState {
            id: jid,
            state: JobStatus::Queued,
        });
        let i = inner.clone();
        self.enqueue(
            Lane::Drive(id.clone()),
            Box::new(move || {
                let res = drive::run(&i, jid, &ctl, backend.as_ref(), &id, op);
                drive::finish(&i, jid, &id, op, res);
                i.release(jid);
                lock(&i.ctls).remove(&jid);
            }),
        );
    }

    /// `JobControl`. Unknown ids get `ESRCH`; a resolve with no conflict
    /// pending gets `EINVAL`.
    pub fn control(&self, id: JobId, action: JobAction, out: &mut dyn FnMut(Reply)) {
        let Some(ctl) = lock(&self.inner.ctls).get(&id).cloned() else {
            return out(err(Errno::SRCH));
        };
        let mut s = ctl.lock();
        match action {
            JobAction::Pause => s.paused = true,
            JobAction::Resume => s.paused = false,
            JobAction::Cancel => s.cancel = true,
            JobAction::Resolve { choice, apply_all } => {
                if !s.asking {
                    drop(s);
                    return out(err(Errno::INVAL));
                }
                s.answer = Some((choice, apply_all));
            }
        }
        drop(s);
        ctl.cv.notify_all();
        // A job waiting for its drive cancels from the gate, not its ctl.
        self.inner.wake();
    }

    /// `Undo`: runs on the queue like any job, with `JobState` broadcasts
    /// under its own id; replies `UndoResult` when done. Refused while a
    /// pending eject touches what it would undo.
    pub fn undo(&self, out: &mut dyn FnMut(Reply)) {
        let inner = &self.inner;
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        let planned = match inner.journal() {
            Err(e) => Err(e),
            Ok(j) => j
                .last_undoable()
                .map(|e| (undo::touch(e), Lane::Dev(undo::device_of(e))))
                .ok_or_else(|| "nothing to undo".to_owned()),
        };
        let (touch, lane) = match planned {
            Ok(p) => p,
            Err(reason) => {
                return out(Reply::UndoResult {
                    ok: false,
                    reason: Some(reason),
                })
            }
        };
        if inner.gate().admit(id, touch).is_err() {
            return out(Reply::UndoResult {
                ok: false,
                reason: Some(REFUSED.to_owned()),
            });
        }
        inner.emit(Reply::JobState {
            id,
            state: JobStatus::Queued,
        });
        let (tx, rx) = std_mpsc::channel();
        let i = inner.clone();
        self.enqueue(
            lane,
            Box::new(move || {
                let res = undo::undo(&i, id);
                i.release(id);
                let _ = tx.send(res);
            }),
        );
        let res = rx
            .recv()
            .unwrap_or_else(|_| Err("undo worker failed".into()));
        out(Reply::UndoResult {
            ok: res.is_ok(),
            reason: res.err(),
        });
    }

    /// `ListTrash`.
    pub fn list_trash(&self, out: &mut dyn FnMut(Reply)) {
        out(Reply::TrashList(self.inner.trash.list()));
    }

    fn enqueue(&self, lane: Lane, task: Task) {
        let mut lanes = lock(&self.inner.lanes);
        if let Some(q) = lanes.get_mut(&lane) {
            q.push_back(task);
            return;
        }
        lanes.insert(lane.clone(), VecDeque::new());
        drop(lanes);
        let inner = self.inner.clone();
        std::thread::Builder::new()
            .name("fog-jobs".into())
            .spawn(move || {
                let mut next = Some(task);
                while let Some(t) = next.take() {
                    t();
                    let mut lanes = lock(&inner.lanes);
                    next = lanes.get_mut(&lane).and_then(VecDeque::pop_front);
                    if next.is_none() {
                        lanes.remove(&lane);
                    }
                }
            })
            .expect("spawn job worker");
    }

    #[cfg(test)]
    pub(crate) fn inner(&self) -> &Inner {
        &self.inner
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn err(e: Errno) -> Reply {
    Reply::Error {
        path: Vec::new(),
        errno: e.raw_os_error(),
    }
}

/// The end state of a file job refused because a pending eject holds its
/// device.
fn refused(id: JobId) -> Reply {
    Reply::JobState {
        id,
        state: JobStatus::Failed {
            errno: Errno::BUSY.raw_os_error(),
            msg: REFUSED.to_owned(),
        },
    }
}

/// The devices and drive a file job touches: every path it reads or writes,
/// followed to its device.
fn spec_touch(inner: &Inner, spec: &JobSpec) -> Touch {
    let paths: Vec<PathBuf> = match spec {
        JobSpec::Copy { srcs, dest, .. } | JobSpec::Move { srcs, dest, .. } => srcs
            .iter()
            .chain(std::iter::once(dest))
            .map(|p| ops::path_of(p))
            .collect(),
        JobSpec::Rename { path, .. }
        | JobSpec::Mkdir { path, .. }
        | JobSpec::CreateFile { path, .. } => vec![ops::path_of(path)],
        JobSpec::Trash { paths, .. } | JobSpec::Delete { paths, .. } => {
            paths.iter().map(|p| ops::path_of(p)).collect()
        }
        JobSpec::Restore { trash_ids, .. } => {
            let mut v = Vec::new();
            for id in trash_ids {
                v.push(ops::path_of(id));
                if let Ok(f) = inner.trash.find(id) {
                    v.push(f.original);
                }
            }
            v
        }
        JobSpec::Drive { .. } => Vec::new(),
    };
    Touch::new(
        paths.iter().filter_map(|p| dev_of(p)).collect(),
        None,
        false,
    )
}

/// The lane a job runs on.
fn lane_of(spec: &JobSpec) -> Lane {
    match spec {
        JobSpec::Drive { id, .. } => Lane::Drive(id.clone()),
        _ => Lane::Dev(device_of(spec)),
    }
}

/// The device a file job writes to: its lane key.
fn device_of(spec: &JobSpec) -> u64 {
    let p = match spec {
        JobSpec::Copy { dest, .. } | JobSpec::Move { dest, .. } => ops::path_of(dest),
        JobSpec::Rename { path, .. } => ops::path_of(path),
        JobSpec::Trash { paths, .. } | JobSpec::Delete { paths, .. } => {
            paths.first().map(|p| ops::path_of(p)).unwrap_or_default()
        }
        JobSpec::Mkdir { path, .. } | JobSpec::CreateFile { path, .. } => {
            let p = ops::path_of(path);
            p.parent().map(Path::to_path_buf).unwrap_or(p)
        }
        JobSpec::Restore { trash_ids, .. } => trash_ids
            .first()
            .map(|p| ops::path_of(p))
            .unwrap_or_default(),
        JobSpec::Drive { .. } => PathBuf::new(),
    };
    ops::lstat(&p).map_or(0, |s| s.st_dev)
}
