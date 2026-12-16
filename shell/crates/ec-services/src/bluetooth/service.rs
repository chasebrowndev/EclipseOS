// SPDX-License-Identifier: AGPL-3.0-only
//! The daemon: `org.eclipse.Services.Bluetooth` on the session bus, and the
//! core that heals behind it.
//!
//! Threads, each with one job:
//!
//! - `eclipse-bt-core` owns the [`Healer`] and the system-bus connection. It is
//!   the only thing that calls BlueZ or changes a record. It blocks on its
//!   input queue with a timeout that matches the healer's next wakeup, and it
//!   publishes the picture when it changes.
//! - `eclipse-bt-bluez` and `eclipse-bt-logind` pump signals. They read, decide
//!   whether a signal could change the picture, and forward a single input.
//! - `eclipse-bt-names` watches the session bus for clients leaving, which ends
//!   their discovery leases.
//!
//! The session-bus methods only queue an input and return, so a method call
//! never waits on BlueZ and a slow pairing cannot stall the bus connection.
//! zbus runs the methods on its own executor; the core is the single writer.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zbus::blocking::{connection, fdo::DBusProxy, Connection, MessageIterator};
use zbus::fdo::{self, RequestNameFlags, RequestNameReply};
use zbus::interface;
use zbus::message::{Header, Message};
use zbus::zvariant::OwnedValue;

use super::bus::{hci_present, Bus};
use super::heal::{BlueZ, Healer};
use super::state::{canonical, Command, State};
use super::{BUS_NAME, INTERFACE, OBJECT_PATH};
use crate::status::signal_rule;

/// The longest the core sleeps with nothing due. Also the rate at which a
/// quiet machine is looked at anyway, whatever BlueZ says.
const SAFETY: Duration = Duration::from_secs(30);
/// How long a signal pump waits before it tries again after its bus went away.
const RETRY: Duration = Duration::from_secs(5);

const BLUEZ: &str = "org.bluez";
const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

/// BlueZ properties whose change can alter the picture. Signal strength is
/// deliberately absent: discovery sends it constantly and changes nothing a
/// human would see.
const RELEVANT: [&str; 12] = [
    "Powered",
    "Discovering",
    "Connected",
    "Paired",
    "Trusted",
    "Blocked",
    "ServicesResolved",
    "UUIDs",
    "Name",
    "Alias",
    "Icon",
    "Percentage",
];

/// What the core is told. Everything that changes state arrives here.
enum Input {
    /// Something in BlueZ changed; look again.
    Refresh,
    /// The machine woke from sleep.
    Resume,
    /// A bus name went away: its discovery lease ends.
    ClientGone(String),
    /// A method call, with the caller's unique bus name.
    Command { from: String, command: Command },
}

/// The published picture, as the JSON the property returns.
struct Shared {
    json: Mutex<String>,
}

impl Shared {
    fn json(&self) -> String {
        self.json.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set(&self, json: String) {
        *self.json.lock().unwrap_or_else(PoisonError::into_inner) = json;
    }
}

/// The session-bus object. Its methods queue work and answer at once.
struct Server {
    shared: Arc<Shared>,
    inputs: Sender<Input>,
}

#[interface(name = "org.eclipse.Services.Bluetooth")]
impl Server {
    /// The picture as JSON. See the module docs of [`super`] for its shape.
    #[zbus(property)]
    fn state(&self) -> String {
        self.shared.json()
    }

    /// Connect now, and keep the device connected while the human wants it.
    fn connect(&self, addr: String, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::Connect(address(&addr)?))
    }

    fn disconnect(&self, addr: String, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::Disconnect(address(&addr)?))
    }

    /// Pair, trust and connect. On a device with a stale bond, this is the
    /// one-tap re-pair: the old bond goes, and the device is paired again once
    /// discovery finds it.
    fn pair(&self, addr: String, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::Pair(address(&addr)?))
    }

    fn forget(&self, addr: String, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::Forget(address(&addr)?))
    }

    /// Clear the circuit breaker for this device and try it now.
    fn retry(&self, addr: String, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::Retry(address(&addr)?))
    }

    fn set_powered(&self, on: bool, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::SetPowered(on))
    }

    /// Hold a discovery lease for the calling bus name. It ends when that
    /// name leaves the bus, or on `StopDiscovery`. No timer.
    fn start_discovery(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::StartDiscovery)
    }

    fn stop_discovery(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.submit(&header, Command::StopDiscovery)
    }
}

