// SPDX-License-Identifier: AGPL-3.0-only

//! Removable drives (FOG §Filesystem backend, Mounts): the pure decisions
//! over a udisks2 object-manager snapshot. Nothing here touches D-Bus.
//! [`crate::udisks`] converts `GetManagedObjects` into a [`Managed`], asks
//! [`list`] for the sidebar, and runs the [`Call`]s that [`plan`] returns.
//!
//! Fail-closed: an operation runs only on an `id` that [`list`] offers in
//! the same snapshot, and only when the filesystem's state allows it.

use std::collections::BTreeMap;

use ec_fog_proto::{Drive, DriveFailure, DriveOp, MAX_DRIVES};

pub const BLOCK: &str = "org.freedesktop.UDisks2.Block";
pub const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
pub const DRIVE: &str = "org.freedesktop.UDisks2.Drive";

/// Longest udisks2 error text kept in [`DriveFailure::Failed`].
const MSG_MAX: usize = 256;

/// Properties of one interface, by name.
pub type Props = BTreeMap<String, Prop>;
/// Interfaces of one object, by name.
pub type Interfaces = BTreeMap<String, Props>;
/// `GetManagedObjects`: object path to its interfaces.
pub type Managed = BTreeMap<String, Interfaces>;

/// The property types this module reads. The D-Bus adapter converts each
/// wire value into the variant its name calls for; others are dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prop {
    Bool(bool),
    U64(u64),
    /// `s`, and `o` for object paths.
    Str(String),
    /// `ay`: a NUL-terminated byte string, such as a device node.
    Bytes(Vec<u8>),
    /// `aay`: `Filesystem.MountPoints`, each NUL-terminated.
    ByteArrays(Vec<Vec<u8>>),
}

fn prop<'a>(m: &'a Managed, obj: &str, iface: &str, name: &str) -> Option<&'a Prop> {
    m.get(obj)?.get(iface)?.get(name)
}

fn has(m: &Managed, obj: &str, iface: &str) -> bool {
    m.get(obj).is_some_and(|i| i.contains_key(iface))
}

fn flag(m: &Managed, obj: &str, iface: &str, name: &str) -> bool {
    matches!(prop(m, obj, iface, name), Some(Prop::Bool(true)))
}

fn text<'a>(m: &'a Managed, obj: &str, iface: &str, name: &str) -> Option<&'a str> {
    match prop(m, obj, iface, name) {
        Some(Prop::Str(s)) => Some(s),
        _ => None,
    }
}

fn num(m: &Managed, obj: &str, iface: &str, name: &str) -> Option<u64> {
    match prop(m, obj, iface, name) {
        Some(Prop::U64(n)) => Some(*n),
        _ => None,
    }
}

/// `bytes` without its trailing NULs (udisks2 sends C strings as `ay`).
fn trim_nul(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    &bytes[..end]
}

/// The current mount points of `obj`, empty entries dropped.
fn mounts(m: &Managed, obj: &str) -> Vec<Vec<u8>> {
    match prop(m, obj, FILESYSTEM, "MountPoints") {
        Some(Prop::ByteArrays(v)) => v
            .iter()
            .map(|p| trim_nul(p))
            .filter(|p| !p.is_empty())
            .map(<[u8]>::to_vec)
            .collect(),
        _ => Vec::new(),
    }
}

/// A removable filesystem in the snapshot, with what the decisions need.
struct Candidate<'a> {
    object: &'a str,
    /// The drive object the block device belongs to.
    drive: &'a str,
    label: String,
    size: u64,
    mounts: Vec<Vec<u8>>,
    ejectable: bool,
    can_power_off: bool,
}

impl Candidate<'_> {
    fn drive(&self) -> Drive {
        Drive {
            id: self.object.to_owned(),
            label: self.label.clone(),
            size: self.size,
            mount_point: self.mounts.first().cloned(),
            ejectable: self.ejectable || self.can_power_off,
        }
    }
}

