// SPDX-License-Identifier: AGPL-3.0-only
//! The state the service publishes, and the commands it takes.
//!
//! One wire shape serves the `State` property, the `StateChanged` signal and
//! the Rust client: a JSON object. Keys and enum names are stable; a frontend
//! codes against them, so rename nothing here without moving the frontend too.

use serde_json::{json, Value};

use crate::status::BtKind;

/// Where a device or the radio stands, for the bar and the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Health {
    /// Nothing to show. A failure may still be explained in `reason`.
    #[default]
    Ok,
    /// A connect is on its way and has not yet succeeded.
    Connecting,
    /// The service is retrying or repairing on its own.
    Healing,
    /// The service has stopped on its own. The human has to act.
    NeedsYou,
}

impl Health {
    /// The wire name. Also what the JSON carries.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ok => "Ok",
            Self::Connecting => "Connecting",
            Self::Healing => "Healing",
            Self::NeedsYou => "NeedsYou",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "Ok" => Self::Ok,
            "Connecting" => Self::Connecting,
            "Healing" => Self::Healing,
            "NeedsYou" => Self::NeedsYou,
            _ => return None,
        })
    }
}

/// The whole picture: the radio, and every device worth showing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub adapter: AdapterState,
    pub devices: Vec<DeviceState>,
}

/// The radio. `reason` and `action` are display text, never an address.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AdapterState {
    pub present: bool,
    pub powered: bool,
    pub discovering: bool,
    pub health: Health,
    pub reason: String,
    pub action: String,
}

/// One device. `name` is empty when BlueZ has none. `reason` and `action` are
/// display text; an empty `reason` means nothing needs saying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceState {
    /// `AA:BB:CC:DD:EE:FF`, upper case. What every command takes.
    pub addr: String,
    pub name: String,
    pub kind: BtKind,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    /// BlueZ's battery percentage, when the device reports one.
    pub battery: Option<u8>,
    pub health: Health,
    pub reason: String,
    pub action: String,
}

/// What a device looks like, for the one glyph a row draws. The wire carries
/// only [`BtKind`] (BlueZ's `Icon` hint, already folded), so the finer split
/// of `Input` into keyboard, mouse and controller reads the device's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceIcon {
    Headphones,
    Gamepad,
    Keyboard,
    Mouse,
    Phone,
    Other,
}

impl DeviceState {
    /// The glyph this device draws. An `Input` with no telling name is a
    /// keyboard, the commonest bluetooth input.
    pub fn icon(&self) -> DeviceIcon {
        let name = self.name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        match self.kind {
            BtKind::Audio => DeviceIcon::Headphones,
            BtKind::Phone => DeviceIcon::Phone,
            BtKind::Other => DeviceIcon::Other,
            BtKind::Input => {
                if has(&[
                    "controller",
                    "dualsense",
                    "dualshock",
                    "gamepad",
                    "xbox",
                    "joy-con",
                ]) {
                    DeviceIcon::Gamepad
                } else if has(&[
                    "mouse",
                    "mx master",
                    "mx anywhere",
                    "mx ergo",
                    "trackball",
                    "trackpad",
                    "pebble",
                    "lift",
                ]) {
                    DeviceIcon::Mouse
                } else {
                    DeviceIcon::Keyboard
                }
            }
        }
    }
}

/// A request from the bar, the settings pane or a script. Each maps to one
/// method on the service of the same name, in PascalCase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Connect(String),
    Disconnect(String),
    /// Pair, trust and connect. On a device whose bond has gone stale, this
    /// removes the old bond first: that is the one-tap re-pair the human asked for.
    Pair(String),
    /// Remove the device and its bond.
    Forget(String),
    /// Clear the circuit breaker for this device and try now.
    Retry(String),
    SetPowered(bool),
    /// Hold a discovery lease for the calling bus name.
    StartDiscovery,
    StopDiscovery,
}

/// The kind's wire name: the `BtKind` variant name.
pub fn kind_name(kind: BtKind) -> &'static str {
    match kind {
        BtKind::Audio => "Audio",
        BtKind::Input => "Input",
        BtKind::Phone => "Phone",
        BtKind::Other => "Other",
    }
}

fn kind_from(name: &str) -> Option<BtKind> {
    Some(match name {
        "Audio" => BtKind::Audio,
        "Input" => BtKind::Input,
        "Phone" => BtKind::Phone,
        "Other" => BtKind::Other,
        _ => return None,
    })
}

/// `addr` in canonical form (`AA:BB:CC:DD:EE:FF`), or `None` if it is not one.
pub fn canonical(addr: &str) -> Option<String> {
    let bytes = addr.as_bytes();
    if bytes.len() != 17 {
        return None;
    }
    for (index, byte) in bytes.iter().enumerate() {
        let ok = if index % 3 == 2 {
            *byte == b':'
        } else {
            byte.is_ascii_hexdigit()
        };
        if !ok {
            return None;
        }
    }
    Some(addr.to_ascii_uppercase())
}

