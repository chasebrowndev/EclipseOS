// SPDX-License-Identifier: AGPL-3.0-only
//! The C ABI a hand-written JS loader drives.
//!
//! Conventions (all numbers are JS numbers: `i32`/`u32`/`f64`, no `i64`, so no BigInt):
//!
//! * A handle is a small positive `u32`; `0` is "none". Pane ids are the wire's `u64` ids,
//!   which the server hands out from 1; an id above `u32::MAX` is ignored.
//! * Bytes JS wants Rust to read go in a buffer from [`apw_alloc`], which JS fills through
//!   `new Uint8Array(memory.buffer, ptr, len)` and releases with [`apw_free`]. Rust finds
//!   the buffer again by its pointer; it never dereferences a pointer it was handed.
//! * Functions that produce bytes put them in the module's result buffer and return the
//!   length: read `new Uint8Array(memory.buffer, apw_result_ptr(), len)` before the next
//!   call. The cell read-out is the same idea in `u32` words ([`apw_words_ptr`]).
//! * `now` is the host clock in milliseconds (`performance.now()`), monotonic.
//! * A `u32` result reaches JS as a signed `i32`; every count here is far below 2^31.
//! * Nothing here panics on bad input; a bad handle, pane or buffer returns 0/-1.
//!
//! The exports are the only `unsafe`-flavoured items in the crate: the `no_mangle` attribute
//! is, in edition 2024, `#[unsafe(no_mangle)]`.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::keys;
use crate::render;
use crate::session::Session;

/// ABI version; bumped when a signature or a read-out layout changes.
pub const ABI_VERSION: u32 = 1;

#[derive(Default)]
struct State {
    sessions: Vec<Option<Session>>,
    bufs: BTreeMap<u32, Vec<u8>>,
    result: Vec<u8>,
    words: Vec<u32>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn ptr_of(v: &[u8]) -> u32 {
    v.as_ptr() as usize as u32
}

impl State {
    fn session(&mut self, h: u32) -> Option<&mut Session> {
        self.sessions
            .get_mut((h as usize).checked_sub(1)?)
            .and_then(Option::as_mut)
    }

    /// The first `len` bytes of the buffer at `ptr`.
    fn input(bufs: &BTreeMap<u32, Vec<u8>>, ptr: u32, len: u32) -> &[u8] {
        bufs.get(&ptr)
            .and_then(|b| b.get(..len as usize))
            .unwrap_or(&[])
    }

