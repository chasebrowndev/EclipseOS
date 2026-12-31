// SPDX-License-Identifier: AGPL-3.0-only
//! `graphics.delete` (T-11, T-15 §4): the host-side delete removes one image of the active
//! screen with its placements, or every image of it; the other screen is left alone.

use std::time::Instant;

use apoth_term::{Term, TermConfig};
use base64::Engine as _;

fn term() -> Term {
    Term::new(TermConfig {
        rows: 6,
        cols: 20,
        cell_px: (8, 16),
        ..TermConfig::default()
    })
}

/// A 1x1 opaque red image transmitted and placed under `id` (kitty `a=T`, quiet).
fn place(t: &mut Term, id: u32, now: Instant) {
    let px = base64::engine::general_purpose::STANDARD.encode([255u8, 0, 0, 255]);
    let seq = format!("\x1b_Ga=T,f=32,s=1,v=1,i={id},q=1;{px}\x1b\\");
    t.feed(seq.as_bytes(), now);
}

fn screen(alt: bool) -> apoth_term::apoth_image::store::Screen {
    if alt {
        apoth_term::apoth_image::store::Screen::Alt
    } else {
        apoth_term::apoth_image::store::Screen::Main
    }
}

#[test]
fn delete_by_id_removes_that_image_and_its_placements() {
    let mut t = term();
    let now = Instant::now();
    place(&mut t, 5, now);
    place(&mut t, 6, now);
    let before = t.image_store().placements().len();
    assert!(before >= 2, "both images are placed");
    let _ = t.graphics_delete(Some(5));
    let store = t.image_store();
    assert!(!store.contains(screen(false), 5), "image 5 freed");
    assert!(store.contains(screen(false), 6), "image 6 kept");
    assert!(
        store.placements().iter().all(|p| p.image != 5),
        "no placement of image 5 is left"
    );
}

#[test]
fn delete_all_clears_the_active_screen_only() {
    let mut t = term();
    let now = Instant::now();
    place(&mut t, 5, now);
    // Enter the alternate screen and place there: its images are the active ones.
    t.feed(b"\x1b[?1049h", now);
    place(&mut t, 7, now);
    let _ = t.graphics_delete(None);
    let store = t.image_store();
    assert!(!store.contains(screen(true), 7), "alternate image freed");
    assert!(store.contains(screen(false), 5), "primary image untouched");
}

#[test]
fn delete_of_an_unknown_id_is_a_no_op() {
    let mut t = term();
    let now = Instant::now();
    place(&mut t, 5, now);
    let _ = t.graphics_delete(Some(99));
    assert!(t.image_store().contains(screen(false), 5));
}
