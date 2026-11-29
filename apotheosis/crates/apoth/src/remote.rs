// SPDX-License-Identifier: AGPL-3.0-only
//! `apoth remote ...`: the owner's side of the remote-shell add-on (ADR 0133). It hands the
//! arguments to `ec-remote-gateway`, which the `eclipseos-remote-shell` package installs next
//! to this binary. Nothing here can start a lease; that needs the master password on the phone.

use std::os::unix::process::CommandExt;
use std::process::Command;

const HELP: &str = "usage: apoth remote <command>\n\
  setup [--dry-run]    connect to Tailscale and record this machine's tailnet address\n\
  passwd               set the master password you will type on your phone\n\
  share [SESSION]      let your phone unlock a session (default: remote); starts it if needed\n\
  unshare [SESSION]    take it back; ends any running lease\n\
  lock                 end every lease now\n\
  status               what is shared, locked or unlocked\n";

pub(crate) fn run(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        eprint!("{HELP}");
        return if args.is_empty() { 2 } else { 0 };
    }
    // `serve` is the unit's job; refusing it here keeps the owner's CLI to the owner's verbs.
    if !matches!(
        args[0].as_str(),
        "setup" | "passwd" | "share" | "unshare" | "lock" | "status"
    ) {
        eprintln!("apoth remote: unknown command {:?}\n\n{HELP}", args[0]);
        return 2;
    }
    let exe = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("ec-remote-gateway")))
        .filter(|p| p.is_file());
    let Some(exe) = exe else {
        eprintln!(
            "apoth remote: the remote-shell add-on is not installed \
             (pacman -S eclipseos-remote-shell)"
        );
        return 1;
    };
    // exec only returns on failure.
    let e = Command::new(exe).args(args).exec();
    eprintln!("apoth remote: cannot run the gateway: {e}");
    1
}
