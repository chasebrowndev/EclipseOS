// SPDX-License-Identifier: AGPL-3.0-only
//! Window-side state the second wave of actions keeps (T-11 §1, T-13 §4-§6): per-pane facts a
//! re-run, a banner, the broadcast group or a title needs, the launch-wide `--hold` flag and
//! the tabs `tab.reopen-closed` can bring back. Plain data, owned by `App`; the behaviour
//! lives in the sibling modules (`hold`, `layouts`, `input_modes`, `more`).
//!
//! Nothing here holds pane content. The argv, cwd and environment kept for a re-run are the
//! ones the pane was started with (user data: never logged).

use std::collections::BTreeMap;
use std::path::PathBuf;

use apoth_mux::TabSpec;

use crate::pane::PaneKey;

/// Most closed tabs `tab.reopen-closed` remembers.
pub(super) const MAX_CLOSED_TABS: usize = 8;
/// Longest pinned pane title (the same bound as every title, T-18 §5).
pub(super) const MAX_PIN_TITLE: usize = 256;

/// What the window keeps for one pane beyond its process and term.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct PaneExtra {
    /// Kept after its process ends whatever `panes.remain-on-exit` says: its launch was
    /// given `--hold` (or `launch --hold`).
    pub(super) hold: bool,
    /// The exit banner is on the grid already (it goes on once per end).
    pub(super) banner: bool,
    /// The argv, cwd and environment the pane was started with: what a re-run starts again.
    pub(super) argv: Option<Vec<String>>,
    pub(super) cwd: Option<PathBuf>,
    pub(super) env: Vec<(String, String)>,
    /// `pane.toggle-readonly`: the program receives no typed input.
    pub(super) readonly: bool,
    /// `pane.set-title`: a pinned title that outranks the program's (T-13 §4).
    pub(super) title: Option<String>,
    /// Shown but not run: no process exists yet, and Enter starts the command in `argv`
    /// (T-13 §6, T-21 §2). Set for a restored pane with a command and for `start-suspended`.
    pub(super) suspended: bool,
}

/// Broadcast groups of `broadcast.set` (T-13 §5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Broadcast {
    #[default]
    Off,
    /// The panes of the source's tab.
    Tab,
    /// Every pane of the window (one OS window per mux window: all of this instance's).
    Window,
}

/// The window's extra state.
#[derive(Debug, Default)]
pub(super) struct Extra {
    /// Per pane facts, by pane id.
    pub(super) panes: BTreeMap<PaneKey, PaneExtra>,
    /// Spawns in the current scope are held (`--hold`, `launch --hold`, a held layout).
    pub(super) launch_hold: bool,
    /// The input broadcast group (T-13 §5).
    pub(super) broadcast: Broadcast,
    /// `keyboard.toggle-inhibit`: binds are suspended and every key goes to the program,
    /// except the toggle itself.
    pub(super) inhibit: bool,
    /// Tabs `tab.reopen-closed` can restore, most recent last.
    pub(super) closed: Vec<TabSpec>,
}

impl Extra {
    /// A pane is starting with `argv`, `cwd` and `env`: keep what a re-run needs. A held
    /// launch marks it held; a pane already held stays held (a re-run).
    pub(super) fn note_spawn(
        &mut self,
        id: PaneKey,
        argv: Option<&[String]>,
        cwd: Option<&PathBuf>,
        env: &[(String, String)],
    ) {
        let launch_hold = self.launch_hold;
        let e = self.panes.entry(id).or_default();
        e.argv = argv.filter(|a| !a.is_empty()).map(<[String]>::to_vec);
        e.cwd = cwd.cloned();
        e.env = env.to_vec();
        e.hold |= launch_hold;
        e.banner = false;
    }

    /// The facts of pane `id`, when it has any.
    pub(super) fn of(&self, id: PaneKey) -> Option<&PaneExtra> {
        self.panes.get(&id)
    }

    /// Pane `id` is held (kept after its process ends).
    pub(super) fn held(&self, id: PaneKey) -> bool {
        self.of(id).is_some_and(|e| e.hold)
    }

    /// Pane `id` takes no typed input (`pane.toggle-readonly`).
    pub(super) fn readonly(&self, id: PaneKey) -> bool {
        self.of(id).is_some_and(|e| e.readonly)
    }

    /// Pane `id` waits for Enter before its command runs.
    pub(super) fn suspended(&self, id: PaneKey) -> bool {
        self.of(id).is_some_and(|e| e.suspended)
    }

    /// The title pane `id` shows: the pinned one, else none.
    pub(super) fn pinned_title(&self, id: PaneKey) -> Option<&str> {
        self.of(id).and_then(|e| e.title.as_deref())
    }

    /// Forget a pane that is gone for good.
    pub(super) fn forget(&mut self, id: PaneKey) {
        self.panes.remove(&id);
    }

    /// Remember a closed tab for `tab.reopen-closed`, bounded.
    pub(super) fn remember_closed(&mut self, tab: TabSpec) {
        self.closed.push(tab);
        if self.closed.len() > MAX_CLOSED_TABS {
            self.closed.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_held_launch_keeps_its_panes_held_through_a_re_run() {
        let mut x = Extra {
            launch_hold: true,
            ..Extra::default()
        };
        x.note_spawn(7, Some(argv(&["false"]).as_slice()), None, &[]);
        assert!(x.held(7));
        x.launch_hold = false;
        x.note_spawn(7, Some(argv(&["false"]).as_slice()), None, &[]);
        assert!(x.held(7), "a re-run of a held pane stays held");
        x.note_spawn(8, None, None, &[]);
        assert!(!x.held(8));
    }

    #[test]
    fn note_spawn_keeps_what_a_re_run_starts_again() {
        let mut x = Extra::default();
        let cwd = PathBuf::from("/srv");
        x.note_spawn(
            3,
            Some(argv(&["htop", "-d", "5"]).as_slice()),
            Some(&cwd),
            &[("A".into(), "1".into())],
        );
        let e = x.of(3).unwrap();
        assert_eq!(
            e.argv.as_deref(),
            Some(argv(&["htop", "-d", "5"]).as_slice())
        );
        assert_eq!(e.cwd.as_ref(), Some(&cwd));
        assert_eq!(e.env, [("A".to_owned(), "1".to_owned())]);
        // A shell (no argv) keeps none.
        x.note_spawn(4, Some(&[]), None, &[]);
        assert_eq!(x.of(4).unwrap().argv, None);
    }

    #[test]
    fn closed_tabs_are_bounded_and_most_recent_last() {
        let mut x = Extra::default();
        for i in 0..(MAX_CLOSED_TABS + 3) {
            x.remember_closed(TabSpec {
                name: i.to_string(),
                root: None,
                floats: Vec::new(),
            });
        }
        assert_eq!(x.closed.len(), MAX_CLOSED_TABS);
        assert_eq!(x.closed[0].name, "3");
        assert_eq!(
            x.closed.last().unwrap().name,
            (MAX_CLOSED_TABS + 2).to_string()
        );
    }

    #[test]
    fn forgetting_a_pane_drops_its_facts() {
        let mut x = Extra::default();
        x.note_spawn(9, None, None, &[]);
        x.panes.get_mut(&9).unwrap().readonly = true;
        x.forget(9);
        assert!(!x.readonly(9));
        assert_eq!(x.pinned_title(9), None);
    }
}
