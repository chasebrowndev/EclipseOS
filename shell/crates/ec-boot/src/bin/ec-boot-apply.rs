// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-boot-apply`: the root entry point of the startup settings. **TCB.**
//! Installed to /usr/lib/eclipse/ec-boot-apply and run only through pkexec under
//! polkit action org.eclipse.boot.apply, or by the installer inside the target
//! chroot.
//!
//!     ec-boot-apply apply  < menu=on|off, messages=on|off, palette=on|off
//!     ec-boot-apply reset
//!
//! `reset` is the shipped default (hidden, quiet, warm). Any other argv exits 2
//! before anything else. It edits `limine.conf` and `/etc/eclipse/boot.conf`
//! and nothing else; widening that is the privilege change to review.

use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

use ec_boot::{apply, BootConfig, Error, MAX_INPUT};

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [verb] = args.as_slice() else {
        return ExitCode::from(2);
    };
    let cfg = match verb.to_str() {
        Some("reset") => Ok(BootConfig::default()),
        Some("apply") => read_input(),
        _ => return ExitCode::from(2),
    };
    // SAFETY: `geteuid` is always safe; it cannot fail and touches no memory.
    if unsafe { libc::geteuid() } != 0 {
        return ExitCode::from(1);
    }
    match cfg.and_then(|c| apply(Path::new("/"), &c)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ec-boot-apply: {e}");
            ExitCode::from(if matches!(e, Error::Invalid(_)) { 2 } else { 3 })
        }
    }
}

fn read_input() -> Result<BootConfig, Error> {
    let mut bytes = Vec::new();
    // One byte over, so an oversize input fails to parse rather than truncating.
    std::io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::Io(format!("stdin: {e}")))?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err(Error::Invalid("too long".into()));
    }
    let text = String::from_utf8(bytes).map_err(|_| Error::Invalid("not utf-8".into()))?;
    BootConfig::parse(&text)
}
