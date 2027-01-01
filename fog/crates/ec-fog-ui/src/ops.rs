// SPDX-License-Identifier: AGPL-3.0-only

//! File operations as the UI sees them (FOG §File operations): the job
//! tray, the conflict dialog, the permanent-delete confirmation and inline
//! name entry. Pure state like [`crate::state`]: every mutation leaves as a
//! [`Request`] for `ec-fogd`'s job queue, never as filesystem I/O here.
//!
//! `ec-fogd` answers `Job` with `JobAccepted` on our connection but broadcasts
//! `JobState` and `JobProgress` to everyone, and it serves requests on a
//! pool, so two jobs sent back to back could be accepted out of order. The
//! tray therefore keeps one submission in flight and holds the rest until
//! the previous `JobAccepted` arrives: that is how it knows which id is
//! which kind of job.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ec_fog_proto::{
    ConflictPolicy, DriveOp, JobAction, JobId, JobSpec, JobStatus, Kind, Reply, Request,
    Resolution, StatReply,
};

use crate::edit::{Edit, LineEdit};
use crate::state::{join, split_parent};

/// How long a finished or cancelled job stays in the tray.
pub const LINGER: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Copy,
    Move,
    Rename,
    Trash,
    Delete,
    Mkdir,
    CreateFile,
    Restore,
    /// Drive operations: they have no undo (FOG §Mounts).
    Mount,
    Unmount,
    Eject,
    Undo,
    /// Submitted by another client (the CLI, another window).
    Other,
}

impl JobKind {
    pub fn of(spec: &JobSpec) -> Self {
        match spec {
            JobSpec::Copy { .. } => Self::Copy,
            JobSpec::Move { .. } => Self::Move,
            JobSpec::Rename { .. } => Self::Rename,
            JobSpec::Trash { .. } => Self::Trash,
            JobSpec::Delete { .. } => Self::Delete,
            JobSpec::Mkdir { .. } => Self::Mkdir,
            JobSpec::CreateFile { .. } => Self::CreateFile,
            JobSpec::Restore { .. } => Self::Restore,
            JobSpec::Drive { op, .. } => match op {
                DriveOp::Mount => Self::Mount,
                DriveOp::Unmount => Self::Unmount,
                DriveOp::Eject => Self::Eject,
            },
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Rename => "rename",
            Self::Trash => "trash",
            Self::Delete => "delete",
            Self::Mkdir => "new folder",
            Self::CreateFile => "new file",
            Self::Restore => "restore",
            Self::Mount => "mount",
            Self::Unmount => "unmount",
            Self::Eject => "eject",
            Self::Undo => "undo",
            Self::Other => "job",
        }
    }
}

/// How many items a spec names, and the first one: for the tray and the
/// status line.
fn subject(spec: &JobSpec) -> (usize, Vec<u8>) {
    match spec {
        JobSpec::Copy { srcs, .. } | JobSpec::Move { srcs, .. } => {
            (srcs.len(), srcs.first().cloned().unwrap_or_default())
        }
        JobSpec::Trash { paths, .. } | JobSpec::Delete { paths, .. } => {
            (paths.len(), paths.first().cloned().unwrap_or_default())
        }
        JobSpec::Restore { trash_ids, .. } => (
            trash_ids.len(),
            trash_ids.first().cloned().unwrap_or_default(),
        ),
        JobSpec::Rename { path, .. }
        | JobSpec::Mkdir { path, .. }
        | JobSpec::CreateFile { path, .. } => (1, path.clone()),
        JobSpec::Drive { id, .. } => (1, id.as_bytes().to_vec()),
    }
}

/// Where a spec puts things: the folder of a copy or move, the new name of a
/// rename. Empty for the rest.
fn dest_of(spec: &JobSpec) -> Vec<u8> {
    match spec {
        JobSpec::Copy { dest, .. } | JobSpec::Move { dest, .. } => dest.clone(),
        JobSpec::Rename { new_name, .. } => new_name.clone(),
        _ => Vec::new(),
    }
}

/// Whether `Undo` would reverse this job: it is ours, and the journal took
/// its effects as undoable (a permanent delete, or a job that replaced a
/// file, is not). Only such a job is offered for undo.
pub fn reversible(j: &Job) -> bool {
    j.journaled == Some(true) && !matches!(j.kind, JobKind::Other | JobKind::Undo)
}

/// One job in the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    /// Items the spec named, and the first of them.
    pub count: usize,
    pub subject: Vec<u8>,
    /// Where it put things (see [`dest_of`]).
    pub dest: Vec<u8>,
    /// What the journal said about its effects (`Reply::Journaled`): `None`
    /// if it wrote nothing.
    pub journaled: Option<bool>,
    /// For an undo: the kind of our job it most likely reverses, whose
    /// count and subject it took. `None` if we did not run one.
    pub undoes: Option<JobKind>,
    pub status: JobStatus,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub files_done: u64,
    pub files_total: u64,
    /// Files a conflict's Skip left alone, counted in `files_done` too.
    pub files_skipped: u64,
    /// The path being worked on, from the last `JobProgress`.
    pub current: Vec<u8>,
    started: Option<Instant>,
    ended: Option<Instant>,
}