impl State {
    /// The wire form. Never carries anything a log line could leak beyond
    /// what the human already sees on the bar.
    pub fn to_json(&self) -> String {
        let devices: Vec<Value> = self
            .devices
            .iter()
            .map(|device| {
                json!({
                    "addr": device.addr,
                    "name": device.name,
                    "kind": kind_name(device.kind),
                    "paired": device.paired,
                    "trusted": device.trusted,
                    "connected": device.connected,
                    "battery": device.battery,
                    "health": device.health.name(),
                    "reason": device.reason,
                    "action": device.action,
                })
            })
            .collect();
        json!({
            "adapter": {
                "present": self.adapter.present,
                "powered": self.adapter.powered,
                "discovering": self.adapter.discovering,
                "health": self.adapter.health.name(),
                "reason": self.adapter.reason,
                "action": self.adapter.action,
            },
            "devices": devices,
        })
        .to_string()
    }

    /// The inverse of [`State::to_json`]. `None` for anything malformed, so a
    /// client never shows half a picture.
    pub fn from_json(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let adapter = value.get("adapter")?;
        let adapter = AdapterState {
            present: flag(adapter, "present")?,
            powered: flag(adapter, "powered")?,
            discovering: flag(adapter, "discovering")?,
            health: Health::parse(&words(adapter, "health")?)?,
            reason: words(adapter, "reason")?,
            action: words(adapter, "action")?,
        };
        let devices = value
            .get("devices")?
            .as_array()?
            .iter()
            .map(device_from)
            .collect::<Option<Vec<_>>>()?;
        Some(Self { adapter, devices })
    }
}

fn device_from(value: &Value) -> Option<DeviceState> {
    let battery = match value.get("battery")? {
        Value::Null => None,
        level => Some(u8::try_from(level.as_u64()?).ok()?),
    };
    Some(DeviceState {
        addr: words(value, "addr")?,
        name: words(value, "name")?,
        kind: kind_from(&words(value, "kind")?)?,
        paired: flag(value, "paired")?,
        trusted: flag(value, "trusted")?,
        connected: flag(value, "connected")?,
        battery,
        health: Health::parse(&words(value, "health")?)?,
        reason: words(value, "reason")?,
        action: words(value, "action")?,
    })
}

fn flag(value: &Value, key: &str) -> Option<bool> {
    value.get(key)?.as_bool()
}

fn words(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_devices_split_by_name() {
        let named = |kind, name: &str| {
            let mut d = sample().devices.remove(0);
            d.kind = kind;
            d.name = name.into();
            d.icon()
        };
        assert_eq!(named(BtKind::Input, "MX Keys"), DeviceIcon::Keyboard);
        assert_eq!(named(BtKind::Input, "Keychron K2"), DeviceIcon::Keyboard);
        assert_eq!(named(BtKind::Input, "MX Master 3S"), DeviceIcon::Mouse);
        assert_eq!(
            named(BtKind::Input, "DualSense Wireless Controller"),
            DeviceIcon::Gamepad
        );
        assert_eq!(named(BtKind::Audio, "MX Master"), DeviceIcon::Headphones);
        assert_eq!(named(BtKind::Phone, "Pixel 9"), DeviceIcon::Phone);
        assert_eq!(named(BtKind::Other, "Tab"), DeviceIcon::Other);
    }

    fn sample() -> State {
        State {
            adapter: AdapterState {
                present: true,
                powered: true,
                discovering: false,
                health: Health::Healing,
                reason: "Bluetooth is not answering.".into(),
                action: "Wait a moment".into(),
            },
            devices: vec![DeviceState {
                addr: "AA:BB:CC:DD:EE:FF".into(),
                name: "Headset".into(),
                kind: BtKind::Audio,
                paired: true,
                trusted: true,
                connected: false,
                battery: Some(84),
                health: Health::NeedsYou,
                reason: "The saved pairing with this device no longer works.".into(),
                action: "Pair again".into(),
            }],
        }
    }

    #[test]
    fn the_wire_form_round_trips() {
        let state = sample();
        assert_eq!(State::from_json(&state.to_json()), Some(state));
    }

    #[test]
    fn an_absent_battery_is_null_and_comes_back_absent() {
        let mut state = sample();
        state.devices[0].battery = None;
        let text = state.to_json();
        assert!(text.contains("\"battery\":null"), "{text}");
        assert_eq!(State::from_json(&text), Some(state));
    }

    #[test]
    fn a_malformed_picture_is_refused_whole() {
        assert_eq!(State::from_json("{}"), None);
        assert_eq!(State::from_json("not json"), None);
        let bad_health = sample().to_json().replace("NeedsYou", "Sulking");
        assert_eq!(State::from_json(&bad_health), None);
    }

    #[test]
    fn the_wire_names_are_the_enum_names() {
        let text = sample().to_json();
        for name in ["\"Healing\"", "\"NeedsYou\"", "\"Audio\"", "\"health\""] {
            assert!(text.contains(name), "{name} missing from {text}");
        }
    }

    #[test]
    fn canonical_accepts_only_six_hex_pairs() {
        assert_eq!(
            canonical("aa:bb:cc:dd:ee:0f").as_deref(),
            Some("AA:BB:CC:DD:EE:0F")
        );
        assert_eq!(canonical("AA:BB:CC:DD:EE"), None);
        assert_eq!(canonical("AA-BB-CC-DD-EE-FF"), None);
        assert_eq!(canonical("AA:BB:CC:DD:EE:GG"), None);
        assert_eq!(canonical("AA:BB:CC:DD:EE:FF;"), None);
        assert_eq!(canonical(""), None);
    }
}
