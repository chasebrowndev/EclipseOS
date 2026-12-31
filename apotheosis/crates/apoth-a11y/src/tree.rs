// SPDX-License-Identifier: AGPL-3.0-only
//! The tree builder (T-20 §2): a pure function of the interface model and pane text
//! snapshots to AccessKit [`TreeUpdate`]s. It knows nothing about D-Bus.
//!
//! Two text models sit behind one switch (T-20 §8): `Runs` (a `Terminal` node of text runs,
//! one line per visible row, with a caret) and the `Lines` fallback (a `List` of read-only
//! static-text rows, focus and caret by line).

use std::collections::HashMap;

use accesskit::{
    Action, Invalid, Live, Node, NodeId, Rect, Role, TextDirection, TextPosition, TextSelection,
    Toggled, TreeId, TreeInfo, TreeUpdate,
};
use apoth_grid::{WordChars, WordClass};

use crate::ids;
use crate::text::{RowText, word_starts};

/// Graphemes per text run: `character_lengths` and `word_starts` index with a byte, and the
/// line break needs one slot.
pub const RUN_GRAPHEMES: usize = 254;

/// Which text model panes use (T-20 §8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextModel {
    /// One text run per visible row (or per 254 graphemes of it), with a caret.
    #[default]
    Runs,
    /// One read-only static-text node per visible row inside a list.
    Lines,
}

/// A tab of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabModel {
    /// Mux tab id.
    pub id: u64,
    /// Shown title.
    pub label: String,
    /// The active tab.
    pub selected: bool,
    /// Badges (bell, activity) as words.
    pub description: Option<String>,
    /// The tab's cell from the strip layout used for hit-testing; `None` when it did not fit.
    pub bounds: Option<Rect>,
    /// Its close button's cell.
    pub close: Option<Rect>,
    /// OSC 9;4 progress, when reported.
    pub progress: Option<ProgressModel>,
    /// The profile in force when not the default (program-supplied name).
    pub profile: Option<String>,
}

/// How a tab's progress line reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressKind {
    /// Running normally.
    #[default]
    Normal,
    /// The reporting program signalled an error.
    Error,
    /// Paused.
    Paused,
    /// Indeterminate: no value.
    Busy,
}

/// A tab's progress (OSC 9;4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProgressModel {
    /// State.
    pub kind: ProgressKind,
    /// 0..=100 (ignored when busy).
    pub value: u8,
}

/// A button of the bar or sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarButtonModel {
    /// Its label.
    pub label: String,
    /// The explicit answer key ("O", "Esc").
    pub key: String,
    /// The 500 ms input guard is running: the button is inert.
    pub disabled: bool,
    /// Its cell from the bar layout used for hit-testing.
    pub bounds: Option<Rect>,
}

/// The consent, link-confirm, error or notice bar, or the confirm-once sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarModel {
    /// Interface-owned headline.
    pub headline: String,
    /// The detail line (program text for consent and link bars).
    pub detail: Option<String>,
    /// The sheet's program-text body; a spec with one is a modal sheet.
    pub body: Option<String>,
    /// Errors read as an alert.
    pub alert: bool,
    /// The buttons, in layout order.
    pub buttons: Vec<BarButtonModel>,
    /// The bar or sheet rectangle.
    pub bounds: Option<Rect>,
    /// The body box rectangle.
    pub body_bounds: Option<Rect>,
}

/// A search mode chip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChipModel {
    /// Spoken name ("Whole word").
    pub name: String,
    /// The state in words when it adds to on/off ("case insensitive").
    pub description: Option<String>,
    /// Toggled on.
    pub on: bool,
    /// Its cell from the search layout.
    pub bounds: Option<Rect>,
}

