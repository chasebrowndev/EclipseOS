// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-greeter-run`: starts the glass greeter for greetd (ADR 0089, 0126).
//! **TCB.**
//!
//! This is the kiosk compositor's client, and the one place that can see how
//! the greeter ended: the compositor only learns that its client is gone.
//! So when `ec-greeter-ui` is missing, cannot start or dies, this leaves a
//! marker for `ec-greeter-session`, which then runs the text login
//! (`ec-greeter-tty`, ADR 0126 amendment 2026-12-15). A greeter that exits 0
//! has started a session, and leaves nothing.

use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitCode};

/// The glass greeter (ADR 0126). Its executable name is what the compositor's
/// glass allow-list matches.
const GREETER_UI: &str = "/usr/lib/eclipse/ec-greeter-ui";
/// Where the failure is recorded: the `greeter` user's own cache, made by
/// `tmpfiles.conf`. `ec-greeter-session` reads and removes it.
const MARKER: &str = "/var/cache/eclipse-greeter/failed";

fn main() -> ExitCode {
    if !Path::new(GREETER_UI).is_file() {
        return failed(&format!("{GREETER_UI} is not installed"));
    }
    match Command::new(GREETER_UI).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        // greetd stopping the greeter is not a failure of it.
        Ok(status) if matches!(status.signal(), Some(libc::SIGTERM | libc::SIGHUP | libc::SIGINT)) => {
            ExitCode::SUCCESS
        }
        Ok(status) => failed(&format!("{GREETER_UI} ended with {status}")),
        Err(e) => failed(&format!("{GREETER_UI}: {e}")),
    }
}

/// Record it and say it. The marker is best effort: with no cache directory the
/// session script still sees a failed compositor exit, and the journal has this.
fn failed(why: &str) -> ExitCode {
    let _ = writeln!(
        std::io::stderr(),
        "ec-greeter-run: {why}; the text login will start"
    );
    let _ = std::fs::write(MARKER, b"greeter\n");
    ExitCode::FAILURE
}
