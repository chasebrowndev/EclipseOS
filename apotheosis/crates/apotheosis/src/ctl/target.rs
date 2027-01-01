// SPDX-License-Identifier: AGPL-3.0-only
//! Socket targets (T-12 §3) in the T-11 §7 match language. `self`, `id:<n>` and
//! `state:focused` resolve directly; any other expression is evaluated over the panes and
//! must select exactly one. The relative tokens `self` is answered here; `last`, `next`,
//! `prev`, `marked` and the directions are reported as not supported yet (their base is not
//! defined in the spec and the mux keeps no focus history), so they are `bad-target`.

use std::cell::Cell;

use apoth_config::expr::{Expr, Fields, RELATIVE};

use crate::rules::Snapshot;

/// A resolved target term.
#[derive(Clone, Debug)]
pub(crate) enum Target {
    /// The pane the client runs in.
    SelfPane,
    /// A pane by id.
    Id(u64),
    /// The focused pane of the window.
    Focused,
    /// Any other match-language expression (T-11 §7), evaluated over the panes.
    Expr(Expr),
}

/// Parse a target expression.
pub(crate) fn parse(s: &str) -> Result<Target, String> {
    let s = s.trim();
    match s {
        "self" => return Ok(Target::SelfPane),
        "state:focused" => return Ok(Target::Focused),
        _ => {}
    }
    if let Some(n) = s.strip_prefix("id:")
        && !RELATIVE.contains(&n)
    {
        return n
            .parse()
            .map(Target::Id)
            .map_err(|_| "id: takes a pane number or a relative token".to_owned());
    }
    Expr::parse(s).map(Target::Expr)
}

/// Why a match-language target did not select one pane.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    /// No pane matches: `no-target`.
    None,
    /// Several panes match; a request names one: `bad-target`, with the count.
    Many(usize),
    /// The expression used a relative token that is not supported yet: `bad-target`.
    Unsupported,
}

/// One pane as a match candidate: its snapshot of fields and whether it is the client's own.
struct Candidate<'a> {
    snap: &'a Snapshot,
    is_self: bool,
    unsupported: Cell<bool>,
}

impl Fields for Candidate<'_> {
    fn text(&self, field: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.snap.text(field)
    }
    fn number(&self, field: &str) -> Option<i64> {
        self.snap.number(field)
    }
    fn state(&self, word: &str) -> bool {
        self.snap.state(word)
    }
    fn var(&self, name: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.snap.var(name)
    }
    fn env(&self, name: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.snap.env(name)
    }
    fn relative(&self, token: &str) -> bool {
        if token == "self" {
            return self.is_self;
        }
        self.unsupported.set(true);
        false
    }
}

/// The single pane `e` selects among `panes` (id, its snapshot, whether it is the client's
/// own pane). Zero matches, several matches and unsupported tokens are all errors.
pub(crate) fn pick<'a>(
    e: &Expr,
    panes: impl IntoIterator<Item = (u64, &'a Snapshot, bool)>,
) -> Result<u64, Pick> {
    let mut hit = None;
    let mut count = 0usize;
    for (id, snap, is_self) in panes {
        let c = Candidate {
            snap,
            is_self,
            unsupported: Cell::new(false),
        };
        let matched = e.eval(&c);
        if c.unsupported.get() {
            return Err(Pick::Unsupported);
        }
        if matched {
            count += 1;
            hit.get_or_insert(id);
        }
    }
    match (count, hit) {
        (1, Some(id)) => Ok(id),
        (0, _) => Err(Pick::None),
        (n, _) => Err(Pick::Many(n)),
    }
}