    fn give(&mut self, bytes: Vec<u8>) -> u32 {
        self.result = bytes;
        self.result.len() as u32
    }
}

fn pane_id(p: u32) -> u32 {
    p
}

// ---- memory ---------------------------------------------------------------------------

/// A zeroed buffer of `len` bytes (at least 1) JS can fill; returns its address.
#[unsafe(no_mangle)]
pub extern "C" fn apw_alloc(len: u32) -> u32 {
    with(|s| {
        let v = vec![0u8; (len as usize).max(1)];
        let p = ptr_of(&v);
        s.bufs.insert(p, v);
        p
    })
}

/// Release a buffer from [`apw_alloc`].
#[unsafe(no_mangle)]
pub extern "C" fn apw_free(ptr: u32) {
    with(|s| {
        s.bufs.remove(&ptr);
    });
}

/// Address of the result bytes of the last call that returned a byte count.
#[unsafe(no_mangle)]
pub extern "C" fn apw_result_ptr() -> u32 {
    with(|s| ptr_of(&s.result))
}

/// Address of the read-out words of the last [`apw_render`].
#[unsafe(no_mangle)]
pub extern "C" fn apw_words_ptr() -> u32 {
    with(|s| s.words.as_ptr() as usize as u32)
}

/// [`ABI_VERSION`].
#[unsafe(no_mangle)]
pub extern "C" fn apw_abi_version() -> u32 {
    ABI_VERSION
}

// ---- sessions -------------------------------------------------------------------------

/// A new session handle.
#[unsafe(no_mangle)]
pub extern "C" fn apw_session_new() -> u32 {
    with(|s| {
        let slot = s.sessions.iter().position(Option::is_none);
        let i = slot.unwrap_or_else(|| {
            s.sessions.push(None);
            s.sessions.len() - 1
        });
        s.sessions[i] = Some(Session::new());
        i as u32 + 1
    })
}

/// Drop a session and every terminal in it.
#[unsafe(no_mangle)]
pub extern "C" fn apw_session_free(h: u32) {
    with(|s| {
        if let Some(slot) = (h as usize)
            .checked_sub(1)
            .and_then(|i| s.sessions.get_mut(i))
        {
            *slot = None;
        }
    });
}

/// Raw WebSocket bytes (any chunking of the record stream). Returns `ST_*` bits (see
/// `session`): 1 dirty, 2 welcome, 4 panes changed, 8 refused, 16 fatal, 32 exited,
/// 64 lease, 128 outbox has records, 256 resync queued.
#[unsafe(no_mangle)]
pub extern "C" fn apw_feed_mux(h: u32, ptr: u32, len: u32, now: f64) -> u32 {
    with(|s| {
        let State { sessions, bufs, .. } = s;
        let data = State::input(bufs, ptr, len);
        (h as usize)
            .checked_sub(1)
            .and_then(|i| sessions.get_mut(i))
            .and_then(Option::as_mut)
            .map_or(0, |ses| ses.feed_mux(data, now as u64))
    })
}

/// Advance timers; returns `ST_*` bits. Call at animation-frame rate while panes exist.
#[unsafe(no_mangle)]
pub extern "C" fn apw_tick(h: u32, now: f64) -> u32 {
    with(|s| s.session(h).map_or(0, |ses| ses.tick(now as u64)))
}

/// Records the session queued itself (resyncs), as bytes to send; returns the length.
#[unsafe(no_mangle)]
pub extern "C" fn apw_take_out(h: u32) -> u32 {
    with(|s| {
        let v = s.session(h).map(Session::take_out).unwrap_or_default();
        s.give(v)
    })
}

// ---- records to send ------------------------------------------------------------------

/// `Hello`; `client` is a UTF-8 name at `ptr`/`len`. Returns the record length.
#[unsafe(no_mangle)]
pub extern "C" fn apw_encode_hello(ptr: u32, len: u32) -> u32 {
    with(|s| {
        let name = String::from_utf8_lossy(State::input(&s.bufs, ptr, len)).into_owned();
        s.give(Session::encode_hello(&name))
    })
}

/// `Attach`.
#[unsafe(no_mangle)]
pub extern "C" fn apw_encode_attach() -> u32 {
    with(|s| s.give(Session::encode_attach()))
}

/// `Detach`.
#[unsafe(no_mangle)]
pub extern "C" fn apw_encode_detach() -> u32 {
    with(|s| s.give(Session::encode_detach()))
}

/// `Resync` for a pane.
#[unsafe(no_mangle)]
pub extern "C" fn apw_encode_resync(pane: u32) -> u32 {
    with(|s| s.give(Session::encode_resync(pane_id(pane))))
}

/// `Input` records carrying the `len` bytes at `ptr` for a pane's PTY.
#[unsafe(no_mangle)]
pub extern "C" fn apw_encode_input(pane: u32, ptr: u32, len: u32) -> u32 {
    with(|s| {
        let v = Session::encode_input(pane_id(pane), State::input(&s.bufs, ptr, len));
        s.give(v)
    })
}

/// `Resize` for a pane; cell pixel size 0 = unknown.
#[unsafe(no_mangle)]
pub extern "C" fn apw_encode_resize(
    pane: u32,
    rows: u32,
    cols: u32,
    cell_w: u32,
    cell_h: u32,
) -> u32 {
    let c = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
    with(|s| {
        s.give(Session::encode_resize(
            pane_id(pane),
            c(rows),
            c(cols),
            c(cell_w),
            c(cell_h),
        ))
    })
}

// ---- keyboard, text, paste, mouse -----------------------------------------------------

fn modes_of(s: &mut State, h: u32, pane: u32) -> apoth_input::InputModes {
    s.session(h)
        .and_then(|ses| ses.input_modes(pane_id(pane)))
        .unwrap_or_default()
}

/// The raw PTY bytes for a key (not wrapped in a record; wrap with [`apw_encode_input`]).
/// `code`: a Unicode scalar for text keys, `0x110000 + id` for functional keys (see
/// `keys::named`), `0x110100 + n` for Fn. `mods`: shift 1, alt 2, ctrl 4, super 8.
/// `kind`: 0 press, 1 repeat, 2 release. `text` is what the key types. `shifted`/`base`
/// are code points or 0. Returns the byte count (0 = send nothing).
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn apw_key(
    h: u32,
    pane: u32,
    code: u32,
    mods: u32,
    kind: u32,
    text_ptr: u32,
    text_len: u32,
    shifted: u32,
    base: u32,
) -> u32 {
    with(|s| {
        let modes = modes_of(s, h, pane);
        let text = String::from_utf8_lossy(State::input(&s.bufs, text_ptr, text_len)).into_owned();
        let v = keys::key(modes, code, mods as u8, kind as u8, &text, shifted, base);
        s.give(v)
    })
}

/// Committed soft-keyboard or IME text, as PTY bytes.
#[unsafe(no_mangle)]
pub extern "C" fn apw_text(h: u32, pane: u32, ptr: u32, len: u32) -> u32 {
    with(|s| {
        let modes = modes_of(s, h, pane);
        let text = String::from_utf8_lossy(State::input(&s.bufs, ptr, len)).into_owned();
        let v = keys::text(modes, &text);
        s.give(v)
    })
}

/// A paste, as PTY bytes (sanitised, newline-translated, bracketed under mode 2004).
#[unsafe(no_mangle)]
pub extern "C" fn apw_paste(h: u32, pane: u32, ptr: u32, len: u32) -> u32 {
    with(|s| {
        let modes = modes_of(s, h, pane);
        let v = keys::paste(modes, State::input(&s.bufs, ptr, len));
        s.give(v)
    })
}

/// A mouse event, as PTY bytes (0 = the pane's mouse mode does not report it).
/// `button`: 0 left, 1 middle, 2 right, 3..6 wheel up/down/left/right, else none.
/// `kind`: 0 press, 1 release, 2 motion.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn apw_mouse(
    h: u32,
    pane: u32,
    button: u32,
    kind: u32,
    mods: u32,
    col: u32,
    row: u32,
    px: u32,
    py: u32,
) -> u32 {
    with(|s| {
        let modes = modes_of(s, h, pane);
        let v = keys::mouse(
            modes,
            button as u8,
            kind as u8,
            mods as u8,
            (col, row),
            (px, py),
        );
        s.give(v)
    })
}

