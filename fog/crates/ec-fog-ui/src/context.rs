// SPDX-License-Identifier: AGPL-3.0-only

//! The right-click and menu-key menus (FOG §UI and navigation: context
//! menus). This module is the model: what each menu offers for its subject,
//! in which order, enabled or not, and which [`Act`] each item means. It
//! draws nothing and runs nothing. [`crate::app`] runs an [`Act`] through the
//! existing action and job pipeline; [`crate::view`] lays the [`Node`]s out
//! with [`crate::anchored`].
//!
//! What is not offered, and why: Compress, Extract here, Star, Tags and
//! Properties have no implementation, so they have no item. A "Choose
//! another app" sheet is [`AppsSheet`], filtered by typing.

use ec_fog_config::Action;
use ec_fog_proto::{fuzzy_match, AppInfo, DriveOp, Kind, PlaceKind, SortKey};

use crate::anchored::Entry;
use crate::edit::{Edit, LineEdit};
use crate::sidebar::busy_text;
use crate::theme::size;

/// What a menu is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    /// The selection, or the cursor's row when nothing is marked. `folders`:
    /// one of them is a folder (or a link, which opens like one), so it
    /// cannot be opened with an application.
    Selection { n: usize, folders: bool },
    /// Empty space in the listing.
    Space,
    /// A sidebar place, by its index in `App::places`.
    Place { index: usize, kind: PlaceKind },
    /// A removable drive in the sidebar: what it is now, so only the items
    /// that work are offered. `busy` is the operation in flight, if any.
    Drive {
        id: String,
        mounted: bool,
        ejectable: bool,
        busy: Option<DriveOp>,
    },
}

/// Whether opening `kind` navigates instead of launching a handler.
pub fn navigable(kind: Kind) -> bool {
    matches!(kind, Kind::Dir | Kind::Symlink | Kind::Unknown)
}

/// A custom action, as the menus list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Custom {
    /// Index into the config's custom actions.
    pub index: usize,
    pub name: String,
    /// Its key, as shown; empty when it has none.
    pub key: String,
    /// Its name says terminal: the empty-space menu offers it as
    /// "Open in terminal".
    pub terminal: bool,
}

/// Everything the items depend on. Built from the app when a menu opens, and
/// refreshed when the clipboard or the applications answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSpec {
    pub subject: Subject,
    /// The active tab is the trash.
    pub trash: bool,
    /// `--pick`: a portal picker offers only New folder, Show hidden and
    /// Sort by, on empty space.
    pub picker: bool,
    /// Paste has something to paste (Fog's clipboard, or the desktop's text
    /// that is a file list).
    pub can_paste: bool,
    /// Applications that open the selection, the default first. `None` while
    /// `ec-fogd` is still answering.
    pub apps: Option<Vec<AppInfo>>,
    pub customs: Vec<Custom>,
}

/// What an item does when chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Open,
    /// Quick Look: the cursor's file in a sheet.
    QuickLook,
    /// Open the selection with this application (a `.desktop` id).
    OpenWith(String),
    /// The "Choose another app" sheet.
    ChooseApp,
    Cut,
    Copy,
    Paste,
    Rename,
    /// A copy into the folder it is in: keep both, as `name (2).ext`.
    Duplicate,
    /// Move to the trash.
    Trash,
    /// Permanent delete, through the confirmation (in the trash).
    Delete,
    Restore,
    CopyPath,
    /// Run custom action `index`.
    Custom(usize),
    NewFolder,
    NewFile,
    Sort(SortKey),
    ToggleHidden,
    /// Open place `index` in a new tab.
    NewTab(usize),
    /// Delete everything in the trash, through the confirmation.
    EmptyTrash,
    /// Open drive `id`: its mount point, else mount it first, then visit it.
    DriveOpen(String),
    /// Mount, unmount or eject drive `id`.
    DriveRun(String, DriveOp),
}

/// One line of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Row {
        label: String,
        /// Every chord bound to the action, from the config. Empty if none.
        shortcut: String,
        enabled: bool,
        act: Act,
    },
    /// A submenu: the items it opens.
    Sub {
        label: String,
        enabled: bool,
        items: Vec<Node>,
    },
    Rule,
}

