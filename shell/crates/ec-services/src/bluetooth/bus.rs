// SPDX-License-Identifier: AGPL-3.0-only
//! The one place this service touches the system bus: BlueZ, systemd, and
//! sysfs and rfkill for the radio.
//!
//! [`Bus`] implements [`BlueZ`] over a borrowed blocking connection. Every
//! error leaves as a [`Class`], never a zbus type, so the ladder above cannot
//! depend on the bus and every rung stays testable.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::process::Command as Process;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue};

use super::heal::{AdapterView, BlueZ, Class, DeviceView, Snapshot};
use crate::status::{uncached, BtKind};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";
const UNIT: &str = "bluetooth.service";
const RFKILL: &str = "/dev/rfkill";
const SYSFS_BLUETOOTH: &str = "/sys/class/bluetooth";

/// From `linux/rfkill.h`: `RFKILL_TYPE_BLUETOOTH` and `RFKILL_OP_CHANGE_ALL`.
const RFKILL_TYPE_BLUETOOTH: u8 = 2;
const RFKILL_OP_CHANGE_ALL: u8 = 3;

/// BlueZ's service UUIDs for audio: A2DP source and sink, headset, hands-free.
const AUDIO_SERVICES: [&str; 4] = ["0000110a", "0000110b", "00001108", "0000111e"];

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// The system bus, as the ladder sees it.
pub struct Bus<'a> {
    connection: &'a Connection,
}

impl<'a> Bus<'a> {
    pub fn new(connection: &'a Connection) -> Self {
        Self { connection }
    }

    fn objects(&self) -> Result<Objects, Class> {
        let manager = uncached(self.connection, BLUEZ, "/", OBJECT_MANAGER).ok_or(Class::BusDown)?;
        manager
            .call("GetManagedObjects", &())
            .map_err(|error| classify_error(&error))
    }

    fn device_path(&self, addr: &str) -> Result<OwnedObjectPath, Class> {
        self.objects()?
            .into_iter()
            .find(|(_, interfaces)| {
                interfaces
                    .get(DEVICE)
                    .and_then(|device| string(device, "Address"))
                    .is_some_and(|a| a.eq_ignore_ascii_case(addr))
            })
            .map(|(path, _)| path)
            .ok_or(Class::Gone)
    }

    fn adapter_path(&self) -> Result<OwnedObjectPath, Class> {
        let objects = self.objects()?;
        first_adapter(&objects).cloned().ok_or(Class::Gone)
    }

    fn device_call(&self, addr: &str, method: &str, ok: &[&str]) -> Result<(), Class> {
        let path = self.device_path(addr)?;
        let proxy = bluez_proxy(self.connection, path.as_str(), DEVICE)?;
        finish(proxy.call_method(method, &()), ok)
    }

    fn device_set(&self, addr: &str, property: &str, on: bool) -> Result<(), Class> {
        let path = self.device_path(addr)?;
        let proxy = bluez_proxy(self.connection, path.as_str(), DEVICE)?;
        finish(proxy.set_property(property, on).map_err(zbus::Error::from), &[])
    }

    fn adapter_call<B>(&self, method: &str, body: &B, ok: &[&str]) -> Result<(), Class>
    where
        B: serde::Serialize + DynamicType,
    {
        let path = self.adapter_path()?;
        let proxy = bluez_proxy(self.connection, path.as_str(), ADAPTER)?;
        finish(proxy.call_method(method, body), ok)
    }
}

