// SPDX-License-Identifier: AGPL-3.0-only

//! The admission gate (FOG §File operations/Queue, §Mounts): every job that
//! is queued, running, paused, conflict-blocked or waiting, and what it
//! touches, by device id (`st_dev`) and by drive.
//!
//! A pending unmount or eject refuses every new job that touches its devices
//! or its drive, and waits for every job that already does. [`Gate::admit`]
//! is the check and the registration in one call, made under the queue's
//! lock, so a job cannot slip in between the check and the registration.
//! Nothing here does I/O: the devices are read by [`dev_of`] before the lock
//! is taken.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use ec_fog_proto::JobId;

use crate::ops;

/// What a job touches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Touch {
    /// Device ids of the paths it reads or writes: sorted, without repeats.
    pub devs: Vec<u64>,
    /// The udisks2 `Drive` object, for a drive job.
    pub drive: Option<String>,
    /// An unmount or an eject: it refuses new jobs and waits for old ones.
    pub eject: bool,
}

impl Touch {
    pub fn new(mut devs: Vec<u64>, drive: Option<String>, eject: bool) -> Self {
        devs.sort_unstable();
        devs.dedup();
        Self { devs, drive, eject }
    }

    /// Whether the two jobs are on the same device or the same drive.
    fn meets(&self, other: &Touch) -> bool {
        self.devs
            .iter()
            .any(|d| other.devs.binary_search(d).is_ok())
            || (self.drive.is_some() && self.drive == other.drive)
    }
}

/// The jobs the queue knows about, by id.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    jobs: HashMap<JobId, Touch>,
}

impl Gate {
    /// Register `id` as touching `t`, unless a pending eject or unmount
    /// already touches it: then nothing is registered and `Err` says so.
    pub fn admit(&mut self, id: JobId, t: Touch) -> Result<(), Refused> {
        if self.jobs.values().any(|p| p.eject && p.meets(&t)) {
            return Err(Refused);
        }
        self.jobs.insert(id, t);
        Ok(())
    }

    /// `id` ended: it no longer touches anything.
    pub fn release(&mut self, id: JobId) {
        self.jobs.remove(&id);
    }

    /// Replace what `id` touches by device, once it has re-read its drive.
    pub fn set_devs(&mut self, id: JobId, mut devs: Vec<u64>) {
        if let Some(t) = self.jobs.get_mut(&id) {
            devs.sort_unstable();
            devs.dedup();
            t.devs = devs;
        }
    }

    /// How many other jobs touch `id`: what a waiting eject waits for.
    pub fn waiting_on(&self, id: JobId) -> u32 {
        let Some(me) = self.jobs.get(&id) else {
            return 0;
        };
        self.jobs
            .iter()
            .filter(|(j, t)| **j != id && me.meets(t))
            .count() as u32
    }
}

/// An admission refused because a pending eject or unmount touches the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refused;

/// The device id of `p` with its symlinks followed. A path that does not
/// exist yet is on the device of its nearest existing ancestor. `None` when
/// nothing on the path can be stat'ed.
pub(crate) fn dev_of(p: &Path) -> Option<u64> {
    let mut q = p;
    loop {
        if let Ok(c) = fs::canonicalize(q) {
            return ops::lstat(&c).ok().map(|s| s.st_dev);
        }
        q = q.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(devs: &[u64]) -> Touch {
        Touch::new(devs.to_vec(), None, false)
    }

    fn drive(devs: &[u64], drive: &str, eject: bool) -> Touch {
        Touch::new(devs.to_vec(), Some(drive.into()), eject)
    }

    #[test]
    fn a_pending_eject_refuses_jobs_on_its_devices_only() {
        let mut g = Gate::default();
        g.admit(1, drive(&[7, 8], "/d/usb", true)).unwrap();
        assert_eq!(g.admit(2, file(&[7])), Err(Refused));
        assert_eq!(g.admit(3, file(&[8, 9])), Err(Refused));
        // Another device is not touched by the eject.
        assert!(g.admit(4, file(&[9])).is_ok());
        assert!(g.admit(5, file(&[])).is_ok());
    }

    #[test]
    fn a_pending_eject_refuses_drive_jobs_on_the_same_drive() {
        let mut g = Gate::default();
        g.admit(1, drive(&[7], "/d/usb", true)).unwrap();
        // A mount has no device yet; it is refused by its drive alone.
        assert_eq!(g.admit(2, drive(&[], "/d/usb", false)), Err(Refused));
        assert!(g.admit(3, drive(&[], "/d/other", false)).is_ok());
    }

    #[test]
    fn a_running_job_does_not_refuse_and_is_waited_for() {
        let mut g = Gate::default();
        g.admit(1, file(&[7])).unwrap();
        g.admit(2, file(&[7])).unwrap();
        g.admit(3, drive(&[7], "/d/usb", true)).unwrap();
        // Jobs 1 and 2 touch the eject's device: the eject waits for both.
        assert_eq!(g.waiting_on(3), 2);
        // Nothing waits on the copies, and they do not wait on each other.
        assert_eq!(g.waiting_on(1), 2);
        g.release(1);
        assert_eq!(g.waiting_on(3), 1);
        g.release(2);
        assert_eq!(g.waiting_on(3), 0);
    }

    #[test]
    fn a_mount_in_flight_is_waited_for_by_an_eject() {
        let mut g = Gate::default();
        g.admit(1, drive(&[], "/d/usb", false)).unwrap();
        g.admit(2, drive(&[7], "/d/usb", true)).unwrap();
        assert_eq!(g.waiting_on(2), 1);
    }

    #[test]
    fn refused_jobs_are_not_registered() {
        let mut g = Gate::default();
        g.admit(1, drive(&[7], "/d/usb", true)).unwrap();
        assert!(g.admit(2, file(&[7])).is_err());
        // Nothing waits for job 2, which never existed.
        assert_eq!(g.waiting_on(1), 0);
    }

    #[test]
    fn set_devs_widens_what_the_eject_waits_for() {
        let mut g = Gate::default();
        g.admit(1, drive(&[7], "/d/usb", true)).unwrap();
        g.admit(2, file(&[9])).unwrap();
        assert_eq!(g.waiting_on(1), 0);
        g.set_devs(1, vec![9, 7, 9]);
        assert_eq!(g.waiting_on(1), 1);
        assert_eq!(g.admit(3, file(&[9])), Err(Refused));
    }

    #[test]
    fn dev_of_follows_symlinks_and_climbs_to_existing_ancestors() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let want = dev_of(&real).unwrap();
        assert_eq!(dev_of(&link), Some(want));
        assert_eq!(dev_of(&link.join("not-yet")), Some(want));
        // A different filesystem is a different device.
        let proc = dev_of(Path::new("/proc/self")).unwrap();
        if proc != want {
            assert_ne!(dev_of(&link), Some(proc));
        }
        assert_eq!(dev_of(Path::new("relative/nothing")), None);
    }
}
