// SPDX-License-Identifier: AGPL-3.0-only
//! `compose` fuzz target (T-18 §11): an untrusted Compose file and key sequence never panic and stay bounded (T-05). Body:
//! [`apoth_input::fuzz_compose`]. Seeds: `corpus/compose/`, replayed on stable by
//! `apoth-testkit/tests/fuzz_corpus.rs`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    apoth_input::fuzz_compose(data);
});