/// The fields an agent may select by. An allow list, so a new field is closed until added:
/// a match or a miss would otherwise leak content the agent's `tree` view redacts.
pub(crate) fn agent_may_read(field: &str) -> bool {
    matches!(
        field,
        "id" | "pane" | "window" | "tab" | "focused" | "active"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn snap(title: &str, states: &[&'static str]) -> Snapshot {
        let mut s = Snapshot::default();
        s.text.insert("title".into(), title.into());
        s.text.insert("cwd".into(), "/home/u/src".into());
        s.text.insert("process".into(), "vim".into());
        s.text.insert("id".into(), "1".into());
        s.states = states.to_vec();
        s.vars = HashMap::from([("env".to_owned(), "prod".to_owned())]);
        s
    }

    #[test]
    fn terms() {
        assert!(matches!(parse("self"), Ok(Target::SelfPane)));
        assert!(matches!(parse(" id:42 "), Ok(Target::Id(42))));
        assert!(matches!(parse("state:focused"), Ok(Target::Focused)));
        assert!(matches!(parse("id:self"), Ok(Target::Expr(_))));
        assert!(matches!(parse("title:vim*"), Ok(Target::Expr(_))));
        assert!(matches!(parse("state:active"), Ok(Target::Expr(_))));
        assert!(matches!(parse("not focused"), Ok(Target::Expr(_))));
        assert!(matches!(parse("focused"), Ok(Target::Expr(_))));
        assert!(parse("id:x").is_err());
        assert!(parse("title:").is_err());
    }

    #[test]
    fn bare_words_numbers_and_booleans_select_one_pane() {
        let mut a = snap("vim main.rs", &["active", "focused"]);
        a.text.insert("pid".into(), "4242".into());
        let mut b = snap("zsh", &["running"]);
        b.text.insert("pid".into(), "5150".into());
        let both = [(1, &a, true), (2, &b, false)];
        let pick_of = |src: &str| pick(&Expr::parse(src).unwrap(), both);
        // REMOTE-01 / AUTOMATION-19: the bare word and the `state:` form name the same pane.
        assert_eq!(pick_of("focused"), Ok(1));
        assert_eq!(pick_of("state:focused"), Ok(1));
        assert_eq!(pick_of("pid:>5000"), Ok(2));
        assert_eq!(pick_of("pid:4242 or pid:5150"), Err(Pick::Many(2)));
        assert_eq!(pick_of("not focused and running"), Ok(2));
        assert_eq!(pick_of("focused and title:zsh"), Err(Pick::None));
        assert_eq!(pick_of("title:*"), Err(Pick::Many(2)));
    }

    #[test]
    fn fields_select_panes() {
        let a = snap("vim main.rs", &["active", "focused"]);
        let mut b = snap("zsh", &["running"]);
        b.text.insert("process".into(), "zsh".into());
        let both = [(1, &a, true), (2, &b, false)];
        let pick_of = |src: &str| pick(&Expr::parse(src).unwrap(), both);
        assert_eq!(pick_of("title:vim*"), Ok(1));
        assert_eq!(pick_of("cwd:/home/*/src"), Err(Pick::Many(2)));
        assert_eq!(pick_of("process:vim"), Ok(1));
        assert_eq!(pick_of("var:env:prod"), Err(Pick::Many(2)));
        assert_eq!(pick_of("var:env:dev"), Err(Pick::None));
        assert_eq!(pick_of("title:nope"), Err(Pick::None));
        assert_eq!(pick_of("state:active"), Ok(1));
        assert_eq!(pick_of("not focused"), Ok(2));
        assert_eq!(pick_of("id:self"), Ok(1));
    }

    #[test]
    fn relative_tokens_other_than_self_are_reported() {
        let a = snap("vim", &["active"]);
        let b = snap("zsh", &[]);
        let all = [(1, &a, true), (2, &b, false)];
        for tok in ["last", "next", "prev", "marked", "left"] {
            let e = Expr::parse(&format!("id:{tok}")).unwrap();
            assert_eq!(pick(&e, all), Err(Pick::Unsupported), "{tok}");
        }
    }

    #[test]
    fn exactly_one_pane_is_selected() {
        let a = snap("vim", &["focused"]);
        let b = snap("vim", &[]);
        let all = [(7, &a, false), (8, &b, false)];
        assert_eq!(
            pick(&Expr::parse("title:vim").unwrap(), all),
            Err(Pick::Many(2))
        );
        assert_eq!(pick(&Expr::parse("state:focused").unwrap(), all), Ok(7));
        assert_eq!(
            pick(&Expr::parse("title:zz").unwrap(), all),
            Err(Pick::None)
        );
    }

    #[test]
    fn agents_select_by_structure_only() {
        for f in ["id", "pane", "window", "tab", "focused", "active"] {
            assert!(agent_may_read(f), "{f}");
        }
        for f in [
            "title",
            "cwd",
            "process",
            "var:token",
            "env:HOME",
            "host",
            "profile",
        ] {
            assert!(!agent_may_read(f), "{f}");
        }
    }
}
