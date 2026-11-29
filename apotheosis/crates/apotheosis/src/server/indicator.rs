// SPDX-License-Identifier: AGPL-3.0-only
//! The compositor's remote-shell indicator, as the server sees it (ADR 0134).
//!
//! "No indicator, no shell": the server grants a lease only after the compositor accepted
//! the report that says so, and drops the lease when a later report is refused. The
//! compositor draws; the server, which enforces the lease, is the only reporter.
//!
//! The compositor side (the gated `remote_shell_state` method) lands with M5. Until it
//! does, the real indicator refuses every report, so no lease is ever granted.

/// What the compositor is told. A closed set: no text but the device label, which it treats
/// as data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// No lease. The indicator is not drawn.
    Locked,
    /// A shell could be opened right now (a lease is live, nobody attached).
    Unlocked { remaining_s: u32, device: String },
    /// A remote view is attached.
    Attached {
        remaining_s: u32,
        views: u32,
        device: String,
    },
}

/// Why a report did not go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refused;

pub(crate) trait Indicator {
    /// Tell the compositor. `Err` means it is absent, off for this add-on or refused.
    fn report(&mut self, state: &State) -> Result<(), Refused>;
}

/// The default until the compositor side exists: always refuses.
pub(crate) struct Unavailable;

impl Indicator for Unavailable {
    fn report(&mut self, state: &State) -> Result<(), Refused> {
        // Reporting "locked" can never harm, so it is always accepted.
        if matches!(state, State::Locked) {
            Ok(())
        } else {
            Err(Refused)
        }
    }
}

/// Debug builds only: `APOTH_TEST_INDICATOR=ok` accepts reports, `refuse` refuses them, and
/// `file:/path` accepts and appends one line per report so a test can read them back.
#[cfg(debug_assertions)]
pub(crate) struct Test {
    accept: bool,
    log: Option<std::path::PathBuf>,
}

#[cfg(debug_assertions)]
impl Indicator for Test {
    fn report(&mut self, state: &State) -> Result<(), Refused> {
        if let Some(p) = &self.log {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
            {
                let _ = writeln!(f, "{}", line(state));
            }
        }
        if self.accept || matches!(state, State::Locked) {
            Ok(())
        } else {
            Err(Refused)
        }
    }
}

/// One line per report, for the test double (no content: states and the device label only).
#[cfg(debug_assertions)]
fn line(s: &State) -> String {
    match s {
        State::Locked => "locked".to_owned(),
        State::Unlocked {
            remaining_s,
            device,
        } => format!("unlocked {remaining_s} {device}"),
        State::Attached {
            remaining_s,
            views,
            device,
        } => format!("attached {remaining_s} {views} {device}"),
    }
}

/// The indicator this server uses.
pub(crate) fn open() -> Box<dyn Indicator> {
    #[cfg(debug_assertions)]
    if let Some(v) = std::env::var_os("APOTH_TEST_INDICATOR") {
        let v = v.to_string_lossy();
        if let Some(path) = v.strip_prefix("file:") {
            return Box::new(Test {
                accept: true,
                log: Some(path.into()),
            });
        }
        return Box::new(Test {
            accept: v == "ok",
            log: None,
        });
    }
    Box::new(Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_refuses_everything_but_locked() {
        let mut i = Unavailable;
        assert!(i.report(&State::Locked).is_ok());
        let u = State::Unlocked {
            remaining_s: 10,
            device: "x".into(),
        };
        assert_eq!(i.report(&u), Err(Refused));
    }
}
