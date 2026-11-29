// SPDX-License-Identifier: AGPL-3.0-only
//! The page's key, text, paste and mouse events as the bytes the native terminal sends.
//!
//! Everything is `apoth-input`'s encoders over the pane's own `InputModes`, so a phone
//! sends exactly what the desktop terminal would for the same key in the same mode. This
//! module only maps the page's integer codes onto that crate's types.
//!
//! Key codes: a Unicode scalar below `0x11_0000` is a text key by its unshifted,
//! lower-cased code point; `NAMED + id` is a functional key (see [`named`]); `F + n` is
//! F1..F35.

use apoth_input::{
    InputModes, Key, KeyEvent, KeyKind, Mods, MouseButton, MouseEvent, MouseKind, Named,
    PasteOptions, encode_key, encode_mouse, encode_paste, encode_text,
};

/// Base of the functional key codes.
pub const NAMED: u32 = 0x11_0000;
/// Base of the function key codes: `F + n` is Fn.
pub const F: u32 = NAMED + 0x100;

/// Functional key ids (`NAMED + id`).
pub mod named {
    pub const ESCAPE: u32 = 1;
    pub const ENTER: u32 = 2;
    pub const TAB: u32 = 3;
    pub const BACKSPACE: u32 = 4;
    pub const INSERT: u32 = 5;
    pub const DELETE: u32 = 6;
    pub const LEFT: u32 = 7;
    pub const RIGHT: u32 = 8;
    pub const UP: u32 = 9;
    pub const DOWN: u32 = 10;
    pub const PAGE_UP: u32 = 11;
    pub const PAGE_DOWN: u32 = 12;
    pub const HOME: u32 = 13;
    pub const END: u32 = 14;
    pub const MENU: u32 = 15;
}

fn key_of(code: u32) -> Option<Key> {
    if code < NAMED {
        return char::from_u32(code).map(Key::Char);
    }
    if (F + 1..=F + 35).contains(&code) {
        return Some(Key::Named(Named::F((code - F) as u8)));
    }
    Some(Key::Named(match code - NAMED {
        named::ESCAPE => Named::Escape,
        named::ENTER => Named::Enter,
        named::TAB => Named::Tab,
        named::BACKSPACE => Named::Backspace,
        named::INSERT => Named::Insert,
        named::DELETE => Named::Delete,
        named::LEFT => Named::Left,
        named::RIGHT => Named::Right,
        named::UP => Named::Up,
        named::DOWN => Named::Down,
        named::PAGE_UP => Named::PageUp,
        named::PAGE_DOWN => Named::PageDown,
        named::HOME => Named::Home,
        named::END => Named::End,
        named::MENU => Named::Menu,
        _ => return None,
    }))
}

/// Bytes for a key event. `mods` are `apoth-input`'s bits (shift 1, alt 2, ctrl 4, super 8);
/// `kind` 0 press, 1 repeat, 2 release; `text` is what the key types (empty for functional
/// keys); `shifted` and `base` are code points or 0. Empty when the key sends nothing.
#[must_use]
pub fn key(
    modes: InputModes,
    code: u32,
    mods: u8,
    kind: u8,
    text: &str,
    shifted: u32,
    base: u32,
) -> Vec<u8> {
    let Some(k) = key_of(code) else {
        return Vec::new();
    };
    let mut ev = KeyEvent::new(k)
        .mods(Mods(mods))
        .text(text)
        .kind(match kind {
            1 => KeyKind::Repeat,
            2 => KeyKind::Release,
            _ => KeyKind::Press,
        });
    if let Some(c) = char::from_u32(shifted).filter(|_| shifted != 0) {
        ev = ev.shifted(c);
    }
    if let Some(c) = char::from_u32(base).filter(|_| base != 0) {
        ev = ev.base(c);
    }
    let mut buf = [0u8; 64];
    let n = encode_key(&ev, modes, &mut buf);
    buf[..n].to_vec()
}

/// Committed IME or soft-keyboard text.
#[must_use]
pub fn text(modes: InputModes, s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    encode_text(s, modes, &mut out);
    out
}

