// SPDX-License-Identifier: AGPL-3.0-only

//! udisks2 over the system bus (FOG §Filesystem backend, Mounts): the D-Bus
//! half of removable drives. Every decision is in [`crate::drives`]; this
//! module reads `GetManagedObjects`, runs the planned calls, and pushes
//! [`Reply::Drives`] to subscribers when the list changes.
//!
//! Blocking zbus calls: run them on the request pool or the watcher thread,
//! never on the reactor. Without udisks2 or a system bus the list is empty
//! and operations are [`DriveFailure::Unavailable`]; nothing retries in a
//! loop (the watcher pauses [`RETRY`] between attempts).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use ec_fog_proto::{encode, Drive, DriveFailure, DriveOp, Reply};
use tokio::sync::mpsc;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::message::Type;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{DBusError, MatchRule};

use crate::drives::{
    self, Call, Interfaces, Managed, Prop, Props, Scope, BLOCK, DRIVE, FILESYSTEM,
};
use crate::jobs::DriveBackend;
use crate::Daemon;

const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

/// Pause before reconnecting to the bus after it failed or went away.
pub const RETRY: Duration = Duration::from_secs(30);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Sub {
    peer: u64,
    tx: mpsc::Sender<Vec<u8>>,
}

/// Removable drives for one daemon: the system bus connection (absent when
/// the daemon was built without drives), the subscribers, and the list last
/// pushed, so an unchanged list is not sent again.
pub struct Drives {
    enabled: bool,
    conn: Mutex<Option<Connection>>,
    subs: Mutex<Vec<Sub>>,
    last: Mutex<Option<Vec<Drive>>>,
}

impl Drives {
    /// No drives at all: every list is empty and every operation is
    /// [`DriveFailure::Unavailable`]. The default, so a test daemon never
    /// reaches the real system bus.
    pub fn disabled() -> Self {
        Self::new(false)
    }

    /// The system bus, connected on first use.
    pub fn system() -> Self {
        Self::new(true)
    }

    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            conn: Mutex::new(None),
            subs: Mutex::new(Vec::new()),
            last: Mutex::new(None),
        }
    }

    /// The bus connection, connecting if needed. `None` when drives are
    /// disabled or the bus is unreachable.
    fn connection(&self) -> Option<Connection> {
        if !self.enabled {
            return None;
        }
        let mut conn = lock(&self.conn);
        if conn.is_none() {
            match Connection::system() {
                Ok(c) => *conn = Some(c),
                Err(e) => {
                    tracing::debug!(error = %e, "system bus unavailable; no drives");
                    return None;
                }
            }
        }
        conn.clone()
    }

    /// Drop the connection after a transport error, so the next use
    /// reconnects.
    fn note(&self, reason: &DriveFailure) {
        if matches!(reason, DriveFailure::Unavailable) {
            *lock(&self.conn) = None;
        }
    }

    /// A fresh snapshot, with its connection. Blocking.
    fn snapshot(&self) -> Result<(Connection, Managed), DriveFailure> {
        let conn = self.connection().ok_or(DriveFailure::Unavailable)?;
        match self.managed(&conn) {
            Ok(m) => Ok((conn, m)),
            Err(reason) => {
                self.note(&reason);
                Err(reason)
            }
        }
    }

    /// The managed objects of udisks2, reduced to what [`drives`] reads.
    fn managed(&self, conn: &Connection) -> Result<Managed, DriveFailure> {
        let proxy = Proxy::new(conn, SERVICE, ROOT, OBJECT_MANAGER).map_err(|e| failure(&e))?;
        let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> = proxy
            .call("GetManagedObjects", &())
            .map_err(|e| failure(&e))?;
        Ok(convert(objects))
    }

    /// Every removable drive now, or none when udisks2 cannot be reached.
    pub fn list(&self) -> Vec<Drive> {
        let Some(conn) = self.connection() else {
            return Vec::new();
        };
        match self.managed(&conn) {
            Ok(m) => drives::list(&m),
            Err(reason) => {
                tracing::debug!(?reason, "udisks2 listing failed");
                self.note(&reason);
                Vec::new()
            }
        }
    }

    /// Send `peer` the list on every change, from now on.
    pub fn subscribe(&self, peer: u64, tx: mpsc::Sender<Vec<u8>>) {
        let mut subs = lock(&self.subs);
        if !subs.iter().any(|s| s.peer == peer) {
            subs.push(Sub { peer, tx });
        }
    }

    pub fn unsubscribe(&self, peer: u64) {
        lock(&self.subs).retain(|s| s.peer != peer);
    }

    /// Re-list and push to every subscriber if the list changed. Called by
    /// the watcher thread only, so pushes stay in order.
    pub fn refresh(&self) {
        let now = self.list();
        {
            let mut last = lock(&self.last);
            if last.as_ref() == Some(&now) {
                return;
            }
            *last = Some(now.clone());
        }
        let frame = match encode(&Reply::Drives { drives: now }) {
            Ok(f) => f,
            Err(e) => return tracing::warn!(error = %e, "drive list not encodable"),
        };
        for s in lock(&self.subs).iter() {
            // Never blocks. A subscriber whose queue is full misses this
            // change; the next change resends the whole list.
            if let Err(mpsc::error::TrySendError::Full(_)) = s.tx.try_send(frame.clone()) {
                tracing::debug!(peer = s.peer, "drive subscriber lagging; push dropped");
            }
        }
    }
}