impl Job {
    pub(crate) fn new(id: JobId, kind: JobKind) -> Self {
        Self {
            id,
            kind,
            count: 0,
            subject: Vec::new(),
            dest: Vec::new(),
            journaled: None,
            undoes: None,
            status: JobStatus::Queued,
            bytes_done: 0,
            bytes_total: 0,
            files_done: 0,
            files_total: 0,
            files_skipped: 0,
            current: Vec::new(),
            started: None,
            ended: None,
        }
    }

    /// Not yet finished, failed or cancelled.
    pub fn live(&self) -> bool {
        matches!(
            self.status,
            JobStatus::Queued
                | JobStatus::Running
                | JobStatus::Paused
                | JobStatus::Waiting { .. }
                | JobStatus::Conflict { .. }
        )
    }

    /// Finished having changed nothing: every file it had was skipped.
    pub fn skipped_all(&self) -> bool {
        self.status == JobStatus::Done
            && self.files_skipped > 0
            && self.files_skipped >= self.files_total
    }

    /// Done so far, 0 to 1: by bytes when there are bytes to move, else by
    /// files. `None` before the totals are known.
    pub fn fraction(&self) -> Option<f32> {
        if self.status == JobStatus::Done {
            return Some(1.0);
        }
        let (d, t) = if self.bytes_total > 0 {
            (self.bytes_done, self.bytes_total)
        } else {
            (self.files_done, self.files_total)
        };
        (t > 0).then(|| (d.min(t) as f64 / t as f64) as f32)
    }

    /// Time left at the rate so far. Only while running with bytes moved.
    pub fn eta(&self, now: Instant) -> Option<Duration> {
        if self.status != JobStatus::Running || self.bytes_done == 0 {
            return None;
        }
        let left = self.bytes_total.checked_sub(self.bytes_done)?;
        let spent = now.checked_duration_since(self.started?)?;
        Some(spent.mul_f64(left as f64 / self.bytes_done as f64))
    }
}

