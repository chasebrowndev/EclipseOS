// SPDX-License-Identifier: Apache-2.0
//! The Compose layer (T-05 §1, INPUT-72..-76, ADR 0125): XCompose tables built by kbvm's
//! pure-Rust compose module, fed one keysym per key press. No libxkbcommon, no C.
//!
//! Two ways to build a table:
//! - [`table_from_environment`] follows the XCompose search order (INPUT-72): `XCOMPOSEFILE`,
//!   `$XDG_CONFIG_HOME/XCompose`, `~/.XCompose`, then the locale's file. It reads the user's
//!   files and the locale index, so the caller runs it off the main thread (PERFORMANCE-87)
//!   and hands the result to `KbvmBackend::set_compose`.
//! - [`table_from_bytes`] is hermetic: it reads nothing but the bytes given. It is what the
//!   tests and [`fuzz_compose`] use, so no result depends on the host's locale files.
//!
//! Includes are never followed on the hermetic path: the builder's include limit is zero, so
//! kbvm skips each `include` line before it opens a file (kbvm `compose.rs`, the
//! `max_includes` check precedes `fs::read`). Modifier-qualified lines (INPUT-75) parse and
//! their modifiers are ignored, as in kbvm. Nothing in this module logs; composed text and
//! keysyms are content (T-05 §7).

use crate::backend::InlineText;
use crate::backend_kbvm::Discard;
use kbvm::Keysym;
use kbvm::xkb::Context;
use kbvm::xkb::compose::{ComposeTable, FeedResult, State};

/// A loaded Compose table, as [`table_from_environment`] and [`table_from_bytes`] return it.
pub use kbvm::xkb::compose::ComposeTable as Table;

/// Largest output string that fits the inline text (see [`InlineText`]). A longer rule
/// output is dropped (emits nothing) rather than truncated.
pub const MAX_TEXT: usize = 16;

/// Largest Compose file the hermetic builder accepts.
pub const MAX_FILE_BYTES: usize = 256 * 1024;

/// Rule statements the hermetic builder processes before it stops.
const MAX_STATEMENTS: u64 = 50_000;

/// Compose rules the hermetic builder keeps.
const MAX_RULES: u64 = 4_096;

/// What one keysym did to the sequence: INPUT-74's four statuses with the output owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fed {
    /// A modifier, or a key outside any sequence: the sequence state is unchanged.
    Ignored,
    /// The keysym continues a sequence that is not complete yet.
    Pending,
    /// The keysym does not continue the sequence. The sequence is discarded and the keysym is
    /// not re-fed to the table (INPUT-74).
    Aborted,
    /// The sequence completed. `text` is the output string, empty when the rule gives a keysym
    /// only or a string longer than [`MAX_TEXT`]. `keysym` is the rule's output keysym, if any.
    Composed {
        /// The output string.
        text: InlineText,
        /// The output keysym.
        keysym: Option<Keysym>,
    },
}

/// A Compose table and its current sequence state.
#[derive(Debug)]
pub struct Compose {
    table: ComposeTable,
    state: State,
}

impl Compose {
    /// Wrap a built table, idle.
    pub fn new(table: ComposeTable) -> Self {
        let state = table.create_state();
        Compose { table, state }
    }

    /// Drop any half-typed sequence (focus loss, keymap change).
    pub fn reset(&mut self) {
        self.state = self.table.create_state();
    }

    /// Whether a sequence is in progress.
    pub fn is_pending(&self) -> bool {
        self.state != self.table.create_state()
    }

    /// Advance the sequence by one keysym. Constant time per call (INPUT-73), no allocation.
    pub fn feed(&mut self, sym: Keysym) -> Fed {
        match self.table.feed(&mut self.state, sym) {
            None => Fed::Ignored,
            Some(FeedResult::Pending) => Fed::Pending,
            Some(FeedResult::Aborted) => Fed::Aborted,
            Some(FeedResult::Composed { string, keysym }) => match string {
                Some(s) if s.len() > MAX_TEXT => Fed::Composed {
                    text: InlineText::default(),
                    keysym: None,
                },
                Some(s) => Fed::Composed {
                    text: InlineText::new(s),
                    keysym,
                },
                None => Fed::Composed {
                    text: InlineText::default(),
                    keysym,
                },
            },
        }
    }
}

/// A context that reads no environment and follows no include, for hermetic builds.
fn hermetic_context() -> Context {
    let mut cb = Context::builder();
    cb.enable_default_includes(false);
    cb.enable_environment(false);
    cb.max_includes(0);
    cb.max_include_depth(0);
    cb.max_compose_rules(MAX_RULES);
    cb.max_runtime(MAX_STATEMENTS);
    cb.build()
}

/// Build a table from the bytes of one Compose file and nothing else (no includes, no
/// environment). `None` when the file is larger than [`MAX_FILE_BYTES`] or kbvm finds no
/// table. Malformed lines are skipped by kbvm; they never make the build panic.
pub fn table_from_bytes(bytes: &[u8]) -> Option<ComposeTable> {
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    let ctx = hermetic_context();
    let mut builder = ctx.compose_table_builder();
    builder.buffer(bytes);
    builder.build(Discard)
}

