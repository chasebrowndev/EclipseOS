// SPDX-License-Identifier: AGPL-3.0-only
//! Working-directory reports (T-14 §3, T-03 §3): OSC 7 `file://` URIs and ConEmu OSC 9;9
//! absolute paths. The last report of either kind wins; other OSC 9 sub-commands stay
//! silent (INTEGRATION-25, SHELLINTEGRATION-13).

use std::time::Instant;

use apoth_term::{Term, TermConfig};

fn term() -> Term {
    Term::new(TermConfig {
        rows: 4,
        cols: 20,
        ..TermConfig::default()
    })
}

/// The pending cwd report, taken as the app takes it between feeds.
fn cwd_of(t: &mut Term, s: &str) -> Option<String> {
    t.feed(s.as_bytes(), Instant::now());
    t.events().cwd.take()
}

#[test]
fn conemu_cwd_is_the_absolute_path_as_written() {
    let mut t = term();
    assert_eq!(
        cwd_of(&mut t, "\x1b]9;9;/home/u/d\x07").as_deref(),
        Some("/home/u/d")
    );
    assert_eq!(
        cwd_of(&mut t, "\x1b]9;9;/home/u/d\x1b\\").as_deref(),
        Some("/home/u/d")
    );
    // One pair of surrounding quotes goes; a path with spaces keeps them inside.
    assert_eq!(
        cwd_of(&mut t, "\x1b]9;9;\"/home/u/my dir\"\x07").as_deref(),
        Some("/home/u/my dir")
    );
    // No percent decoding.
    assert_eq!(
        cwd_of(&mut t, "\x1b]9;9;/tmp/a%20b\x07").as_deref(),
        Some("/tmp/a%20b")
    );
    // Only one pair is stripped, and what is left must still be absolute.
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;\"\"/x\"\"\x07"), None);
}

#[test]
fn refused_conemu_reports_change_nothing() {
    let mut t = term();
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;relative/dir\x07"), None);
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;file:///tmp\x07"), None);
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;\"\"\x07"), None);
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;\x07"), None);
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;/a\x01b\x07"), None);
}

#[test]
fn last_report_wins_across_osc7_and_osc9_9() {
    let mut t = term();
    assert_eq!(
        cwd_of(&mut t, "\x1b]7;file:///a\x07").as_deref(),
        Some("file:///a")
    );
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;/b\x07").as_deref(), Some("/b"));
    assert_eq!(
        cwd_of(&mut t, "\x1b]7;file:///c\x07").as_deref(),
        Some("file:///c")
    );
    // Both kinds in one feed: the second report is what is pending.
    assert_eq!(
        cwd_of(&mut t, "\x1b]9;9;/d\x07\x1b]7;file:///e\x07").as_deref(),
        Some("file:///e")
    );
}

#[test]
fn other_conemu_subcommands_keep_their_behaviour() {
    let mut t = term();
    // 9;5 (a ConEmu command) and 9;1 are consumed silently: no notification, no cwd.
    for s in ["\x1b]9;5;x\x07", "\x1b]9;1;x\x07", "\x1b]9;12\x07"] {
        assert_eq!(cwd_of(&mut t, s), None, "{s:?}");
        assert!(t.events_ref().render().is_empty(), "{s:?} notified");
    }
    // 9;4 is still progress, not a cwd.
    assert_eq!(cwd_of(&mut t, "\x1b]9;4;1;50\x07"), None);
    // Plain OSC 9 is still a notification.
    t.feed(b"\x1b]9;hello\x07", Instant::now());
    assert!(t.events_ref().render().iter().any(|l| l.contains("hello")));
}

#[test]
fn shell_integration_off_ignores_conemu_reports() {
    let mut t = term();
    t.set_shell_integration(false);
    assert_eq!(cwd_of(&mut t, "\x1b]9;9;/x\x07"), None);
}

#[test]
fn chunking_does_not_change_the_report() {
    let bytes = "\x1b]9;9;\"/home/u/x y\"\x1b\\".as_bytes();
    let mut whole = term();
    whole.feed(bytes, Instant::now());
    let mut split = term();
    for b in bytes {
        split.feed(std::slice::from_ref(b), Instant::now());
    }
    assert_eq!(whole.events_ref().cwd, split.events_ref().cwd);
    assert_eq!(split.events_ref().cwd.as_deref(), Some("/home/u/x y"));
}
