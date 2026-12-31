// SPDX-License-Identifier: AGPL-3.0-only
//! Tree-builder tests (T-20 §8): snapshot to nodes, offsets and extents, read back through
//! `accesskit_consumer` (the same model the AT-SPI adapter serves).

use accesskit::{NodeId, Role, TextDirection};
use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler};
use apoth_a11y::{
    Builder, PaletteModel, PaneModel, RowText, SelectedCells, TabModel, TextModel, WindowModel, ids,
};
use apoth_grid::WordChars;

fn pane(id: u64, rows: &[(&str, bool)], cursor: (usize, usize), focused: bool) -> PaneModel {
    PaneModel {
        id,
        label: format!("pane {id}"),
        focused,
        origin: (10.0, 20.0),
        cell: (8.0, 16.0),
        cols: 80,
        rows: rows.iter().map(|(s, w)| RowText::plain(s, *w)).collect(),
        cursor: Some(cursor),
        selection: None,
        credential: false,
        media: Vec::new(),
    }
}

fn window(panes: Vec<PaneModel>) -> WindowModel {
    WindowModel {
        title: "shell".into(),
        tabs: vec![
            TabModel {
                id: 1,
                label: "one".into(),
                selected: true,
                description: None,
                ..TabModel::default()
            },
            TabModel {
                id: 2,
                label: "two".into(),
                selected: false,
                description: Some("bell".into()),
                ..TabModel::default()
            },
        ],
        panes,
        palette: None,
        announcement: String::new(),
        ..WindowModel::default()
    }
}

fn builder(m: TextModel) -> Builder {
    Builder::new(m, WordChars::new(""))
}

fn find<'a>(n: NodeRef<'a>, id: NodeId) -> Option<NodeRef<'a>> {
    if n.locate().0 == id {
        return Some(n);
    }
    n.children().find_map(|c| find(c, id))
}

#[test]
fn terminal_text_joins_wrapped_rows_and_ends_hard_lines() {
    let m = window(vec![pane(
        7,
        &[
            ("$ echo hello wor", true),
            ("ld", false),
            ("hello world", false),
            ("$", false),
        ],
        (3, 2),
        true,
    )]);
    let mut b = builder(TextModel::Runs);
    let tree = Tree::new(b.full(&m), true);
    let st = tree.state();
    let focus = st.focus().expect("focus");
    assert_eq!(focus.role(), Role::Terminal);
    assert!(focus.supports_text_ranges());
    assert_eq!(
        focus.document_range().text(),
        "$ echo hello world\nhello world\n$"
    );
    // The caret sits after "$ " on the last row: scalar offset 18+1+11+1+1.
    let caret = focus.text_selection_focus().expect("caret");
    assert_eq!(caret.to_global_usv_index(), 32);
    // One line per visible row, wrapped rows included.
    assert_eq!(
        focus.line_range_from_index(1).map(|r| r.text()).as_deref(),
        Some("ld\n")
    );
}

#[test]
fn wide_and_combining_text_has_cell_extents() {
    let mut row = RowText::new(false);
    row.push(0, "a", 1);
    row.push(1, "界", 2);
    row.push(3, "e\u{301}", 1);
    let mut p = pane(3, &[], (0, 3), true);
    p.rows = vec![row];
    let mut b = builder(TextModel::Runs);
    let u = b.full(&window(vec![p]));
    let (_, run) = u
        .nodes
        .iter()
        .find(|(id, _)| *id == ids::run(3, 0, 0))
        .expect("run");
    assert_eq!(run.value(), Some("a界e\u{301}"));
    assert_eq!(run.character_lengths(), &[1, 3, 3]);
    assert_eq!(run.character_positions(), Some(&[0.0f32, 8.0, 24.0][..]));
    assert_eq!(run.character_widths(), Some(&[8.0f32, 16.0, 8.0][..]));
    assert_eq!(run.text_direction(), Some(TextDirection::LeftToRight));
    let r = run.bounds().expect("bounds");
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (10.0, 20.0, 42.0, 36.0));
    // Caret on the combining cell is grapheme 2.
    let tree = Tree::new(u, true);
    let f = tree.state().focus().expect("focus");
    assert_eq!(
        f.text_selection_focus().map(|p| p.to_global_usv_index()),
        Some(2)
    );
    // Character extents (ACCESSIBILITY-06/28): the document range yields one box per cell
    // run, inside the terminal's bounds, not an empty list or (-1, -1) placeholders.
    let boxes = f.document_range().bounding_boxes();
    assert!(!boxes.is_empty(), "no character extents");
    assert!(boxes.iter().all(|b| b.x0 >= 10.0 && b.x1 <= 42.0));
}

#[test]
fn long_rows_split_into_runs_on_one_line() {
    let long: String = "x".repeat(300);
    let m = window(vec![pane(
        1,
        &[(&long, false), ("y", false)],
        (0, 290),
        true,
    )]);
    let mut b = builder(TextModel::Runs);
    let tree = Tree::new(b.full(&m), true);
    let f = tree.state().focus().expect("focus");
    assert_eq!(
        f.line_range_from_index(0).map(|r| r.text()),
        Some(format!("{long}\n"))
    );
    assert_eq!(
        f.text_selection_focus().map(|p| p.to_global_usv_index()),
        Some(290)
    );
}

