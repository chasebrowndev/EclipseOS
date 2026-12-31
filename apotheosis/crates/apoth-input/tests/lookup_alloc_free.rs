// SPDX-License-Identifier: Apache-2.0
//! INPUT-62 / T-05 §1: the stateless lookup on the key path never allocates. The keymap is
//! compiled first (not a hot path); then every lookup, modifier state and group runs under a
//! counting global allocator (per thread, so the harness cannot disturb it).

use apoth_input::backend_kbvm::KbvmBackend;
use apoth_input::{Components, KeyboardBackend};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// The keymap the unit tests use: group 1 us, group 2 de, group 3 ru.
const KEYMAP: &str = include_str!("fixtures/us-de-ru.xkb");

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

fn bump() {
    // `try_with`: the slot is gone during thread teardown; nothing to count then.
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
}

// SAFETY: every method forwards unchanged to `System`, which upholds the `GlobalAlloc`
// contract; the only addition is a thread-local counter increment that cannot allocate.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        bump();
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        bump();
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        bump();
        unsafe { System.realloc(p, l, n) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn allocations<R>(f: impl FnOnce() -> R) -> (R, usize) {
    let before = ALLOCS.with(Cell::get);
    let r = f();
    (r, ALLOCS.with(Cell::get) - before)
}

#[test]
fn lookup_does_not_allocate_for_any_modifier_state_or_group() {
    let mut b = KbvmBackend::new();
    b.load_keymap(KEYMAP).expect("test keymap compiles");
    // Evdev codes of the keys the keymap defines (letters, digits, keypad-free rows, named
    // keys, the modifiers themselves), plus one code it does not define.
    let codes: [u32; 12] = [1, 2, 3, 15, 16, 21, 28, 29, 30, 42, 52, 999];
    let mut hits = 0usize;
    for group in 0..3u32 {
        for depressed in [0u32, 0x01, 0x04, 0x08, 0x05] {
            for locked in [0u32, 0x02] {
                b.update_modifiers(Components {
                    depressed,
                    latched: 0,
                    locked,
                    group,
                });
                for &code in &codes {
                    let (hit, n) = allocations(|| b.lookup(code));
                    assert_eq!(n, 0, "lookup allocated for evdev {code}");
                    hits += usize::from(hit.is_some());
                    let (_, n) = allocations(|| b.press(code));
                    assert_eq!(n, 0, "press allocated for evdev {code}");
                }
            }
        }
    }
    assert!(hits > 0, "the keymap resolved no key at all");
}
