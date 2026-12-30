// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-bluetoothd`: keeps Bluetooth working for the human, and says so when it
//! cannot (ADR 0066, ADR 0038).
//!
//! BlueZ already reconnects most things. This service handles the rest: a
//! trusted device that should be connected but is not, an audio device whose
//! profile never came up, a radio that has wedged, and a pairing that has gone
//! stale. It heals the cheap things on its own, and it stops and says so for
//! the ones only a human can fix. It never deletes a bond by itself.
//!
//! Not TCB. It holds no capability and enforces no policy; the most it can
//! do is reconnect or restart Bluetooth, which the human can already do.
//!
//! # The session-bus API
//!
//! Bus name `org.eclipse.Services.Bluetooth`, object path
//! `/org/eclipse/Services/Bluetooth`, interface `org.eclipse.Services.Bluetooth`.
//! Every address is `AA:BB:CC:DD:EE:FF` and is canonicalised to upper case;
//! anything else is `InvalidArgs`.
//!
//! Methods (each returns once the request is queued; the outcome arrives in
//! `State`, and a failure is explained there, not as an error here):
//!
//! - `Connect(s addr)`: connect now, and keep it connected while wanted.
//! - `Disconnect(s addr)`: disconnect, and do not reconnect it.
//! - `Pair(s addr)`: pair, trust, connect. On a device whose bond has gone
//!   stale, removes the old bond first, then pairs again once discovery finds
//!   the device (one tap for "Pair again").
//! - `Forget(s addr)`: remove the device and its bond.
//! - `Retry(s addr)`: clear the circuit breaker for the device and try now.
//! - `SetPowered(b on)`: power the radio on or off. Clears the radio breaker.
//! - `StartDiscovery()`: hold a discovery lease for the caller. Scanning runs
//!   while any caller holds one, with no timer. A lease ends with the caller's
//!   bus name, or with `StopDiscovery()`.
//! - `StopDiscovery()`: release the caller's lease.
//!
//! Property `State` (`s`, read-only): the picture as a JSON object. The same
//! object is the payload of the signal `StateChanged(s)`, emitted only when
//! the picture changes.
//!
//! ```json
//! {
//!   "adapter": {"present": true, "powered": true, "discovering": false,
//!               "health": "Ok", "reason": "", "action": ""},
//!   "devices": [{"addr": "AA:BB:CC:DD:EE:FF", "name": "Headset",
//!                "kind": "Audio", "paired": true, "trusted": true,
//!                "connected": false, "battery": 84,
//!                "health": "NeedsYou",
//!                "reason": "The saved pairing with this device no longer works.",
//!                "action": "Pair again"}]
//! }
//! ```
//!
//! - `health` is one of `Ok`, `Connecting`, `Healing`, `NeedsYou`. `NeedsYou`
//!   means the service has stopped on its own and a human has to act.
//! - `kind` is one of `Audio`, `Input`, `Phone`, `Other`.
//! - `battery` is a percentage, or `null`.
//! - `reason` and `action` are display text. Empty means nothing to say.
//!   Neither ever contains an address.
//! - Devices are listed connected first, then paired, then by name. Unnamed
//!   strangers from a scan are left out.
//!
//! # The Rust client
//!
//! GUI panes link this library rather than speaking raw D-Bus.
//!
//! - [`watch`] returns a [`Watch`]. Its thread reads the current picture, then
//!   follows `StateChanged`. Call [`Watch::try_recv`] from a tick; it yields an
//!   [`Update::State`] each time the picture changes, and an
//!   [`Update::Unavailable`] when the service stops or is not running (the last
//!   picture is then stale). A service that restarts is reconnected to on its
//!   own and sends a fresh `State`.
//! - [`Client`] sends [`Command`]s. A `StartDiscovery` lease lasts as long as
//!   the `Client`'s connection does, so keep it alive while scanning.
//!
//! Blocking zbus only. Neither type needs a runtime.
//!
//! # Plain-language failures
//!
//! [`explain`] maps a failure class, a device kind and its name to a sentence
//! and an action. The name only chooses a sentence; it is never copied into one.

pub(crate) mod bus;
mod explain;
mod heal;
pub(crate) mod pair;
mod service;
mod state;

#[cfg(test)]
mod fake;

mod client;

pub use client::{watch, Client, Watch};
pub use explain::{explain, Explanation};
pub use heal::Class;
pub use service::{spawn, Service};
pub use state::{canonical, AdapterState, Command, DeviceIcon, DeviceState, Health, State};

/// The bus name, object path and interface of the session service.
pub const BUS_NAME: &str = "org.eclipse.Services.Bluetooth";
pub const OBJECT_PATH: &str = "/org/eclipse/Services/Bluetooth";
pub const INTERFACE: &str = "org.eclipse.Services.Bluetooth";

/// One change the GUI folds in. Nothing else is ever sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The whole picture, as of this change.
    State(State),
    /// The service is not running, or has stopped. The last picture is stale;
    /// show a calm "starting" state, not an error. A later `State` means it is
    /// back.
    Unavailable,
}