/// What the app must do after the tray took a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    None,
    /// The held-back next submission: send it.
    Send(Request),
    /// Job `id` paused on a name collision.
    Conflict {
        id: JobId,
        src: Vec<u8>,
        dest: Vec<u8>,
    },
    /// A job of ours ended (done, failed or cancelled).
    Ended(Job),
    /// The journal's newest undoable entry moved to a new job: an offer to
    /// undo the last one is no longer what `Undo` would reverse.
    Journaled,
    /// `ec-fogd` answered `Undo`. `of` is the job it most likely reversed,
    /// if we offered that job.
    Undone {
        ok: bool,
        reason: Option<String>,
        of: Option<Job>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tray {
    /// Oldest first.
    pub jobs: Vec<Job>,
    /// The last jobs to go, as they were: the tray folds away showing
    /// them rather than collapsing in one frame under the pointer.
    pub gone: Vec<Job>,
    /// Index into `jobs`, while the tray has the keyboard.
    pub cursor: usize,
    /// Sent, not yet accepted.
    inflight: Option<JobSpec>,
    outbox: VecDeque<JobSpec>,
    /// An `Undo` was sent and not answered: the next unknown job id is it.
    undoing: bool,
    /// Our newest finished job that `ec-fogd` journals as undoable, for the
    /// undo's row: what an undo now would reverse, unless another client
    /// changed something since.
    last_done: Option<Job>,
    /// `last_done`, taken by the `Undo` in flight.
    undo_of: Option<Job>,
}

impl Tray {
    /// Queue `spec`. Returns the request to send now, or `None` while an
    /// earlier submission awaits its `JobAccepted`.
    pub fn submit(&mut self, spec: JobSpec) -> Option<Request> {
        if self.inflight.is_some() {
            self.outbox.push_back(spec);
            return None;
        }
        self.inflight = Some(spec.clone());
        Some(Request::Job(spec))
    }

    pub fn undo(&mut self) -> Request {
        self.undoing = true;
        self.undo_of = self.last_done.take();
        Request::Undo
    }

    /// Jobs still running, queued, paused or asking.
    pub fn live(&self) -> usize {
        self.jobs.iter().filter(|j| j.live()).count()
    }

    pub fn get(&self, id: JobId) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    fn entry(&mut self, id: JobId) -> &mut Job {
        if let Some(i) = self.jobs.iter().position(|j| j.id == id) {
            return &mut self.jobs[i];
        }
        let mut j = Job::new(id, JobKind::Other);
        if std::mem::take(&mut self.undoing) {
            j.kind = JobKind::Undo;
            // Read, not taken: `UndoResult` still needs it to name the undo.
            if let Some(of) = self.undo_of.as_ref() {
                j.undoes = Some(of.kind);
                j.count = of.count;
                j.subject.clone_from(&of.subject);
            }
        }
        self.jobs.push(j);
        let n = self.jobs.len() - 1;
        &mut self.jobs[n]
    }

    pub fn on_reply(&mut self, r: &Reply, now: Instant) -> TrayEvent {
        match r {
            Reply::JobAccepted { id } => {
                let Some(spec) = self.inflight.take() else {
                    return TrayEvent::None;
                };
                let (count, subject) = subject(&spec);
                let dest = dest_of(&spec);
                let j = self.entry(*id);
                j.kind = JobKind::of(&spec);
                j.count = count;
                j.subject = subject;
                j.dest = dest;
                match self.outbox.pop_front() {
                    Some(next) => {
                        self.inflight = Some(next.clone());
                        TrayEvent::Send(Request::Job(next))
                    }
                    None => TrayEvent::None,
                }
            }
            Reply::JobProgress {
                id,
                bytes_done,
                bytes_total,
                files_done,
                files_total,
                files_skipped,
                current,
            } => {
                let j = self.entry(*id);
                j.bytes_done = *bytes_done;
                j.bytes_total = *bytes_total;
                j.files_done = *files_done;
                j.files_total = *files_total;
                j.files_skipped = *files_skipped;
                j.current.clone_from(current);
                j.started.get_or_insert(now);
                TrayEvent::None
            }
            Reply::JobState { id, state } => {
                let j = self.entry(*id);
                j.status = state.clone();
                match state {
                    JobStatus::Running => {
                        j.started.get_or_insert(now);
                        TrayEvent::None
                    }
                    JobStatus::Conflict { src, dest } => TrayEvent::Conflict {
                        id: *id,
                        src: src.clone(),
                        dest: dest.clone(),
                    },
                    JobStatus::Done | JobStatus::Cancelled | JobStatus::Failed { .. } => {
                        j.ended = Some(now);
                        let j = j.clone();
                        // Undo reverses the journal's newest undoable entry,
                        // so only a job the journal took as undoable becomes
                        // the offer (a later delete does not move it).
                        if reversible(&j) {
                            self.last_done = Some(j.clone());
                        }
                        TrayEvent::Ended(j)
                    }
                    JobStatus::Queued | JobStatus::Paused | JobStatus::Waiting { .. } => {
                        TrayEvent::None
                    }
                }
            }
            Reply::Journaled { id, undoable } => {
                self.entry(*id).journaled = Some(*undoable);
                if !*undoable {
                    return TrayEvent::None;
                }
                // The newest undoable entry is this job's now: an older
                // offer would reverse the wrong thing.
                self.last_done = None;
                TrayEvent::Journaled
            }
            Reply::UndoResult { ok, reason } => {
                self.undoing = false;
                TrayEvent::Undone {
                    ok: *ok,
                    reason: reason.clone(),
                    of: self.undo_of.take(),
                }
            }
            _ => TrayEvent::None,
        }
    }

    /// Clear jobs that finished or were cancelled more than [`LINGER`] ago.
    /// Failures stay until dismissed. Returns whether anything went.
    pub fn tick(&mut self, now: Instant) -> bool {
        let before = self.jobs.len();
        self.keep(|j| {
            matches!(j.status, JobStatus::Failed { .. })
                || j.ended.is_none_or(|t| now.duration_since(t) < LINGER)
        });
        self.jobs.len() != before
    }

    /// Keep the jobs `f` accepts; if that empties the tray, what it last
    /// showed becomes [`Tray::gone`].
    fn keep(&mut self, f: impl Fn(&Job) -> bool) {
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.jobs)
            .into_iter()
            .partition(|j| f(j));
        if keep.is_empty() && !gone.is_empty() {
            self.gone = gone;
        }
        self.jobs = keep;
        self.clamp();
    }

    /// Drop a job that is over (a failure, usually). Live jobs stay: they
    /// are cancelled, not dismissed.
    pub fn dismiss(&mut self, id: JobId) {
        self.keep(|j| j.id != id || j.live());
    }

    /// Pause a running job, resume a paused one.
    pub fn toggle_pause(&self, id: JobId) -> Option<Request> {
        // A drive job has no checkpoints to pause at: it waits or it runs.
        if matches!(
            self.get(id)?.kind,
            JobKind::Mount | JobKind::Unmount | JobKind::Eject
        ) {
            return None;
        }
        let action = match self.get(id)?.status {
            JobStatus::Running | JobStatus::Queued => JobAction::Pause,
            JobStatus::Paused => JobAction::Resume,
            _ => return None,
        };
        Some(Request::JobControl { id, action })
    }

    pub fn cancel(&self, id: JobId) -> Option<Request> {
        self.get(id)
            .filter(|j| j.live())
            .map(|_| Request::JobControl {
                id,
                action: JobAction::Cancel,
            })
    }

    pub fn step(&mut self, delta: isize) {
        self.cursor = self.cursor.saturating_add_signed(delta);
        self.clamp();
    }

    pub fn at_cursor(&self) -> Option<JobId> {
        self.jobs.get(self.cursor).map(|j| j.id)
    }

    fn clamp(&mut self) {
        self.cursor = self.cursor.min(self.jobs.len().saturating_sub(1));
    }

    /// The connection to `ec-fogd` went away: its job ids mean nothing to the
    /// next one, and a submission in flight may or may not have landed.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The conflict dialog: job `id` found `dest` in the way of `src`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub id: JobId,
    pub src: Vec<u8>,
    pub dest: Vec<u8>,
    pub apply_all: bool,
    /// The highlighted choice; Enter takes it. Starts on Skip, the choice
    /// that changes nothing.
    pub pick: Resolution,
    pub src_stat: Option<StatReply>,
    pub dest_stat: Option<StatReply>,
}

