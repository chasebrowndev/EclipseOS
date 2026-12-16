// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-bluetoothd`: keeps Bluetooth working for the session and serves its
//! state on `org.eclipse.Services.Bluetooth`.
//!
//! Its own user unit (`packaging/ec-bluetoothd.service`), so healing works with
//! or without a taskbar. Not TCB: it holds no capability and enforces no
//! policy. The API is documented in `ec_services::bluetooth`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let _service = match ec_services::bluetooth::spawn() {
        Ok(service) => service,
        Err(err) => {
            // Journald picks stderr up. Not fatal to the session: Bluetooth
            // still works through BlueZ's own rules, and the unit retries.
            eprintln!("ec-bluetoothd: cannot start: {err}");
            return ExitCode::FAILURE;
        }
    };
    // The bus connections and the core run on their own threads.
    loop {
        std::thread::park();
    }
}