/// The search bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchModel {
    /// The query as typed (the AT reads it; never logged).
    pub query: String,
    /// Placeholder of the empty field.
    pub placeholder: String,
    /// "3/12", "No matches" or the refusal message.
    pub count: String,
    /// The pattern is refused.
    pub error: bool,
    /// The field has the keyboard.
    pub focused: bool,
    /// Previous and next have somewhere to go.
    pub can_step: bool,
    /// The mode chips.
    pub chips: Vec<ChipModel>,
    /// The sheet.
    pub bounds: Option<Rect>,
    /// The field.
    pub field: Option<Rect>,
    /// Previous.
    pub prev: Option<Rect>,
    /// Next.
    pub next: Option<Rect>,
    /// Close.
    pub close: Option<Rect>,
}

/// The link tooltip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TooltipModel {
    /// The sanitised program text.
    pub text: String,
    /// Where it is drawn.
    pub bounds: Option<Rect>,
}

/// A selected span of the visible grid, inclusive, in viewport `(row, column)` cells. A
/// block or line selection is reported as the box round it (its first and last cells).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedCells {
    /// First selected cell.
    pub start: (usize, usize),
    /// Last selected cell.
    pub end: (usize, usize),
}

/// A pane of the shown tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaneModel {
    /// Mux pane id.
    pub id: u64,
    /// Pane title.
    pub label: String,
    /// Has keyboard focus within the window.
    pub focused: bool,
    /// Grid origin, window-relative.
    pub origin: (f64, f64),
    /// Cell size in the same units.
    pub cell: (f64, f64),
    /// Grid columns.
    pub cols: u16,
    /// Visible rows, top to bottom.
    pub rows: Vec<RowText>,
    /// Cursor (row, column) when visible.
    pub cursor: Option<(usize, usize)>,
    /// The selection in view, when there is one (T-20 §2: anchor and focus on the terminal).
    /// Without it the terminal carries the caret as a degenerate selection.
    pub selection: Option<SelectedCells>,
    /// The credential state (T-17 §5): exposed as protected.
    pub credential: bool,
    /// Media placements in view (T-20 §5), back to front.
    pub media: Vec<MediaModel>,
}

/// A media placement's playback state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MediaState {
    /// Waiting for the player.
    #[default]
    Opening,
    Playing,
    Paused,
    Ended,
}

impl MediaState {
    fn word(self) -> &'static str {
        match self {
            MediaState::Opening => "loading",
            MediaState::Playing => "playing",
            MediaState::Paused => "paused",
            MediaState::Ended => "ended",
        }
    }
}

/// A media placement in a pane (T-16 §2): one node with its state and a play/pause action.
/// No content: the name is the kind of media, never the file or the program's text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaModel {
    /// The term's placement key ([`ids::media`]).
    pub key: u64,
    /// Has a video track (else audio only, or not known yet).
    pub video: bool,
    pub state: MediaState,
    /// The box, window-relative.
    pub bounds: Rect,
}

/// The open command palette.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaletteModel {
    /// What was typed.
    pub query: String,
    /// Placeholder of the empty field.
    pub placeholder: String,
    /// Result titles in view.
    pub rows: Vec<String>,
    /// The highlighted row.
    pub selected: Option<usize>,
}

/// Everything the tree shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowModel {
    /// Window title.
    pub title: String,
    /// Tabs in strip order.
    pub tabs: Vec<TabModel>,
    /// The shown tab's panes.
    pub panes: Vec<PaneModel>,
    /// The palette, when open (it takes focus).
    pub palette: Option<PaletteModel>,
    /// The latest polite announcement (bell, notification, command finished).
    pub announcement: String,
    /// The tab strip rectangle.
    pub strip: Option<Rect>,
    /// The new-tab button, when the strip is shown.
    pub new_tab: Option<Rect>,
    /// The bar or modal sheet, when up.
    pub bar: Option<BarModel>,
    /// The search bar, when open.
    pub search: Option<SearchModel>,
    /// The link tooltip, when shown.
    pub tooltip: Option<TooltipModel>,
}

/// Builds full and incremental updates; remembers what it last sent.
#[derive(Debug)]
pub struct Builder {
    model: TextModel,
    words: WordChars,
    prev: HashMap<NodeId, Node>,
    focus: Option<NodeId>,
}

