// SPDX-License-Identifier: AGPL-3.0-only
//! wasm build of the Apotheosis terminal core for the remote-shell page (ADR 0133).
//!
//! The page is a hand-written JS loader plus a canvas. This crate is everything else: it
//! decodes the mux records the gateway forwards from `apotheosis --server` (ADR 0123),
//! keeps one `apoth-term` terminal per pane from `SnapBegin`/`SnapPage`/`SnapEnd` and then
//! `Tee`/`Resized`, turns keys, text, paste and mouse into the bytes the native terminal
//! would send, and reads a pane out as a flat `u32` array for the canvas.
//!
//! * [`session`] is plain Rust, no pointers, tested natively.
//! * [`render`] is the cell read-out layout.
//! * [`keys`] maps the page's key codes onto `apoth-input`.
//! * [`abi`] is the `extern "C"` surface: a pointer/length ABI over module-owned buffers, no
//!   JS glue generation. It holds no `unsafe` block: buffers the JS side fills are
//!   allocated by `apw_alloc` and found again by pointer, never dereferenced raw. The only
//!   unsafe-flavoured item is the `#[unsafe(no_mangle)]` export attribute.
//!
//! The terminal clock is the host's: every entry point that can advance time takes
//! `now_ms`, and `apoth-term` is built with its clock-free `Instant` (`apoth_term::clock`)
//! because `std::time::Instant::now()` panics on wasm32-unknown-unknown.
//!
//! Replies the local terminal would write to the PTY (DA, DSR, ...) are dropped: the
//! server's own terminal answers, exactly as for a native view. Content is never logged;
//! this crate has no logging.
#![deny(unsafe_code)]

pub mod abi;
pub mod keys;
pub mod render;
pub mod session;

pub use session::Session;