/// Every removable, user-visible filesystem in `m`, in object-path order.
///
/// A filesystem qualifies when its block device has a `Filesystem`
/// interface, is not `HintIgnore`d or `HintSystem`, and sits on a drive that
/// is removable, media-removable or ejectable. Partitions of such a drive
/// each qualify; a block with no drive (loop devices, device-mapper) does not.
fn candidates(m: &Managed) -> impl Iterator<Item = Candidate<'_>> {
    m.keys()
        .filter_map(|obj| candidate(m, obj))
        .take(MAX_DRIVES)
}

fn candidate<'a>(m: &'a Managed, obj: &'a str) -> Option<Candidate<'a>> {
    if !has(m, obj, BLOCK) || !has(m, obj, FILESYSTEM) {
        return None;
    }
    if flag(m, obj, BLOCK, "HintIgnore") || flag(m, obj, BLOCK, "HintSystem") {
        return None;
    }
    let drive = text(m, obj, BLOCK, "Drive").filter(|d| !d.is_empty() && *d != "/")?;
    if !has(m, drive, DRIVE)
        || !(flag(m, drive, DRIVE, "Removable")
            || flag(m, drive, DRIVE, "MediaRemovable")
            || flag(m, drive, DRIVE, "Ejectable"))
    {
        return None;
    }
    let size = num(m, obj, BLOCK, "Size").filter(|&s| s > 0)?;
    Some(Candidate {
        object: obj,
        drive,
        label: label(m, obj, drive),
        size,
        mounts: mounts(m, obj),
        ejectable: flag(m, drive, DRIVE, "Ejectable"),
        can_power_off: flag(m, drive, DRIVE, "CanPowerOff"),
    })
}

/// The first non-empty of the volume label, the udisks hint name, the
/// drive's model, the device node's name, and the object's own name.
fn label(m: &Managed, obj: &str, drive: &str) -> String {
    let named = [
        text(m, obj, BLOCK, "IdLabel"),
        text(m, obj, BLOCK, "HintName"),
        text(m, drive, DRIVE, "Model"),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty());
    if let Some(s) = named {
        return s.to_owned();
    }
    let node = match prop(m, obj, BLOCK, "Device") {
        Some(Prop::Bytes(b)) => String::from_utf8_lossy(trim_nul(b)).into_owned(),
        _ => String::new(),
    };
    let base = node.rsplit('/').next().unwrap_or_default();
    if !base.is_empty() {
        return base.to_owned();
    }
    obj.rsplit('/').next().unwrap_or(obj).to_owned()
}

/// The sidebar's drives, from `m`.
pub fn list(m: &Managed) -> Vec<Drive> {
    candidates(m).map(|c| c.drive()).collect()
}

/// One udisks2 method to run, by object path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// `org.freedesktop.UDisks2.Filesystem.Mount`.
    Mount(String),
    /// `org.freedesktop.UDisks2.Filesystem.Unmount`.
    Unmount(String),
    /// `org.freedesktop.UDisks2.Drive.Eject`.
    Eject(String),
    /// `org.freedesktop.UDisks2.Drive.PowerOff`.
    PowerOff(String),
}

/// What a [`DriveOp`] runs, in order. An empty `calls` with `mounted_at`
/// set is a mount that is already in place: nothing to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub calls: Vec<Call>,
    pub mounted_at: Option<Vec<u8>>,
}

/// What an operation on a drive touches, in one snapshot: the drive object
/// it belongs to, and every mount point an eject or unmount must wait on
/// (FOG §Mounts). A mount touches no mount point yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    /// The udisks2 `Drive` object of the filesystem.
    pub drive: String,
    pub mounts: Vec<Vec<u8>>,
}