/// Build a table from one explicit file (`keyboard.compose-file`, INPUT-72). The file replaces
/// the environment search order, as kbvm's top-level file does; includes are followed as the
/// environment path follows them. At most [`MAX_FILE_BYTES`] are read: a larger, missing or
/// unreadable file gives `None`. Reads a file: call it off the main thread.
pub fn table_from_file(path: &std::path::Path) -> Option<ComposeTable> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    let ctx = Context::default();
    let mut builder = ctx.compose_table_builder();
    builder.buffer(&bytes);
    builder.build(Discard)
}

/// Build the user's table in the INPUT-72 search order. Reads files: call it off the main
/// thread. `None` when no Compose file is found.
pub fn table_from_environment() -> Option<ComposeTable> {
    let ctx = Context::default();
    ctx.compose_table_builder().build(Discard)
}

/// Keysyms the fuzz body feeds, indexed by one key byte each (mod the length).
const FUZZ_SYMS: [u32; 16] = [
    0xfe51, // dead_acute
    0xfe50, // dead_grave
    0xfe52, // dead_circumflex
    0xfe57, // dead_diaeresis
    0xfe53, // dead_tilde
    0xff20, // Multi_key
    0x61,   // a
    0x65,   // e
    0x6f,   // o
    0x63,   // c
    0x20,   // space
    0xffe1, // Shift_L
    0xff1b, // Escape
    0xff08, // BackSpace
    0x2d,   // minus
    0x3c,   // less
];

/// Largest Compose file the fuzz body parses; a longer one is cut to this.
const FUZZ_FILE_MAX: usize = 16 * 1024;

/// Most keys the fuzz body feeds.
const FUZZ_KEYS_MAX: usize = 4_096;

