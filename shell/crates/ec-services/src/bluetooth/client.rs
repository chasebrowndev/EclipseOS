// SPDX-License-Identifier: AGPL-3.0-only
//! The client side: follow the service's picture, and send it commands.
//!
//! Like the rest of `status`, this is blocking zbus on a thread of its own,
//! talking to the GUI over a channel, because iced runs no async runtime.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use zbus::blocking::{Connection, Proxy};

use super::state::{Command, State};
use super::Update;
use super::{BUS_NAME, INTERFACE, OBJECT_PATH};

/// How long to wait before trying the session bus again.
const RETRY: Duration = Duration::from_secs(5);

/// The GUI's end of the picture. Dropping it ends the thread.
pub struct Watch {
    updates: Receiver<Update>,
}

impl Watch {
    /// The next change, if one is waiting. Never blocks.
    pub fn try_recv(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }
}

/// Follow the service. The first update is the current picture, if the
/// service is running; until then the picture is `State::default()`, which
/// the bar reads as an absent radio.
pub fn watch() -> Watch {
    let (tx, updates) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("eclipse-bt-watch".into())
        .spawn(move || follow(&tx));
    // A thread we cannot start leaves the GUI with no updates, which it reads
    // as an absent radio. That is honest.
    drop(spawned);
    Watch { updates }
}

fn follow(tx: &Sender<Update>) {
    while follow_once(tx) {
        thread::sleep(RETRY);
    }
}

/// One subscription. Returns `false` when the GUI has gone and nothing more
/// should be done; `true` when the session bus or the service went away and a
/// retry is worth it.
fn follow_once(tx: &Sender<Update>) -> bool {
    let Ok(connection) = Connection::session() else {
        return true;
    };
    let Ok(proxy) = Proxy::new(&connection, BUS_NAME, OBJECT_PATH, INTERFACE) else {
        return true;
    };
    // Subscribe before reading, so a change between the two is not lost.
    let Ok(signals) = proxy.receive_signal("StateChanged") else {
        return true;
    };
    if let Ok(json) = proxy.get_property::<String>("State") {
        if !send(tx, &json) {
            return false;
        }
    }
    for message in signals {
        let Ok(json) = message.body().deserialize::<String>() else {
            continue;
        };
        if !send(tx, &json) {
            return false;
        }
    }
    true
}

fn send(tx: &Sender<Update>, json: &str) -> bool {
    match State::from_json(json) {
        Some(state) => tx.send(Update::State(state)).is_ok(),
        // A picture that does not parse is dropped, not shown half-made.
        None => true,
    }
}

/// Sends commands to the service. Hold one for as long as a discovery lease
/// should last: the lease belongs to this connection's bus name.
pub struct Client {
    connection: Connection,
}

impl Client {
    /// Fails only if the session bus is unreachable.
    pub fn connect() -> zbus::Result<Self> {
        Ok(Self {
            connection: Connection::session()?,
        })
    }

    /// Send one command. An `Err` means the service did not take the request
    /// (not running, or the address was refused); the outcome of an accepted
    /// request is in the picture.
    pub fn send(&self, command: &Command) -> zbus::Result<()> {
        let proxy = Proxy::new(&self.connection, BUS_NAME, OBJECT_PATH, INTERFACE)?;
        match command {
            Command::Connect(addr) => proxy.call_method("Connect", &(addr,)).map(drop),
            Command::Disconnect(addr) => proxy.call_method("Disconnect", &(addr,)).map(drop),
            Command::Pair(addr) => proxy.call_method("Pair", &(addr,)).map(drop),
            Command::Forget(addr) => proxy.call_method("Forget", &(addr,)).map(drop),
            Command::Retry(addr) => proxy.call_method("Retry", &(addr,)).map(drop),
            Command::SetPowered(on) => proxy.call_method("SetPowered", &(on,)).map(drop),
            Command::StartDiscovery => proxy.call_method("StartDiscovery", &()).map(drop),
            Command::StopDiscovery => proxy.call_method("StopDiscovery", &()).map(drop),
        }
    }
}
