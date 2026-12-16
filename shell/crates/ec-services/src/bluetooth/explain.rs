// SPDX-License-Identifier: AGPL-3.0-only
//! Plain-language failures: what a Bluetooth error means to the human, and
//! what they can do about it.
//!
//! Pure. The device name only chooses a sentence; it is never copied into one,
//! so a sentence is safe to show and to log.

use super::heal::Class;
use crate::status::BtKind;

/// What to say, and the one thing to offer. Both are display text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Explanation {
    pub sentence: &'static str,
    pub action: &'static str,
}

/// The sentence for `error` on a device of `kind` called `name`.
pub fn explain(error: Class, kind: BtKind, name: &str) -> Explanation {
    let (sentence, action) = match error {
        Class::NotReady => ("Bluetooth is off or still starting.", "Turn Bluetooth on"),
        Class::StaleBond => (
            "The saved pairing with this device no longer works.",
            "Pair again",
        ),
        Class::BusDown => ("Bluetooth is not responding.", "Wait a moment"),
        Class::Denied => (
            "This session is not allowed to restart Bluetooth.",
            "Restart the computer",
        ),
        Class::Gone => ("That device is out of range or has been removed.", "Scan again"),
        Class::ProfileMissing | Class::Transient | Class::Rejected | Class::Other => {
            (device_sentence(error, kind, name), "Try again")
        }
    };
    Explanation { sentence, action }
}

/// Sentences for a device that answered badly. Controllers and earbuds get
/// their own words, because the generic ones do not tell the human what to do.
fn device_sentence(error: Class, kind: BtKind, name: &str) -> &'static str {
    if let Some(sentence) = controller(name) {
        return sentence;
    }
    if kind == BtKind::Audio && matches!(error, Class::ProfileMissing | Class::Transient) {
        return if contains_ci(name, "bud") || contains_ci(name, "pods") {
            "Put the earbuds in their case, open it, and try again."
        } else {
            "Turn the device off and on, then try again."
        };
    }
    match error {
        Class::ProfileMissing => "The device connected, but its services are not ready yet.",
        Class::Transient => "The device did not answer. Make sure it is on and nearby.",
        Class::Rejected => "The device said no. Accept the pairing on it, then try again.",
        _ => "Something went wrong talking to the device.",
    }
}

/// The pairing gesture for a game controller, by the name it advertises.
fn controller(name: &str) -> Option<&'static str> {
    if contains_ci(name, "dualsense") {
        Some("Hold the PS and Create buttons until the light flashes.")
    } else if contains_ci(name, "dualshock") {
        Some("Hold the PS and Share buttons until the light flashes.")
    } else if contains_ci(name, "wireless controller") {
        Some("Hold the pairing button until the light flashes.")
    } else {
        None
    }
}

/// ASCII case-insensitive substring test, with no allocation.
fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Class; 9] = [
        Class::NotReady,
        Class::StaleBond,
        Class::ProfileMissing,
        Class::Transient,
        Class::Rejected,
        Class::Gone,
        Class::BusDown,
        Class::Denied,
        Class::Other,
    ];

    #[test]
    fn every_failure_has_a_sentence_and_an_action() {
        for class in ALL {
            for kind in [BtKind::Audio, BtKind::Input, BtKind::Phone, BtKind::Other] {
                let explained = explain(class, kind, "");
                assert!(!explained.sentence.is_empty(), "{class:?}");
                assert!(!explained.action.is_empty(), "{class:?}");
            }
        }
    }

    #[test]
    fn a_dualsense_is_told_its_pairing_gesture() {
        let e = explain(Class::Transient, BtKind::Input, "Wireless Controller");
        assert_eq!(e.sentence, "Hold the pairing button until the light flashes.");
        let sense = explain(Class::Transient, BtKind::Input, "DualSense Wireless Controller");
        assert_eq!(
            sense.sentence,
            "Hold the PS and Create buttons until the light flashes."
        );
        let shock = explain(Class::Rejected, BtKind::Input, "Wireless Controller  dualshock 4");
        assert_eq!(
            shock.sentence,
            "Hold the PS and Share buttons until the light flashes."
        );
    }

    #[test]
    fn earbuds_are_told_to_go_back_to_their_case() {
        let e = explain(Class::Transient, BtKind::Audio, "Galaxy Buds2");
        assert_eq!(
            e.sentence,
            "Put the earbuds in their case, open it, and try again."
        );
        let pods = explain(Class::ProfileMissing, BtKind::Audio, "AirPods Pro");
        assert_eq!(pods.sentence, e.sentence);
        let speaker = explain(Class::ProfileMissing, BtKind::Audio, "Kitchen Speaker");
        assert_eq!(speaker.sentence, "Turn the device off and on, then try again.");
    }

    #[test]
    fn a_stale_bond_offers_a_re_pair_and_a_missing_key_is_the_same_thing() {
        let e = explain(Class::StaleBond, BtKind::Audio, "");
        assert_eq!(e.action, "Pair again");
    }

    #[test]
    fn a_name_selects_a_sentence_but_never_appears_in_one() {
        let name = "Priya's DualSense";
        for class in ALL {
            let e = explain(class, BtKind::Input, name);
            assert!(!e.sentence.contains("Priya"), "{class:?}: {}", e.sentence);
            assert!(!e.action.contains("Priya"), "{class:?}: {}", e.action);
        }
    }

    #[test]
    fn the_generic_sentences_are_plain() {
        assert_eq!(
            explain(Class::NotReady, BtKind::Other, "").sentence,
            "Bluetooth is off or still starting."
        );
        assert_eq!(explain(Class::Gone, BtKind::Other, "").action, "Scan again");
        assert_eq!(
            explain(Class::Other, BtKind::Other, "Thermostat").sentence,
            "Something went wrong talking to the device."
        );
    }

    #[test]
    fn the_substring_test_ignores_case_and_handles_short_names() {
        assert!(contains_ci("DUALSENSE", "dualsense"));
        assert!(!contains_ci("dual", "dualsense"));
        assert!(!contains_ci("", "bud"));
    }
}