/// One chord from a joined list (`"l · enter · right"`): `enter` when it is
/// bound, else the first. A menu row names its action with one key, not all.
fn one_chord(joined: String) -> String {
    let mut keys = joined.split(" · ").filter(|k| !k.is_empty());
    let first = keys.clone().next().unwrap_or_default().to_owned();
    if keys.any(|k| k == "enter") {
        "enter".to_owned()
    } else {
        first
    }
}

fn row(label: &str, shortcut: String, enabled: bool, act: Act) -> Node {
    Node::Row {
        label: label.to_owned(),
        shortcut,
        enabled,
        act,
    }
}

/// The menu for `spec`, top to bottom. `chord` gives an action's bound keys
/// as text. Empty when the context offers nothing (a picker's file).
pub fn build(spec: &MenuSpec, chord: &dyn Fn(Action) -> String) -> Vec<Node> {
    match &spec.subject {
        Subject::Selection { n, folders } => selection(spec, *n, *folders, chord),
        Subject::Space => space(spec, chord),
        Subject::Place { index, kind } => place(spec, *index, *kind, chord),
        Subject::Drive {
            id,
            mounted,
            ejectable,
            busy,
        } => drive(spec, id, *mounted, *ejectable, *busy),
    }
}

fn selection(
    spec: &MenuSpec,
    n: usize,
    folders: bool,
    chord: &dyn Fn(Action) -> String,
) -> Vec<Node> {
    if spec.picker {
        return Vec::new();
    }
    if spec.trash {
        return vec![
            row("Restore", chord(Action::Restore), true, Act::Restore),
            row(
                "Delete permanently",
                chord(Action::Delete),
                true,
                Act::Delete,
            ),
        ];
    }
    let mut v = vec![row("Open", one_chord(chord(Action::Open)), true, Act::Open)];
    if !folders {
        v.push(Node::Sub {
            label: "Open with".to_owned(),
            enabled: true,
            items: open_with(spec.apps.as_deref()),
        });
    }
    v.push(row(
        "Quick look",
        chord(Action::QuickLook),
        true,
        Act::QuickLook,
    ));
    v.push(Node::Rule);
    v.push(row("Cut", chord(Action::Cut), true, Act::Cut));
    v.push(row("Copy", chord(Action::Copy), true, Act::Copy));
    v.push(row(
        "Paste",
        chord(Action::Paste),
        spec.can_paste,
        Act::Paste,
    ));
    v.push(Node::Rule);
    v.push(row("Rename", chord(Action::Rename), n == 1, Act::Rename));
    v.push(row("Duplicate", String::new(), true, Act::Duplicate));
    v.push(row("Move to trash", chord(Action::Trash), true, Act::Trash));
    v.push(Node::Rule);
    v.push(row("Copy path", String::new(), true, Act::CopyPath));
    if !spec.customs.is_empty() {
        v.push(Node::Rule);
        for c in &spec.customs {
            v.push(row(&c.name, c.key.clone(), true, Act::Custom(c.index)));
        }
    }
    v
}

/// The "Open with" submenu: the applications (the default first, marked),
/// then "Choose another app".
fn open_with(apps: Option<&[AppInfo]>) -> Vec<Node> {
    let Some(apps) = apps else {
        return vec![row(
            "Looking for applications…",
            String::new(),
            false,
            Act::ChooseApp,
        )];
    };
    let mut v: Vec<Node> = apps
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let hint = if i == 0 { "default" } else { "" };
            row(&a.name, hint.to_owned(), true, Act::OpenWith(a.id.clone()))
        })
        .collect();
    if !v.is_empty() {
        v.push(Node::Rule);
    }
    v.push(row(
        "Choose another app…",
        String::new(),
        true,
        Act::ChooseApp,
    ));
    v
}