impl Server {
    fn submit(&self, header: &Header<'_>, command: Command) -> fdo::Result<()> {
        let from = header
            .sender()
            .ok_or_else(|| fdo::Error::Failed("no sender on the call".into()))?
            .to_string();
        self.inputs
            .send(Input::Command { from, command })
            .map_err(|_| fdo::Error::Failed("the service is stopping".into()))
    }
}

/// A MAC address from the wire, canonical, or an argument error.
fn address(addr: &str) -> fdo::Result<String> {
    canonical(addr).ok_or_else(|| fdo::Error::InvalidArgs("not a bluetooth address".into()))
}

/// The running service. Dropping it leaves the session bus.
pub struct Service {
    _session: Connection,
}

/// Start the service: claim the name on the session bus, start the pumps and
/// the core. Fails if the name is taken or a bus is unreachable.
pub fn spawn() -> zbus::Result<Service> {
    let system = Connection::system()?;
    let shared = Arc::new(Shared {
        json: Mutex::new(State::default().to_json()),
    });
    let (inputs, queue) = mpsc::channel();

    let session = connection::Builder::session()?
        .serve_at(
            OBJECT_PATH,
            Server {
                shared: Arc::clone(&shared),
                inputs: inputs.clone(),
            },
        )?
        .build()?;
    match session.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into())? {
        RequestNameReply::PrimaryOwner => {}
        _ => return Err(zbus::Error::NameTaken),
    }

    watch_names(&session, inputs.clone())?;
    pump_bluez(inputs.clone());
    pump_logind(inputs);

    let core_session = session.clone();
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_nanos() as u64);
    thread::Builder::new()
        .name("eclipse-bt-core".into())
        .spawn(move || core(&queue, &system, &core_session, &shared, &mut Healer::new(seed)))
        .map_err(|error| zbus::Error::InputOutput(Arc::new(error)))?;

    Ok(Service { _session: session })
}

/// The loop. Each turn: apply whatever arrived, read BlueZ once, let the
/// ladder run what is due, and publish if the picture changed.
fn core(
    queue: &Receiver<Input>,
    system: &Connection,
    session: &Connection,
    shared: &Shared,
    healer: &mut Healer,
) {
    let mut published: Option<State> = None;
    loop {
        let wait = match healer.next_wakeup() {
            Some(at) => at.saturating_duration_since(Instant::now()).min(SAFETY),
            None => SAFETY,
        };
        let mut batch = Vec::new();
        match queue.recv_timeout(wait) {
            Ok(input) => batch.push(input),
            Err(RecvTimeoutError::Timeout) => {}
            // Every sender is gone: the service has stopped.
            Err(RecvTimeoutError::Disconnected) => return,
        }
        batch.extend(queue.try_iter());

        let bus = Bus::new(system);
        let now = Instant::now();
        for input in batch {
            match input {
                Input::Refresh => {}
                Input::Resume => healer.resume(now),
                Input::ClientGone(name) => healer.client_gone(&bus, &name),
                Input::Command { from, command } => healer.command(&bus, &from, command, now),
            }
        }
        healer.observe(bus.snapshot(), hci_present(), now);
        healer.tick(&bus, now);
        publish(healer, shared, session, &mut published);
    }
}

/// Store the picture and tell listeners, but only when it changed.
fn publish(healer: &Healer, shared: &Shared, session: &Connection, published: &mut Option<State>) {
    let state = healer.view();
    if published.as_ref() == Some(&state) {
        return;
    }
    let json = state.to_json();
    shared.set(json.clone());
    // Nobody listening is fine: the property is always current.
    let _ = session.emit_signal(None::<&str>, OBJECT_PATH, INTERFACE, "StateChanged", &json);
    *published = Some(state);
}

/// Forward a client's bus name leaving the session bus.
fn watch_names(session: &Connection, inputs: Sender<Input>) -> zbus::Result<()> {
    let names = DBusProxy::new(session)?.receive_name_owner_changed()?;
    thread::Builder::new()
        .name("eclipse-bt-names".into())
        .spawn(move || {
            for signal in names {
                let Ok(args) = signal.args() else { continue };
                // A unique name that lost its owner is a connection closing.
                let Some(old) = args.old_owner().as_ref() else {
                    continue;
                };
                if args.new_owner().is_none()
                    && args.name().as_str() == old.as_str()
                    && inputs.send(Input::ClientGone(old.to_string())).is_err()
                {
                    return;
                }
            }
        })
        .map(drop)
        .map_err(|error| zbus::Error::InputOutput(Arc::new(error)))
}