/// The scope of `op` on `id`, refused for the same reasons as [`plan`] (an
/// operation that could not run is not queued behind anything).
pub fn scope(m: &Managed, id: &str, op: DriveOp) -> Result<Scope, DriveFailure> {
    let c = candidates(m)
        .find(|c| c.object == id)
        .ok_or(DriveFailure::NotListed)?;
    let mounts = match op {
        DriveOp::Mount => Vec::new(),
        DriveOp::Unmount if c.mounts.is_empty() => return Err(DriveFailure::NotMounted),
        DriveOp::Unmount => c.mounts.clone(),
        DriveOp::Eject => {
            if !(c.ejectable || c.can_power_off) {
                return Err(DriveFailure::NotSupported);
            }
            // Every partition of the drive, mounted or not: the eject takes
            // them all off.
            m.keys()
                .filter(|o| text(m, o, BLOCK, "Drive") == Some(c.drive) && has(m, o, FILESYSTEM))
                .flat_map(|o| mounts(m, o))
                .collect()
        }
    };
    Ok(Scope {
        drive: c.drive.to_owned(),
        mounts,
    })
}

/// Plan `op` on `id`. `id` must be listed in `m`, else
/// [`DriveFailure::NotListed`]: the client can only name what the daemon
/// offered.
pub fn plan(m: &Managed, id: &str, op: DriveOp) -> Result<Plan, DriveFailure> {
    let c = candidates(m)
        .find(|c| c.object == id)
        .ok_or(DriveFailure::NotListed)?;
    match op {
        DriveOp::Mount => Ok(match c.mounts.first() {
            Some(at) => Plan {
                calls: Vec::new(),
                mounted_at: Some(at.clone()),
            },
            None => Plan {
                calls: vec![Call::Mount(id.to_owned())],
                mounted_at: None,
            },
        }),
        DriveOp::Unmount if c.mounts.is_empty() => Err(DriveFailure::NotMounted),
        DriveOp::Unmount => Ok(Plan {
            calls: vec![Call::Unmount(id.to_owned())],
            mounted_at: None,
        }),
        DriveOp::Eject => {
            if !(c.ejectable || c.can_power_off) {
                return Err(DriveFailure::NotSupported);
            }
            // Every mounted partition of the drive comes off first; the
            // drive itself is then powered off where it can be, else ejected.
            let mut calls: Vec<Call> = m
                .keys()
                .filter(|o| {
                    text(m, o, BLOCK, "Drive") == Some(c.drive)
                        && has(m, o, FILESYSTEM)
                        && !mounts(m, o).is_empty()
                })
                .map(|o| Call::Unmount(o.clone()))
                .collect();
            calls.push(if c.can_power_off {
                Call::PowerOff(c.drive.to_owned())
            } else {
                Call::Eject(c.drive.to_owned())
            });
            Ok(Plan {
                calls,
                mounted_at: None,
            })
        }
    }
}