/// The [`DriveFailure`] for a D-Bus error from zbus.
fn failure(e: &zbus::Error) -> DriveFailure {
    match e {
        zbus::Error::MethodError(name, desc, _) => {
            drives::failure(name.as_str(), desc.as_deref().unwrap_or(""))
        }
        zbus::Error::FDO(f) => drives::failure(f.name().as_str(), f.description().unwrap_or("")),
        zbus::Error::InputOutput(_) => DriveFailure::Unavailable,
        other => DriveFailure::Failed {
            msg: other.to_string(),
        },
    }
}

impl DriveBackend for Drives {
    /// Read-only: one `GetManagedObjects`, nothing is called.
    fn scope(&self, id: &str, op: DriveOp) -> Result<Scope, DriveFailure> {
        let (_, m) = self.snapshot()?;
        drives::scope(&m, id, op)
    }

    /// Plan `op` on `id` from a fresh snapshot, then make the calls. Blocking.
    fn run(&self, id: &str, op: DriveOp) -> Result<Option<Vec<u8>>, DriveFailure> {
        let (conn, m) = self.snapshot()?;
        let plan = drives::plan(&m, id, op).inspect_err(|r| self.note(r))?;
        let mut mount_point = plan.mounted_at;
        for call in &plan.calls {
            match call_one(&conn, call) {
                Ok(Some(at)) => mount_point = Some(at),
                Ok(None) => {}
                Err(reason) => {
                    self.note(&reason);
                    return Err(reason);
                }
            }
        }
        Ok(mount_point)
    }
}

/// Run one planned call. `Mount` returns where it mounted.
fn call_one(conn: &Connection, call: &Call) -> Result<Option<Vec<u8>>, DriveFailure> {
    let no_options: HashMap<&str, Value<'_>> = HashMap::new();
    let (path, iface, method) = match call {
        Call::Mount(p) => (p, FILESYSTEM, "Mount"),
        Call::Unmount(p) => (p, FILESYSTEM, "Unmount"),
        Call::Eject(p) => (p, DRIVE, "Eject"),
        Call::PowerOff(p) => (p, DRIVE, "PowerOff"),
    };
    let proxy = Proxy::new(conn, SERVICE, path.as_str(), iface).map_err(|e| failure(&e))?;
    if let Call::Mount(_) = call {
        let at: String = proxy.call(method, &no_options).map_err(|e| failure(&e))?;
        return Ok(Some(at.into_bytes()));
    }
    proxy
        .call_method(method, &no_options)
        .map_err(|e| failure(&e))?;
    Ok(None)
}

/// `GetManagedObjects` as [`Managed`]: the three interfaces the decisions
/// read, and only the properties [`prop`] knows.
fn convert(
    objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>,
) -> Managed {
    objects
        .into_iter()
        .map(|(path, ifaces)| {
            let ifaces: Interfaces = ifaces
                .into_iter()
                .filter(|(iface, _)| matches!(iface.as_str(), BLOCK | FILESYSTEM | DRIVE))
                .map(|(iface, props)| {
                    let props: Props = props
                        .into_iter()
                        .filter_map(|(name, v)| prop(&iface, &name, v).map(|p| (name, p)))
                        .collect();
                    (iface, props)
                })
                .collect();
            (path.to_string(), ifaces)
        })
        .collect()
}

/// One wire value as the [`Prop`] its name calls for; `None` for properties
/// this daemon does not read, or values of an unexpected type.
fn prop(iface: &str, name: &str, v: OwnedValue) -> Option<Prop> {
    Some(match (iface, name) {
        (BLOCK, "Size") => Prop::U64(u64::try_from(v).ok()?),
        (BLOCK, "Drive") => Prop::Str(OwnedObjectPath::try_from(v).ok()?.to_string()),
        (BLOCK, "IdLabel" | "HintName") | (DRIVE, "Model") => Prop::Str(String::try_from(v).ok()?),
        (BLOCK, "Device") => Prop::Bytes(Vec::<u8>::try_from(v).ok()?),
        (BLOCK, "HintIgnore" | "HintSystem")
        | (DRIVE, "Removable" | "MediaRemovable" | "Ejectable" | "CanPowerOff") => {
            Prop::Bool(bool::try_from(v).ok()?)
        }
        (FILESYSTEM, "MountPoints") => Prop::ByteArrays(Vec::<Vec<u8>>::try_from(v).ok()?),
        _ => return None,
    })
}

/// Start the watcher thread for `daemon`, when drives are enabled. It
/// refreshes on every udisks2 signal, and reconnects after the bus drops.
pub fn spawn(daemon: &Arc<Daemon>) {
    if !daemon.drives.enabled {
        return;
    }
    let weak = Arc::downgrade(daemon);
    let res = thread::Builder::new()
        .name("fogd-drives".into())
        .spawn(move || run_watch(&weak));
    if let Err(e) = res {
        tracing::warn!(error = %e, "drive watcher not started");
    }
}

fn run_watch(weak: &Weak<Daemon>) {
    loop {
        let Some(d) = weak.upgrade() else { return };
        let iter = d.drives.connection().and_then(|conn| {
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .sender(SERVICE)
                .ok()?
                .build();
            MessageIterator::for_match_rule(rule, &conn, None).ok()
        });
        let Some(iter) = iter else {
            drop(d);
            thread::sleep(RETRY);
            continue;
        };
        d.drives.refresh();
        drop(d);
        for msg in iter {
            if msg.is_err() {
                break;
            }
            let Some(d) = weak.upgrade() else { return };
            d.drives.refresh();
        }
        // The stream ended: the bus went away. Reconnect after a pause.
        if let Some(d) = weak.upgrade() {
            *lock(&d.drives.conn) = None;
        }
        thread::sleep(RETRY);
    }
}