/// BlueZ signals, forwarded when they could change the picture.
fn pump_bluez(inputs: Sender<Input>) {
    pump(
        "eclipse-bt-bluez",
        || signal_rule(BLUEZ, None, None),
        inputs,
        bluez_input,
    );
}

/// The machine waking: logind's `PrepareForSleep(false)`.
fn pump_logind(inputs: Sender<Input>) {
    pump(
        "eclipse-bt-logind",
        || signal_rule(LOGIND, Some(LOGIND_PATH), Some(LOGIND_MANAGER)),
        inputs,
        logind_input,
    );
}

/// Subscribe, forward every input `classify` makes of a message, and
/// resubscribe after the bus goes away. If a pump gives up, the safety tick
/// still keeps the picture honest.
fn pump(
    name: &'static str,
    rule: fn() -> zbus::Result<zbus::MatchRule<'static>>,
    inputs: Sender<Input>,
    classify: fn(&Message) -> Option<Input>,
) {
    let spawned = thread::Builder::new().name(name.into()).spawn(move || loop {
        let subscribed = Connection::system().and_then(|connection| {
            let messages = MessageIterator::for_match_rule(rule()?, &connection, Some(64))?;
            Ok(messages)
        });
        let Ok(messages) = subscribed else {
            thread::sleep(RETRY);
            continue;
        };
        for message in messages {
            let Ok(message) = message else { continue };
            if let Some(input) = classify(&message) {
                if inputs.send(input).is_err() {
                    return;
                }
            }
        }
        thread::sleep(RETRY);
    });
    // A thread we cannot start leaves the safety tick to do the work.
    drop(spawned);
}

fn bluez_input(message: &Message) -> Option<Input> {
    let member = message.header().member().map(|m| m.as_str().to_owned())?;
    match member.as_str() {
        "InterfacesAdded" | "InterfacesRemoved" => Some(Input::Refresh),
        "PropertiesChanged" => {
            let (_, changed, _): (String, HashMap<String, OwnedValue>, Vec<String>) =
                message.body().deserialize().ok()?;
            let keys: Vec<&str> = changed.keys().map(String::as_str).collect();
            is_relevant(&member, &keys).then_some(Input::Refresh)
        }
        _ => None,
    }
}

/// Whether a BlueZ signal with this member and these changed properties could
/// change what the human sees.
fn is_relevant(member: &str, changed: &[&str]) -> bool {
    match member {
        "InterfacesAdded" | "InterfacesRemoved" => true,
        "PropertiesChanged" => changed.iter().any(|key| RELEVANT.contains(key)),
        _ => false,
    }
}

fn logind_input(message: &Message) -> Option<Input> {
    if message.header().member()?.as_str() != "PrepareForSleep" {
        return None;
    }
    let sleeping: bool = message.body().deserialize().ok()?;
    (!sleeping).then_some(Input::Resume)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_appearing_or_leaving_is_always_relevant() {
        assert!(is_relevant("InterfacesAdded", &[]));
        assert!(is_relevant("InterfacesRemoved", &[]));
    }

    #[test]
    fn a_property_change_is_relevant_only_if_a_human_could_see_it() {
        assert!(is_relevant("PropertiesChanged", &["Connected"]));
        assert!(is_relevant("PropertiesChanged", &["RSSI", "Connected"]));
        assert!(is_relevant("PropertiesChanged", &["ServicesResolved"]));
        assert!(!is_relevant("PropertiesChanged", &["RSSI"]));
        assert!(!is_relevant(
            "PropertiesChanged",
            &["TxPower", "ManufacturerData"]
        ));
        assert!(!is_relevant("PropertiesChanged", &[]));
    }

    #[test]
    fn an_unknown_member_is_never_relevant() {
        assert!(!is_relevant("DeviceFound", &["Connected"]));
    }

    #[test]
    fn a_bad_address_is_an_argument_error_and_a_good_one_is_canonical() {
        assert!(matches!(address("nope"), Err(fdo::Error::InvalidArgs(_))));
        assert_eq!(address("aa:bb:cc:dd:ee:ff").unwrap(), "AA:BB:CC:DD:EE:FF");
    }
}