impl Conflict {
    pub fn new(id: JobId, src: Vec<u8>, dest: Vec<u8>) -> Self {
        Self {
            id,
            src,
            dest,
            apply_all: false,
            pick: Resolution::Skip,
            src_stat: None,
            dest_stat: None,
        }
    }

    /// The `Stat` requests that fill in both sides.
    pub fn stats(&self) -> [Request; 2] {
        [
            Request::Stat {
                path: self.src.clone(),
            },
            Request::Stat {
                path: self.dest.clone(),
            },
        ]
    }

    pub fn on_stat(&mut self, st: &StatReply) {
        if st.path == self.src {
            self.src_stat = Some(st.clone());
        }
        if st.path == self.dest {
            self.dest_stat = Some(st.clone());
        }
    }

    /// Both sides are folders, so Merge is on offer.
    pub fn dirs(&self) -> bool {
        let dir = |s: &Option<StatReply>| s.as_ref().is_some_and(|s| s.kind == Kind::Dir);
        dir(&self.src_stat) && dir(&self.dest_stat)
    }

    pub fn choices(&self) -> Vec<Resolution> {
        let mut v = vec![Resolution::Replace, Resolution::Skip, Resolution::KeepBoth];
        if self.dirs() {
            v.push(Resolution::Merge);
        }
        v
    }

    /// The answer to send, if `choice` is on offer.
    pub fn resolve(&self, choice: Resolution) -> Option<Request> {
        self.choices()
            .contains(&choice)
            .then_some(Request::JobControl {
                id: self.id,
                action: JobAction::Resolve {
                    choice,
                    apply_all: self.apply_all,
                },
            })
    }

    /// A typed key: `r` `s` `k` `m` answer, `a` toggles apply-to-all.
    pub fn key(&mut self, c: &str) -> Option<Request> {
        if c.eq_ignore_ascii_case("a") {
            self.apply_all = !self.apply_all;
            return None;
        }
        self.resolve(resolution_key(c)?)
    }

    pub fn step(&mut self, delta: isize) {
        let c = self.choices();
        let at = c.iter().position(|&r| r == self.pick).unwrap_or(1);
        let to = at.saturating_add_signed(delta).min(c.len() - 1);
        self.pick = c[to];
    }
}

/// The dialog's letter for each answer.
pub fn resolution_key(c: &str) -> Option<Resolution> {
    Some(match c.to_ascii_lowercase().as_str() {
        "r" => Resolution::Replace,
        "s" => Resolution::Skip,
        "k" => Resolution::KeepBoth,
        "m" => Resolution::Merge,
        _ => return None,
    })
}

pub fn resolution_label(r: Resolution) -> &'static str {
    match r {
        Resolution::Replace => "replace",
        Resolution::Skip => "skip",
        Resolution::KeepBoth => "keep both",
        Resolution::Merge => "merge",
    }
}

/// The permanent-delete confirmation. Nothing is deleted unless the user
/// moves to "delete" and presses Enter (or clicks it): the pick starts on
/// cancel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    pub paths: Vec<Vec<u8>>,
    /// Display names, in the same order.
    pub names: Vec<String>,
    /// Whether "delete" is highlighted rather than "cancel".
    pub delete: bool,
    /// Empty trash: every item in the trash, named by where it came from.
    pub emptying: bool,
}

impl Confirm {
    /// How many names the prompt spells out.
    const SHOWN: usize = 3;

    pub fn new(paths: Vec<Vec<u8>>, names: Vec<String>) -> Self {
        Self {
            paths,
            names,
            delete: false,
            emptying: false,
        }
    }

    /// The trash's contents, to be deleted for good: the same job as a
    /// permanent delete, asked for with the trash's words.
    pub fn emptying(paths: Vec<Vec<u8>>, names: Vec<String>) -> Self {
        Self {
            emptying: true,
            ..Self::new(paths, names)
        }
    }

    pub fn headline(&self) -> String {
        match (self.emptying, self.paths.len()) {
            (true, 1) => "Empty the trash? 1 item is deleted for good.".to_owned(),
            (true, n) => format!("Empty the trash? {n} items are deleted for good."),
            (false, 1) => "Delete 1 item permanently?".to_owned(),
            (false, n) => format!("Delete {n} items permanently?"),
        }
    }

    /// The first names, and how many more.
    pub fn listing(&self) -> String {
        let shown: Vec<&str> = self
            .names
            .iter()
            .take(Self::SHOWN)
            .map(String::as_str)
            .collect();
        let rest = self.names.len().saturating_sub(Self::SHOWN);
        if rest == 0 {
            shown.join(", ")
        } else {
            format!("{} and {rest} more", shown.join(", "))
        }
    }

    pub fn toggle(&mut self) {
        self.delete = !self.delete;
    }

    /// Enter: the delete job only if "delete" is highlighted.
    pub fn enter(&self) -> Option<JobSpec> {
        self.delete.then(|| self.job())
    }