impl BlueZ for Bus<'_> {
    fn snapshot(&self) -> Result<Snapshot, Class> {
        let objects = self.objects()?;
        let adapter = first_adapter(&objects)
            .and_then(|path| objects.get(path))
            .and_then(|interfaces| interfaces.get(ADAPTER))
            .map(|props| AdapterView {
                powered: flag(props, "Powered"),
                discovering: flag(props, "Discovering"),
            });
        let devices = objects
            .values()
            .filter_map(|interfaces| device_view(interfaces.get(DEVICE)?, interfaces.get(BATTERY)))
            .collect();
        Ok(Snapshot { adapter, devices })
    }

    fn connect(&self, addr: &str) -> Result<(), Class> {
        self.device_call(addr, "Connect", &["org.bluez.Error.AlreadyConnected"])
    }

    fn disconnect(&self, addr: &str) -> Result<(), Class> {
        self.device_call(addr, "Disconnect", &["org.bluez.Error.NotConnected"])
    }

    fn pair(&self, addr: &str) -> Result<(), Class> {
        self.device_call(addr, "Pair", &["org.bluez.Error.AlreadyExists"])
    }

    fn remove_device(&self, addr: &str) -> Result<(), Class> {
        let device = self.device_path(addr)?;
        self.adapter_call("RemoveDevice", &(device,), &["org.bluez.Error.DoesNotExist"])
    }

    fn set_trusted(&self, addr: &str, on: bool) -> Result<(), Class> {
        self.device_set(addr, "Trusted", on)
    }

    fn set_blocked(&self, addr: &str, on: bool) -> Result<(), Class> {
        self.device_set(addr, "Blocked", on)
    }

    fn set_powered(&self, on: bool) -> Result<(), Class> {
        let path = self.adapter_path()?;
        let proxy = bluez_proxy(self.connection, path.as_str(), ADAPTER)?;
        finish(proxy.set_property("Powered", on).map_err(zbus::Error::from), &[])
    }

    fn start_discovery(&self) -> Result<(), Class> {
        // Already discovering for another holder is the state we wanted.
        self.adapter_call("StartDiscovery", &(), &["org.bluez.Error.InProgress"])
    }

    fn stop_discovery(&self) -> Result<(), Class> {
        // BlueZ answers Failed when nothing was discovering: the same as stopped.
        self.adapter_call("StopDiscovery", &(), &["org.bluez.Error.Failed"])
    }

    fn unblock_rfkill(&self) -> Result<(), Class> {
        // One rfkill event: every switch (index 0) of type bluetooth, set to
        // unblocked. The kernel only takes this from a privileged writer.
        let event = [0, 0, 0, 0, RFKILL_TYPE_BLUETOOTH, RFKILL_OP_CHANGE_ALL, 0, 0];
        let written = OpenOptions::new()
            .write(true)
            .open(RFKILL)
            .and_then(|mut device| device.write_all(&event));
        if written.is_ok() {
            return Ok(());
        }
        // The rfkill binary can only help when the device is readable, so
        // there is something to tell it about.
        if File::open(RFKILL).is_err() {
            return Err(Class::Denied);
        }
        match Process::new("rfkill").args(["unblock", "bluetooth"]).status() {
            Ok(status) if status.success() => Ok(()),
            Ok(_) => Err(Class::Denied),
            Err(_) => Err(Class::Other),
        }
    }

    fn restart_bluetooth(&self) -> Result<(), Class> {
        let manager =
            uncached(self.connection, SYSTEMD, SYSTEMD_PATH, SYSTEMD_MANAGER).ok_or(Class::BusDown)?;
        finish(manager.call_method("RestartUnit", &(UNIT, "replace")), &[])
    }
}

/// Whether the kernel has a bluetooth controller at all, whether or not BlueZ
/// has taken it up. A machine with none has no radio to heal.
pub fn hci_present() -> bool {
    std::fs::read_dir(SYSFS_BLUETOOTH).is_ok_and(|mut entries| entries.next().is_some())
}

fn bluez_proxy<'a>(connection: &Connection, path: &'a str, interface: &'a str) -> Result<Proxy<'a>, Class> {
    uncached(connection, BLUEZ, path, interface).ok_or(Class::BusDown)
}

/// Outcome of one call. Names in `ok` are success by another name: already
/// connected, already discovering, and so on.
fn finish<T>(result: zbus::Result<T>, ok: &[&str]) -> Result<(), Class> {
    match result {
        Ok(_) => Ok(()),
        Err(zbus::Error::MethodError(name, _, _)) if ok.contains(&name.as_str()) => Ok(()),
        Err(error) => Err(classify_error(&error)),
    }
}