/// The [`DriveFailure`] for a udisks2 or D-Bus error `name` with text
/// `desc`. polkit refusals are `NotAuthorized*`; a missing service or a
/// dead bus is `Unavailable`; a vanished object is `NotListed`.
pub fn failure(name: &str, desc: &str) -> DriveFailure {
    let last = name.rsplit('.').next().unwrap_or(name);
    if last.starts_with("NotAuthorized") || last == "AccessDenied" {
        DriveFailure::NotAuthorized
    } else if matches!(
        last,
        "ServiceUnknown" | "NoReply" | "Disconnected" | "NameHasNoOwner"
    ) {
        DriveFailure::Unavailable
    } else if matches!(last, "UnknownObject" | "UnknownInterface" | "UnknownMethod") {
        DriveFailure::NotListed
    } else {
        let text = if desc.is_empty() { name } else { desc };
        DriveFailure::Failed {
            msg: truncate(text, MSG_MAX),
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> Prop {
        Prop::Str(v.into())
    }

    fn put(m: &mut Managed, obj: &str, iface: &str, props: &[(&str, Prop)]) {
        let e = m.entry(obj.into()).or_default();
        let p = e.entry(iface.into()).or_default();
        for (k, v) in props {
            p.insert((*k).into(), v.clone());
        }
    }

    const USB: &str = "/org/freedesktop/UDisks2/drives/Stick";
    const STICK: &str = "/org/freedesktop/UDisks2/block_devices/sdb1";
    const DISK: &str = "/org/freedesktop/UDisks2/drives/Nvme";
    const ROOT: &str = "/org/freedesktop/UDisks2/block_devices/nvme0n1p2";

    /// A USB stick with one mounted partition, a system NVMe drive with a
    /// root filesystem, and a loop device.
    fn fake() -> Managed {
        let mut m = Managed::new();
        put(
            &mut m,
            USB,
            DRIVE,
            &[
                ("Removable", Prop::Bool(true)),
                ("Ejectable", Prop::Bool(false)),
                ("CanPowerOff", Prop::Bool(false)),
                ("Model", s("Cruzer Blade ")),
            ],
        );
        put(
            &mut m,
            STICK,
            BLOCK,
            &[
                ("Drive", s(USB)),
                ("Size", Prop::U64(16 << 30)),
                ("IdLabel", s("")),
                ("HintName", s("")),
                ("Device", Prop::Bytes(b"/dev/sdb1\0".to_vec())),
            ],
        );
        put(
            &mut m,
            STICK,
            FILESYSTEM,
            &[(
                "MountPoints",
                Prop::ByteArrays(vec![b"/run/media/u/Photos\0".to_vec(), b"\0".to_vec()]),
            )],
        );
        put(
            &mut m,
            DISK,
            DRIVE,
            &[
                ("Removable", Prop::Bool(false)),
                ("Ejectable", Prop::Bool(false)),
                ("MediaRemovable", Prop::Bool(false)),
                ("CanPowerOff", Prop::Bool(false)),
            ],
        );
        put(
            &mut m,
            ROOT,
            BLOCK,
            &[
                ("Drive", s(DISK)),
                ("Size", Prop::U64(900 << 30)),
                ("IdLabel", s("root")),
            ],
        );
        put(
            &mut m,
            ROOT,
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(vec![b"/\0".to_vec()]))],
        );
        // A loop device: a filesystem with no drive behind it.
        put(
            &mut m,
            "/org/freedesktop/UDisks2/block_devices/loop0",
            BLOCK,
            &[("Drive", s("/")), ("Size", Prop::U64(1 << 20))],
        );
        put(
            &mut m,
            "/org/freedesktop/UDisks2/block_devices/loop0",
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(Vec::new()))],
        );
        m
    }

    #[test]
    fn lists_only_removable_filesystems() {
        let got = list(&fake());
        assert_eq!(
            got,
            vec![Drive {
                id: STICK.into(),
                label: "Cruzer Blade".into(),
                size: 16 << 30,
                mount_point: Some(b"/run/media/u/Photos".to_vec()),
                ejectable: false,
            }]
        );
    }

    #[test]
    fn hints_and_empty_snapshot_are_skipped() {
        let mut m = fake();
        put(&mut m, STICK, BLOCK, &[("HintSystem", Prop::Bool(true))]);
        assert!(list(&m).is_empty());
        let mut m = fake();
        put(&mut m, STICK, BLOCK, &[("HintIgnore", Prop::Bool(true))]);
        assert!(list(&m).is_empty());
        assert!(list(&Managed::new()).is_empty());
    }

    #[test]
    fn zero_size_and_missing_filesystem_are_skipped() {
        let mut m = fake();
        put(&mut m, STICK, BLOCK, &[("Size", Prop::U64(0))]);
        assert!(list(&m).is_empty());
        let mut m = fake();
        m.get_mut(STICK).unwrap().remove(FILESYSTEM);
        assert!(list(&m).is_empty());
    }

    #[test]
    fn media_removable_or_ejectable_drive_qualifies() {
        let mut m = fake();
        put(
            &mut m,
            USB,
            DRIVE,
            &[
                ("Removable", Prop::Bool(false)),
                ("MediaRemovable", Prop::Bool(true)),
            ],
        );
        assert_eq!(list(&m).len(), 1);
        let mut m = fake();
        put(
            &mut m,
            USB,
            DRIVE,
            &[
                ("Removable", Prop::Bool(false)),
                ("Ejectable", Prop::Bool(true)),
            ],
        );
        assert_eq!(list(&m).len(), 1);
    }

    #[test]
    fn label_falls_back_to_hint_model_then_device() {
        let mut m = fake();
        put(&mut m, STICK, BLOCK, &[("IdLabel", s("  "))]);
        assert_eq!(list(&m)[0].label, "Cruzer Blade");
        put(&mut m, STICK, BLOCK, &[("HintName", s("Backup"))]);
        assert_eq!(list(&m)[0].label, "Backup");
        put(&mut m, USB, DRIVE, &[("Model", s(""))]);
        put(&mut m, STICK, BLOCK, &[("HintName", s(""))]);
        assert_eq!(list(&m)[0].label, "sdb1");
    }

    #[test]
    fn mount_points_drop_empty_entries_and_nul() {
        let mut m = fake();
        put(
            &mut m,
            STICK,
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(vec![b"\0".to_vec()]))],
        );
        assert_eq!(list(&m)[0].mount_point, None);
    }

    #[test]
    fn mount_plans_a_call_only_when_unmounted() {
        let m = fake();
        assert_eq!(
            plan(&m, STICK, DriveOp::Mount),
            Ok(Plan {
                calls: Vec::new(),
                mounted_at: Some(b"/run/media/u/Photos".to_vec()),
            })
        );
        let mut m = fake();
        put(
            &mut m,
            STICK,
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(Vec::new()))],
        );
        assert_eq!(
            plan(&m, STICK, DriveOp::Mount),
            Ok(Plan {
                calls: vec![Call::Mount(STICK.into())],
                mounted_at: None,
            })
        );
    }

    #[test]
    fn unlisted_ids_are_refused_for_every_op() {
        let m = fake();
        for id in [
            DISK,
            ROOT,
            "/org/freedesktop/UDisks2/block_devices/loop0",
            "/nope",
            "",
        ] {
            for op in [DriveOp::Mount, DriveOp::Unmount, DriveOp::Eject] {
                assert_eq!(
                    plan(&m, id, op),
                    Err(DriveFailure::NotListed),
                    "{id} {op:?}"
                );
            }
        }
        assert_eq!(
            plan(&Managed::new(), STICK, DriveOp::Mount),
            Err(DriveFailure::NotListed)
        );
    }

    #[test]
    fn unmount_needs_a_mount() {
        let mut m = fake();
        put(
            &mut m,
            STICK,
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(Vec::new()))],
        );
        assert_eq!(
            plan(&m, STICK, DriveOp::Unmount),
            Err(DriveFailure::NotMounted)
        );
        assert_eq!(
            plan(&fake(), STICK, DriveOp::Unmount),
            Ok(Plan {
                calls: vec![Call::Unmount(STICK.into())],
                mounted_at: None,
            })
        );
    }

    #[test]
    fn eject_unmounts_every_partition_then_powers_off() {
        let part2 = "/org/freedesktop/UDisks2/block_devices/sdb2";
        let mut m = fake();
        put(
            &mut m,
            USB,
            DRIVE,
            &[
                ("Ejectable", Prop::Bool(true)),
                ("CanPowerOff", Prop::Bool(true)),
            ],
        );
        put(
            &mut m,
            part2,
            BLOCK,
            &[("Drive", s(USB)), ("Size", Prop::U64(1 << 30))],
        );
        put(
            &mut m,
            part2,
            FILESYSTEM,
            &[(
                "MountPoints",
                Prop::ByteArrays(vec![b"/run/media/u/Two\0".to_vec()]),
            )],
        );
        assert_eq!(
            plan(&m, STICK, DriveOp::Eject),
            Ok(Plan {
                calls: vec![
                    Call::Unmount(STICK.into()),
                    Call::Unmount(part2.into()),
                    Call::PowerOff(USB.into()),
                ],
                mounted_at: None,
            })
        );
    }

    #[test]
    fn eject_without_power_off_ejects() {
        let mut m = fake();
        put(&mut m, USB, DRIVE, &[("Ejectable", Prop::Bool(true))]);
        put(
            &mut m,
            STICK,
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(Vec::new()))],
        );
        assert_eq!(
            plan(&m, STICK, DriveOp::Eject),
            Ok(Plan {
                calls: vec![Call::Eject(USB.into())],
                mounted_at: None,
            })
        );
    }

    #[test]
    fn eject_refused_when_drive_supports_neither() {
        assert_eq!(
            plan(&fake(), STICK, DriveOp::Eject),
            Err(DriveFailure::NotSupported)
        );
    }

    #[test]
    fn scope_of_an_eject_covers_every_partition() {
        let part2 = "/org/freedesktop/UDisks2/block_devices/sdb2";
        let mut m = fake();
        put(
            &mut m,
            USB,
            DRIVE,
            &[
                ("Ejectable", Prop::Bool(true)),
                ("CanPowerOff", Prop::Bool(true)),
            ],
        );
        put(
            &mut m,
            part2,
            BLOCK,
            &[("Drive", s(USB)), ("Size", Prop::U64(1 << 30))],
        );
        put(
            &mut m,
            part2,
            FILESYSTEM,
            &[(
                "MountPoints",
                Prop::ByteArrays(vec![b"/run/media/u/Two\0".to_vec()]),
            )],
        );
        let got = scope(&m, STICK, DriveOp::Eject).unwrap();
        assert_eq!(got.drive, USB);
        assert_eq!(got.mounts.len(), 2);
        assert!(got.mounts.contains(&b"/run/media/u/Photos".to_vec()));
        assert!(got.mounts.contains(&b"/run/media/u/Two".to_vec()));
        // The root disk is never in a drive's scope.
        assert!(!got.mounts.contains(&b"/".to_vec()));
    }

    #[test]
    fn scope_of_an_unmount_and_a_mount() {
        let m = fake();
        assert_eq!(
            scope(&m, STICK, DriveOp::Unmount),
            Ok(Scope {
                drive: USB.into(),
                mounts: vec![b"/run/media/u/Photos".to_vec()],
            })
        );
        assert_eq!(
            scope(&m, STICK, DriveOp::Mount),
            Ok(Scope {
                drive: USB.into(),
                mounts: Vec::new(),
            })
        );
    }

    #[test]
    fn scope_refuses_what_plan_refuses() {
        let m = fake();
        assert_eq!(
            scope(&m, DISK, DriveOp::Eject),
            Err(DriveFailure::NotListed)
        );
        assert_eq!(
            scope(&m, STICK, DriveOp::Eject),
            Err(DriveFailure::NotSupported)
        );
        let mut m = fake();
        put(
            &mut m,
            STICK,
            FILESYSTEM,
            &[("MountPoints", Prop::ByteArrays(Vec::new()))],
        );
        assert_eq!(
            scope(&m, STICK, DriveOp::Unmount),
            Err(DriveFailure::NotMounted)
        );
        assert_eq!(
            scope(&Managed::new(), STICK, DriveOp::Mount),
            Err(DriveFailure::NotListed)
        );
    }

    #[test]
    fn failure_mapping() {
        let auth = "org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain";
        assert_eq!(failure(auth, "x"), DriveFailure::NotAuthorized);
        assert_eq!(
            failure("org.freedesktop.DBus.Error.AccessDenied", ""),
            DriveFailure::NotAuthorized
        );
        assert_eq!(
            failure("org.freedesktop.DBus.Error.ServiceUnknown", "gone"),
            DriveFailure::Unavailable
        );
        assert_eq!(
            failure("org.freedesktop.DBus.Error.UnknownObject", ""),
            DriveFailure::NotListed
        );
        assert_eq!(
            failure("org.freedesktop.UDisks2.Error.Failed", "device is busy"),
            DriveFailure::Failed {
                msg: "device is busy".into()
            }
        );
        assert_eq!(
            failure("org.freedesktop.UDisks2.Error.Failed", ""),
            DriveFailure::Failed {
                msg: "org.freedesktop.UDisks2.Error.Failed".into()
            }
        );
        let long = "é".repeat(200);
        match failure("x.Y", &long) {
            DriveFailure::Failed { msg } => assert_eq!(msg.len(), MSG_MAX),
            other => panic!("{other:?}"),
        }
    }
}