    /// The job itself, for a click on "delete".
    pub fn job(&self) -> JobSpec {
        JobSpec::Delete {
            paths: self.paths.clone(),
            on_conflict: ConflictPolicy::Fail,
        }
    }
}

/// What an inline name is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameFor {
    /// Rename the entry at `path`, whose name is `old`.
    Rename {
        path: Vec<u8>,
        old: Vec<u8>,
    },
    Folder,
    File,
}

/// Inline name entry: a row's name while renaming, or the name of a new
/// folder or file in the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEntry {
    pub what: NameFor,
    /// The folder the name goes in.
    pub dir: Vec<u8>,
    pub line: LineEdit,
    /// Why the last Enter was refused.
    pub error: Option<&'static str>,
}

impl NameEntry {
    /// Rename `path`: the line starts with its current name.
    pub fn rename(path: Vec<u8>) -> Option<Self> {
        let (dir, old) = split_parent(&path)?;
        Some(Self {
            line: LineEdit::new(String::from_utf8_lossy(&old).into_owned()),
            what: NameFor::Rename { path, old },
            dir,
            error: None,
        })
    }

    pub fn create(dir: Vec<u8>, folder: bool) -> Self {
        Self {
            what: if folder {
                NameFor::Folder
            } else {
                NameFor::File
            },
            dir,
            line: LineEdit::default(),
            error: None,
        }
    }

    pub fn edit(&mut self, e: Edit) {
        self.line.apply(e);
        self.error = None;
    }

    /// Enter. `Ok(None)`: nothing to do (a rename to the same name).
    /// `Ok(Some)`: the job, and the new entry's name to select. `Err`: the
    /// name is refused and the entry stays open with the reason.
    pub fn submit(&mut self) -> Result<Option<(JobSpec, Vec<u8>)>, &'static str> {
        let name = validate_name(self.line.text()).inspect_err(|e| self.error = Some(e))?;
        let on_conflict = ConflictPolicy::Ask;
        let spec = match &self.what {
            NameFor::Rename { old, .. } if *old == name => return Ok(None),
            NameFor::Rename { path, .. } => JobSpec::Rename {
                path: path.clone(),
                new_name: name.clone(),
                on_conflict,
            },
            NameFor::Folder => JobSpec::Mkdir {
                path: join(&self.dir, &name),
                on_conflict,
            },
            NameFor::File => JobSpec::CreateFile {
                path: join(&self.dir, &name),
                on_conflict,
            },
        };
        Ok(Some((spec, name)))
    }
}

