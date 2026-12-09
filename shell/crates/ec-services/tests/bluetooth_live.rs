// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-bluetoothd` against a real bus.
//!
//! `#[ignore]`d on purpose: it needs `dbus-daemon` on PATH, and it must never
//! run against the human's session or system bus. It spawns a private daemon
//! and points both `DBUS_SESSION_BUS_ADDRESS` and `DBUS_SYSTEM_BUS_ADDRESS` at
//! it. No BlueZ runs there, so the picture must report an absent radio, and
//! that is the behaviour under test.
//!
//! Run it by hand:
//!
//! ```text
//! cargo test -p ec-services --test bluetooth_live -- --ignored
//! ```

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use ec_services::bluetooth::{self, State};

/// A `dbus-daemon` of our own, killed when the guard drops.
struct PrivateBus(Child);

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn private_bus() -> (PrivateBus, String) {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon on PATH");
    let mut address = String::new();
    BufReader::new(child.stdout.take().expect("piped stdout"))
        .read_line(&mut address)
        .expect("the daemon prints its address first");
    (PrivateBus(child), address.trim().to_owned())
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn the_service_claims_its_name_and_publishes_an_absent_radio() {
    let (_session_bus, session) = private_bus();
    let (_system_bus, system) = private_bus();
    // SAFETY: this is the only test in this binary, and it sets these before
    // any thread of this process reads them.
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &session);
        std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &system);
    }

    let _service = bluetooth::spawn().expect("the service starts on a private bus");

    // A second claim on the same name is refused, not queued.
    assert!(
        bluetooth::spawn().is_err(),
        "a second instance must not take the name"
    );

    // Read the published picture as a client would.
    let connection = zbus::blocking::Connection::session().expect("private session bus");
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        bluetooth::BUS_NAME,
        bluetooth::OBJECT_PATH,
        bluetooth::INTERFACE,
    )
    .expect("proxy");
    let json: String = proxy.get_property("State").expect("State property");
    let picture = State::from_json(&json).expect("the property is a valid picture");
    assert!(picture.devices.is_empty(), "no BlueZ, so no devices");
    assert!(!picture.adapter.powered, "no BlueZ, so no powered radio");
}