#[test]
fn words_match_double_click_rules() {
    let m = window(vec![pane(1, &[("ls -la foo.txt", false)], (0, 0), true)]);
    let mut b = builder(TextModel::Runs);
    let tree = Tree::new(b.full(&m), true);
    let f = tree.state().focus().expect("focus");
    let mut p = f.document_range().start();
    let mut starts = vec![p.to_global_usv_index()];
    loop {
        let n = p.forward_to_word_start();
        if n.is_document_end() || n.to_global_usv_index() == p.to_global_usv_index() {
            break;
        }
        starts.push(n.to_global_usv_index());
        p = n;
    }
    // "ls ", "-", "la ", "foo", ".", "txt" (the selection classes: '-' and '.' are other).
    assert_eq!(starts, [0, 3, 4, 7, 10, 11]);
}

#[derive(Default)]
struct Count {
    added: usize,
    updated: Vec<NodeId>,
    removed: usize,
}

impl TreeChangeHandler for Count {
    fn node_added(&mut self, _: &NodeRef) {
        self.added += 1;
    }
    fn node_updated(&mut self, _: &NodeRef, new: &NodeRef) {
        self.updated.push(new.locate().0);
    }
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {
        self.removed += 1;
    }
}

#[test]
fn updates_carry_only_the_changed_rows() {
    let rows = [("$ ls", false), ("", false), ("", false)];
    let mut m = window(vec![pane(1, &rows, (0, 4), true)]);
    let mut b = builder(TextModel::Runs);
    let mut tree = Tree::new(b.full(&m), true);
    assert!(b.update(&m).is_none(), "nothing changed");

    // Output on row 1, cursor unchanged: exactly that run is sent.
    m.panes[0].rows[1] = RowText::plain("a.txt", false);
    let u = b.update(&m).expect("update");
    assert_eq!(u.nodes.len(), 1);
    assert_eq!(u.nodes[0].0, ids::run(1, 1, 0));
    let mut c = Count::default();
    tree.update_and_process_changes(u, &mut c);
    assert_eq!((c.added, c.removed), (0, 0));
    assert_eq!(c.updated, [ids::run(1, 1, 0)]);

    // A caret move alone updates only the terminal node.
    m.panes[0].cursor = Some((2, 0));
    let u = b.update(&m).expect("update");
    assert_eq!(u.nodes.len(), 1);
    assert_eq!(u.nodes[0].0, ids::terminal(1));
}

#[test]
fn line_model_puts_focus_on_the_cursor_row() {
    let m = window(vec![pane(
        4,
        &[("one", false), ("two", false)],
        (1, 1),
        true,
    )]);
    let mut b = builder(TextModel::Lines);
    let tree = Tree::new(b.full(&m), true);
    let f = tree.state().focus().expect("focus");
    assert_eq!(f.role(), Role::Label);
    assert_eq!(f.value().as_deref(), Some("two"));
    assert!(f.is_read_only());
    assert_eq!(f.parent().map(|p| p.role()), Some(Role::List));
}

#[test]
fn tabs_palette_and_toast_have_standard_roles() {
    let mut m = window(vec![pane(1, &[("x", false)], (0, 0), true)]);
    m.palette = Some(PaletteModel {
        query: "spl".into(),
        placeholder: "Run an action".into(),
        rows: vec!["Split right".into(), "Split down".into()],
        selected: Some(1),
    });
    m.announcement = "Bell".into();
    let mut b = builder(TextModel::Runs);
    let tree = Tree::new(b.full(&m), true);
    let st = tree.state();
    // The field has focus; its active descendant (the highlighted row) is what is read.
    let f = st.focus().expect("focus");
    assert_eq!(f.role(), Role::ListBoxOption);
    assert_eq!(f.label().as_deref(), Some("Split down"));
    let root = st.root();
    let input = find(root, ids::PALETTE_INPUT).expect("input");
    assert_eq!(input.role(), Role::SearchInput);
    assert_eq!(input.value().as_deref(), Some("spl"));
    let tab2 = find(root, ids::tab(2)).expect("tab");
    assert_eq!(tab2.role(), Role::Tab);
    assert!(!tab2.is_selected().unwrap_or(true));
    assert_eq!(tab2.description().as_deref(), Some("bell"));
    let row = find(root, ids::palette_row(1)).expect("row");
    assert_eq!(row.is_selected(), Some(true));
    assert_eq!(row.label().as_deref(), Some("Split down"));
    let toast = find(root, ids::TOAST).expect("toast");
    assert_eq!(toast.label().as_deref(), Some("Bell"));
    assert!(toast.live() != accesskit::Live::Off);
}