// ---- panes ----------------------------------------------------------------------------

/// Panes with a terminal.
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_count(h: u32) -> u32 {
    with(|s| s.session(h).map_or(0, |ses| ses.pane_ids().count() as u32))
}

/// The id of the `i`th pane (ascending), 0 if none.
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_id(h: u32, i: u32) -> u32 {
    with(|s| {
        s.session(h)
            .and_then(|ses| ses.pane_ids().nth(i as usize))
            .unwrap_or(0)
    })
}

/// 1 if the pane's screen changed since its last [`apw_render`].
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_dirty(h: u32, pane: u32) -> u32 {
    with(|s| {
        s.session(h)
            .and_then(|ses| ses.pane(pane_id(pane)).map(|p| u32::from(p.dirty)))
            .unwrap_or(0)
    })
}

/// Read a pane out, `back` rows into scrollback. Returns the word count (0 = no such pane);
/// the words are at [`apw_words_ptr`] in the layout documented in `render`.
#[unsafe(no_mangle)]
pub extern "C" fn apw_render(h: u32, pane: u32, back: u32) -> u32 {
    with(|s| {
        let State {
            sessions, words, ..
        } = s;
        let p = (h as usize)
            .checked_sub(1)
            .and_then(|i| sessions.get_mut(i))
            .and_then(Option::as_mut)
            .and_then(|ses| ses.pane_mut(pane_id(pane)));
        match p {
            Some(p) => {
                render::read_out(p, back as usize, words);
                words.len() as u32
            }
            None => {
                words.clear();
                0
            }
        }
    })
}

/// Scrollback rows available for `pane` (0 on the alternate screen).
#[unsafe(no_mangle)]
pub extern "C" fn apw_history_rows(h: u32, pane: u32) -> u32 {
    with(|s| {
        s.session(h)
            .and_then(|ses| {
                ses.pane(pane_id(pane))
                    .map(|p| render::history_rows(&p.term))
            })
            .unwrap_or(0) as u32
    })
}

/// The pane's title (UTF-8, in the result buffer).
#[unsafe(no_mangle)]
pub extern "C" fn apw_title(h: u32, pane: u32) -> u32 {
    with(|s| {
        let v = s
            .session(h)
            .and_then(|ses| {
                ses.pane(pane_id(pane))
                    .map(|p| p.term.title().as_bytes().to_vec())
            })
            .unwrap_or_default();
        s.give(v)
    })
}

/// The hyperlink URI under `(row, col)` of the read-out taken with the same `back`.
#[unsafe(no_mangle)]
pub extern "C" fn apw_link(h: u32, pane: u32, back: u32, row: u32, col: u32) -> u32 {
    with(|s| {
        let v = s
            .session(h)
            .and_then(|ses| ses.pane(pane_id(pane)))
            .and_then(|p| render::link_at(p, back as usize, row as usize, col as usize))
            .map(String::into_bytes)
            .unwrap_or_default();
        s.give(v)
    })
}

/// Bells since the last call.
#[unsafe(no_mangle)]
pub extern "C" fn apw_take_bell(h: u32, pane: u32) -> u32 {
    with(|s| s.session(h).map_or(0, |ses| ses.take_bell(pane_id(pane))))
}

// ---- session facts --------------------------------------------------------------------

/// The session name from `Welcome` (UTF-8 in the result buffer); 0 length before it.
#[unsafe(no_mangle)]
pub extern "C" fn apw_session_name(h: u32) -> u32 {
    with(|s| {
        let v = s
            .session(h)
            .and_then(|ses| ses.welcome().map(|w| w.2.clone().into_bytes()))
            .unwrap_or_default();
        s.give(v)
    })
}