fn space(spec: &MenuSpec, chord: &dyn Fn(Action) -> String) -> Vec<Node> {
    let sort = Node::Sub {
        label: "Sort by".to_owned(),
        enabled: true,
        items: [
            ("Name", Action::SortName, SortKey::Name),
            ("Size", Action::SortSize, SortKey::Size),
            ("Modified", Action::SortModified, SortKey::Modified),
            ("Type", Action::SortType, SortKey::Type),
        ]
        .into_iter()
        .map(|(label, a, key)| row(label, chord(a), true, Act::Sort(key)))
        .collect(),
    };
    let hidden = row(
        "Show hidden files",
        chord(Action::ToggleHidden),
        true,
        Act::ToggleHidden,
    );
    if spec.picker {
        return vec![
            row("New folder", chord(Action::NewFolder), true, Act::NewFolder),
            hidden,
            sort,
        ];
    }
    if spec.trash {
        // The trash takes no new names and no pastes.
        return vec![sort, hidden];
    }
    let mut v = vec![
        row("New folder", chord(Action::NewFolder), true, Act::NewFolder),
        row("New file", chord(Action::NewFile), true, Act::NewFile),
        row("Paste", chord(Action::Paste), spec.can_paste, Act::Paste),
        Node::Rule,
        sort,
        hidden,
    ];
    if let Some(t) = spec.customs.iter().find(|c| c.terminal) {
        v.push(Node::Rule);
        v.push(row(
            "Open in terminal",
            t.key.clone(),
            true,
            Act::Custom(t.index),
        ));
    }
    v
}

fn place(
    spec: &MenuSpec,
    index: usize,
    kind: PlaceKind,
    chord: &dyn Fn(Action) -> String,
) -> Vec<Node> {
    if spec.picker {
        return Vec::new();
    }
    let mut v = vec![row(
        "Open in new tab",
        chord(Action::NewTab),
        true,
        Act::NewTab(index),
    )];
    if kind == PlaceKind::Trash {
        v.push(Node::Rule);
        v.push(row("Empty trash", String::new(), true, Act::EmptyTrash));
    }
    v
}

/// A removable drive: Open (which mounts it first when it is not mounted),
/// then Mount or Unmount, and Eject where the drive can be ejected or powered
/// off. While an operation runs, the menu says what it is doing and offers
/// nothing else.
fn drive(
    spec: &MenuSpec,
    id: &str,
    mounted: bool,
    ejectable: bool,
    busy: Option<DriveOp>,
) -> Vec<Node> {
    if spec.picker {
        return Vec::new();
    }
    if let Some(op) = busy {
        return vec![row(
            busy_text(op),
            String::new(),
            false,
            Act::DriveOpen(id.to_owned()),
        )];
    }
    let mut v = vec![
        row("Open", String::new(), true, Act::DriveOpen(id.to_owned())),
        Node::Rule,
    ];
    if mounted {
        v.push(row(
            "Unmount",
            String::new(),
            true,
            Act::DriveRun(id.to_owned(), DriveOp::Unmount),
        ));
    } else {
        v.push(row(
            "Mount",
            String::new(),
            true,
            Act::DriveRun(id.to_owned(), DriveOp::Mount),
        ));
    }
    if ejectable {
        v.push(row(
            "Eject",
            String::new(),
            true,
            Act::DriveRun(id.to_owned(), DriveOp::Eject),
        ));
    }
    v
}

/// Whether `n` can take the keyboard cursor.
pub fn pickable(n: &Node) -> bool {
    match n {
        Node::Row { enabled, .. } | Node::Sub { enabled, .. } => *enabled,
        Node::Rule => false,
    }
}

/// The first row that can take the cursor.
pub fn first_pick(items: &[Node]) -> Option<usize> {
    items.iter().position(pickable)
}

/// The row `delta` steps from `from` that can take the cursor, moving over
/// rules and disabled rows; `from` when there is none that way.
pub fn step_pick(items: &[Node], from: usize, delta: isize) -> usize {
    let mut i = from;
    let mut left = delta.unsigned_abs();
    while left > 0 {
        let next = if delta > 0 {
            (i + 1..items.len()).find(|&j| pickable(&items[j]))
        } else {
            (0..i).rev().find(|&j| pickable(&items[j]))
        };
        match next {
            Some(j) => i = j,
            None => break,
        }
        left -= 1;
    }
    i
}

/// The node at `path`: a top-level index, or a top-level index and an index
/// into that submenu.
pub fn node_at<'a>(items: &'a [Node], path: &[usize]) -> Option<&'a Node> {
    match path {
        [i] => items.get(*i),
        [i, j] => match items.get(*i)? {
            Node::Sub { items, .. } => items.get(*j),
            _ => None,
        },
        _ => None,
    }
}