#[test]
fn credential_state_is_protected() {
    let mut p = pane(1, &[("Password:", false)], (0, 9), true);
    p.credential = true;
    let mut b = builder(TextModel::Runs);
    let tree = Tree::new(b.full(&window(vec![p])), true);
    let f = tree.state().focus().expect("focus");
    assert!(f.is_password_input());
}

/// A media placement is a node of its pane (T-20 §5): video or audio by role, a name that
/// carries no content, its state toggled and in words, and Click to play or pause.
#[test]
fn media_placements_have_role_state_and_a_toggle() {
    use accesskit::{Action, Rect, Toggled};
    use apoth_a11y::{MediaModel, MediaState};
    let mut p = pane(3, &[("", false), ("", false)], (1, 0), true);
    let bounds = Rect {
        x0: 10.0,
        y0: 20.0,
        x1: 42.0,
        y1: 52.0,
    };
    p.media = vec![
        MediaModel {
            key: 5,
            video: true,
            state: MediaState::Playing,
            bounds,
        },
        MediaModel {
            key: 6,
            video: false,
            state: MediaState::Paused,
            bounds,
        },
    ];
    let mut m = window(vec![p]);
    for model in [TextModel::Runs, TextModel::Lines] {
        let mut b = builder(model);
        let tree = Tree::new(b.full(&m), true);
        let root = tree.state().root();
        let v = find(root, ids::media(3, 5)).expect("video node");
        assert_eq!(v.role(), Role::Video);
        assert_eq!(v.label().as_deref(), Some("Video"));
        assert_eq!(v.toggled(), Some(Toggled::True));
        assert_eq!(v.data().state_description(), Some("playing"));
        assert!(v.data().supports_action(Action::Click));
        assert_eq!(v.data().bounds(), Some(bounds));
        assert_eq!(v.parent().map(|n| n.locate().0), Some(ids::pane(3)));
        let a = find(root, ids::media(3, 6)).expect("audio node");
        assert_eq!(a.role(), Role::Audio);
        assert_eq!(a.toggled(), Some(Toggled::False));
        assert_eq!(a.data().state_description(), Some("paused"));
        assert_eq!(
            ids::target(ids::media(3, 6)),
            ids::Target::Media { pane: 3, key: 6 }
        );
    }
    // A pause updates only that node.
    let mut b = builder(TextModel::Runs);
    let _ = b.full(&m);
    m.panes[0].media[0].state = MediaState::Paused;
    let u = b.update(&m).expect("update");
    assert_eq!(u.nodes.len(), 1);
    assert_eq!(u.nodes[0].0, ids::media(3, 5));
}

/// A selection in view is the terminal's text selection: anchor and focus read back as the
/// selected text (T-20 §2, ACCESSIBILITY-01, -32).
#[test]
fn selection_reads_back_as_its_text() {
    let mut p = pane(
        4,
        &[("hello world", false), ("second line", false)],
        (1, 0),
        true,
    );
    p.selection = Some(SelectedCells {
        start: (0, 6),
        end: (1, 5),
    });
    let tree = Tree::new(builder(TextModel::Runs).full(&window(vec![p])), true);
    let f = tree.state().focus().expect("focus");
    let sel = f.text_selection().expect("selection");
    assert_eq!(sel.text(), "world\nsecond");
    assert_eq!(
        f.text_selection_anchor().map(|p| p.to_global_usv_index()),
        Some(6)
    );
    assert_eq!(
        f.text_selection_focus().map(|p| p.to_global_usv_index()),
        Some(18)
    );
}

/// Without a selection the terminal carries the caret as a degenerate selection.
#[test]
fn no_selection_means_a_collapsed_caret() {
    let p = pane(4, &[("abc", false)], (0, 1), true);
    let tree = Tree::new(builder(TextModel::Runs).full(&window(vec![p])), true);
    let f = tree.state().focus().expect("focus");
    let sel = f.text_selection().expect("caret");
    assert!(sel.text().is_empty());
    assert_eq!(
        f.text_selection_focus().map(|p| p.to_global_usv_index()),
        Some(1)
    );
}

/// Selecting, then extending, changes the terminal node only; an unchanged selection sends
/// nothing (T-20 §4).
#[test]
fn selection_changes_send_only_the_terminal() {
    let rows = [("hello world", false)];
    let mut m = window(vec![pane(5, &rows, (0, 0), true)]);
    let mut b = builder(TextModel::Runs);
    let _ = b.full(&m);
    m.panes[0].selection = Some(SelectedCells {
        start: (0, 0),
        end: (0, 4),
    });
    let u = b.update(&m).expect("selection changed");
    let ids_sent: Vec<NodeId> = u.nodes.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids_sent, vec![ids::terminal(5)]);
    assert!(b.update(&m).is_none(), "same selection, nothing to send");
    m.panes[0].selection = Some(SelectedCells {
        start: (0, 0),
        end: (0, 6),
    });
    let u = b.update(&m).expect("extended");
    assert_eq!(u.nodes.len(), 1);
    let tree = Tree::new(builder(TextModel::Runs).full(&m), true);
    let f = tree.state().focus().expect("focus");
    assert_eq!(f.text_selection().expect("sel").text(), "hello w");
}
