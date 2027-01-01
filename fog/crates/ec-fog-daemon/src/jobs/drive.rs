// SPDX-License-Identifier: AGPL-3.0-only

//! Drive jobs (FOG §Mounts, §File operations/Queue): mount, unmount and eject
//! are jobs on the queue, so they show in the tray and can be cancelled while
//! they wait. They are never journaled, so they have no undo.
//!
//! An unmount or eject waits, with [`JobStatus::Waiting`], until no other job
//! touches its drive, then makes its calls. Cancelling it while it waits
//! leaves those jobs running. udisks2 is reached only through
//! [`DriveBackend`], so the waiting, refusal and cancel rules run against a
//! fake in tests.

use ec_fog_proto::{DriveFailure, DriveOp, JobId, JobStatus, Reply};
use rustix::io::Errno;
use std::sync::PoisonError;

use super::gate::Touch;
use super::{Ctl, Inner};
use crate::drives::Scope;
use crate::ops;

/// The udisks2 side of a drive job. Both calls block: they run on a job
/// worker, never on the reactor.
pub trait DriveBackend: Send + Sync {
    /// The drive `id` as it is now: what `op` would touch. Read-only.
    fn scope(&self, id: &str, op: DriveOp) -> Result<Scope, DriveFailure>;
    /// Make the calls for `op` on `id`. `Some` is where a mount landed.
    fn run(&self, id: &str, op: DriveOp) -> Result<Option<Vec<u8>>, DriveFailure>;
}

/// No drive source: every drive job fails as unavailable. The queue uses it
/// when it is given no backend, so a drive job never reaches a bus unasked.
pub(crate) struct NoDrives;

impl DriveBackend for NoDrives {
    fn scope(&self, _: &str, _: DriveOp) -> Result<Scope, DriveFailure> {
        Err(DriveFailure::Unavailable)
    }

    fn run(&self, _: &str, _: DriveOp) -> Result<Option<Vec<u8>>, DriveFailure> {
        Err(DriveFailure::Unavailable)
    }
}

/// How a drive job ended without its operation succeeding.
pub(crate) enum End {
    Cancelled,
    Failed(DriveFailure),
}

/// What a drive job touches, by the devices of its drive's mount points.
pub(crate) fn touch(scope: &Scope, op: DriveOp) -> Touch {
    let devs = scope
        .mounts
        .iter()
        .filter_map(|m| super::gate::dev_of(&ops::path_of(m)))
        .collect();
    Touch::new(
        devs,
        Some(scope.drive.clone()),
        matches!(op, DriveOp::Eject | DriveOp::Unmount),
    )
}

/// Run a drive job: read the drive as it is now, wait until no other job
/// touches it, then make the calls. A cancel is honoured while waiting; once
/// the calls start they run to their end.
pub(crate) fn run(
    inner: &Inner,
    jid: JobId,
    ctl: &Ctl,
    backend: &dyn DriveBackend,
    id: &str,
    op: DriveOp,
) -> Result<Option<Vec<u8>>, End> {
    let scope = backend.scope(id, op).map_err(End::Failed)?;
    let devs = touch(&scope, op).devs;
    inner.gate().set_devs(jid, devs);
    // A mount never waits: an eject admitted after it waits for it, on the
    // same lane.
    if matches!(op, DriveOp::Eject | DriveOp::Unmount) {
        wait(inner, jid, ctl)?;
    } else if ctl.lock().cancel {
        return Err(End::Cancelled);
    }
    inner.emit(Reply::JobState {
        id: jid,
        state: JobStatus::Running,
    });
    backend.run(id, op).map_err(End::Failed)
}

/// Block until no other job touches `jid`, saying how many it waits for.
fn wait(inner: &Inner, jid: JobId, ctl: &Ctl) -> Result<(), End> {
    let mut gate = inner.gate();
    let mut shown = None;
    loop {
        // Checked under the gate's lock: `Inner::wake` takes that lock after
        // a cancel is set, so the wake-up cannot be missed.
        if ctl.lock().cancel {
            return Err(End::Cancelled);
        }
        let n = gate.waiting_on(jid);
        if n == 0 {
            return Ok(());
        }
        if shown != Some(n) {
            shown = Some(n);
            inner.emit(Reply::JobState {
                id: jid,
                state: JobStatus::Waiting { jobs: n },
            });
        }
        gate = inner
            .gate_cv
            .wait(gate)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// The end of a drive job: its result to every client (`DriveDone` or
/// `DriveFailed`), then its end state. Nothing is journaled.
pub(crate) fn finish(
    inner: &Inner,
    jid: JobId,
    id: &str,
    op: DriveOp,
    res: Result<Option<Vec<u8>>, End>,
) {
    let state = match res {
        Ok(mount_point) => {
            inner.emit(Reply::DriveDone {
                id: id.to_owned(),
                op,
                mount_point,
            });
            JobStatus::Done
        }
        Err(End::Cancelled) => {
            inner.emit(Reply::DriveFailed {
                id: id.to_owned(),
                op,
                reason: DriveFailure::Cancelled,
            });
            JobStatus::Cancelled
        }
        Err(End::Failed(reason)) => {
            let (errno, msg) = describe(&reason);
            inner.emit(Reply::DriveFailed {
                id: id.to_owned(),
                op,
                reason,
            });
            JobStatus::Failed { errno, msg }
        }
    };
    inner.emit(Reply::JobState { id: jid, state });
}

/// The errno and the plain words a failed drive job ends with.
fn describe(r: &DriveFailure) -> (i32, String) {
    let (e, msg) = match r {
        DriveFailure::NotListed => (Errno::NODEV, "the drive is no longer there".to_owned()),
        DriveFailure::NotMounted => (Errno::INVAL, "it is not mounted".to_owned()),
        DriveFailure::NotSupported => (Errno::OPNOTSUPP, "it cannot be ejected".to_owned()),
        DriveFailure::Unavailable => (
            Errno::NOTCONN,
            "the drive service is not running".to_owned(),
        ),
        DriveFailure::NotAuthorized => (Errno::PERM, "an administrator has to allow it".to_owned()),
        DriveFailure::Ejecting => (Errno::BUSY, EJECTING.to_owned()),
        DriveFailure::Cancelled => (Errno::CANCELED, "cancelled".to_owned()),
        DriveFailure::Failed { msg } => (Errno::IO, msg.clone()),
    };
    (e.raw_os_error(), msg)
}

/// Said to a job refused because its drive is being ejected.
pub(crate) const EJECTING: &str =
    "the drive is being ejected; it takes no new jobs until it is safe to remove";
