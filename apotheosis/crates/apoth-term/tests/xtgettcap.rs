// SPDX-License-Identifier: AGPL-3.0-only
//! XTGETTCAP through the whole `Term`: answers come from the terminfo table the shipped
//! entry is compiled from, and `TN` is the `TERM` the child got (PACKAGING-01, -09,
//! INTEGRATION-26; T-19 §4).

use std::time::Instant;

use apoth_term::{Term, TermConfig};

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02X}")).collect()
}

fn term_for(child_term: &str) -> Term {
    let mut t = Term::new(TermConfig {
        rows: 3,
        cols: 10,
        ..TermConfig::default()
    });
    t.set_term_name(child_term);
    t
}

/// Send `DCS + q` with `names` and return every reply, concatenated.
fn query(t: &mut Term, names: &[&str]) -> String {
    let payload = names.iter().map(|n| hex(n)).collect::<Vec<_>>().join(";");
    t.feed(format!("\x1bP+q{payload}\x1b\\").as_bytes(), Instant::now());
    String::from_utf8(t.replies().take_all()).unwrap()
}

#[test]
fn shipped_table_names_are_answered_positively() {
    let mut t = term_for("xterm-apotheosis");
    let names = [
        "Ms", "setaf", "Smulx", "Sync", "Su", "kcuu1", "khome", "cols", "am", "bel", "colors",
    ];
    let r = query(&mut t, &names);
    assert!(!r.contains("\x1bP0+r"), "{r}");
    assert_eq!(r.matches("\x1bP1+r").count(), names.len(), "{r}");
}

#[test]
fn string_value_is_the_table_value_hex_encoded() {
    let mut t = term_for("xterm-apotheosis");
    let want = format!(
        "\x1bP1+r{}={}\x1b\\",
        hex("Ms"),
        hex("\x1b]52;%p1%s;%p2%s\x07")
    );
    assert_eq!(query(&mut t, &["Ms"]), want);
}

#[test]
fn boolean_is_answered_without_a_value() {
    let mut t = term_for("xterm-apotheosis");
    assert_eq!(
        query(&mut t, &["am"]),
        format!("\x1bP1+r{}\x1b\\", hex("am"))
    );
}

#[test]
fn tn_is_the_child_term_and_co_rgb_describe_the_emulator() {
    let mut t = term_for("xterm-apotheosis-direct");
    let r = query(&mut t, &["TN", "Co", "RGB"]);
    let want = format!(
        "\x1bP1+r{}={}\x1b\\\x1bP1+r{}={}\x1b\\\x1bP1+r{}={}\x1b\\",
        hex("TN"),
        hex("xterm-apotheosis-direct"),
        hex("Co"),
        hex("256"),
        hex("RGB"),
        hex("8/8/8"),
    );
    assert_eq!(r, want);
}

#[test]
fn unknown_name_is_answered_and_ends_the_list() {
    let mut t = term_for("xterm-256color");
    let r = query(&mut t, &["Tc", "nosuchcap", "Ss"]);
    assert_eq!(
        r,
        format!(
            "\x1bP1+r{}\x1b\\\x1bP0+r{}\x1b\\",
            hex("Tc"),
            hex("nosuchcap")
        )
    );
}

#[test]
fn non_hex_name_answers_bare_zero_and_stops() {
    // Raw payloads: these are not hex, so they cannot go through `query`.
    for raw in ["zz;5373", "4G;5373"] {
        let mut t = term_for("xterm-256color");
        t.feed(format!("\x1bP+q{raw}\x1b\\").as_bytes(), Instant::now());
        let r = String::from_utf8(t.replies().take_all()).unwrap();
        assert_eq!(r, "\x1bP0+r\x1b\\", "{raw}");
    }
}

#[test]
fn split_feeds_give_the_same_replies() {
    let payload = format!("{};{}", hex("TN"), hex("Ms"));
    let whole = {
        let mut t = term_for("xterm-256color");
        t.feed(format!("\x1bP+q{payload}\x1b\\").as_bytes(), Instant::now());
        t.replies().take_all()
    };
    let mut t = term_for("xterm-256color");
    let bytes = format!("\x1bP+q{payload}\x1b\\");
    let (a, b) = bytes.as_bytes().split_at(7);
    t.feed(a, Instant::now());
    t.feed(b, Instant::now());
    assert_eq!(t.replies().take_all(), whole);
}