/// A name that can be one path component: not empty, no `/`, no NUL, not
/// `.` or `..`.
pub fn validate_name(s: &str) -> Result<Vec<u8>, &'static str> {
    match s {
        "" => Err("name is empty"),
        "." | ".." => Err("name cannot be . or .."),
        s if s.contains('/') => Err("name cannot contain /"),
        s if s.contains('\0') => Err("name cannot contain NUL"),
        s => Ok(s.as_bytes().to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(src: &str) -> JobSpec {
        JobSpec::Copy {
            srcs: vec![src.as_bytes().to_vec()],
            dest: b"/d".to_vec(),
            on_conflict: ConflictPolicy::Ask,
        }
    }

    fn state(id: JobId, state: JobStatus) -> Reply {
        Reply::JobState { id, state }
    }

    fn progress(id: JobId, done: u64, total: u64) -> Reply {
        Reply::JobProgress {
            id,
            bytes_done: done,
            bytes_total: total,
            files_done: 0,
            files_total: 1,
            files_skipped: 0,
            current: b"/a/big".to_vec(),
        }
    }

    #[test]
    fn submissions_wait_for_acceptance_so_ids_match_kinds() {
        let mut t = Tray::default();
        let now = Instant::now();
        assert_eq!(t.submit(copy("/a")), Some(Request::Job(copy("/a"))));
        let trash = JobSpec::Trash {
            paths: vec![b"/x".to_vec(), b"/y".to_vec()],
            on_conflict: ConflictPolicy::Fail,
        };
        // Held back until the copy is accepted.
        assert_eq!(t.submit(trash.clone()), None);
        // The broadcast can beat the acceptance.
        t.on_reply(&state(7, JobStatus::Queued), now);
        assert_eq!(t.get(7).unwrap().kind, JobKind::Other);
        assert_eq!(
            t.on_reply(&Reply::JobAccepted { id: 7 }, now),
            TrayEvent::Send(Request::Job(trash))
        );
        assert_eq!(t.get(7).unwrap().kind, JobKind::Copy);
        t.on_reply(&Reply::JobAccepted { id: 8 }, now);
        let j = t.get(8).unwrap();
        assert_eq!(
            (j.kind, j.count, j.subject.as_slice()),
            (JobKind::Trash, 2, &b"/x"[..])
        );
        // Nothing in flight: the next goes straight out.
        assert!(t.submit(copy("/b")).is_some());
    }

    #[test]
    fn tray_lifecycle_lingers_done_and_keeps_failures() {
        let mut t = Tray::default();
        let t0 = Instant::now();
        t.submit(copy("/a"));
        t.on_reply(&Reply::JobAccepted { id: 1 }, t0);
        t.submit(copy("/b"));
        t.on_reply(&Reply::JobAccepted { id: 2 }, t0);
        t.on_reply(&state(1, JobStatus::Running), t0);
        t.on_reply(&progress(1, 25, 100), t0 + Duration::from_secs(1));
        assert_eq!(t.live(), 2);
        let j = t.get(1).unwrap();
        assert_eq!(j.fraction(), Some(0.25));
        // 25 bytes in 2 s: 75 more take 6 s.
        assert_eq!(
            j.eta(t0 + Duration::from_secs(2)),
            Some(Duration::from_secs(6))
        );
        assert_eq!(
            t.toggle_pause(1),
            Some(Request::JobControl {
                id: 1,
                action: JobAction::Pause
            })
        );
        t.on_reply(&state(1, JobStatus::Paused), t0);
        assert_eq!(
            t.toggle_pause(1),
            Some(Request::JobControl {
                id: 1,
                action: JobAction::Resume
            })
        );
        assert_eq!(t.get(1).unwrap().eta(t0), None);

        let end = t0 + Duration::from_secs(3);
        assert!(
            matches!(t.on_reply(&state(1, JobStatus::Done), end), TrayEvent::Ended(j) if j.id == 1)
        );
        let failed = JobStatus::Failed {
            errno: 28,
            msg: "no space".into(),
        };
        assert!(matches!(t.on_reply(&state(2, failed), end), TrayEvent::Ended(j) if j.id == 2));
        assert_eq!(t.live(), 0);
        assert_eq!(t.cancel(2), None);
        // Still lingering.
        assert!(!t.tick(end + LINGER / 2));
        assert_eq!(t.jobs.len(), 2);
        // The done job clears; the failure waits for dismissal.
        assert!(t.tick(end + LINGER));
        assert_eq!(t.jobs.iter().map(|j| j.id).collect::<Vec<_>>(), [2]);
        assert!(t.gone.is_empty());
        t.dismiss(2);
        assert!(t.jobs.is_empty());
        // The tray folds away showing what it last held.
        assert_eq!(t.gone.iter().map(|j| j.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn live_jobs_are_not_dismissed_and_unknown_ids_are_undo_while_undoing() {
        let mut t = Tray::default();
        let now = Instant::now();
        t.on_reply(&state(3, JobStatus::Running), now);
        t.dismiss(3);
        assert_eq!(t.jobs.len(), 1);
        assert_eq!(
            t.cancel(3),
            Some(Request::JobControl {
                id: 3,
                action: JobAction::Cancel
            })
        );
        assert_eq!(t.undo(), Request::Undo);
        t.on_reply(&state(4, JobStatus::Queued), now);
        assert_eq!(t.get(4).unwrap().kind, JobKind::Undo);
        assert_eq!(t.get(4).unwrap().undoes, None, "nothing of ours to undo");
        t.on_reply(&state(5, JobStatus::Queued), now);
        assert_eq!(t.get(5).unwrap().kind, JobKind::Other);
        let refused = Reply::UndoResult {
            ok: false,
            reason: Some("target changed since the operation".into()),
        };
        assert_eq!(
            t.on_reply(&refused, now),
            TrayEvent::Undone {
                ok: false,
                reason: Some("target changed since the operation".into()),
                of: None,
            }
        );
    }

    #[test]
    fn undo_result_names_the_job_it_reversed_after_its_states_arrive() {
        let mut t = Tray::default();
        let now = Instant::now();
        t.submit(JobSpec::Trash {
            paths: vec![b"/w/Reports".to_vec()],
            on_conflict: ConflictPolicy::Fail,
        });
        t.on_reply(&Reply::JobAccepted { id: 1 }, now);
        t.on_reply(
            &Reply::Journaled {
                id: 1,
                undoable: true,
            },
            now,
        );
        t.on_reply(&state(1, JobStatus::Done), now);
        assert_eq!(t.undo(), Request::Undo);
        t.on_reply(&state(2, JobStatus::Running), now);
        t.on_reply(&state(2, JobStatus::Done), now);
        match t.on_reply(
            &Reply::UndoResult {
                ok: true,
                reason: None,
            },
            now,
        ) {
            TrayEvent::Undone {
                ok: true,
                of: Some(j),
                ..
            } => {
                assert_eq!(
                    (j.kind, j.subject.as_slice()),
                    (JobKind::Trash, &b"/w/Reports"[..])
                );
            }
            other => panic!("expected the trash named, got {other:?}"),
        }
    }

    #[test]
    fn only_a_job_the_journal_took_as_undoable_is_offered() {
        let mut t = Tray::default();
        let now = Instant::now();
        // A rename that replaced a file: journaled, but not undoable.
        t.submit(JobSpec::Copy {
            srcs: vec![b"/w/a".to_vec()],
            dest: b"/x".to_vec(),
            on_conflict: ConflictPolicy::Replace,
        });
        t.on_reply(&Reply::JobAccepted { id: 1 }, now);
        t.on_reply(
            &Reply::Journaled {
                id: 1,
                undoable: false,
            },
            now,
        );
        t.on_reply(&state(1, JobStatus::Done), now);
        assert_eq!(t.undo(), Request::Undo);
        assert_eq!(t.get(1).unwrap().journaled, Some(false));
        let undone = Reply::UndoResult {
            ok: true,
            reason: None,
        };
        assert!(matches!(
            t.on_reply(&undone, now),
            TrayEvent::Undone { of: None, .. }
        ));
        // A job the journal never heard of (nothing written) is not offered.
        t.submit(JobSpec::Mkdir {
            path: b"/w/d".to_vec(),
            on_conflict: ConflictPolicy::Fail,
        });
        t.on_reply(&Reply::JobAccepted { id: 2 }, now);
        t.on_reply(&state(2, JobStatus::Done), now);
        t.undo();
        assert!(matches!(
            t.on_reply(&undone, now),
            TrayEvent::Undone { of: None, .. }
        ));
    }

    #[test]
    fn another_clients_undoable_entry_withdraws_our_offer() {
        let mut t = Tray::default();
        let now = Instant::now();
        t.submit(JobSpec::Trash {
            paths: vec![b"/w/a".to_vec()],
            on_conflict: ConflictPolicy::Fail,
        });
        t.on_reply(&Reply::JobAccepted { id: 1 }, now);
        t.on_reply(
            &Reply::Journaled {
                id: 1,
                undoable: true,
            },
            now,
        );
        t.on_reply(&state(1, JobStatus::Done), now);
        assert!(t.last_done.is_some());
        // The CLI moves something: the newest undoable entry is theirs.
        assert_eq!(
            t.on_reply(
                &Reply::Journaled {
                    id: 9,
                    undoable: true
                },
                now
            ),
            TrayEvent::Journaled
        );
        assert!(t.last_done.is_none());
        t.on_reply(&state(9, JobStatus::Done), now);
        assert!(t.last_done.is_none(), "a foreign job is never offered");
        assert_eq!(t.undo(), Request::Undo);
        assert!(matches!(
            t.on_reply(
                &Reply::UndoResult {
                    ok: true,
                    reason: None
                },
                now
            ),
            TrayEvent::Undone { of: None, .. }
        ));
    }

    #[test]
    fn an_undo_takes_the_subject_of_our_last_finished_job() {
        let mut t = Tray::default();
        let now = Instant::now();
        let mv = JobSpec::Move {
            srcs: vec![b"/w/a.txt".to_vec(), b"/w/b".to_vec()],
            dest: b"/x".to_vec(),
            on_conflict: ConflictPolicy::Ask,
        };
        t.submit(mv);
        t.on_reply(&Reply::JobAccepted { id: 1 }, now);
        t.on_reply(
            &Reply::Journaled {
                id: 1,
                undoable: true,
            },
            now,
        );
        t.on_reply(&state(1, JobStatus::Done), now);
        // A permanent delete after it is not what undo reverses.
        t.submit(JobSpec::Delete {
            paths: vec![b"/w/c".to_vec()],
            on_conflict: ConflictPolicy::Fail,
        });
        t.on_reply(&Reply::JobAccepted { id: 2 }, now);
        t.on_reply(
            &Reply::Journaled {
                id: 2,
                undoable: false,
            },
            now,
        );
        t.on_reply(&state(2, JobStatus::Done), now);
        assert_eq!(t.undo(), Request::Undo);
        t.on_reply(&state(3, JobStatus::Running), now);
        let u = t.get(3).unwrap();
        assert_eq!(
            (u.kind, u.undoes, u.count, u.subject.as_slice()),
            (JobKind::Undo, Some(JobKind::Move), 2, &b"/w/a.txt"[..])
        );
        // Undone once: a second undo does not claim the same job.
        t.on_reply(&state(3, JobStatus::Done), now);
        t.undo();
        t.on_reply(&state(4, JobStatus::Running), now);
        let u = t.get(4).unwrap();
        assert_eq!((u.kind, u.undoes, u.count), (JobKind::Undo, None, 0));
    }

    fn stat(path: &str, kind: Kind) -> StatReply {
        StatReply {
            path: path.as_bytes().to_vec(),
            kind,
            size: 3,
            mtime_ns: 0,
            inode: 1,
        }
    }

    #[test]
    fn conflict_keys_map_to_resolutions() {
        let mut t = Tray::default();
        let ev = t.on_reply(
            &state(
                9,
                JobStatus::Conflict {
                    src: b"/a/f".to_vec(),
                    dest: b"/b/f".to_vec(),
                },
            ),
            Instant::now(),
        );
        let TrayEvent::Conflict { id, src, dest } = ev else {
            panic!("no conflict event")
        };
        let mut c = Conflict::new(id, src, dest);
        let answer = |choice, apply_all| {
            Some(Request::JobControl {
                id: 9,
                action: JobAction::Resolve { choice, apply_all },
            })
        };
        assert_eq!(c.pick, Resolution::Skip);
        assert_eq!(c.key("r"), answer(Resolution::Replace, false));
        assert_eq!(c.key("s"), answer(Resolution::Skip, false));
        assert_eq!(c.key("k"), answer(Resolution::KeepBoth, false));
        // Files cannot merge.
        c.on_stat(&stat("/a/f", Kind::File));
        c.on_stat(&stat("/b/f", Kind::File));
        assert_eq!(c.key("m"), None);
        assert_eq!(c.key("a"), None);
        assert!(c.apply_all);
        assert_eq!(c.key("R"), answer(Resolution::Replace, true));
        assert_eq!(c.key("x"), None);
        // Two folders can.
        c.on_stat(&stat("/a/f", Kind::Dir));
        c.on_stat(&stat("/b/f", Kind::Dir));
        assert_eq!(c.key("m"), answer(Resolution::Merge, true));
        c.step(10);
        assert_eq!(c.pick, Resolution::Merge);
        c.step(-10);
        assert_eq!(c.pick, Resolution::Replace);
        assert_eq!(
            c.stats()[1],
            Request::Stat {
                path: b"/b/f".to_vec()
            }
        );
    }

    #[test]
    fn delete_confirm_defaults_to_cancel() {
        let names: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
        let paths = names
            .iter()
            .map(|n| format!("/w/{n}").into_bytes())
            .collect();
        let mut c = Confirm::new(paths, names);
        assert_eq!(c.headline(), "Delete 5 items permanently?");
        assert_eq!(c.listing(), "a, b, c and 2 more");
        // Enter straight away cancels.
        assert_eq!(c.enter(), None);
        c.toggle();
        assert!(matches!(c.enter(), Some(JobSpec::Delete { paths, .. }) if paths.len() == 5));
        c.toggle();
        assert_eq!(c.enter(), None);
        let one = Confirm::new(vec![b"/w/x".to_vec()], vec!["x".into()]);
        assert_eq!(
            (one.headline().as_str(), one.listing().as_str()),
            ("Delete 1 item permanently?", "x")
        );
    }

    #[test]
    fn names_are_validated() {
        assert_eq!(validate_name("ok.txt"), Ok(b"ok.txt".to_vec()));
        assert_eq!(validate_name(" spaced "), Ok(b" spaced ".to_vec()));
        assert!(validate_name("").is_err());
        assert!(validate_name("a/b").is_err());
        assert!(validate_name(".").is_err());
        assert!(validate_name("..").is_err());
        assert!(validate_name("nul\0").is_err());
    }

    #[test]
    fn rename_and_create_build_their_jobs() {
        let mut r = NameEntry::rename(b"/w/old.txt".to_vec()).unwrap();
        assert_eq!(r.line.text(), "old.txt");
        // Unchanged: nothing to do.
        assert_eq!(r.submit(), Ok(None));
        r.edit(Edit::Home);
        r.edit(Edit::Insert("x/".into()));
        assert_eq!(r.submit(), Err("name cannot contain /"));
        assert_eq!(r.error, Some("name cannot contain /"));
        // The caret sits after "x/": drop the slash.
        r.edit(Edit::Backspace);
        assert_eq!(r.error, None);
        assert_eq!(
            r.submit(),
            Ok(Some((
                JobSpec::Rename {
                    path: b"/w/old.txt".to_vec(),
                    new_name: b"xold.txt".to_vec(),
                    on_conflict: ConflictPolicy::Ask,
                },
                b"xold.txt".to_vec()
            )))
        );
        let mut n = NameEntry::create(b"/w".to_vec(), true);
        assert_eq!(n.submit(), Err("name is empty"));
        n.edit(Edit::Insert("new".into()));
        assert_eq!(
            n.submit(),
            Ok(Some((
                JobSpec::Mkdir {
                    path: b"/w/new".to_vec(),
                    on_conflict: ConflictPolicy::Ask
                },
                b"new".to_vec()
            )))
        );
        let mut f = NameEntry::create(b"/".to_vec(), false);
        f.edit(Edit::Insert("f".into()));
        assert!(
            matches!(f.submit(), Ok(Some((JobSpec::CreateFile { path, .. }, _))) if path == b"/f")
        );
    }

    #[test]
    fn a_drive_job_is_a_tray_row_that_waits_and_cancels_without_undo() {
        let mut t = Tray::default();
        let now = std::time::Instant::now();
        let spec = JobSpec::Drive {
            id: "/org/freedesktop/UDisks2/block_devices/sdb1".into(),
            op: DriveOp::Eject,
        };
        assert!(t.submit(spec).is_some());
        t.on_reply(&Reply::JobAccepted { id: 5 }, now);
        let j = t.get(5).expect("row");
        assert_eq!(j.kind, JobKind::Eject);
        assert_eq!(j.subject, b"/org/freedesktop/UDisks2/block_devices/sdb1");
        t.on_reply(&state(5, JobStatus::Waiting { jobs: 2 }), now);
        let waiting = t.get(5).expect("row");
        assert!(waiting.live());
        assert!(t.cancel(5).is_some(), "a waiting eject can be cancelled");
        assert!(t.toggle_pause(5).is_none(), "and has nothing to pause");
        // Done with nothing journaled: no undo is offered for it.
        let ended = t.on_reply(&state(5, JobStatus::Done), now);
        assert!(matches!(ended, TrayEvent::Ended(j) if j.journaled.is_none()));
        assert!(!reversible(t.get(5).expect("row")));
    }
}