/// The menu's rows as the panel draws them. `prefix` is the path of the
/// submenu these items are in (empty at the top level).
pub fn entries(items: &[Node], prefix: &[usize]) -> Vec<Entry<Vec<usize>>> {
    items
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let mut path = prefix.to_vec();
            path.push(i);
            match n {
                Node::Row {
                    label,
                    shortcut,
                    enabled,
                    ..
                } => Entry::Row {
                    label: label.clone(),
                    shortcut: shortcut.clone(),
                    enabled: *enabled,
                    submenu: false,
                    value: path,
                },
                Node::Sub { label, enabled, .. } => Entry::Row {
                    label: label.clone(),
                    shortcut: String::new(),
                    enabled: *enabled,
                    submenu: true,
                    value: path,
                },
                Node::Rule => Entry::Rule,
            }
        })
        .collect()
}

/// The height of a menu of `items` as [`crate::anchored::height`] measures it.
pub fn panel_height(items: &[Node]) -> f32 {
    crate::anchored::height(&entries(items, &[]))
}

/// The height of the rows above item `p`, from the panel's top padding's
/// edge: where a submenu of item `p` starts.
pub fn rows_before(items: &[Node], p: usize) -> f32 {
    entries(&items[..p.min(items.len())], &[])
        .iter()
        .map(|e| match e {
            Entry::Row { .. } => size::ROW_H,
            Entry::Rule => size::HAIRLINE,
        })
        .sum()
}

/// An open context menu: the items, the keyboard's place in them, and where
/// it sits in the window (logical pixels; `i32` keeps the overlay `Eq`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenu {
    pub at: (i32, i32),
    /// The paths the menu was opened on, for "Open with" and the rest.
    pub paths: Vec<Vec<u8>>,
    pub spec: MenuSpec,
    pub items: Vec<Node>,
    /// The keyboard's top-level row.
    pub cursor: usize,
    /// An open submenu: its parent's top-level index, and the keyboard's row
    /// in it.
    pub sub: Option<(usize, usize)>,
}

impl ContextMenu {
    /// The items of the open submenu, if any.
    pub fn sub_items(&self) -> Option<&[Node]> {
        let (p, _) = self.sub?;
        match self.items.get(p)? {
            Node::Sub { items, .. } => Some(items),
            _ => None,
        }
    }

    /// The path of the keyboard's row: the submenu's row while one is open.
    pub fn current(&self) -> Vec<usize> {
        match self.sub {
            Some((p, j)) => vec![p, j],
            None => vec![self.cursor],
        }
    }

    /// Move the keyboard's row by `delta`, in the open submenu or the menu.
    pub fn step(&mut self, delta: isize) {
        match self.sub {
            Some((p, j)) => {
                let j = match self.items.get(p) {
                    Some(Node::Sub { items, .. }) => step_pick(items, j, delta),
                    _ => j,
                };
                self.sub = Some((p, j));
            }
            None => self.cursor = step_pick(&self.items, self.cursor, delta),
        }
    }