fn classify_error(error: &zbus::Error) -> Class {
    match error {
        zbus::Error::MethodError(name, detail, _) => classify(name.as_str(), detail.as_deref().unwrap_or("")),
        zbus::Error::InputOutput(_) => Class::BusDown,
        _ => Class::Other,
    }
}

/// A BlueZ or D-Bus error name, and its message, as a [`Class`].
///
/// The message is read only for the cases BlueZ reports as a generic `Failed`
/// (a key that is missing, a profile that is absent), and it is never stored.
pub fn classify(name: &str, message: &str) -> Class {
    let lower = message.to_ascii_lowercase();
    match name {
        "org.bluez.Error.NotReady" => Class::NotReady,
        "org.bluez.Error.AuthenticationFailed" => Class::StaleBond,
        "org.bluez.Error.AuthenticationCanceled" | "org.bluez.Error.AuthenticationRejected" => {
            Class::Rejected
        }
        "org.bluez.Error.AuthenticationTimeout"
        | "org.bluez.Error.ConnectionAttemptFailed"
        | "org.bluez.Error.InProgress"
        | "org.bluez.Error.Busy" => Class::Transient,
        "org.bluez.Error.DoesNotExist" | "org.freedesktop.DBus.Error.UnknownObject" => Class::Gone,
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NoReply"
        | "org.freedesktop.DBus.Error.Timeout"
        | "org.freedesktop.DBus.Error.NameHasNoOwner"
        | "org.freedesktop.DBus.Error.Disconnected" => Class::BusDown,
        "org.freedesktop.DBus.Error.AccessDenied"
        | "org.freedesktop.DBus.Error.AuthFailed"
        | "org.freedesktop.PolicyKit1.Error.NotAuthorized" => Class::Denied,
        _ if lower.contains("key missing") || lower.contains("key is missing") => Class::StaleBond,
        _ if lower.contains("protocol not available") || lower.contains("profile") => Class::ProfileMissing,
        _ if lower.contains("timed out") || lower.contains("host is down") => Class::Transient,
        "org.bluez.Error.NotAvailable" => Class::Transient,
        _ => Class::Other,
    }
}

fn first_adapter(objects: &Objects) -> Option<&OwnedObjectPath> {
    objects
        .iter()
        .filter(|(_, interfaces)| interfaces.contains_key(ADAPTER))
        .map(|(path, _)| path)
        .min_by(|a, b| a.as_str().cmp(b.as_str()))
}

fn device_view(device: &Props, battery: Option<&Props>) -> Option<DeviceView> {
    let addr = string(device, "Address")?.to_ascii_uppercase();
    let paired = flag(device, "Paired");
    let name = string(device, "Name")
        .or_else(|| paired.then(|| string(device, "Alias")).flatten())
        .filter(|name| !name.is_empty());
    let audio_profile = uuids(device).iter().any(|uuid| {
        AUDIO_SERVICES.iter().any(|service| {
            uuid.get(..8)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(service))
        })
    });
    Some(DeviceView {
        kind: BtKind::from_icon(&string(device, "Icon").unwrap_or_default()),
        paired,
        trusted: flag(device, "Trusted"),
        blocked: flag(device, "Blocked"),
        connected: flag(device, "Connected"),
        services_resolved: flag(device, "ServicesResolved"),
        audio_profile,
        battery: battery.and_then(|props| percentage(props, "Percentage")),
        name,
        addr,
    })
}

fn uuids(properties: &Props) -> Vec<String> {
    properties
        .get("UUIDs")
        .and_then(|value| Vec::<String>::try_from(value.try_clone().ok()?).ok())
        .unwrap_or_default()
}

fn flag(properties: &Props, name: &str) -> bool {
    properties
        .get(name)
        .and_then(|value| value.downcast_ref::<bool>().ok())
        .unwrap_or(false)
}