/// A paste: sanitised, newline-translated and bracketed under mode 2004. Empty when it is
/// over the size limit.
#[must_use]
pub fn paste(modes: InputModes, bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    match encode_paste(bytes, modes, &PasteOptions::default(), &mut out) {
        Ok(()) => out,
        Err(_) => Vec::new(),
    }
}

/// A mouse event. `button` 0 left, 1 middle, 2 right, 3 wheel up, 4 wheel down, 5 wheel
/// left, 6 wheel right, anything else none; `kind` 0 press, 1 release, 2 motion. Cell and
/// pixel coordinates are 0-based. Empty when the pane's mouse mode does not report it.
#[must_use]
pub fn mouse(
    modes: InputModes,
    button: u8,
    kind: u8,
    mods: u8,
    (col, row): (u32, u32),
    (px, py): (u32, u32),
) -> Vec<u8> {
    let ev = MouseEvent {
        button: match button {
            0 => Some(MouseButton::Left),
            1 => Some(MouseButton::Middle),
            2 => Some(MouseButton::Right),
            3 => Some(MouseButton::WheelUp),
            4 => Some(MouseButton::WheelDown),
            5 => Some(MouseButton::WheelLeft),
            6 => Some(MouseButton::WheelRight),
            _ => None,
        },
        kind: match kind {
            1 => MouseKind::Release,
            2 => MouseKind::Motion,
            _ => MouseKind::Press,
        },
        mods: Mods(mods),
        col,
        row,
        px,
        py,
    };
    let mut buf = [0u8; 32];
    let n = encode_mouse(&ev, modes, &mut buf);
    buf[..n].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_input::modes::bit;

    #[test]
    fn matches_the_native_encoder() {
        let m = InputModes::default();
        assert_eq!(key(m, 'a' as u32, 0, 0, "a", 0, 0), b"a");
        assert_eq!(key(m, 'c' as u32, 4, 0, "", 0, 0), vec![3]);
        assert_eq!(key(m, 'x' as u32, 2, 0, "x", 0, 0), b"\x1bx");
        assert_eq!(key(m, NAMED + named::UP, 0, 0, "", 0, 0), b"\x1b[A");
        let app = InputModes::default().with(bit::DECCKM, true);
        assert_eq!(key(app, NAMED + named::UP, 0, 0, "", 0, 0), b"\x1bOA");
        assert_eq!(key(m, F + 5, 0, 0, "", 0, 0), b"\x1b[15~");
        assert_eq!(key(m, NAMED + named::ENTER, 0, 0, "", 0, 0), b"\r");
        assert!(key(m, NAMED + 999, 0, 0, "", 0, 0).is_empty());
        assert!(key(m, 0xd800, 0, 0, "", 0, 0).is_empty());
    }

    #[test]
    fn paste_brackets_only_when_asked_and_text_drops_controls() {
        let plain = InputModes::default();
        assert_eq!(paste(plain, b"a\nb"), b"a\rb");
        let bp = InputModes::default().with(bit::BRACKETED_PASTE, true);
        assert_eq!(paste(bp, b"hi"), b"\x1b[200~hi\x1b[201~");
        let evil = paste(bp, b"a\x1b[201~b");
        let end = b"\x1b[201~";
        assert!(evil.ends_with(end));
        assert_eq!(
            evil.iter().filter(|&&b| b == 0x1b).count(),
            2,
            "only the two brackets keep ESC"
        );
        assert_eq!(text(plain, "é\u{1b}"), "é".as_bytes());
    }

    #[test]
    fn mouse_reports_only_when_the_mode_is_on() {
        let off = InputModes::default();
        assert!(mouse(off, 0, 0, 0, (1, 2), (0, 0)).is_empty());
        let on = InputModes::default()
            .with(bit::MOUSE_1000, true)
            .with(bit::MOUSE_SGR_1006, true);
        assert_eq!(mouse(on, 0, 0, 0, (1, 2), (0, 0)), b"\x1b[<0;2;3M");
        assert_eq!(mouse(on, 0, 1, 0, (1, 2), (0, 0)), b"\x1b[<0;2;3m");
    }
}