    /// Open the submenu on the keyboard's row, if that row is an enabled
    /// submenu. Its cursor starts on its first row. `true` if it opened.
    pub fn open_sub(&mut self) -> bool {
        if self.sub.is_some() {
            return false;
        }
        match self.items.get(self.cursor) {
            Some(Node::Sub {
                enabled: true,
                items,
                ..
            }) => match first_pick(items) {
                Some(j) => {
                    self.sub = Some((self.cursor, j));
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    /// Close the open submenu, back to its row. `true` if one was open.
    pub fn close_sub(&mut self) -> bool {
        match self.sub.take() {
            Some((p, _)) => {
                self.cursor = p;
                true
            }
            None => false,
        }
    }
}

/// The "Choose another app" sheet: the installed applications, filtered by
/// what is typed, and the one the keyboard is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppsSheet {
    /// The paths to open. Absolute, raw bytes.
    pub paths: Vec<Vec<u8>>,
    /// `None` until `ec-fogd` answers.
    pub apps: Option<Vec<AppInfo>>,
    pub line: LineEdit,
    /// Index into [`Self::matches`].
    pub pick: usize,
}

impl AppsSheet {
    pub fn new(paths: Vec<Vec<u8>>) -> Self {
        Self {
            paths,
            apps: None,
            line: LineEdit::default(),
            pick: 0,
        }
    }

    pub fn edit(&mut self, e: Edit) {
        self.line.apply(e);
        self.pick = 0;
    }

    /// The applications whose names contain the typed letters, in order.
    pub fn matches(&self) -> Vec<&AppInfo> {
        let q: String = self.line.text().split_whitespace().collect();
        self.apps
            .iter()
            .flatten()
            .filter(|a| fuzzy_match(&q, a.name.as_bytes()))
            .collect()
    }

    /// Move the pick by `delta`, clamped to the matches.
    pub fn step(&mut self, delta: isize) {
        let n = self.matches().len();
        self.pick = self
            .pick
            .saturating_add_signed(delta)
            .min(n.saturating_sub(1));
    }

    /// The paths and the application id of match `i`, if there is one.
    pub fn choose(&self, i: usize) -> Option<(Vec<Vec<u8>>, String)> {
        let id = self.matches().get(i)?.id.clone();
        Some((self.paths.clone(), id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(subject: Subject) -> MenuSpec {
        MenuSpec {
            subject,
            trash: false,
            picker: false,
            can_paste: false,
            apps: Some(Vec::new()),
            customs: Vec::new(),
        }
    }

    fn file() -> Subject {
        Subject::Selection {
            n: 1,
            folders: false,
        }
    }

    /// A chord text per action: a fixed one for each, so tests can read them.
    fn chord(a: Action) -> String {
        match a {
            Action::Open => "enter · l".into(),
            Action::Cut => "ctrl+x".into(),
            Action::Copy => "ctrl+c".into(),
            Action::Paste => "ctrl+v".into(),
            Action::Rename => "f2".into(),
            Action::Trash => "delete".into(),
            Action::Delete => "shift+delete".into(),
            Action::Restore => "ctrl+r".into(),
            Action::NewFolder => "ctrl+shift+n".into(),
            Action::NewFile => "ctrl+alt+n".into(),
            Action::ToggleHidden => "ctrl+h".into(),
            Action::NewTab => "ctrl+t".into(),
            Action::SortName => "alt+1".into(),
            _ => String::new(),
        }
    }

    fn labels(items: &[Node]) -> Vec<String> {
        items
            .iter()
            .map(|n| match n {
                Node::Row { label, .. } | Node::Sub { label, .. } => label.clone(),
                Node::Rule => "—".into(),
            })
            .collect()
    }

    fn app(id: &str, name: &str) -> AppInfo {
        AppInfo {
            id: id.into(),
            name: name.into(),
            icon: String::new(),
        }
    }

    fn row_named<'a>(items: &'a [Node], label: &str) -> &'a Node {
        items
            .iter()
            .find(|n| matches!(n, Node::Row { label: l, .. } | Node::Sub { label: l, .. } if l == label))
            .unwrap_or_else(|| panic!("no row named {label}"))
    }

    fn enabled(n: &Node) -> bool {
        match n {
            Node::Row { enabled, .. } | Node::Sub { enabled, .. } => *enabled,
            Node::Rule => false,
        }
    }

    #[test]
    fn file_menu_offers_the_spec_set_and_no_more() {
        let mut s = spec(file());
        s.customs = vec![Custom {
            index: 0,
            name: "Open in Cataclysm".into(),
            key: "ctrl+alt+t".into(),
            terminal: false,
        }];
        let items = build(&s, &chord);
        assert_eq!(
            labels(&items),
            vec![
                "Open",
                "Open with",
                "Quick look",
                "—",
                "Cut",
                "Copy",
                "Paste",
                "—",
                "Rename",
                "Duplicate",
                "Move to trash",
                "—",
                "Copy path",
                "—",
                "Open in Cataclysm",
            ]
        );
        // Compress, Extract, Star, Tags and Properties have no item.
        for absent in ["Compress", "Extract here", "Star", "Tags", "Properties"] {
            assert!(!labels(&items).iter().any(|l| l == absent), "{absent}");
        }
    }

    #[test]
    fn open_shows_one_chord_and_prefers_enter() {
        assert_eq!(one_chord("l · enter · right".into()), "enter");
        assert_eq!(one_chord("right · l".into()), "right");
        assert_eq!(one_chord("enter".into()), "enter");
        assert_eq!(one_chord(String::new()), "");
        let items = build(&spec(file()), &|_| "l · enter · right".into());
        let Node::Row { shortcut, .. } = row_named(&items, "Open") else {
            panic!()
        };
        assert_eq!(shortcut, "enter");
    }

    #[test]
    fn every_row_shows_its_bound_chord() {
        let items = build(&spec(file()), &chord);
        let Node::Row { shortcut, .. } = row_named(&items, "Cut") else {
            panic!()
        };
        assert_eq!(shortcut, "ctrl+x");
        let Node::Row { shortcut, .. } = row_named(&items, "Move to trash") else {
            panic!()
        };
        assert_eq!(shortcut, "delete");
        // Duplicate and Copy path have no binding, so no shortcut.
        let Node::Row { shortcut, .. } = row_named(&items, "Duplicate") else {
            panic!()
        };
        assert!(shortcut.is_empty());
    }

    #[test]
    fn paste_is_disabled_without_a_clipboard() {
        let items = build(&spec(file()), &chord);
        assert!(!enabled(row_named(&items, "Paste")));
        let mut s = spec(file());
        s.can_paste = true;
        assert!(enabled(row_named(&build(&s, &chord), "Paste")));
    }

    #[test]
    fn rename_needs_one_name() {
        let multi = Subject::Selection {
            n: 3,
            folders: false,
        };
        assert!(!enabled(row_named(&build(&spec(multi), &chord), "Rename")));
        assert!(enabled(row_named(&build(&spec(file()), &chord), "Rename")));
    }

    #[test]
    fn a_folder_selection_has_no_open_with() {
        let folder = Subject::Selection {
            n: 1,
            folders: true,
        };
        let items = build(&spec(folder), &chord);
        assert!(!labels(&items).contains(&"Open with".to_owned()));
        assert!(labels(&items).contains(&"Cut".to_owned()));
    }

    #[test]
    fn open_with_lists_the_default_first_then_others_then_the_chooser() {
        let mut s = spec(file());
        s.apps = Some(vec![app("a.desktop", "Editor"), app("b.desktop", "Viewer")]);
        let items = build(&s, &chord);
        let Node::Sub { items: sub, .. } = row_named(&items, "Open with") else {
            panic!("Open with is a submenu")
        };
        let names: Vec<String> = sub
            .iter()
            .map(|n| match n {
                Node::Row { label, .. } | Node::Sub { label, .. } => label.clone(),
                Node::Rule => "—".into(),
            })
            .collect();
        assert_eq!(names, vec!["Editor", "Viewer", "—", "Choose another app…"]);
        let Node::Row { shortcut, act, .. } = &sub[0] else {
            panic!()
        };
        assert_eq!(shortcut, "default");
        assert_eq!(act, &Act::OpenWith("a.desktop".into()));
        assert!(
            matches!(&sub[1], Node::Row { shortcut, .. } if shortcut.is_empty()),
            "only the first is the default"
        );
    }

    #[test]
    fn open_with_waits_for_the_applications() {
        let mut s = spec(file());
        s.apps = None;
        let items = build(&s, &chord);
        let Node::Sub { items: sub, .. } = row_named(&items, "Open with") else {
            panic!()
        };
        assert_eq!(sub.len(), 1);
        assert!(!enabled(&sub[0]), "the placeholder takes no press");
    }

    #[test]
    fn trash_selection_offers_restore_and_delete_only() {
        let mut s = spec(file());
        s.trash = true;
        s.customs = vec![Custom {
            index: 0,
            name: "x".into(),
            key: String::new(),
            terminal: false,
        }];
        let items = build(&s, &chord);
        assert_eq!(labels(&items), vec!["Restore", "Delete permanently"]);
        assert!(matches!(
            &items[0],
            Node::Row {
                act: Act::Restore,
                ..
            }
        ));
        assert!(matches!(
            &items[1],
            Node::Row {
                act: Act::Delete,
                ..
            }
        ));
    }

    #[test]
    fn empty_space_offers_the_new_and_view_set() {
        let mut s = spec(Subject::Space);
        s.can_paste = true;
        let items = build(&s, &chord);
        assert_eq!(
            labels(&items),
            vec![
                "New folder",
                "New file",
                "Paste",
                "—",
                "Sort by",
                "Show hidden files",
            ]
        );
        assert!(enabled(row_named(&items, "New folder")));
    }

    #[test]
    fn empty_space_offers_open_in_terminal_only_with_a_terminal_action() {
        let without = build(&spec(Subject::Space), &chord);
        assert!(!labels(&without).contains(&"Open in terminal".to_owned()));

        let mut s = spec(Subject::Space);
        s.customs = vec![
            Custom {
                index: 0,
                name: "Notes".into(),
                key: String::new(),
                terminal: false,
            },
            Custom {
                index: 1,
                name: "Terminal here".into(),
                key: "ctrl+alt+t".into(),
                terminal: true,
            },
        ];
        let items = build(&s, &chord);
        let Node::Row { act, shortcut, .. } = row_named(&items, "Open in terminal") else {
            panic!()
        };
        assert_eq!(act, &Act::Custom(1));
        assert_eq!(shortcut, "ctrl+alt+t");
    }

    #[test]
    fn empty_space_in_the_trash_takes_no_new_names_or_pastes() {
        let mut s = spec(Subject::Space);
        s.trash = true;
        s.can_paste = true;
        let items = build(&s, &chord);
        assert_eq!(labels(&items), vec!["Sort by", "Show hidden files"]);
    }

    #[test]
    fn the_picker_offers_only_new_folder_hidden_and_sort() {
        let mut s = spec(Subject::Space);
        s.picker = true;
        s.can_paste = true;
        s.customs = vec![Custom {
            index: 0,
            name: "Terminal".into(),
            key: String::new(),
            terminal: true,
        }];
        assert_eq!(
            labels(&build(&s, &chord)),
            vec!["New folder", "Show hidden files", "Sort by"]
        );
        // A picker's file offers nothing: its only action is the pick.
        let mut f = spec(file());
        f.picker = true;
        assert!(build(&f, &chord).is_empty());
    }

    #[test]
    fn sort_by_is_a_submenu_of_the_four_keys() {
        let items = build(&spec(Subject::Space), &chord);
        let Node::Sub { items: sub, .. } = row_named(&items, "Sort by") else {
            panic!()
        };
        assert_eq!(labels(sub), vec!["Name", "Size", "Modified", "Type"]);
        assert!(matches!(
            &sub[0],
            Node::Row { act: Act::Sort(SortKey::Name), shortcut, .. } if shortcut == "alt+1"
        ));
    }

    fn drive_subject(mounted: bool, ejectable: bool, busy: Option<DriveOp>) -> Subject {
        Subject::Drive {
            id: "/dev/a".into(),
            mounted,
            ejectable,
            busy,
        }
    }

    #[test]
    fn a_drive_offers_only_what_works_now() {
        let off = build(&spec(drive_subject(false, false, None)), &chord);
        assert_eq!(labels(&off), vec!["Open", "—", "Mount"]);
        let on = build(&spec(drive_subject(true, true, None)), &chord);
        assert_eq!(labels(&on), vec!["Open", "—", "Unmount", "Eject"]);
        assert!(matches!(
            &on[3],
            Node::Row {
                act: Act::DriveRun(id, DriveOp::Eject),
                enabled: true,
                ..
            } if id == "/dev/a"
        ));
        assert!(matches!(
            &off[0],
            Node::Row {
                act: Act::DriveOpen(_),
                enabled: true,
                ..
            }
        ));
    }

    #[test]
    fn a_drive_busy_with_an_operation_says_so_and_offers_nothing_else() {
        let items = build(
            &spec(drive_subject(true, true, Some(DriveOp::Eject))),
            &chord,
        );
        assert_eq!(labels(&items), vec!["Ejecting…"]);
        assert!(!pickable(&items[0]));
    }

    #[test]
    fn a_drive_on_the_picker_offers_nothing() {
        let mut s = spec(drive_subject(false, true, None));
        s.picker = true;
        assert!(build(&s, &chord).is_empty());
    }

    #[test]
    fn a_sidebar_place_offers_a_new_tab_and_the_trash_empties() {
        let home = build(
            &spec(Subject::Place {
                index: 0,
                kind: PlaceKind::Home,
            }),
            &chord,
        );
        assert_eq!(labels(&home), vec!["Open in new tab"]);
        let trash = build(
            &spec(Subject::Place {
                index: 4,
                kind: PlaceKind::Trash,
            }),
            &chord,
        );
        assert_eq!(labels(&trash), vec!["Open in new tab", "—", "Empty trash"]);
        assert!(matches!(
            &trash[0],
            Node::Row {
                act: Act::NewTab(4),
                ..
            }
        ));
        assert!(matches!(
            &trash[2],
            Node::Row {
                act: Act::EmptyTrash,
                ..
            }
        ));
    }

    #[test]
    fn no_place_menu_in_the_picker() {
        let mut s = spec(Subject::Place {
            index: 0,
            kind: PlaceKind::Trash,
        });
        s.picker = true;
        assert!(build(&s, &chord).is_empty());
    }

    #[test]
    fn keyboard_moves_over_rules_and_disabled_rows() {
        let mut s = spec(file());
        s.apps = Some(vec![app("a.desktop", "Editor")]);
        let items = build(&s, &chord);
        // Open (0), Open with (1), Quick look (2), rule (3), Cut (4), Copy (5),
        // Paste (6, off), rule (7), Rename (8).
        assert_eq!(first_pick(&items), Some(0));
        assert_eq!(step_pick(&items, 0, 1), 1);
        assert_eq!(step_pick(&items, 1, 1), 2);
        assert_eq!(step_pick(&items, 2, 1), 4, "the rule is skipped");
        assert_eq!(
            step_pick(&items, 5, 1),
            8,
            "Paste is disabled and the rule after it is skipped"
        );
        assert_eq!(step_pick(&items, 4, -1), 2);
        assert_eq!(step_pick(&items, 0, -1), 0, "stays at the top");
    }

    #[test]
    fn a_menu_opens_its_submenu_and_comes_back() {
        let mut s = spec(file());
        s.apps = Some(vec![app("a.desktop", "Editor")]);
        let mut m = ContextMenu {
            at: (0, 0),
            paths: vec![b"/w/a".to_vec()],
            items: build(&s, &chord),
            spec: s,
            cursor: 1,
            sub: None,
        };
        assert!(m.open_sub(), "Open with is a submenu");
        assert_eq!(m.sub, Some((1, 0)), "its cursor starts on the first app");
        assert_eq!(m.current(), vec![1, 0]);
        m.step(1);
        assert_eq!(
            m.current(),
            vec![1, 2],
            "down skips the rule to Choose another app"
        );
        assert!(m.close_sub());
        assert_eq!(m.current(), vec![1]);
        assert!(!m.close_sub(), "no submenu left to close");
        m.cursor = 0;
        assert!(!m.open_sub(), "Open is no submenu");
    }

    #[test]
    fn a_menu_paths_node_by_path() {
        let items = build(&spec(file()), &chord);
        assert!(matches!(
            node_at(&items, &[0]),
            Some(Node::Row { act: Act::Open, .. })
        ));
        assert!(node_at(&items, &[1, 0]).is_some(), "Open with's first row");
        assert!(node_at(&items, &[0, 0]).is_none(), "Open has no submenu");
    }

    #[test]
    fn the_chooser_filters_by_typed_letters() {
        let mut sheet = AppsSheet::new(vec![b"/w/a.txt".to_vec()]);
        sheet.apps = Some(vec![
            app("e.desktop", "Text Editor"),
            app("v.desktop", "Image Viewer"),
            app("t.desktop", "Terminal"),
        ]);
        assert_eq!(sheet.matches().len(), 3);
        sheet.edit(Edit::Insert("te".into()));
        let names: Vec<&str> = sheet.matches().iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Text Editor", "Terminal"]);
        sheet.step(1);
        assert_eq!(sheet.pick, 1);
        assert_eq!(
            sheet.choose(1),
            Some((vec![b"/w/a.txt".to_vec()], "t.desktop".to_owned()))
        );
        // Typing starts the pick over at the top.
        sheet.edit(Edit::Insert("x".into()));
        assert_eq!(sheet.pick, 0);
    }

    #[test]
    fn the_chooser_has_nothing_to_show_until_it_is_answered() {
        let sheet = AppsSheet::new(Vec::new());
        assert!(sheet.matches().is_empty());
        assert!(sheet.choose(0).is_none());
    }
}