/// Why the server refused the stream (UTF-8 in the result buffer).
#[unsafe(no_mangle)]
pub extern "C" fn apw_refusal(h: u32) -> u32 {
    with(|s| {
        let v = s
            .session(h)
            .and_then(|ses| ses.refusal().map(|r| r.as_bytes().to_vec()))
            .unwrap_or_default();
        s.give(v)
    })
}

/// Lease seconds remaining from the last `Lease` record, -1 if none arrived.
#[unsafe(no_mangle)]
pub extern "C" fn apw_lease_remaining(h: u32) -> i32 {
    with(|s| {
        s.session(h)
            .and_then(|ses| ses.lease())
            .map_or(-1, |(_, r)| r.min(i32::MAX as u32) as i32)
    })
}

/// 1 if the last `Lease` said the session is shared.
#[unsafe(no_mangle)]
pub extern "C" fn apw_lease_shared(h: u32) -> u32 {
    with(|s| {
        s.session(h)
            .and_then(|ses| ses.lease())
            .map_or(0, |(sh, _)| u32::from(sh))
    })
}

/// Why the last lease request was refused (UTF-8 in the result buffer).
#[unsafe(no_mangle)]
pub extern "C" fn apw_lease_denied(h: u32) -> u32 {
    with(|s| {
        let v = s
            .session(h)
            .and_then(|ses| ses.lease_denied().map(|r| r.as_bytes().to_vec()))
            .unwrap_or_default();
        s.give(v)
    })
}

// ---- probe (the differential test only) -----------------------------------------------

/// Open a standalone pane no server feeds, with the default configuration, keeping its
/// replies and events. Only in builds with the `probe` feature.
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_open(
    h: u32,
    pane: u32,
    rows: u32,
    cols: u32,
    major: u32,
    minor: u32,
    patch: u32,
) {
    with(|s| {
        if let Some(ses) = s.session(h) {
            ses.open_probe(
                pane_id(pane),
                rows as usize,
                cols as usize,
                (major, minor, patch),
            );
        }
    });
}

/// Feed raw terminal bytes to a pane directly.
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_feed(h: u32, pane: u32, ptr: u32, len: u32, now: f64) -> u32 {
    with(|s| {
        let State { sessions, bufs, .. } = s;
        let data = State::input(bufs, ptr, len);
        (h as usize)
            .checked_sub(1)
            .and_then(|i| sessions.get_mut(i))
            .and_then(Option::as_mut)
            .map_or(0, |ses| ses.feed_pane(pane_id(pane), data, now as u64))
    })
}

/// Resize a pane directly.
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_resize(h: u32, pane: u32, rows: u32, cols: u32) {
    with(|s| {
        if let Some(ses) = s.session(h) {
            ses.resize_pane(pane_id(pane), rows as usize, cols as usize);
        }
    });
}

/// The replies the pane's terminal wrote since the last call (result buffer).
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_take_replies(h: u32, pane: u32) -> u32 {
    with(|s| {
        let v = s
            .session(h)
            .map(|ses| ses.take_replies(pane_id(pane)))
            .unwrap_or_default();
        s.give(v)
    })
}

#[cfg(feature = "probe")]
fn lp(out: &mut Vec<u8>, item: &str) {
    out.extend_from_slice(&(item.len() as u32).to_le_bytes());
    out.extend_from_slice(item.as_bytes());
}

/// The events since the last call, each `u32 LE length | UTF-8` (result buffer).
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_take_events(h: u32, pane: u32) -> u32 {
    with(|s| {
        let mut v = Vec::new();
        if let Some(ses) = s.session(h) {
            for e in ses.take_events(pane_id(pane)) {
                lp(&mut v, &e);
            }
        }
        s.give(v)
    })
}

/// Image placements of the active screen, each `u32 LE length | UTF-8` (result buffer).
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_placements(h: u32, pane: u32) -> u32 {
    with(|s| {
        let mut v = Vec::new();
        if let Some(p) = s.session(h).and_then(|ses| ses.pane(pane_id(pane))) {
            for e in render::placements(&p.term) {
                lp(&mut v, &e);
            }
        }
        s.give(v)
    })
}

/// Text of row `i` of the primary screen's scrollback (result buffer), or `-1` past
/// the end. Reads the primary screen even while the alternate one is showing.
#[cfg(feature = "probe")]
#[unsafe(no_mangle)]
pub extern "C" fn apw_pane_history_row(h: u32, pane: u32, i: u32) -> i32 {
    with(|s| {
        let row = s
            .session(h)
            .and_then(|ses| ses.pane(pane_id(pane)))
            .and_then(|p| render::primary_history_text(&p.term, i as usize));
        match row {
            Some(t) => s.give(t.into_bytes()) as i32,
            None => -1,
        }
    })
}