/// Fuzz body (T-05 §8, T-18 §11). `data` is an untrusted Compose file, then one NUL byte,
/// then a key sequence (each byte picks one keysym from a fixed set). With no NUL the whole
/// input is the file and no key is fed. The file is capped at 16 KiB, includes are never
/// followed (see the module docs), and rule count and statement count are capped, so memory
/// is bounded by the input length. Never panics; logs nothing.
pub fn fuzz_compose(data: &[u8]) {
    let (file, keys) = match data.iter().position(|&b| b == 0) {
        Some(i) => (&data[..i], &data[i + 1..]),
        None => (data, &[][..]),
    };
    let file = &file[..file.len().min(FUZZ_FILE_MAX)];
    let Some(table) = table_from_bytes(file) else {
        return;
    };
    let mut c = Compose::new(table);
    for &b in keys.iter().take(FUZZ_KEYS_MAX) {
        let sym = Keysym(FUZZ_SYMS[usize::from(b) % FUZZ_SYMS.len()]);
        let _ = c.feed(sym);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The in-test table. Standard XCompose syntax; no host file is read.
    const TABLE: &str = r#"
<dead_acute> <e> : "é"
<dead_acute> <z> : "ź"
<dead_grave> <a> : "à"
<Multi_key> <a> <e> : "æ"
<Multi_key> <o> <c> : copyright
<Multi_key> <l> <o> <n> <g> : "0123456789abcdef0123"
include "/nonexistent/apoth-input-test/XCompose"
"#;

    fn ks(name: &str) -> Keysym {
        Keysym::from_str(name).expect("known keysym name")
    }

    fn table() -> Compose {
        Compose::new(table_from_bytes(TABLE.as_bytes()).expect("test table builds"))
    }

    #[test]
    fn fuzz_alphabet_names_match_their_keysyms() {
        let names = [
            "dead_acute",
            "dead_grave",
            "dead_circumflex",
            "dead_diaeresis",
            "dead_tilde",
            "Multi_key",
            "a",
            "e",
            "o",
            "c",
            "space",
            "Shift_L",
            "Escape",
            "BackSpace",
            "minus",
            "less",
        ];
        for (name, v) in names.iter().zip(FUZZ_SYMS) {
            assert_eq!(ks(name), Keysym(v), "{name}");
        }
    }

    #[test]
    fn dead_key_then_letter_composes() {
        let mut c = table();
        assert_eq!(c.feed(ks("dead_acute")), Fed::Pending);
        assert!(c.is_pending());
        assert_eq!(
            c.feed(ks("e")),
            Fed::Composed {
                text: InlineText::new("é"),
                keysym: None
            }
        );
        assert!(!c.is_pending());
    }

    #[test]
    fn three_key_multi_key_sequence() {
        let mut c = table();
        assert_eq!(c.feed(ks("Multi_key")), Fed::Pending);
        assert_eq!(c.feed(ks("a")), Fed::Pending);
        assert_eq!(
            c.feed(ks("e")),
            Fed::Composed {
                text: InlineText::new("æ"),
                keysym: None
            }
        );
    }

    #[test]
    fn keysym_only_output() {
        let mut c = table();
        c.feed(ks("Multi_key"));
        c.feed(ks("o"));
        assert_eq!(
            c.feed(ks("c")),
            Fed::Composed {
                text: InlineText::default(),
                keysym: Some(Keysym(0xa9))
            }
        );
    }

    #[test]
    fn output_longer_than_inline_text_emits_nothing() {
        let mut c = table();
        c.feed(ks("Multi_key"));
        c.feed(ks("l"));
        c.feed(ks("o"));
        c.feed(ks("n"));
        assert_eq!(
            c.feed(ks("g")),
            Fed::Composed {
                text: InlineText::default(),
                keysym: None
            }
        );
    }

    #[test]
    fn modifiers_do_not_move_the_sequence() {
        let mut c = table();
        c.feed(ks("dead_acute"));
        assert_eq!(c.feed(ks("Shift_L")), Fed::Ignored);
        assert!(c.is_pending());
        assert_eq!(
            c.feed(ks("e")),
            Fed::Composed {
                text: InlineText::new("é"),
                keysym: None
            }
        );
    }

    #[test]
    fn mismatch_aborts_and_is_not_refed() {
        let mut c = table();
        c.feed(ks("dead_acute"));
        assert_eq!(c.feed(ks("x")), Fed::Aborted);
        assert!(!c.is_pending());
        // The aborting key was not re-fed: 'e' alone is not a start, so it is ignored.
        assert_eq!(c.feed(ks("e")), Fed::Ignored);
    }

    #[test]
    fn mismatch_deep_in_a_sequence_aborts() {
        let mut c = table();
        c.feed(ks("Multi_key"));
        c.feed(ks("a"));
        assert_eq!(c.feed(ks("c")), Fed::Aborted);
        assert!(!c.is_pending());
    }

    #[test]
    fn keys_outside_a_sequence_are_ignored() {
        let mut c = table();
        assert_eq!(c.feed(ks("a")), Fed::Ignored);
        assert_eq!(c.feed(ks("space")), Fed::Ignored);
        assert!(!c.is_pending());
    }

    #[test]
    fn reset_returns_to_idle() {
        let mut c = table();
        c.feed(ks("dead_acute"));
        assert!(c.is_pending());
        c.reset();
        assert!(!c.is_pending());
        assert_eq!(c.feed(ks("e")), Fed::Ignored);
    }

    #[test]
    fn include_lines_are_not_followed() {
        // The table built with an include line still has its own rules, and the include
        // line itself adds none (its path does not exist; it is never opened).
        let mut c = table();
        assert_eq!(c.feed(ks("dead_grave")), Fed::Pending);
        assert_eq!(
            c.feed(ks("a")),
            Fed::Composed {
                text: InlineText::new("à"),
                keysym: None
            }
        );
    }

    #[test]
    fn oversize_file_is_refused() {
        let big = vec![b'\n'; MAX_FILE_BYTES + 1];
        assert!(table_from_bytes(&big).is_none());
    }

    #[test]
    fn explicit_file_builds_a_table_and_is_bounded() {
        let dir = std::env::temp_dir().join(format!("apoth-compose-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("XCompose");
        std::fs::write(&path, TABLE).expect("write compose file");
        let mut c = Compose::new(table_from_file(&path).expect("explicit file builds"));
        assert!(matches!(c.feed(ks("dead_acute")), Fed::Pending));
        match c.feed(ks("z")) {
            Fed::Composed { text, .. } => assert_eq!(text.as_str(), "ź"),
            _ => panic!("the explicit file's rule composes"),
        }
        std::fs::write(&path, vec![b'\n'; MAX_FILE_BYTES + 1]).expect("write big file");
        assert!(
            table_from_file(&path).is_none(),
            "an oversize file is refused"
        );
        assert!(
            table_from_file(&dir.join("missing")).is_none(),
            "a missing file is None"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn garbage_builds_without_panicking() {
        let junk: &[&[u8]] = &[
            b"",
            b"\0\0\0",
            b"<dead_acute> <e> : \"unterminated",
            b"<nosuchkeysym> <e> : \"x\"",
            b"include",
            b"include \"\"",
            b"\xff\xfe<<<: : \"\n",
        ];
        for bytes in junk {
            if let Some(t) = table_from_bytes(bytes) {
                let mut c = Compose::new(t);
                for name in ["dead_acute", "e", "Multi_key", "Escape"] {
                    let _ = c.feed(ks(name));
                }
            }
        }
    }

    /// Deterministic byte soup through the fuzz body: no panic, and the seeds below pass.
    #[test]
    fn fuzz_body_survives_seeds_and_noise() {
        let seeds: &[&[u8]] = &[
            b"<dead_acute> <e> : \"\xc3\xa9\"\0\x00\x06\x01",
            b"<Multi_key> <o> <c> : copyright\0\x05\x06\x07",
            b"<Multi_key> <a> <e> : \"\xc3\xa6\"\0\x05\x06\x06\x07",
            b"include \"/etc/passwd\"\n<dead_grave> <a> : \"\xc3\xa0\"\0\x01\x06\x0b\x01",
        ];
        for s in seeds {
            fuzz_compose(s);
        }
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..2_000 {
            let mut buf = Vec::new();
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let len = (x >> 56) as usize;
            for _ in 0..len {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                buf.push((x >> 56) as u8);
            }
            fuzz_compose(&buf);
        }
    }
}
