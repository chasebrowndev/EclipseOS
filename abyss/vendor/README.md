<!-- SPDX-License-Identifier: AGPL-3.0-only -->
# vendor/

`smithay/` is smithay 0.7.0 from crates.io (MIT, third-party, so no SPDX
headers added) with two changes applied: `docs/decisions/0079-smithay-argb-frame.patch` to
`src/xwayland/xwm/mod.rs` (ADR 0079) and
`docs/decisions/0136-smithay-text-input-password.patch` to
`src/wayland/text_input/text_input_handle.rs` (ADR 0136). To re-derive: unpack
the crate, `patch -p1` each file. Drop this directory when upstream smithay carries the fix.
It also carries `#![allow(warnings, clippy::all)]` in `src/lib.rs` so our `-D warnings` gate does not lint upstream code.
