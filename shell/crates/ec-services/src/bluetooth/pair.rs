// SPDX-License-Identifier: AGPL-3.0-only
//! Pairing, as one sequence: Pair, then Trust, then Connect.
//!
//! Trust is what lets a device reconnect later without asking again, so a
//! failed Trust is an error, not a shrug. It was `let _ =` before; a device
//! that paired but was not trusted then looked fine and quietly never came
//! back. Pair blocks until the pairing agent has had its answer, which may be
//! a human typing a PIN.

use std::fmt;

use super::heal::{BlueZ, Class};

/// Which step failed, and how. The step decides the human's next move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairError {
    /// Pairing itself failed: nothing was bonded.
    Pair(Class),
    /// Paired, but could not be marked trusted.
    Trust(Class),
    /// Paired and trusted, but the first connect did not come up.
    Connect(Class),
}

impl PairError {
    /// The failure class, for [`super::explain`].
    pub fn class(self) -> Class {
        match self {
            Self::Pair(class) | Self::Trust(class) | Self::Connect(class) => class,
        }
    }
}

impl fmt::Display for PairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pair(_) => "could not pair with the device",
            Self::Trust(_) => "paired, but could not mark the device as trusted",
            Self::Connect(_) => "paired and trusted, but could not connect",
        })
    }
}

/// Pair `addr`, trust it, and connect. A transient connect failure is retried
/// once; anything else is the answer.
pub fn pair_device(bz: &dyn BlueZ, addr: &str) -> Result<(), PairError> {
    let already_paired = bz
        .snapshot()
        .ok()
        .and_then(|snapshot| {
            snapshot
                .devices
                .iter()
                .find(|device| device.addr.eq_ignore_ascii_case(addr))
                .map(|device| device.paired)
        })
        .unwrap_or(false);
    if !already_paired {
        bz.pair(addr).map_err(PairError::Pair)?;
    }
    bz.set_trusted(addr, true).map_err(PairError::Trust)?;
    match bz.connect(addr) {
        Ok(()) => Ok(()),
        Err(Class::Transient) => bz.connect(addr).map_err(PairError::Connect),
        Err(class) => Err(PairError::Connect(class)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::Fake;
    use super::super::heal::{AdapterView, DeviceView, Snapshot};
    use super::*;
    use crate::status::BtKind;

    const A: &str = "AA:BB:CC:DD:EE:01";

    fn unpaired() -> Result<Snapshot, Class> {
        Ok(Snapshot {
            adapter: Some(AdapterView {
                powered: true,
                discovering: true,
            }),
            devices: vec![DeviceView {
                addr: A.into(),
                name: Some("Keyboard".into()),
                kind: BtKind::Input,
                paired: false,
                trusted: false,
                blocked: false,
                connected: false,
                services_resolved: false,
                audio_profile: false,
                battery: None,
            }],
        })
    }

    #[test]
    fn the_steps_run_in_order() {
        let bz = Fake::new(unpaired());
        assert_eq!(pair_device(&bz, A), Ok(()));
        assert_eq!(bz.calls(), ["snapshot", "pair", "set_trusted", "connect"]);
    }

    /// The regression: a Trusted write that fails must be an error. Before this
    /// the write was `let _ =`, and a device that paired but was not trusted
    /// reported success and never reconnected.
    #[test]
    fn a_failed_trust_write_is_an_error_and_connect_is_not_attempted() {
        let bz = Fake::new(unpaired());
        bz.script("set_trusted", [Err(Class::Other)]);
        assert_eq!(pair_device(&bz, A), Err(PairError::Trust(Class::Other)));
        assert_eq!(bz.count("connect"), 0);
    }

    #[test]
    fn a_transient_connect_is_retried_once() {
        let bz = Fake::new(unpaired());
        bz.script("connect", [Err(Class::Transient), Ok(())]);
        assert_eq!(pair_device(&bz, A), Ok(()));
        assert_eq!(bz.count("connect"), 2);
    }

    #[test]
    fn a_transient_connect_that_fails_again_is_the_answer() {
        let bz = Fake::new(unpaired());
        bz.script("connect", [Err(Class::Transient), Err(Class::Transient)]);
        assert_eq!(pair_device(&bz, A), Err(PairError::Connect(Class::Transient)));
        assert_eq!(bz.count("connect"), 2);
    }

    #[test]
    fn a_rejection_is_not_retried() {
        let bz = Fake::new(unpaired());
        bz.script("connect", [Err(Class::Rejected)]);
        assert_eq!(pair_device(&bz, A), Err(PairError::Connect(Class::Rejected)));
        assert_eq!(bz.count("connect"), 1);
    }

    #[test]
    fn a_refused_pairing_stops_before_trust() {
        let bz = Fake::new(unpaired());
        bz.script("pair", [Err(Class::Rejected)]);
        assert_eq!(pair_device(&bz, A), Err(PairError::Pair(Class::Rejected)));
        assert_eq!(bz.count("set_trusted"), 0);
    }

    #[test]
    fn an_already_paired_device_is_not_paired_again() {
        let paired = Ok(Snapshot {
            adapter: None,
            devices: vec![DeviceView {
                paired: true,
                ..unpaired().unwrap().devices[0].clone()
            }],
        });
        let bz = Fake::new(paired);
        assert_eq!(pair_device(&bz, A), Ok(()));
        assert_eq!(bz.count("pair"), 0);
        assert_eq!(bz.count("connect"), 1);
    }

    #[test]
    fn the_errors_say_which_step_failed_in_plain_words() {
        assert_eq!(
            PairError::Trust(Class::Other).to_string(),
            "paired, but could not mark the device as trusted"
        );
        assert_eq!(PairError::Connect(Class::Gone).class(), Class::Gone);
    }
}