impl Builder {
    /// A builder for `model` with selection word rules `words`.
    #[must_use]
    pub fn new(model: TextModel, words: WordChars) -> Builder {
        Builder {
            model,
            words,
            prev: HashMap::new(),
            focus: None,
        }
    }

    /// The text model in use.
    #[must_use]
    pub fn text_model(&self) -> TextModel {
        self.model
    }

    /// Switch the text model or word rules; the next update is full.
    pub fn configure(&mut self, model: TextModel, words: WordChars) {
        self.model = model;
        self.words = words;
        self.reset();
    }

    /// Forget what was sent (the adapter deactivated).
    pub fn reset(&mut self) {
        self.prev.clear();
        self.focus = None;
    }

    /// A full tree (initial or after a reset).
    pub fn full(&mut self, m: &WindowModel) -> TreeUpdate {
        let (nodes, focus) = self.build(m);
        self.prev = nodes.iter().cloned().collect();
        self.focus = Some(focus);
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo {
                root: ids::WINDOW,
                toolkit_name: Some("apotheosis".into()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    /// Only the nodes that changed since the last update, or `None` when nothing did.
    /// A builder that has sent nothing yet returns a full tree.
    pub fn update(&mut self, m: &WindowModel) -> Option<TreeUpdate> {
        if self.prev.is_empty() {
            return Some(self.full(m));
        }
        let (nodes, focus) = self.build(m);
        let mut changed = Vec::new();
        let mut next = HashMap::with_capacity(nodes.len());
        for (id, n) in nodes {
            if self.prev.get(&id) != Some(&n) {
                changed.push((id, n.clone()));
            }
            next.insert(id, n);
        }
        self.prev = next;
        let moved = self.focus != Some(focus);
        self.focus = Some(focus);
        if changed.is_empty() && !moved {
            return None;
        }
        Some(TreeUpdate {
            nodes: changed,
            tree: None,
            tree_id: TreeId::ROOT,
            focus,
        })
    }

    fn build(&self, m: &WindowModel) -> (Vec<(NodeId, Node)>, NodeId) {
        let mut out = Vec::new();
        let mut focus = ids::WINDOW;
        let mut win = Node::new(Role::Window);
        win.set_label(m.title.as_str());
        let mut kids = vec![ids::TAB_LIST];

        let mut list = Node::new(Role::TabList);
        list.set_label("Tabs");
        if let Some(b) = m.strip {
            list.set_bounds(b);
        }
        let mut tabs = Vec::with_capacity(m.tabs.len() + 1);
        for t in &m.tabs {
            let id = ids::tab(t.id);
            tabs.push(id);
            tab(t, id, &mut out);
        }
        if let Some(b) = m.new_tab {
            tabs.push(ids::NEW_TAB);
            button("New tab", b, &mut out, ids::NEW_TAB);
        }
        list.set_children(tabs);
        out.push((ids::TAB_LIST, list));

        for p in &m.panes {
            kids.push(ids::pane(p.id));
            if let Some(f) = self.pane(p, &mut out) {
                focus = f;
            }
        }

        if let Some(se) = &m.search {
            kids.push(ids::SEARCH);
            if se.focused {
                focus = ids::SEARCH_FIELD;
            }
            search(se, &mut out);
        }

        if let Some(b) = &m.bar {
            kids.push(ids::BAR);
            if b.body.is_some() {
                // A modal sheet takes the screen reader's focus.
                focus = ids::BAR;
            }
            bar(b, &mut out);
        }

        if let Some(pal) = &m.palette {
            kids.push(ids::PALETTE);
            focus = ids::PALETTE_INPUT;
            palette(pal, &mut out);
        }

        if let Some(t) = &m.tooltip {
            kids.push(ids::TOOLTIP);
            let mut n = Node::new(Role::Tooltip);
            n.set_label(t.text.as_str());
            if let Some(b) = t.bounds {
                n.set_bounds(b);
            }
            out.push((ids::TOOLTIP, n));
        }

        kids.push(ids::TOAST);
        let mut toast = Node::new(Role::Status);
        toast.set_live(Live::Polite);
        toast.set_label(m.announcement.as_str());
        out.push((ids::TOAST, toast));

        win.set_children(kids);
        out.push((ids::WINDOW, win));
        (out, focus)
    }

    /// A pane's nodes; returns the node that has focus when the pane does.
    fn pane(&self, p: &PaneModel, out: &mut Vec<(NodeId, Node)>) -> Option<NodeId> {
        let (cw, ch) = p.cell;
        let (ox, oy) = p.origin;
        let rows = p.rows.len();
        let bounds = Rect {
            x0: ox,
            y0: oy,
            x1: ox + f64::from(p.cols) * cw,
            y1: oy + rows as f64 * ch,
        };
        let mut group = Node::new(Role::Group);
        group.set_label(p.label.as_str());
        group.set_bounds(bounds);
        group.add_action(Action::Focus);
        let mut focus = None;
        let media_ids: Vec<NodeId> = p.media.iter().map(|m| media(p.id, m, out)).collect();
        let with_media = |first: NodeId| {
            let mut v = Vec::with_capacity(1 + media_ids.len());
            v.push(first);
            v.extend_from_slice(&media_ids);
            v
        };
        match self.model {
            TextModel::Runs => {
                let tid = ids::terminal(p.id);
                group.set_children(with_media(tid));
                let mut term = Node::new(if p.credential {
                    Role::PasswordInput
                } else {
                    Role::Terminal
                });
                term.set_label(p.label.as_str());
                term.set_bounds(bounds);
                // Character extents need a direction on the node that holds the metrics
                // (accesskit_consumer `bounding_boxes`, `character_index_at_point`).
                term.set_text_direction(TextDirection::LeftToRight);
                term.add_action(Action::Focus);
                let mut runs = Vec::new();
                let mut before: Option<WordClass> = None;
                for (y, row) in p.rows.iter().enumerate() {
                    let last = y + 1 == rows;
                    let classes = row.classes(&self.words);
                    let starts = word_starts(&classes, before);
                    before = if row.wrapped {
                        Some(classes.last().copied().unwrap_or(WordClass::Space))
                    } else {
                        None
                    };
                    self.row_runs(p, y, row, last, &starts, &mut runs, out);
                }
                if let Some(sel) = text_selection(p) {
                    term.set_text_selection(sel);
                }
                term.set_children(runs);
                out.push((tid, term));
                if p.focused {
                    focus = Some(tid);
                }
            }
            TextModel::Lines => {
                let mut kids = Vec::with_capacity(rows);
                for (y, row) in p.rows.iter().enumerate() {
                    let id = ids::line(p.id, y);
                    kids.push(id);
                    let mut n = Node::new(Role::Label);
                    n.set_value(row.text.as_str());
                    n.set_read_only();
                    n.set_bounds(Rect {
                        x0: ox,
                        y0: oy + y as f64 * ch,
                        x1: ox + f64::from(p.cols) * cw,
                        y1: oy + (y + 1) as f64 * ch,
                    });
                    n.add_action(Action::Focus);
                    out.push((id, n));
                }
                let lid = ids::terminal(p.id);
                let mut list = Node::new(Role::List);
                list.set_label(p.label.as_str());
                if p.credential {
                    list.set_description("password entry");
                }
                list.set_bounds(bounds);
                list.set_children(kids);
                out.push((lid, list));
                group.set_children(with_media(lid));
                if p.focused {
                    let row = p.cursor.map_or(0, |c| c.0).min(rows.saturating_sub(1));
                    focus = Some(if rows == 0 { lid } else { ids::line(p.id, row) });
                }
            }
        }
        out.push((ids::pane(p.id), group));
        focus
    }

    #[allow(clippy::too_many_arguments)]
    fn row_runs(
        &self,
        p: &PaneModel,
        y: usize,
        row: &RowText,
        last: bool,
        starts: &[usize],
        runs: &mut Vec<NodeId>,
        out: &mut Vec<(NodeId, Node)>,
    ) {
        let (cw, ch) = p.cell;
        let (ox, oy) = p.origin;
        let n = chunks(row.len());
        // Byte offset of each grapheme.
        let mut byte = Vec::with_capacity(row.len() + 1);
        let mut at = 0usize;
        for g in &row.graphemes {
            byte.push(at);
            at += usize::from(g.bytes);
        }
        byte.push(at);
        for k in 0..n {
            let a = (k * RUN_GRAPHEMES).min(row.len());
            let b = ((k + 1) * RUN_GRAPHEMES).min(row.len());
            let gs = &row.graphemes[a..b];
            let col0 = gs.first().map_or(0, |g| usize::from(g.col));
            let col_end = gs
                .last()
                .map_or(col0, |g| usize::from(g.col) + usize::from(g.width));
            let mut value = row.text[byte[a]..byte[b]].to_owned();
            let mut lens: Vec<u8> = gs.iter().map(|g| g.bytes).collect();
            let mut pos: Vec<f32> = gs
                .iter()
                .map(|g| ((usize::from(g.col) - col0) as f64 * cw) as f32)
                .collect();
            let mut wid: Vec<f32> = gs
                .iter()
                .map(|g| (f64::from(g.width) * cw) as f32)
                .collect();
            if k + 1 == n && !row.wrapped && !last {
                value.push('\n');
                lens.push(1);
                pos.push(((col_end - col0) as f64 * cw) as f32);
                wid.push(0.0);
            }
            let ws: Vec<u8> = starts
                .iter()
                .filter(|&&s| s >= a && s < b)
                .map(|&s| (s - a) as u8)
                .collect();
            let id = ids::run(p.id, y, k);
            let mut r = Node::new(Role::TextRun);
            r.set_value(value);
            r.set_character_lengths(lens);
            r.set_character_positions(pos);
            r.set_character_widths(wid);
            r.set_word_starts(ws);
            r.set_text_direction(TextDirection::LeftToRight);
            r.set_bounds(Rect {
                x0: ox + col0 as f64 * cw,
                y0: oy + y as f64 * ch,
                x1: ox + col_end as f64 * cw,
                y1: oy + (y + 1) as f64 * ch,
            });
            if k > 0 {
                r.set_previous_on_line(ids::run(p.id, y, k - 1));
            }
            if k + 1 < n {
                r.set_next_on_line(ids::run(p.id, y, k + 1));
            }
            runs.push(id);
            out.push((id, r));
        }
    }
}

/// Text runs a row of `len` graphemes needs (an empty row still has one).
fn chunks(len: usize) -> usize {
    len.div_ceil(RUN_GRAPHEMES).max(1)
}

/// The text position of grapheme `gi` of row `y`: its run and its character index in that run.
/// `gi` may be the row's length (the end of its last run).
fn position(p: &PaneModel, y: usize, gi: usize) -> Option<TextPosition> {
    let row = p.rows.get(y)?;
    let n = chunks(row.len());
    let k = if gi >= row.len() {
        n - 1
    } else {
        gi / RUN_GRAPHEMES
    };
    Some(TextPosition {
        node: ids::run(p.id, y, k),
        character_index: gi - k * RUN_GRAPHEMES,
    })
}

/// The caret as a degenerate selection at the cursor cell.
fn caret(p: &PaneModel) -> Option<TextSelection> {
    let (y, x) = p.cursor?;
    let gi = p.rows.get(y)?.index_of_col(x);
    let at = position(p, y, gi)?;
    Some(TextSelection {
        anchor: at,
        focus: at,
    })
}

/// The selection in view as anchor and focus: the focus is the end of the last selected
/// cell (exclusive), so a selected range reads back as its text. Without a selection, the
/// caret.
fn text_selection(p: &PaneModel) -> Option<TextSelection> {
    let Some(s) = p.selection else {
        return caret(p);
    };
    let (y0, x0) = s.start;
    let (y1, x1) = s.end;
    let (r0, r1) = (p.rows.get(y0)?, p.rows.get(y1)?);
    let anchor = position(p, y0, r0.index_of_col(x0))?;
    let focus = position(p, y1, (r1.index_of_col(x1) + 1).min(r1.len()))?;
    Some(TextSelection { anchor, focus })
}

fn palette(p: &PaletteModel, out: &mut Vec<(NodeId, Node)>) {
    let mut sheet = Node::new(Role::Dialog);
    sheet.set_label("Command palette");
    sheet.set_modal();
    sheet.set_children(vec![ids::PALETTE_INPUT, ids::PALETTE_LIST]);
    out.push((ids::PALETTE, sheet));
    let mut input = Node::new(Role::SearchInput);
    input.set_value(p.query.as_str());
    input.set_placeholder(p.placeholder.as_str());
    input.add_action(Action::Focus);
    if let Some(s) = p.selected {
        input.set_active_descendant(ids::palette_row(s));
    }
    out.push((ids::PALETTE_INPUT, input));
    let mut list = Node::new(Role::ListBox);
    list.set_label("Results");
    let mut kids = Vec::with_capacity(p.rows.len());
    for (i, r) in p.rows.iter().enumerate() {
        let id = ids::palette_row(i);
        kids.push(id);
        let mut n = Node::new(Role::ListBoxOption);
        n.set_label(r.as_str());
        n.set_selected(p.selected == Some(i));
        n.add_action(Action::Click);
        out.push((id, n));
    }
    list.set_children(kids);
    out.push((ids::PALETTE_LIST, list));
}

/// A media placement's node: video or audio, its state as a toggled flag (pressed while
/// playing) and in words, and Click = play or pause, as the mouse click (T-20 §5, T-08 §4).
fn media(pane: u64, m: &MediaModel, out: &mut Vec<(NodeId, Node)>) -> NodeId {
    let id = ids::media(pane, m.key);
    let mut n = Node::new(if m.video { Role::Video } else { Role::Audio });
    n.set_label(if m.video { "Video" } else { "Audio" });
    n.set_state_description(m.state.word());
    n.set_toggled(if m.state == MediaState::Playing {
        Toggled::True
    } else {
        Toggled::False
    });
    n.set_bounds(m.bounds);
    n.add_action(Action::Click);
    n.add_action(Action::Focus);
    out.push((id, n));
    id
}

/// A plain labelled button with a click action.
fn button(label: &str, bounds: Rect, out: &mut Vec<(NodeId, Node)>, id: NodeId) {
    let mut n = Node::new(Role::Button);
    n.set_label(label);
    n.set_bounds(bounds);
    n.add_action(Action::Click);
    out.push((id, n));
}

fn tab(t: &TabModel, id: NodeId, out: &mut Vec<(NodeId, Node)>) {
    let mut n = Node::new(Role::Tab);
    n.set_label(t.label.as_str());
    n.set_selected(t.selected);
    if let Some(d) = &t.description {
        n.set_description(d.as_str());
    }
    if let Some(b) = t.bounds {
        n.set_bounds(b);
    }
    n.add_action(Action::Click);
    n.add_action(Action::Focus);
    let mut kids = Vec::new();
    if let Some(p) = t.progress {
        let pid = ids::tab_progress(t.id);
        kids.push(pid);
        let mut pn = Node::new(Role::ProgressIndicator);
        pn.set_label("Progress");
        match p.kind {
            ProgressKind::Busy => pn.set_description("in progress"),
            k => {
                let v = f64::from(p.value.min(100));
                pn.set_min_numeric_value(0.0);
                pn.set_max_numeric_value(100.0);
                pn.set_numeric_value(v);
                match k {
                    ProgressKind::Error => pn.set_description("error"),
                    ProgressKind::Paused => pn.set_description("paused"),
                    _ => {}
                }
            }
        }
        if let Some(b) = t.bounds {
            pn.set_bounds(b);
        }
        out.push((pid, pn));
    }
    if let Some(name) = &t.profile {
        let pid = ids::tab_profile(t.id);
        kids.push(pid);
        let mut pn = Node::new(Role::Label);
        pn.set_label("Profile");
        pn.set_value(name.as_str());
        pn.set_read_only();
        if let Some(b) = t.bounds {
            pn.set_bounds(b);
        }
        out.push((pid, pn));
    }
    if let Some(c) = t.close {
        let cid = ids::tab_close(t.id);
        kids.push(cid);
        button("Close tab", c, out, cid);
    }
    n.set_children(kids);
    out.push((id, n));
}

fn bar(b: &BarModel, out: &mut Vec<(NodeId, Node)>) {
    let modal = b.body.is_some();
    let mut n = Node::new(if modal {
        Role::Dialog
    } else if b.alert {
        Role::Alert
    } else {
        Role::Group
    });
    n.set_label(b.headline.as_str());
    if let Some(d) = &b.detail {
        n.set_description(d.as_str());
    }
    if modal {
        n.set_modal();
        n.add_action(Action::Focus);
    }
    if let Some(r) = b.bounds {
        n.set_bounds(r);
    }
    let mut kids = Vec::with_capacity(b.buttons.len() + 1);
    if let Some(body) = &b.body {
        kids.push(ids::BAR_BODY);
        let mut t = Node::new(Role::Label);
        t.set_label("Actions");
        t.set_value(body.as_str());
        t.set_read_only();
        if let Some(r) = b.body_bounds {
            t.set_bounds(r);
        }
        out.push((ids::BAR_BODY, t));
    }
    for (i, bt) in b.buttons.iter().enumerate() {
        let id = ids::bar_button(i);
        kids.push(id);
        let mut x = Node::new(Role::Button);
        x.set_label(bt.label.as_str());
        if !bt.key.is_empty() {
            x.set_keyboard_shortcut(bt.key.as_str());
        }
        if let Some(r) = bt.bounds {
            x.set_bounds(r);
        }
        if bt.disabled {
            x.set_disabled();
        }
        x.add_action(Action::Click);
        out.push((id, x));
    }
    n.set_children(kids);
    out.push((ids::BAR, n));
}

fn search(s: &SearchModel, out: &mut Vec<(NodeId, Node)>) {
    let mut g = Node::new(Role::Search);
    g.set_label("Find");
    if let Some(r) = s.bounds {
        g.set_bounds(r);
    }
    let mut kids = vec![ids::SEARCH_FIELD, ids::SEARCH_COUNT];

    let mut f = Node::new(Role::SearchInput);
    f.set_label("Find");
    f.set_value(s.query.as_str());
    f.set_placeholder(s.placeholder.as_str());
    if s.error {
        f.set_invalid(Invalid::True);
    }
    if let Some(r) = s.field {
        f.set_bounds(r);
    }
    f.add_action(Action::Focus);
    f.add_action(Action::Click);
    out.push((ids::SEARCH_FIELD, f));

    let mut c = Node::new(Role::Label);
    c.set_label("Matches");
    c.set_value(s.count.as_str());
    c.set_read_only();
    if let Some(r) = s.field {
        c.set_bounds(r);
    }
    out.push((ids::SEARCH_COUNT, c));

    for (i, chip) in s.chips.iter().enumerate() {
        let id = ids::chip(i);
        kids.push(id);
        let mut n = Node::new(Role::Button);
        n.set_label(chip.name.as_str());
        n.set_toggled(Toggled::from(chip.on));
        if let Some(d) = &chip.description {
            n.set_description(d.as_str());
        }
        if let Some(r) = chip.bounds {
            n.set_bounds(r);
        }
        n.add_action(Action::Click);
        out.push((id, n));
    }
    for (id, label, r) in [
        (ids::SEARCH_PREV, "Previous match", s.prev),
        (ids::SEARCH_NEXT, "Next match", s.next),
        (ids::SEARCH_CLOSE, "Close search", s.close),
    ] {
        kids.push(id);
        let mut n = Node::new(Role::Button);
        n.set_label(label);
        if let Some(r) = r {
            n.set_bounds(r);
        }
        if !s.can_step && id != ids::SEARCH_CLOSE {
            n.set_disabled();
        }
        n.add_action(Action::Click);
        out.push((id, n));
    }
    g.set_children(kids);
    out.push((ids::SEARCH, g));
}
