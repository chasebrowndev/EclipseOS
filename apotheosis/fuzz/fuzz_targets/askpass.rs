// SPDX-License-Identifier: AGPL-3.0-only
//! `askpass` fuzz target (T-18 §11): the askpass-socket request (T-22 §3) decoder never panics and a decoded request re-encodes to itself. Body:
//! [`apoth_proto::askpass::fuzz_askpass`]. Seeds: `corpus/askpass/`, replayed on stable by
//! `apoth-testkit/tests/fuzz_corpus.rs`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    apoth_proto::askpass::fuzz_askpass(data);
});