/// A battery level is a byte from 0 to 100, or nothing. Never a guess.
fn percentage(properties: &Props, name: &str) -> Option<u8> {
    properties
        .get(name)
        .and_then(|value| value.downcast_ref::<u8>().ok())
        .filter(|level| *level <= 100)
}

fn string(properties: &Props, name: &str) -> Option<String> {
    properties
        .get(name)
        .and_then(|value| value.downcast_ref::<&str>().ok())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use zbus::zvariant::Value;

    use super::*;

    #[test]
    fn bluez_states_map_to_the_ladder_classes() {
        assert_eq!(classify("org.bluez.Error.NotReady", ""), Class::NotReady);
        assert_eq!(
            classify("org.bluez.Error.AuthenticationFailed", ""),
            Class::StaleBond
        );
        assert_eq!(
            classify("org.bluez.Error.AuthenticationCanceled", ""),
            Class::Rejected
        );
        assert_eq!(
            classify("org.bluez.Error.AuthenticationRejected", ""),
            Class::Rejected
        );
        assert_eq!(
            classify("org.bluez.Error.ConnectionAttemptFailed", ""),
            Class::Transient
        );
        assert_eq!(classify("org.bluez.Error.InProgress", ""), Class::Transient);
        assert_eq!(classify("org.bluez.Error.DoesNotExist", ""), Class::Gone);
    }

    #[test]
    fn a_missing_key_is_a_stale_bond_whatever_bluez_calls_it() {
        assert_eq!(
            classify("org.bluez.Error.Failed", "Key Missing"),
            Class::StaleBond
        );
        assert_eq!(
            classify("org.bluez.Error.Failed", "Key is missing for this device"),
            Class::StaleBond
        );
    }

    #[test]
    fn a_missing_profile_is_its_own_class() {
        assert_eq!(
            classify("org.bluez.Error.Failed", "Protocol not available"),
            Class::ProfileMissing
        );
        assert_eq!(
            classify("org.bluez.Error.Failed", "Profile unavailable"),
            Class::ProfileMissing
        );
    }

    #[test]
    fn a_silent_or_absent_daemon_is_bus_down() {
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.Timeout",
        ] {
            assert_eq!(classify(name, ""), Class::BusDown, "{name}");
        }
    }

    #[test]
    fn a_refusal_from_polkit_or_dbus_is_denied() {
        assert_eq!(
            classify("org.freedesktop.PolicyKit1.Error.NotAuthorized", ""),
            Class::Denied
        );
        assert_eq!(
            classify("org.freedesktop.DBus.Error.AccessDenied", ""),
            Class::Denied
        );
    }

    #[test]
    fn anything_unrecognised_is_other_and_never_a_retry_loop() {
        assert_eq!(classify("org.bluez.Error.NotSupported", ""), Class::Other);
        assert_eq!(classify("com.example.Surprise", "???"), Class::Other);
    }

    #[test]
    fn a_battery_is_a_byte_from_zero_to_a_hundred() {
        let with = |value: Value<'_>| {
            let mut props = Props::new();
            props.insert("Percentage".into(), OwnedValue::try_from(value).unwrap());
            props
        };
        assert_eq!(percentage(&with(Value::U8(84)), "Percentage"), Some(84));
        assert_eq!(percentage(&with(Value::U8(101)), "Percentage"), None);
        assert_eq!(percentage(&with(Value::U32(84)), "Percentage"), None);
    }

    #[test]
    fn the_radio_event_is_the_kernels_eight_bytes() {
        // struct rfkill_event { u32 idx; u8 type; u8 op; u8 soft; u8 hard; }
        let event = [0u8, 0, 0, 0, RFKILL_TYPE_BLUETOOTH, RFKILL_OP_CHANGE_ALL, 0, 0];
        assert_eq!(event.len(), 8);
        assert_eq!(event[4], 2, "RFKILL_TYPE_BLUETOOTH");
        assert_eq!(event[5], 3, "RFKILL_OP_CHANGE_ALL");
    }
}
