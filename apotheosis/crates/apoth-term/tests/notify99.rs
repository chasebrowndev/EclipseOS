// SPDX-License-Identifier: AGPL-3.0-only
//! OSC 99 desktop notifications: chunks by `i=` until `d=1`, `o=` occasion and `u=` urgency
//! (INTEGRATION-01, INTEGRATION-02; T-17 §6).

use std::time::Instant;

use apoth_term::{Notification, Occasion, Term, TermConfig};

fn feed(t: &mut Term, s: &str) {
    t.feed(s.as_bytes(), Instant::now());
}

fn notes(t: &Term) -> Vec<Notification> {
    t.events_ref().notifications.iter().cloned().collect()
}

#[test]
fn title_chunks_join_until_the_last_body_chunk() {
    let mut t = Term::new(TermConfig::default());
    feed(&mut t, "\x1b]99;i=a:d=0:p=title;Hel\x1b\\");
    feed(&mut t, "\x1b]99;i=a:d=0:p=title;lo\x1b\\");
    assert!(notes(&t).is_empty(), "nothing is shown before d=1");
    feed(&mut t, "\x1b]99;i=a:p=body;World\x1b\\");
    let got = notes(&t);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].source, 99);
    assert_eq!(got[0].title, "Hello");
    assert_eq!(got[0].text, "World");
    assert_eq!(got[0].occasion, Occasion::Always);
    assert_eq!(got[0].urgency, 1);
}

#[test]
fn chunks_of_different_ids_do_not_mix() {
    let mut t = Term::new(TermConfig::default());
    feed(&mut t, "\x1b]99;i=a:d=0:p=title;A\x1b\\");
    feed(&mut t, "\x1b]99;i=b:p=body;B\x1b\\");
    feed(&mut t, "\x1b]99;i=a:p=body;C\x1b\\");
    let got: Vec<(String, String)> = notes(&t).into_iter().map(|n| (n.title, n.text)).collect();
    assert_eq!(
        got,
        vec![
            (String::new(), "B".to_owned()),
            ("A".to_owned(), "C".to_owned())
        ]
    );
}

#[test]
fn occasion_and_urgency_come_from_the_last_chunk() {
    let mut t = Term::new(TermConfig::default());
    feed(&mut t, "\x1b]99;o=unfocused:u=2;hi\x1b\\");
    feed(&mut t, "\x1b]99;o=invisible:u=0;there\x1b\\");
    feed(&mut t, "\x1b]99;o=bogus;x\x1b\\");
    let got = notes(&t);
    assert_eq!(got[0].occasion, Occasion::Unfocused);
    assert_eq!(got[0].urgency, 2);
    assert_eq!(got[1].occasion, Occasion::Invisible);
    assert_eq!(got[1].urgency, 0);
    assert_eq!(got[2].occasion, Occasion::Always, "unknown o= is always");
    assert_eq!(got[2].urgency, 1);
}

#[test]
fn close_buttons_and_queries_raise_no_notification() {
    let mut t = Term::new(TermConfig::default());
    feed(
        &mut t,
        "\x1b]99;i=a:p=close;\x1b\\\x1b]99;i=a:p=buttons;Yes\x1b\\\x1b]99;p=?;\x1b\\\x1b]99;p=alive;\x1b\\",
    );
    assert!(notes(&t).is_empty());
}

#[test]
fn only_a_bounded_number_of_ids_wait_for_their_last_chunk() {
    let mut t = Term::new(TermConfig::default());
    for i in 0..5 {
        feed(&mut t, &format!("\x1b]99;i=id{i}:d=0:p=title;t{i}\x1b\\"));
    }
    // id0 was the oldest waiting id and was dropped: its body arrives on its own.
    feed(&mut t, "\x1b]99;i=id0:p=body;x\x1b\\");
    let got = notes(&t);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].title, "");
    assert_eq!(got[0].text, "x");
}
