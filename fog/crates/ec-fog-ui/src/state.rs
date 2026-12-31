// SPDX-License-Identifier: AGPL-3.0-only

//! The browser's pure state: which folder each tab shows, its listing as
//! `ec-fogd` sent it, the filter and the selection. No I/O and no sorting —
//! `order` always comes from `ec-fogd` (invariant: the UI thread never does
//! filesystem I/O or sorting). The filter and hidden-file toggle only drop
//! rows from that order; they never reorder it. Every method returns an
//! [`Effect`] for the app to carry out.

use std::collections::{BTreeSet, HashSet};

use ec_fog_config::ViewMode;
use ec_fog_proto::{apply_diff, fuzzy_match, Entry, Kind, Reply, SearchHit, Sort, SortKey};
use ec_fog_widgets::Covered;

use crate::boxsel::{self, Band, Mode};
use crate::clip::ClipOp;
use crate::ops::JobKind;

/// What the app must do after a state change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Several effects, in order.
    Many(Vec<Effect>),
    /// Send `Search`: a recursive search below `root` for `query`.
    Search {
        id: u64,
        root: Vec<u8>,
        query: String,
        show_hidden: bool,
    },
    /// Send `CancelSearch` for search `id`.
    CancelSearch(u64),
    /// Keep row `usize` (an index into the visible rows) in view.
    Reveal(usize),
    /// A new folder is shown: reset the scroll, then reveal this row.
    Entered(usize),
    /// Send `Subscribe` for this path: a listing, then pushed diffs.
    List(Vec<u8>),
    /// Stop the pushes for a listing we no longer show.
    Unsubscribe(u64),
    /// Send `Open` for this file: `ec-fogd` launches its handler.
    Open(Vec<u8>),
    /// Send `SetSort`: `ec-fogd` reorders the listing and says `Sorted`.
    SetSort(u64, Sort),
}

/// What the selection holds on to while a listing arrives in pieces.
///
/// `ec-fogd` answers an uncached folder with a partial snapshot (the first
/// batch, sorted on its own) and then a diff carrying the full order. Until
/// the user moves, the selection is pinned to where entering put it, not to
/// whichever name happened to be first in the partial batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pin {
    /// The top row of whatever order is current.
    Top,
    /// The folder we came up from, once it shows up in the listing.
    Name(Vec<u8>),
    /// The user has moved: follow the selected name across updates.
    Free,
}

/// How a navigation moves through the tab's history, applied only once its
/// listing arrives (a failed navigation changes nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// A new folder: the one left is pushed onto Back and Forward is cleared.
    New,
    /// Back, this many steps (`1` is the previous folder).
    Back(usize),
    /// Forward, this many steps.
    Forward(usize),
}

/// Most folders either side of the cursor a tab keeps.
pub const HISTORY_CAP: usize = 100;

/// One tab's visited folders, as two stacks with the nearest on top. Pure:
/// [`History::settle`] applies a navigation once it has shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    back: Vec<Vec<u8>>,
    forward: Vec<Vec<u8>>,
}

impl History {
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// The folder `n` steps Back reaches (`1..=len`).
    pub fn back_target(&self, n: usize) -> Option<&[u8]> {
        let i = self.back.len().checked_sub(n).filter(|_| n >= 1)?;
        self.back.get(i).map(Vec::as_slice)
    }

    /// The folder `n` steps Forward reaches.
    pub fn forward_target(&self, n: usize) -> Option<&[u8]> {
        let i = self.forward.len().checked_sub(n).filter(|_| n >= 1)?;
        self.forward.get(i).map(Vec::as_slice)
    }

    /// Back's steps, nearest first, for the history list.
    pub fn back_steps(&self) -> impl Iterator<Item = (usize, &[u8])> {
        self.back
            .iter()
            .rev()
            .enumerate()
            .map(|(i, p)| (i + 1, p.as_slice()))
    }

    /// Forward's steps, nearest first, for the history list.
    pub fn forward_steps(&self) -> impl Iterator<Item = (usize, &[u8])> {
        self.forward
            .iter()
            .rev()
            .enumerate()
            .map(|(i, p)| (i + 1, p.as_slice()))
    }

    /// A navigation from `from` to `to` has shown its listing. Going to the
    /// folder it is already on adds nothing. A Back or Forward that lands
    /// where its target says moves the stacks; anything else is a new folder.
    pub fn settle(&mut self, from: &[u8], to: &[u8], via: Via) {
        if from == to {
            return;
        }
        match via {
            Via::Back(n) if self.back_target(n) == Some(to) => {
                let i = self.back.len() - n;
                self.forward.push(from.to_vec());
                self.forward
                    .extend(self.back[i + 1..].iter().rev().cloned());
                self.back.truncate(i);
            }
            Via::Forward(n) if self.forward_target(n) == Some(to) => {
                let i = self.forward.len() - n;
                self.back.push(from.to_vec());
                self.back
                    .extend(self.forward[i + 1..].iter().rev().cloned());
                self.forward.truncate(i);
            }
            _ => {
                self.back.push(from.to_vec());
                self.forward.clear();
            }
        }
        cap(&mut self.back);
        cap(&mut self.forward);
    }
}

/// Keep the nearest [`HISTORY_CAP`] entries of a stack.
fn cap(v: &mut Vec<Vec<u8>>) {
    if v.len() > HISTORY_CAP {
        v.drain(..v.len() - HISTORY_CAP);
    }
}

/// A navigation waiting for its first snapshot. Until it arrives the old
/// listing stays on screen, so a failed open leaves you where you were.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nav {
    pub path: Vec<u8>,
    /// Entry name to select once the listing arrives: the folder we came up
    /// from.
    pub select: Option<Vec<u8>>,
    /// How the history moves when it arrives.
    pub via: Via,
}

/// Where a recursive search stands (FOG §UI and navigation, Search).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// `ec-fogd` is still walking; more hits may come.
    Running,
    /// `SearchDone`: every match was sent. `truncated`: the walk hit a bound,
    /// so more matches may exist.
    Done { truncated: bool },
    /// Stopped by `CancelSearch`, by a newer search, or by the connection
    /// going down.
    Cancelled,
    /// Refused, or its root could not be read: the errno.
    Failed(i32),
}

/// A recursive search below one folder, as `ec-fogd` answers it. The hits
/// are shown in place of the folder's rows until the search is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    /// The id the UI chose. A reply with any other id is stale.
    pub id: u64,
    /// The folder searched (absolute, raw bytes).
    pub root: Vec<u8>,
    /// The text searched for: the field's text when Enter ran it.
    pub query: String,
    pub phase: Phase,
    /// The hits in walk order, never sorted here. Each is an entry named by
    /// its path relative to `root`, so a row reads as its location.
    pub hits: Vec<Entry>,
}

impl Search {
    fn running(&self) -> bool {
        self.phase == Phase::Running
    }
}

/// A hit as a row: `ec-fogd`'s own kind, size and time.
fn hit(h: SearchHit) -> Entry {
    Entry {
        name: h.path,
        kind: h.kind,
        size: h.size,
        mtime_ns: h.mtime_ns,
        mode: None,
    }
}

/// The last component of a name (a hit's path is relative to its root).
fn base(name: &[u8]) -> &[u8] {
    name.rsplit(|&c| c == b'/').next().unwrap_or(name)
}

/// Whether any component of `name` is a dot-name (hidden).
fn hidden(name: &[u8]) -> bool {
    name.split(|&c| c == b'/').any(|p| p.starts_with(b"."))
}

/// Effects in order, as one: nothing when every part is nothing.
fn many(parts: impl IntoIterator<Item = Effect>) -> Effect {
    let mut v: Vec<Effect> = parts.into_iter().filter(|e| *e != Effect::None).collect();
    match v.len() {
        0 => Effect::None,
        1 => v.remove(0),
        _ => Effect::Many(v),
    }
}

/// A one-line report for the status line, replaced by the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// `ec-fogd` launched a handler for this file.
    Opened(Vec<u8>),
    /// Opening this file failed with this errno.
    OpenFailed(Vec<u8>, i32),
    /// A custom action started.
    Ran(String),
    /// A custom action could not be started: name and reason.
    RunFailed(String, String),
    /// A one-line hint about why an action did nothing here.
    Hint(&'static str),
    /// An action this build has no behaviour for yet.
    Unavailable(&'static str),
    /// Copy or Cut took this many items.
    Clipboard(ClipOp, usize),
    /// Paste found no files on either clipboard.
    NothingToPaste,
    /// A job of ours finished having changed nothing: every item it named
    /// was skipped at a conflict. (Other outcomes are the undo bar's.)
    Skipped(JobKind),
}

/// How a row was clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// Move the cursor there and drop the marks.
    Only,
    /// Ctrl: toggle that row's mark.
    Toggle,
    /// Shift: mark from the cursor to there.
    Extend,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    /// The folder whose listing is shown (absolute, raw bytes).
    pub path: Vec<u8>,
    /// `ec-fogd`'s id for that listing; `None` until the first snapshot.
    pub dir: Option<u64>,
    pub generation: u64,
    pub entries: Vec<Entry>,
    /// Display order, indices into `entries`, exactly as `ec-fogd` sent it.
    pub order: Vec<u32>,
    /// `order` without hidden or filtered-out rows. What is drawn.
    visible: Vec<u32>,
    /// Index into the visible rows: the cursor.
    pub selected: usize,
    pub pin: Pin,
    pub complete: bool,
    pub pending: Option<Nav>,
    /// The last error for the shown or requested folder: path and errno.
    pub error: Option<(Vec<u8>, i32)>,
    /// How `ec-fogd` orders this listing, from its last `Sorted`.
    pub sort: Sort,
    pub show_hidden: bool,
    /// Type-to-filter text: a fuzzy match on names. Empty is no filter.
    pub filter: String,
    /// Marked names (Ctrl+click, select-all, a finished visual range).
    pub marked: BTreeSet<Vec<u8>>,
    /// Visual mode: the name the range started on. The range runs from it
    /// to the cursor.
    pub anchor: Option<Vec<u8>>,
    /// A file sent to `ec-fogd` with `Open`, until it answers.
    pub opening: Option<Vec<u8>>,
    pub notice: Option<Notice>,
    /// Free and total bytes on the shown folder's filesystem.
    pub space: Option<(u64, u64)>,
    /// A name to put the cursor on once it shows up: what we just created
    /// or renamed.
    pub want: Option<Vec<u8>>,
    /// Picker mode: only files matching one of these globs are listed
    /// (folders always are, to navigate by). Empty lists everything.
    globs: Vec<String>,
    /// Picker mode, folder choosers: files are not listed at all.
    dirs_only: bool,
    /// The folders this tab visited: Back and Forward.
    pub history: History,
    /// A recursive search whose hits are the rows shown, if one was run and
    /// not yet dropped (any edit of the filter, or a navigation, drops it).
    pub search: Option<Search>,
    /// A box (rubber-band) selection being drawn, if any. A listing change
    /// ends it: the rows it covers would no longer be the same rows.
    pub band: Option<Band>,
    /// How this tab shows its folder: the list or the grid (FOG §UI, Views).
    pub view: ViewMode,
}

/// Where the cursor goes for a move of `dx` columns and `dy` rows in a grid
/// `cols` wide holding `len` items. Left and right stay in their row; up
/// and down move a row, landing on the last item when the row below is
/// short. Never out of the list.
pub fn cell_target(selected: usize, len: usize, cols: usize, dx: isize, dy: isize) -> usize {
    let last = len.saturating_sub(1);
    let cols = cols.max(1);
    if selected > last {
        return last;
    }
    if dx != 0 {
        let col = (selected % cols) as isize + dx;
        if col < 0 || col >= cols as isize {
            return selected;
        }
        let t = selected as isize + dx;
        return if t < 0 || t as usize > last {
            selected
        } else {
            t as usize
        };
    }
    if dy < 0 {
        selected.saturating_sub(cols)
    } else if dy > 0 {
        (selected + cols).min(last)
    } else {
        selected
    }
}

impl Browser {
    /// A browser that has asked for `path` and shows nothing yet.
    pub fn new(path: Vec<u8>) -> Self {
        Self {
            pending: Some(Nav {
                path: path.clone(),
                select: None,
                via: Via::New,
            }),
            path,
            dir: None,
            generation: 0,
            entries: Vec::new(),
            order: Vec::new(),
            visible: Vec::new(),
            selected: 0,
            pin: Pin::Top,
            complete: false,
            error: None,
            sort: Sort::default(),
            show_hidden: false,
            filter: String::new(),
            marked: BTreeSet::new(),
            anchor: None,
            opening: None,
            notice: None,
            space: None,
            want: None,
            globs: Vec::new(),
            dirs_only: false,
            history: History::default(),
            search: None,
            band: None,
            view: ViewMode::List,
        }
    }

    /// Picker mode: narrow the listing to `globs` (folders stay) or, with
    /// `dirs_only`, to folders. The cursor stays on its entry if it still
    /// shows. In memory only; the listing is `ec-fogd`'s.
    pub fn set_mask(&mut self, globs: Vec<String>, dirs_only: bool) -> Effect {
        let keep = self.selected_name();
        self.globs = globs;
        self.dirs_only = dirs_only;
        self.refilter();
        self.follow(keep)
    }

    /// Whether the picker's mask lets `e` through (a hit by its own name).
    fn masked(&self, e: &Entry) -> bool {
        if e.kind == Kind::Dir {
            return true;
        }
        if self.dirs_only {
            return e.kind == Kind::Symlink;
        }
        let name = base(&e.name);
        self.globs.is_empty() || self.globs.iter().any(|g| crate::picker::glob(g, name))
    }

    /// The path to (re)request when a connection comes up.
    pub fn target(&self) -> &[u8] {
        self.pending.as_ref().map_or(&self.path, |n| &n.path)
    }

    /// A new `ec-fogd` connection is a new id space: `ec-fogd` numbers listings
    /// from 1 on every start, so the id and generation we hold mean nothing
    /// to it. Forget them, so the relist's snapshot is taken as-is.
    pub fn reconnected(&mut self) {
        self.dir = None;
        self.generation = 0;
        // The daemon ended its searches with the connection.
        if let Some(s) = self.search.as_mut().filter(|s| s.running()) {
            s.phase = Phase::Cancelled;
        }
    }

    /// Visible rows.
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// Every row of the listing, hidden and filtered ones included.
    pub fn total(&self) -> usize {
        self.order
            .iter()
            .filter_map(|&i| self.entries.get(i as usize))
            .filter(|e| self.masked(e))
            .count()
    }

    /// Rows the hidden-files setting shows, before the filter narrows them.
    pub fn unfiltered(&self) -> usize {
        if self.show_hidden {
            return self.total();
        }
        self.order
            .iter()
            .filter_map(|&i| self.entries.get(i as usize))
            .filter(|e| !e.name.starts_with(b".") && self.masked(e))
            .count()
    }

    /// The entry shown at visible row `i`.
    pub fn row(&self, i: usize) -> Option<&Entry> {
        let idx = *self.visible.get(i)?;
        self.source().get(idx as usize)
    }

    /// What `visible` indexes: the listing, or a search's hits.
    fn source(&self) -> &[Entry] {
        match &self.search {
            Some(s) => &s.hits,
            None => &self.entries,
        }
    }

    /// Whether a search is running below the folder.
    pub fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(Search::running)
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.row(self.selected)
    }

    pub fn on_reply(&mut self, reply: Reply) -> Effect {
        let moves = match &reply {
            Reply::DirSnapshot { .. } => true,
            Reply::DirDiff { dir, .. } => self.dir == Some(*dir),
            _ => false,
        };
        if moves {
            self.band = None;
        }
        match reply {
            Reply::DirSnapshot {
                path,
                dir,
                generation,
                entries,
                order,
                complete,
            } => {
                if let Some(nav) = self.pending.take_if(|n| n.path == path) {
                    self.history.settle(&self.path, &path, nav.via);
                    self.path = path;
                    self.filter.clear();
                    self.marked.clear();
                    self.anchor = None;
                    self.space = None;
                    self.set_listing(dir, generation, entries, order, complete);
                    self.pin = nav.select.map_or(Pin::Top, Pin::Name);
                    self.selected = 0;
                    self.settle(None);
                    self.error = None;
                    return Effect::Entered(self.selected);
                }
                if path != self.path {
                    // A navigation we moved on from: its subscription is ours
                    // to end.
                    return Effect::Unsubscribe(dir);
                }
                // A refresh of the shown folder. An older generation of the
                // same listing is a reply that lost a race; drop it.
                if self.dir == Some(dir) && generation < self.generation {
                    return Effect::None;
                }
                let keep = self.selected_name();
                self.set_listing(dir, generation, entries, order, complete);
                self.settle_moved(keep)
            }
            Reply::DirDiff {
                dir,
                generation,
                removed,
                added,
                changed,
                order,
                complete,
            } => {
                if self.dir != Some(dir) {
                    return Effect::None;
                }
                if generation != self.generation + 1 {
                    // Not based on what we hold: indices would not line up.
                    return if generation > self.generation {
                        Effect::List(self.path.clone())
                    } else {
                        Effect::None
                    };
                }
                let keep = self.selected_name();
                apply_diff(&mut self.entries, &removed, &added, &changed);
                for gone in &removed {
                    self.marked.remove(gone);
                }
                self.order = order;
                self.generation = generation;
                self.complete = complete;
                self.refilter();
                self.settle_moved(keep)
            }
            Reply::Error { path, errno } => {
                if self.opening.take_if(|p| *p == path).is_some() {
                    self.notice = Some(Notice::OpenFailed(path, errno));
                    return Effect::None;
                }
                let navigating = self.pending.take_if(|n| n.path == path).is_some();
                // A refused search answers with its root and no `SearchDone`.
                // Only the folder's own search can be that reply: it is
                // running on this root.
                if !navigating {
                    if let Some(s) = self.search.as_mut().filter(|s| s.running() && s.root == path)
                    {
                        s.phase = Phase::Failed(errno);
                        return Effect::None;
                    }
                }
                if !navigating && path != self.path {
                    return Effect::None;
                }
                let not_dir = std::io::Error::from_raw_os_error(errno).kind()
                    == std::io::ErrorKind::NotADirectory;
                if not_dir && navigating {
                    // The start path is a file (`ec-fog-ui FILE`, or a file://
                    // URI from the desktop entry): nothing is shown yet, so
                    // open its parent with the file selected.
                    if self.dir.is_none() {
                        if let Some((parent, name)) = split_parent(&path) {
                            self.path = parent.clone();
                            return self.navigate(parent, Some(name));
                        }
                    }
                    // A symlink or unknown kind we tried as a folder is a
                    // file after all: open it instead.
                    self.opening = Some(path.clone());
                    return Effect::Open(path);
                }
                self.error = Some((path, errno));
                Effect::None
            }
            Reply::Opened { path } => {
                if self.opening.take_if(|p| *p == path).is_some() {
                    self.notice = Some(Notice::Opened(path));
                }
                Effect::None
            }
            Reply::Sorted { dir, sort } => {
                if self.dir == Some(dir) {
                    self.sort = sort;
                }
                Effect::None
            }
            Reply::FsInfo { path, free, total } => {
                if path == self.path {
                    self.space = Some((free, total));
                }
                Effect::None
            }
            // A batch is kept only for the search it names; the walk's order
            // is the display order.
            Reply::SearchBatch { id, hits } => {
                let live = self
                    .search
                    .as_mut()
                    .filter(|s| s.id == id && s.running())
                    .map(|s| s.hits.extend(hits.into_iter().map(hit)))
                    .is_some();
                if live {
                    self.refilter();
                    self.selected = self.selected.min(self.len().saturating_sub(1));
                }
                Effect::None
            }
            Reply::SearchDone {
                id,
                truncated,
                cancelled,
            } => {
                if let Some(s) = self.search.as_mut().filter(|s| s.id == id && s.running()) {
                    s.phase = if cancelled {
                        Phase::Cancelled
                    } else {
                        Phase::Done { truncated }
                    };
                }
                Effect::None
            }
            // Jobs, trash and places belong to the window, not a tab;
            // config errors get a view in a later unit.
            Reply::Stat(_)
            | Reply::JobAccepted { .. }
            | Reply::JobProgress { .. }
            | Reply::JobState { .. }
            | Reply::Journaled { .. }
            | Reply::UndoResult { .. }
            | Reply::TrashList(_)
            | Reply::PlacesList(_)
            | Reply::ConfigError { .. }
            | Reply::ConfigReloaded { .. }
            // Thumbnails: the view side is not wired yet.
            | Reply::Thumbnail { .. }
            | Reply::ThumbnailFailed { .. }
            | Reply::ThumbnailsDone { .. }
            // Quick Look: the overlay side is not wired yet.
            | Reply::Preview { .. }
            | Reply::PreviewFailed { .. }
            // Open-with menus: the view side is not wired yet.
            | Reply::OpenApps { .. }
            | Reply::InstalledApps { .. }
            // Removable drives: the sidebar side is not wired yet.
            | Reply::Drives { .. }
            | Reply::DriveDone { .. }
            | Reply::DriveFailed { .. } => Effect::None,
        }
    }

    /// Move the cursor one cell across (`dx`) or down the grid (`dy`), in a
    /// grid `cols` wide. See [`cell_target`].
    pub fn grid_step(&mut self, dx: isize, dy: isize, cols: usize) -> Effect {
        if self.visible.is_empty() {
            return Effect::None;
        }
        let t = cell_target(self.selected, self.visible.len(), cols, dx, dy);
        if t == self.selected {
            return Effect::None;
        }
        self.pin = Pin::Free;
        self.selected = t;
        Effect::Reveal(t)
    }

    /// Move the selection by `delta` rows, clamped.
    pub fn step(&mut self, delta: isize) -> Effect {
        if self.visible.is_empty() {
            return Effect::None;
        }
        let last = self.visible.len() - 1;
        self.pin = Pin::Free;
        self.selected = self.selected.saturating_add_signed(delta).min(last);
        Effect::Reveal(self.selected)
    }

    pub fn first(&mut self) -> Effect {
        self.jump(0)
    }

    pub fn last(&mut self) -> Effect {
        self.jump(self.visible.len().saturating_sub(1))
    }

    fn jump(&mut self, i: usize) -> Effect {
        if self.visible.is_empty() {
            return Effect::None;
        }
        self.pin = Pin::Free;
        self.selected = i;
        Effect::Reveal(i)
    }

    /// Open the selected entry: a folder (or a symlink or unknown kind,
    /// which `ec-fogd` answers `ENOTDIR` for if it is not one) is entered, a
    /// file is handed to `ec-fogd`'s `Open`.
    pub fn open(&mut self) -> Effect {
        let Some(e) = self.selected_entry() else {
            return Effect::None;
        };
        let path = join(&self.path, &e.name);
        if matches!(e.kind, Kind::Dir | Kind::Symlink | Kind::Unknown) {
            return self.navigate(path, None);
        }
        self.opening = Some(path.clone());
        Effect::Open(path)
    }

    /// Go to the parent folder and reselect the one we left. Lexical, like a
    /// shell's `cd ..`: leaving a symlinked folder returns to where the link
    /// is, not to the target's parent.
    pub fn parent(&mut self) -> Effect {
        let Some((parent, name)) = split_parent(&self.path) else {
            return Effect::None;
        };
        self.navigate(parent, Some(name))
    }

    /// Back one folder in this tab's history.
    pub fn back(&mut self) -> Effect {
        self.back_by(1)
    }

    /// Forward one folder.
    pub fn forward(&mut self) -> Effect {
        self.forward_by(1)
    }

    /// Back `n` steps at once: the history list's jump. Nothing moves until
    /// the listing arrives.
    pub fn back_by(&mut self, n: usize) -> Effect {
        match self.history.back_target(n).map(<[u8]>::to_vec) {
            Some(path) => self.navigate_via(path, None, Via::Back(n)),
            None => Effect::None,
        }
    }

    /// Forward `n` steps at once.
    pub fn forward_by(&mut self, n: usize) -> Effect {
        match self.history.forward_target(n).map(<[u8]>::to_vec) {
            Some(path) => self.navigate_via(path, None, Via::Forward(n)),
            None => Effect::None,
        }
    }

    /// Go to `path` (a place, a breadcrumb, the edited path bar).
    pub fn go(&mut self, path: Vec<u8>) -> Effect {
        self.navigate(path, None)
    }

    fn navigate(&mut self, path: Vec<u8>, select: Option<Vec<u8>>) -> Effect {
        self.navigate_via(path, select, Via::New)
    }

    fn navigate_via(&mut self, path: Vec<u8>, select: Option<Vec<u8>>, via: Via) -> Effect {
        // Navigating cancels the search.
        let cancel = self.drop_search();
        self.pending = Some(Nav {
            path: path.clone(),
            select,
            via,
        });
        many([cancel, Effect::List(path)])
    }

    /// Reveal in folder (FOG §UI and navigation, Search): the selected hit's
    /// folder, with the hit selected there. Outside a search, nothing.
    pub fn reveal(&mut self) -> Effect {
        if self.search.is_none() {
            return Effect::None;
        }
        let Some(rel) = self.selected_entry().map(|e| e.name.clone()) else {
            return Effect::None;
        };
        match split_parent(&join(&self.path, &rel)) {
            Some((parent, name)) => self.navigate(parent, Some(name)),
            None => Effect::None,
        }
    }

    /// Search below the shown folder for the filter's text (FOG §UI and
    /// navigation, Search): the field's Enter and its "search below" hint.
    /// Empty text, or a navigation still pending, starts nothing. A search
    /// already shown is replaced, and a running one is cancelled.
    pub fn begin_search(&mut self, id: u64) -> Effect {
        if self.filter.is_empty() || self.pending.is_some() {
            return Effect::None;
        }
        let cancel = self.drop_search();
        let query = self.filter.clone();
        self.search = Some(Search {
            id,
            root: self.path.clone(),
            query: query.clone(),
            phase: Phase::Running,
            hits: Vec::new(),
        });
        self.anchor = None;
        self.pin = Pin::Top;
        self.selected = 0;
        self.refilter();
        many([
            cancel,
            Effect::Search {
                id,
                root: self.path.clone(),
                query,
                show_hidden: self.show_hidden,
            },
        ])
    }

    /// Drop the search being shown, and return the cancel if it still runs.
    /// The visible rows go back to the folder's listing. Marks of hits (names
    /// with a `/`) go with it, and so does an open visual range.
    fn drop_search(&mut self) -> Effect {
        let Some(s) = self.search.take() else {
            return Effect::None;
        };
        self.marked.retain(|n| !n.contains(&b'/'));
        self.anchor = None;
        self.refilter();
        if s.running() {
            Effect::CancelSearch(s.id)
        } else {
            Effect::None
        }
    }

    // Filter and hidden files.

    /// Type-to-filter: add `s`. The cursor stays on its entry while that
    /// still matches, else goes to the first match; marks and an open
    /// visual range are kept. A shown search is dropped: the text now
    /// filters the folder.
    pub fn push_filter(&mut self, s: &str) -> Effect {
        let keep = self.selected_name();
        let cancel = self.drop_search();
        self.filter.push_str(s);
        self.refilter();
        let fx = match keep.and_then(|n| self.position(&n)) {
            Some(i) => self.jump(i),
            None => self.jump(0),
        };
        many([cancel, fx])
    }

    /// Backspace in the filter. The cursor stays on its entry if it still
    /// matches.
    pub fn pop_filter(&mut self) -> Effect {
        let keep = self.selected_name();
        let cancel = self.drop_search();
        self.filter.pop();
        self.refilter();
        let fx = self.follow(keep);
        many([cancel, fx])
    }

    /// Esc: drop the filter and any search; the cursor stays on the entry it
    /// was on.
    pub fn clear_filter(&mut self) -> Effect {
        let keep = self.selected_name();
        let cancel = self.drop_search();
        self.filter.clear();
        self.refilter();
        let fx = self.follow(keep);
        many([cancel, fx])
    }

    pub fn toggle_hidden(&mut self) -> Effect {
        let keep = self.selected_name();
        self.show_hidden = !self.show_hidden;
        self.refilter();
        self.follow(keep)
    }

    /// Esc, innermost first: the filter, then a visual range, then marks.
    pub fn escape(&mut self) -> Effect {
        if !self.filter.is_empty() {
            return self.clear_filter();
        }
        if self.anchor.take().is_none() {
            self.marked.clear();
        }
        Effect::None
    }

    fn refilter(&mut self) {
        let shown: Vec<u32> = match &self.search {
            // The hits already match the search; the hidden-files setting and
            // the picker's mask still narrow them, in the walk's order.
            Some(s) => (0..s.hits.len() as u32)
                .filter(|&i| {
                    let e = &s.hits[i as usize];
                    (self.show_hidden || !hidden(&e.name)) && self.masked(e)
                })
                .collect(),
            None => self
                .order
                .iter()
                .copied()
                .filter(|&i| {
                    self.entries.get(i as usize).is_some_and(|e| {
                        (self.show_hidden || !hidden(&e.name))
                            && self.masked(e)
                            && fuzzy_match(&self.filter, &e.name)
                    })
                })
                .collect(),
        };
        self.visible = shown;
    }

    /// Put the cursor back on `keep` after the visible rows changed, else
    /// keep the index, clamped; reveal it.
    fn follow(&mut self, keep: Option<Vec<u8>>) -> Effect {
        if let Some(i) = keep.and_then(|n| self.position(&n)) {
            self.selected = i;
        }
        self.selected = self.selected.min(self.visible.len().saturating_sub(1));
        if self.visible.is_empty() {
            Effect::None
        } else {
            Effect::Reveal(self.selected)
        }
    }

    // Selection.

    /// `v`: start a range at the cursor, or mark the range and end it.
    pub fn visual(&mut self) {
        if self.anchor.is_none() {
            self.anchor = self.selected_name();
        } else {
            let names = self.range_names();
            self.marked.extend(names);
            self.anchor = None;
        }
    }

    /// Mark every visible row; if all are marked already, unmark them.
    pub fn select_all(&mut self) {
        self.anchor = None;
        let names: Vec<Vec<u8>> = (0..self.len())
            .filter_map(|i| self.row(i).map(|e| e.name.clone()))
            .collect();
        if names.iter().all(|n| self.marked.contains(n)) {
            self.marked.clear();
        } else {
            self.marked.extend(names);
        }
    }

    pub fn click(&mut self, i: usize, how: Click) {
        let Some(name) = self.row(i).map(|e| e.name.clone()) else {
            return;
        };
        match how {
            Click::Only => {
                self.marked.clear();
                self.anchor = None;
            }
            Click::Toggle => {
                if !self.marked.remove(&name) {
                    self.marked.insert(name);
                }
            }
            Click::Extend => {
                let (a, b) = (self.selected.min(i), self.selected.max(i));
                let names: Vec<Vec<u8>> = (a..=b)
                    .filter_map(|r| self.row(r).map(|e| e.name.clone()))
                    .collect();
                self.marked.extend(names);
            }
        }
        self.pin = Pin::Free;
        self.selected = i;
    }

    /// Whether a box selection is being drawn.
    pub fn band_active(&self) -> bool {
        self.band.is_some()
    }

    /// A box selection begins on the ground. A plain drag clears the marks
    /// now (the band replaces them); Ctrl and Shift keep them, and Esc puts
    /// them back either way.
    pub fn band_begin(&mut self, mode: Mode) {
        self.anchor = None;
        self.pin = Pin::Free;
        let base = self.marked.clone();
        if mode == Mode::Replace {
            self.marked.clear();
        }
        self.band = Some(Band {
            base,
            mode,
            covered: Vec::new(),
        });
    }

    /// The band now covers the visible rows `covered`. Only the rows that
    /// entered or left it change their marks, so a motion costs the rows it
    /// moved over. Ignored when no band is drawn.
    pub fn band_cover(&mut self, covered: Covered) {
        let Some(band) = self.band.as_mut() else {
            return;
        };
        let old = std::mem::replace(&mut band.covered, covered.clone());
        let source: &[Entry] = match &self.search {
            Some(s) => &s.hits,
            None => &self.entries,
        };
        let (mode, base, visible, marked) =
            (band.mode, &band.base, &self.visible, &mut self.marked);
        let left = boxsel::minus_runs(&old, &covered);
        let entered = boxsel::minus_runs(&covered, &old);
        for (runs, inside) in [(left, false), (entered, true)] {
            for i in runs.into_iter().flatten() {
                let Some(e) = visible.get(i).and_then(|&idx| source.get(idx as usize)) else {
                    continue;
                };
                if boxsel::marked(mode, base.contains(&e.name), inside) {
                    if !marked.contains(&e.name) {
                        marked.insert(e.name.clone());
                    }
                } else {
                    marked.remove(&e.name);
                }
            }
        }
    }

    /// Esc during a band: the marks it started on come back.
    pub fn band_cancel(&mut self) {
        if let Some(band) = self.band.take() {
            self.marked = band.base;
        }
    }

    /// The button came up: the band's marks stay.
    pub fn band_end(&mut self) {
        self.band = None;
    }

    /// A click on empty space with no modifier: the marks go.
    pub fn clear_marks(&mut self) {
        self.anchor = None;
        self.marked.clear();
    }

    /// The visual range as visible-row bounds, while one is open.
    pub fn range(&self) -> Option<(usize, usize)> {
        let a = self.position(self.anchor.as_deref()?)?;
        Some((a.min(self.selected), a.max(self.selected)))
    }

    fn range_names(&self) -> Vec<Vec<u8>> {
        self.range().map_or_else(Vec::new, |(a, b)| {
            (a..=b)
                .filter_map(|r| self.row(r).map(|e| e.name.clone()))
                .collect()
        })
    }

    /// Whether visible row `i` is marked or inside the visual range.
    pub fn is_marked(&self, i: usize) -> bool {
        self.range().is_some_and(|(a, b)| (a..=b).contains(&i))
            || self.row(i).is_some_and(|e| self.marked.contains(&e.name))
    }

    /// Marked entries plus the visual range, in display order. Rows the
    /// filter hides stay selected.
    pub fn selection(&self) -> Vec<&Entry> {
        let range: HashSet<Vec<u8>> = self.range_names().into_iter().collect();
        let keep = |e: &&Entry| self.marked.contains(&e.name) || range.contains(&e.name);
        match &self.search {
            Some(s) => s.hits.iter().filter(keep).collect(),
            None => self
                .order
                .iter()
                .filter_map(|&i| self.entries.get(i as usize))
                .filter(keep)
                .collect(),
        }
    }

    /// Bytes in the selection's files. A folder's own size is its
    /// directory inode's, not its contents': it is not added.
    pub fn selected_bytes(&self) -> Option<u64> {
        let files: Vec<u64> = self
            .selection()
            .iter()
            .filter(|e| e.kind != Kind::Dir)
            .filter_map(|e| e.size)
            .collect();
        (!files.is_empty()).then(|| files.iter().sum())
    }

    /// What an action works on: the selection, else the cursor's entry.
    pub fn picked(&self) -> Vec<&Entry> {
        let sel = self.selection();
        if sel.is_empty() {
            self.selected_entry().into_iter().collect()
        } else {
            sel
        }
    }

    /// [`Self::picked`] as absolute paths: what a custom action runs on,
    /// and what copy, cut, trash and delete take.
    pub fn targets(&self) -> Vec<Vec<u8>> {
        self.picked()
            .iter()
            .map(|e| join(&self.path, &e.name))
            .collect()
    }

    // Sorting: asked of `ec-fogd`, never done here.

    /// Order by `key`. The key already in use flips direction; a new size or
    /// date key starts largest or newest first, a name or type key A to Z.
    pub fn sort_by(&mut self, key: SortKey) -> Effect {
        let reverse = if key == self.sort.key {
            !self.sort.reverse
        } else {
            matches!(key, SortKey::Size | SortKey::Modified)
        };
        self.resort(Sort {
            key,
            reverse,
            ..self.sort
        })
    }

    pub fn sort_reverse(&mut self) -> Effect {
        self.resort(Sort {
            reverse: !self.sort.reverse,
            ..self.sort
        })
    }

    pub fn sort_dirs_first(&mut self) -> Effect {
        self.resort(Sort {
            dirs_first: !self.sort.dirs_first,
            ..self.sort
        })
    }

    fn resort(&mut self, sort: Sort) -> Effect {
        self.pin = Pin::Free;
        match self.dir {
            Some(dir) if self.pending.is_none() => Effect::SetSort(dir, sort),
            _ => Effect::None,
        }
    }

    fn set_listing(
        &mut self,
        dir: u64,
        generation: u64,
        entries: Vec<Entry>,
        order: Vec<u32>,
        complete: bool,
    ) {
        self.dir = Some(dir);
        self.generation = generation;
        self.entries = entries;
        self.order = order;
        self.complete = complete;
        self.refilter();
    }

    fn selected_name(&self) -> Option<Vec<u8>> {
        self.selected_entry().map(|e| e.name.clone())
    }

    /// Place the selection in a new order by the [`Pin`]. `keep` is the name
    /// that was selected before, which a free selection follows; if it is
    /// gone, the index stays, clamped.
    fn settle(&mut self, keep: Option<Vec<u8>>) {
        let found = match &self.pin {
            Pin::Top => Some(0),
            Pin::Name(n) => Some(self.position(n).unwrap_or(0)),
            Pin::Free => keep.and_then(|n| self.position(&n)),
        };
        self.selected = found
            .unwrap_or(self.selected)
            .min(self.visible.len().saturating_sub(1));
        // A complete listing is the full order: the pin has placed the
        // cursor, and from here it follows its entry, so a re-sort from
        // another tab on this folder does not throw it back to the top.
        if self.complete {
            self.pin = Pin::Free;
        }
    }

    /// [`Self::settle`] for an update of the shown folder: if the selected
    /// row moved, it is scrolled back into view.
    fn settle_moved(&mut self, keep: Option<Vec<u8>>) -> Effect {
        let before = self.selected;
        self.settle(keep);
        if let Some(i) = self.want.as_deref().and_then(|n| self.position(n)) {
            self.want = None;
            self.pin = Pin::Free;
            self.selected = i;
        }
        if self.selected == before {
            Effect::None
        } else {
            Effect::Reveal(self.selected)
        }
    }

    fn position(&self, name: &[u8]) -> Option<usize> {
        (0..self.len()).find(|&i| self.row(i).is_some_and(|e| e.name == name))
    }
}

/// The window's tabs (FOG §UI and navigation). One `ec-fogd` connection serves
/// them all, so a reply is offered to every tab and each keeps what is its
/// own; a subscription ends only when no tab still shows that listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tabs {
    tabs: Vec<Browser>,
    active: usize,
}

impl Tabs {
    pub fn new(first: Browser) -> Self {
        Self {
            tabs: vec![first],
            active: 0,
        }
    }

    pub fn active(&self) -> &Browser {
        &self.tabs[self.active]
    }

    pub fn active_mut(&mut self) -> &mut Browser {
        &mut self.tabs[self.active]
    }

    pub fn index(&self) -> usize {
        self.active
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Browser> {
        self.tabs.get_mut(i)
    }

    pub fn get(&self, i: usize) -> Option<&Browser> {
        self.tabs.get(i)
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Browser> {
        self.tabs.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Browser> {
        self.tabs.iter_mut()
    }

    /// Offer `reply` to every tab. Returns each tab's effect, by tab index,
    /// with the subscriptions that no tab holds any more ended (the folders
    /// tabs left, and replies no tab wanted).
    pub fn on_reply(&mut self, reply: Reply) -> Vec<(usize, Effect)> {
        let before: Vec<Option<u64>> = self.tabs.iter().map(|b| b.dir).collect();
        let mut out: Vec<(usize, Effect)> = Vec::new();
        for (i, b) in self.tabs.iter_mut().enumerate() {
            match b.on_reply(reply.clone()) {
                Effect::None => {}
                fx => out.push((i, fx)),
            }
        }
        let left = before
            .into_iter()
            .zip(self.tabs.iter().map(|b| b.dir))
            .filter_map(|(was, now)| was.filter(|&w| Some(w) != now));
        let mut ended: Vec<u64> = out
            .iter()
            .filter_map(|(_, fx)| match fx {
                Effect::Unsubscribe(d) => Some(*d),
                _ => None,
            })
            .chain(left)
            .filter(|d| !self.holds(*d))
            .collect();
        ended.sort_unstable();
        ended.dedup();
        out.retain(|(_, fx)| !matches!(fx, Effect::Unsubscribe(_)));
        out.extend(
            ended
                .into_iter()
                .map(|d| (self.active, Effect::Unsubscribe(d))),
        );
        out
    }

    fn holds(&self, dir: u64) -> bool {
        self.tabs.iter().any(|b| b.dir == Some(dir))
    }

    /// A new tab on the active tab's folder, placed after it and made
    /// active.
    pub fn open(&mut self) -> Effect {
        let cur = self.active();
        let mut b = Browser::new(cur.path.clone());
        b.show_hidden = cur.show_hidden;
        self.active += 1;
        self.tabs.insert(self.active, b);
        Effect::List(self.active().path.clone())
    }

    /// Close the active tab. `None` when it was the last one: the window
    /// closes.
    pub fn close(&mut self) -> Option<Effect> {
        if self.tabs.len() == 1 {
            return None;
        }
        let gone = self.tabs.remove(self.active);
        self.active = self.active.min(self.tabs.len() - 1);
        let cancel = match &gone.search {
            Some(s) if s.running() => Effect::CancelSearch(s.id),
            _ => Effect::None,
        };
        let unsub = match gone.dir {
            Some(d) if !self.holds(d) => Effect::Unsubscribe(d),
            _ => Effect::None,
        };
        Some(many([cancel, unsub]))
    }

    pub fn select(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
        }
    }

    /// Next (`1`) or previous (`-1`) tab, wrapping.
    pub fn cycle(&mut self, delta: isize) {
        let n = self.tabs.len() as isize;
        self.active = (self.active as isize + delta).rem_euclid(n) as usize;
    }
}

/// `dir` + `/` + `name`, on raw bytes.
pub fn join(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut p = dir.to_vec();
    if !p.ends_with(b"/") {
        p.push(b'/');
    }
    p.extend_from_slice(name);
    p
}

/// `/a/b` into (`/a`, `b`); `/a` into (`/`, `a`); `/` has no parent.
pub fn split_parent(path: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let end = path.iter().rposition(|&b| b != b'/')?;
    let trimmed = &path[..=end];
    let cut = trimmed.iter().rposition(|&b| b == b'/')?;
    let parent = if cut == 0 {
        b"/".to_vec()
    } else {
        trimmed[..cut].to_vec()
    };
    Some((parent, trimmed[cut + 1..].to_vec()))
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn e(name: &str, kind: Kind) -> Entry {
        Entry::new(name.as_bytes().to_vec(), kind)
    }

    fn snap(path: &str, dir: u64, gen: u64, names: &[(&str, Kind)], order: &[u32]) -> Reply {
        Reply::DirSnapshot {
            path: path.as_bytes().to_vec(),
            dir,
            generation: gen,
            entries: names.iter().map(|&(n, k)| e(n, k)).collect(),
            order: order.to_vec(),
            complete: true,
        }
    }

    fn names(b: &Browser) -> Vec<String> {
        (0..b.len())
            .map(|i| b.row(i).unwrap().display().into_owned())
            .collect()
    }

    fn sel(b: &Browser) -> String {
        b.selected_entry().unwrap().display().into_owned()
    }

    #[test]
    fn snapshot_for_requested_path_is_applied_in_fogd_order() {
        let mut b = Browser::new(b"/home".to_vec());
        assert_eq!(b.target(), b"/home");
        let fx = b.on_reply(snap(
            "/home",
            1,
            0,
            &[("b", Kind::File), ("a", Kind::Dir)],
            &[1, 0],
        ));
        assert_eq!(fx, Effect::Entered(0));
        assert_eq!(names(&b), ["a", "b"]);
        assert_eq!(b.dir, Some(1));
        assert!(b.pending.is_none());
    }

    #[test]
    fn stale_path_snapshot_is_rejected() {
        let mut b = Browser::new(b"/home".to_vec());
        b.on_reply(snap("/home", 1, 0, &[("a", Kind::Dir)], &[0]));
        b.open();
        // A late reply for somewhere we are neither in nor going to.
        let before = b.clone();
        assert_eq!(
            b.on_reply(snap("/etc", 9, 0, &[("x", Kind::File)], &[0])),
            Effect::Unsubscribe(9)
        );
        assert_eq!(b, before);
        // A diff for another listing id is dropped too.
        b.on_reply(Reply::DirDiff {
            dir: 9,
            generation: 1,
            removed: vec![b"a".to_vec()],
            added: vec![],
            changed: vec![],
            order: vec![],
            complete: true,
        });
        assert_eq!(b, before);
    }

    #[test]
    fn partial_snapshot_then_diff_completes() {
        let mut b = Browser::new(b"/d".to_vec());
        let mut first = snap("/d", 4, 0, &[("m", Kind::File), ("c", Kind::File)], &[1, 0]);
        if let Reply::DirSnapshot { complete, .. } = &mut first {
            *complete = false;
        }
        b.on_reply(first);
        assert!(!b.complete);
        b.on_reply(Reply::DirDiff {
            dir: 4,
            generation: 1,
            removed: vec![],
            added: vec![e("a", Kind::Dir), e("z", Kind::File)],
            changed: vec![],
            order: vec![2, 1, 0, 3],
            complete: true,
        });
        assert!(b.complete);
        assert_eq!(names(&b), ["a", "c", "m", "z"]);
    }

    fn partial(path: &str, dir: u64, names: &[(&str, Kind)], order: &[u32]) -> Reply {
        let mut r = snap(path, dir, 0, names, order);
        if let Reply::DirSnapshot { complete, .. } = &mut r {
            *complete = false;
        }
        r
    }

    #[test]
    fn cold_open_keeps_the_top_row_selected() {
        // The partial batch holds "m" and "c"; the full order puts both
        // far from the top.
        let mut b = Browser::new(b"/big".to_vec());
        let fx = b.on_reply(partial(
            "/big",
            1,
            &[("m", Kind::File), ("c", Kind::File)],
            &[1, 0],
        ));
        assert_eq!(fx, Effect::Entered(0));
        assert_eq!(sel(&b), "c");
        let fx = b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![],
            added: vec![e("a", Kind::File), e("b", Kind::File)],
            changed: vec![],
            order: vec![2, 3, 1, 0],
            complete: true,
        });
        assert_eq!(names(&b), ["a", "b", "c", "m"]);
        assert_eq!(b.selected, 0);
        assert_eq!(sel(&b), "a");
        assert_eq!(fx, Effect::None);
    }

    #[test]
    fn cold_open_follows_a_moved_selection_and_reveals_it() {
        let mut b = Browser::new(b"/big".to_vec());
        b.on_reply(partial(
            "/big",
            1,
            &[("m", Kind::File), ("c", Kind::File)],
            &[1, 0],
        ));
        b.step(1);
        assert_eq!(sel(&b), "m");
        let fx = b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![],
            added: vec![e("a", Kind::File), e("b", Kind::File)],
            changed: vec![],
            order: vec![2, 3, 1, 0],
            complete: true,
        });
        assert_eq!(sel(&b), "m");
        assert_eq!(fx, Effect::Reveal(3));
    }

    #[test]
    fn cold_parent_reselects_the_folder_we_left_once_it_arrives() {
        let mut b = Browser::new(b"/p/src".to_vec());
        b.on_reply(snap("/p/src", 1, 0, &[("x", Kind::File)], &[0]));
        b.parent();
        // "src" is not in the first batch.
        let fx = b.on_reply(partial("/p", 2, &[("m", Kind::File)], &[0]));
        assert_eq!(fx, Effect::Entered(0));
        let fx = b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 1,
            removed: vec![],
            added: vec![e("a", Kind::Dir), e("src", Kind::Dir)],
            changed: vec![],
            order: vec![1, 2, 0],
            complete: true,
        });
        assert_eq!(sel(&b), "src");
        assert_eq!(fx, Effect::Reveal(1));
    }

    #[test]
    fn reconnect_accepts_a_relist_that_reuses_the_old_id() {
        let mut b = Browser::new(b"/t".to_vec());
        b.on_reply(snap("/t", 1, 0, &[("a", Kind::File)], &[0]));
        b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![],
            added: vec![e("b", Kind::File)],
            changed: vec![],
            order: vec![0, 1],
            complete: true,
        });
        b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 2,
            removed: vec![],
            added: vec![e("c", Kind::File)],
            changed: vec![],
            order: vec![0, 1, 2],
            complete: true,
        });
        assert_eq!(b.generation, 2);
        // ec-fogd restarts: ids begin at 1 again and generations at 0.
        b.reconnected();
        b.on_reply(partial("/t", 1, &[("a", Kind::File)], &[0]));
        assert_eq!(names(&b), ["a"]);
        assert!(!b.complete);
        b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![],
            added: vec![e("d", Kind::File)],
            changed: vec![],
            order: vec![0, 1],
            complete: true,
        });
        assert_eq!(names(&b), ["a", "d"]);
        assert!(b.complete);
    }

    #[test]
    fn diff_keeps_selection_on_the_same_name() {
        let mut b = Browser::new(b"/d".to_vec());
        b.on_reply(snap(
            "/d",
            2,
            0,
            &[("a", Kind::File), ("b", Kind::File), ("c", Kind::File)],
            &[0, 1, 2],
        ));
        b.step(2);
        assert_eq!(sel(&b), "c");
        // "0" is added and sorts first; "a" is removed. "c" moves but stays
        // selected.
        b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 1,
            removed: vec![b"a".to_vec()],
            added: vec![e("0", Kind::File), e("bb", Kind::File)],
            changed: vec![],
            order: vec![2, 0, 3, 1],
            complete: true,
        });
        assert_eq!(names(&b), ["0", "b", "bb", "c"]);
        assert_eq!(sel(&b), "c");
        assert_eq!(b.selected, 3);
        // The selected entry itself goes away: the index stays, clamped.
        b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 2,
            removed: vec![b"c".to_vec()],
            added: vec![],
            changed: vec![],
            // entries are now [b, 0, bb]
            order: vec![1, 0, 2],
            complete: true,
        });
        assert_eq!(b.selected, 2);
        assert_eq!(sel(&b), "bb");
    }

    #[test]
    fn an_unmoved_cursor_follows_its_entry_when_another_tab_resorts() {
        // A background tab on the same folder: entered, never moved.
        let mut b = Browser::new(b"/d".to_vec());
        b.on_reply(snap(
            "/d",
            2,
            0,
            &[("a", Kind::File), ("b", Kind::File), ("c", Kind::File)],
            &[0, 1, 2],
        ));
        assert_eq!(sel(&b), "a");
        // The other tab reverses the order: ec-fogd resends it to both.
        let fx = b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 1,
            removed: vec![],
            added: vec![],
            changed: vec![],
            order: vec![2, 1, 0],
            complete: true,
        });
        assert_eq!(names(&b), ["c", "b", "a"]);
        assert_eq!(sel(&b), "a");
        assert_eq!(fx, Effect::Reveal(2));
    }

    #[test]
    fn a_created_name_is_selected_when_it_arrives() {
        let mut b = Browser::new(b"/d".to_vec());
        b.on_reply(snap("/d", 2, 0, &[("a", Kind::File)], &[0]));
        b.want = Some(b"new".to_vec());
        // Not there yet: the wish waits.
        b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 1,
            removed: vec![],
            added: vec![e("b", Kind::File)],
            changed: vec![],
            order: vec![0, 1],
            complete: true,
        });
        assert_eq!(sel(&b), "a");
        assert!(b.want.is_some());
        let fx = b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 2,
            removed: vec![],
            added: vec![e("new", Kind::Dir)],
            changed: vec![],
            order: vec![0, 1, 2],
            complete: true,
        });
        assert_eq!(sel(&b), "new");
        assert_eq!(b.want, None);
        assert_eq!(fx, Effect::Reveal(2));
    }

    #[test]
    fn actions_pick_the_selection_else_the_cursor_and_size_only_files() {
        let mut b = Browser::new(b"/d".to_vec());
        let mut f = e("f", Kind::File);
        f.size = Some(10);
        let mut g = e("g", Kind::File);
        g.size = Some(5);
        let mut dir = e("sub", Kind::Dir);
        dir.size = Some(4096);
        b.on_reply(Reply::DirSnapshot {
            path: b"/d".to_vec(),
            dir: 2,
            generation: 0,
            entries: vec![dir, f, g],
            order: vec![0, 1, 2],
            complete: true,
        });
        assert_eq!(b.targets(), [b"/d/sub".to_vec()]);
        assert_eq!(b.selected_bytes(), None);
        b.select_all();
        assert_eq!(b.targets().len(), 3);
        // The folder's 4096 is its inode, not its contents.
        assert_eq!(b.selected_bytes(), Some(15));
    }

    #[test]
    fn diff_with_a_generation_gap_asks_for_a_resync() {
        let mut b = Browser::new(b"/d".to_vec());
        b.on_reply(snap("/d", 2, 3, &[("a", Kind::File)], &[0]));
        let before = b.clone();
        let fx = b.on_reply(Reply::DirDiff {
            dir: 2,
            generation: 7,
            removed: vec![],
            added: vec![e("b", Kind::File)],
            changed: vec![],
            order: vec![0, 1],
            complete: true,
        });
        assert_eq!(fx, Effect::List(b"/d".to_vec()));
        assert_eq!(b, before);
    }

    #[test]
    fn refresh_snapshot_keeps_selection_and_drops_older_generations() {
        let mut b = Browser::new(b"/d".to_vec());
        b.on_reply(snap(
            "/d",
            2,
            1,
            &[("a", Kind::File), ("b", Kind::File)],
            &[0, 1],
        ));
        b.step(1);
        assert_eq!(
            b.on_reply(snap("/d", 2, 0, &[("zz", Kind::File)], &[0])),
            Effect::None
        );
        assert_eq!(names(&b), ["a", "b"]);
        b.on_reply(snap(
            "/d",
            2,
            2,
            &[("a", Kind::File), ("b", Kind::File), ("0", Kind::File)],
            &[2, 0, 1],
        ));
        assert_eq!(sel(&b), "b");
    }

    #[test]
    fn open_and_parent_reselect_the_folder_we_came_from() {
        let mut b = Browser::new(b"/home/u".to_vec());
        b.on_reply(snap(
            "/home/u",
            1,
            0,
            &[("f", Kind::File), ("src", Kind::Dir), ("docs", Kind::Dir)],
            &[2, 1, 0],
        ));
        b.step(1);
        assert_eq!(b.open(), Effect::List(b"/home/u/src".to_vec()));
        // Until the listing arrives, the old one stays.
        assert_eq!(b.path, b"/home/u");
        b.on_reply(snap("/home/u/src", 2, 0, &[("main.rs", Kind::File)], &[0]));
        assert_eq!(b.path, b"/home/u/src");

        assert_eq!(b.parent(), Effect::List(b"/home/u".to_vec()));
        let fx = b.on_reply(snap(
            "/home/u",
            1,
            0,
            &[("f", Kind::File), ("src", Kind::Dir), ("docs", Kind::Dir)],
            &[2, 1, 0],
        ));
        assert_eq!(fx, Effect::Entered(1));
        assert_eq!(sel(&b), "src");
    }

    #[test]
    fn starting_on_a_file_opens_its_parent_with_the_file_selected() {
        let mut b = Browser::new(b"/d/f".to_vec());
        let fx = b.on_reply(Reply::Error {
            path: b"/d/f".to_vec(),
            errno: 20,
        });
        assert_eq!(fx, Effect::List(b"/d".to_vec()));
        assert_eq!(b.target(), b"/d");
        assert_eq!(b.error, None);
        b.on_reply(snap(
            "/d",
            1,
            0,
            &[("a", Kind::File), ("f", Kind::File)],
            &[0, 1],
        ));
        assert_eq!(sel(&b), "f");
    }

    #[test]
    fn open_hands_files_to_fogd_and_reports_the_outcome() {
        let mut b = Browser::new(b"/".to_vec());
        b.on_reply(snap(
            "/",
            1,
            0,
            &[("f", Kind::File), ("l", Kind::Symlink), ("d", Kind::Dir)],
            &[0, 1, 2],
        ));
        assert_eq!(b.open(), Effect::Open(b"/f".to_vec()));
        b.on_reply(Reply::Opened {
            path: b"/f".to_vec(),
        });
        assert_eq!(b.notice, Some(Notice::Opened(b"/f".to_vec())));
        assert_eq!(b.opening, None);

        b.open();
        b.on_reply(Reply::Error {
            path: b"/f".to_vec(),
            errno: 2,
        });
        assert_eq!(b.notice, Some(Notice::OpenFailed(b"/f".to_vec(), 2)));
        assert_eq!(b.error, None, "a failed open is not a listing error");

        // A symlink is tried as a folder; ENOTDIR means it is a file.
        b.step(1);
        assert_eq!(b.open(), Effect::List(b"/l".to_vec()));
        let fx = b.on_reply(Reply::Error {
            path: b"/l".to_vec(),
            errno: 20,
        });
        assert_eq!(fx, Effect::Open(b"/l".to_vec()));
        assert!(b.pending.is_none());
        assert_eq!(b.path, b"/");
        assert_eq!(names(&b), ["f", "l", "d"]);

        // Any other failure to enter keeps the old listing and says why.
        b.step(1);
        b.open();
        b.on_reply(Reply::Error {
            path: b"/d".to_vec(),
            errno: 13,
        });
        assert_eq!(b.error, Some((b"/d".to_vec(), 13)));
        assert_eq!(b.path, b"/");
        // An error for an unrelated path is ignored.
        b.on_reply(Reply::Error {
            path: b"/x".to_vec(),
            errno: 2,
        });
        assert_eq!(b.error, Some((b"/d".to_vec(), 13)));
    }

    #[test]
    fn movement_clamps() {
        let mut b = Browser::new(b"/".to_vec());
        assert_eq!(b.step(1), Effect::None);
        b.on_reply(snap(
            "/",
            1,
            0,
            &[("a", Kind::File), ("b", Kind::File), ("c", Kind::File)],
            &[0, 1, 2],
        ));
        assert_eq!(b.step(-1), Effect::Reveal(0));
        assert_eq!(b.step(10), Effect::Reveal(2));
        assert_eq!(b.first(), Effect::Reveal(0));
        assert_eq!(b.last(), Effect::Reveal(2));
    }

    #[test]
    fn path_helpers() {
        assert_eq!(join(b"/", b"a"), b"/a");
        assert_eq!(join(b"/a", b"b"), b"/a/b");
        assert_eq!(split_parent(b"/"), None);
        assert_eq!(split_parent(b"/a"), Some((b"/".to_vec(), b"a".to_vec())));
        assert_eq!(
            split_parent(b"/a/b/"),
            Some((b"/a".to_vec(), b"b".to_vec()))
        );
        let mut b = Browser::new(b"/".to_vec());
        assert_eq!(b.parent(), Effect::None);
    }

    fn listed(names: &[(&str, Kind)]) -> Browser {
        let mut b = Browser::new(b"/w".to_vec());
        let order: Vec<u32> = (0..names.len() as u32).collect();
        b.on_reply(snap("/w", 1, 0, names, &order));
        b
    }

    fn marked(b: &Browser) -> Vec<String> {
        b.selection()
            .iter()
            .map(|e| e.display().into_owned())
            .collect()
    }

    #[test]
    fn filter_narrows_in_fogd_order_and_esc_restores() {
        let mut b = listed(&[
            ("Cargo.toml", Kind::File),
            ("crates", Kind::Dir),
            ("docs", Kind::Dir),
            ("README.md", Kind::File),
            (".git", Kind::Dir),
        ]);
        assert_eq!(names(&b), ["Cargo.toml", "crates", "docs", "README.md"]);
        assert_eq!(b.total(), 5);
        b.step(2);
        assert_eq!(sel(&b), "docs");

        // Fuzzy, case-insensitive; the order is never changed. The cursor
        // stays on "docs" while it matches...
        assert_eq!(b.push_filter("c"), Effect::Reveal(2));
        assert_eq!(names(&b), ["Cargo.toml", "crates", "docs"]);
        assert_eq!(sel(&b), "docs");
        // ...and goes to the first match once it does not.
        assert_eq!(b.push_filter("r"), Effect::Reveal(0));
        assert_eq!(names(&b), ["Cargo.toml", "crates"]);
        b.step(1);
        assert_eq!(sel(&b), "crates");
        b.push_filter("zz");
        assert_eq!(b.len(), 0);
        assert_eq!(b.open(), Effect::None);
        b.pop_filter();
        b.pop_filter();
        assert_eq!(names(&b), ["Cargo.toml", "crates"]);

        // A diff while filtering is filtered too.
        b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![],
            added: vec![e("scripts", Kind::Dir)],
            changed: vec![],
            order: vec![5, 0, 1, 2, 3, 4],
            complete: true,
        });
        assert_eq!(names(&b), ["scripts", "Cargo.toml", "crates"]);

        // Esc drops the filter and the cursor stays on its entry.
        b.step(2);
        assert_eq!(b.escape(), Effect::Reveal(2));
        assert_eq!(b.filter, "");
        assert_eq!(sel(&b), "crates");
        assert_eq!(b.len(), 5);

        // Hidden files: shown and hidden again around the cursor.
        assert_eq!(b.toggle_hidden(), Effect::Reveal(2));
        assert_eq!(b.len(), 6);
        b.last();
        assert_eq!(sel(&b), ".git");
        b.toggle_hidden();
        assert_eq!(b.selected, 4);

        // Entering a folder ends the filter.
        b.push_filter("do");
        assert_eq!(sel(&b), "docs");
        b.open();
        b.on_reply(snap("/w/docs", 2, 0, &[("x", Kind::File)], &[0]));
        assert_eq!(b.filter, "");
        assert_eq!(names(&b), ["x"]);
    }

    #[test]
    fn visual_marks_a_range_and_esc_unwinds() {
        let mut b = listed(&[
            ("a", Kind::File),
            ("b", Kind::File),
            ("c", Kind::File),
            ("d", Kind::File),
            ("e", Kind::File),
        ]);
        b.step(1);
        b.visual();
        assert_eq!(b.anchor.as_deref(), Some(&b"b"[..]));
        b.step(2);
        assert_eq!(b.range(), Some((1, 3)));
        assert!(b.is_marked(2) && !b.is_marked(0));
        assert_eq!(marked(&b), ["b", "c", "d"]);
        // Moving back past the anchor flips the range.
        b.first();
        assert_eq!(marked(&b), ["a", "b"]);
        // A second `v` keeps the range as marks.
        b.visual();
        assert_eq!(b.anchor, None);
        b.last();
        assert_eq!(marked(&b), ["a", "b"]);
        assert_eq!(b.targets(), [b"/w/a".to_vec(), b"/w/b".to_vec()]);

        // Ctrl+click toggles one, Shift+click extends from the cursor.
        b.click(2, Click::Toggle);
        assert_eq!(marked(&b), ["a", "b", "c"]);
        b.click(4, Click::Extend);
        assert_eq!(marked(&b), ["a", "b", "c", "d", "e"]);
        b.click(0, Click::Toggle);
        assert_eq!(marked(&b), ["b", "c", "d", "e"]);

        // A marked entry that is deleted is no longer marked.
        b.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![b"c".to_vec()],
            added: vec![],
            changed: vec![],
            order: vec![0, 1, 2, 3],
            complete: true,
        });
        assert_eq!(marked(&b), ["b", "d", "e"]);

        // Esc: an open range first, then the marks.
        b.visual();
        assert!(b.anchor.is_some());
        b.escape();
        assert_eq!(b.anchor, None);
        assert_eq!(marked(&b), ["b", "d", "e"]);
        b.escape();
        assert!(marked(&b).is_empty());
        // Nothing marked: an action runs on the cursor.
        assert_eq!(b.targets(), [b"/w/a".to_vec()]);

        b.select_all();
        assert_eq!(marked(&b), ["a", "b", "d", "e"]);
        b.select_all();
        assert!(marked(&b).is_empty());
        b.click(3, Click::Toggle);
        b.click(1, Click::Only);
        assert!(marked(&b).is_empty());
        assert_eq!(sel(&b), "b");
    }

    #[test]
    fn filtering_keeps_an_open_range_and_the_marks() {
        let mut b = listed(&[
            ("a1", Kind::File),
            ("b", Kind::File),
            ("a2", Kind::File),
            ("a3", Kind::File),
        ]);
        b.click(1, Click::Toggle);
        b.step(-1);
        b.visual();
        b.step(2);
        assert_eq!(marked(&b), ["a1", "b", "a2"]);
        // "a" hides "b" but the range from a1 to a2 stays open, the cursor
        // stays on a2, and b's mark survives the filter.
        b.push_filter("a");
        assert_eq!(names(&b), ["a1", "a2", "a3"]);
        assert_eq!(sel(&b), "a2");
        assert_eq!(b.anchor.as_deref(), Some(&b"a1"[..]));
        assert_eq!(b.range(), Some((0, 1)));
        assert_eq!(marked(&b), ["a1", "b", "a2"]);
    }

    #[test]
    fn sort_asks_fogd_and_follows_sorted() {
        let mut b = Browser::new(b"/w".to_vec());
        assert_eq!(b.sort_by(SortKey::Size), Effect::None, "nothing listed");
        b.on_reply(snap("/w", 4, 0, &[("a", Kind::File)], &[0]));
        let size_desc = Sort {
            key: SortKey::Size,
            reverse: true,
            dirs_first: true,
        };
        assert_eq!(b.sort_by(SortKey::Size), Effect::SetSort(4, size_desc));
        // Nothing changes until ec-fogd says so.
        assert_eq!(b.sort, Sort::default());
        b.on_reply(Reply::Sorted {
            dir: 9,
            sort: size_desc,
        });
        assert_eq!(b.sort, Sort::default(), "another listing's sort");
        b.on_reply(Reply::Sorted {
            dir: 4,
            sort: size_desc,
        });
        assert_eq!(b.sort, size_desc);
        // The same key again flips direction; a name key starts A to Z.
        let Effect::SetSort(_, s) = b.sort_by(SortKey::Size) else {
            panic!("no SetSort")
        };
        assert!(!s.reverse);
        let Effect::SetSort(_, s) = b.sort_by(SortKey::Name) else {
            panic!("no SetSort")
        };
        assert_eq!((s.key, s.reverse), (SortKey::Name, false));
        let Effect::SetSort(_, s) = b.sort_dirs_first() else {
            panic!("no SetSort")
        };
        assert!(!s.dirs_first && s.key == SortKey::Size);
    }

    #[test]
    fn fs_info_is_kept_for_the_shown_folder_only() {
        let mut b = listed(&[("a", Kind::File)]);
        b.on_reply(Reply::FsInfo {
            path: b"/elsewhere".to_vec(),
            free: 1,
            total: 2,
        });
        assert_eq!(b.space, None);
        b.on_reply(Reply::FsInfo {
            path: b"/w".to_vec(),
            free: 3,
            total: 4,
        });
        assert_eq!(b.space, Some((3, 4)));
    }

    #[test]
    fn tabs_share_listings_and_unsubscribe_only_the_last_holder() {
        let mut t = Tabs::new(Browser::new(b"/a".to_vec()));
        t.on_reply(snap("/a", 1, 0, &[("s", Kind::Dir)], &[0]));
        assert_eq!(t.open(), Effect::List(b"/a".to_vec()));
        assert_eq!((t.len(), t.index()), (2, 1));
        // ec-fogd answers the second Subscribe from its cache: both tabs take
        // it, one as its first listing, one as a refresh.
        let fx = t.on_reply(snap("/a", 1, 0, &[("s", Kind::Dir)], &[0]));
        assert_eq!(fx, [(1, Effect::Entered(0))]);
        assert!(t.iter().all(|b| b.dir == Some(1)));

        // Tab 1 goes into /a/s: tab 0 still shows /a, so no Unsubscribe.
        assert_eq!(t.active_mut().open(), Effect::List(b"/a/s".to_vec()));
        let fx = t.on_reply(snap("/a/s", 2, 0, &[("x", Kind::File)], &[0]));
        assert_eq!(fx, [(1, Effect::Entered(0))]);

        // Back to tab 0 and into /a/s too.
        t.cycle(1);
        assert_eq!(t.index(), 0);
        t.active_mut().open();
        let fx = t.on_reply(snap("/a/s", 2, 0, &[("x", Kind::File)], &[0]));
        // Nobody shows /a any more.
        assert_eq!(fx, [(0, Effect::Entered(0)), (0, Effect::Unsubscribe(1))]);
        t.select(1);
        assert_eq!(t.close(), Some(Effect::None), "tab 0 still holds dir 2");
        assert_eq!(t.index(), 0);
        assert_eq!(t.close(), None, "the last tab closes the window");

        // A listing no tab wants (the path bar's completion) is ended.
        let fx = t.on_reply(snap("/z", 7, 0, &[], &[]));
        assert_eq!(fx, [(0, Effect::Unsubscribe(7))]);
    }

    #[test]
    fn tabs_route_diffs_by_listing() {
        let mut t = Tabs::new(Browser::new(b"/a".to_vec()));
        t.on_reply(snap("/a", 1, 0, &[("x", Kind::File)], &[0]));
        t.open();
        t.on_reply(snap("/a", 1, 0, &[("x", Kind::File)], &[0]));
        t.active_mut().parent();
        t.on_reply(snap("/", 2, 0, &[("a", Kind::Dir)], &[0]));
        t.on_reply(Reply::DirDiff {
            dir: 1,
            generation: 1,
            removed: vec![],
            added: vec![e("y", Kind::File)],
            changed: vec![],
            order: vec![0, 1],
            complete: true,
        });
        let lens: Vec<usize> = t.iter().map(Browser::len).collect();
        assert_eq!(lens, [2, 1]);
        t.cycle(1);
        assert_eq!(t.index(), 0);
        t.cycle(-1);
        assert_eq!(t.active().path, b"/");
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    fn p(s: &str) -> Vec<u8> {
        s.as_bytes().to_vec()
    }

    /// Visit `to` from wherever `at` is, as a new folder.
    fn visit(h: &mut History, at: &mut Vec<u8>, to: &str) {
        let to = p(to);
        h.settle(at, &to, Via::New);
        *at = to;
    }

    #[test]
    fn back_then_forward_round_trips() {
        let mut h = History::default();
        let mut at = p("/a");
        visit(&mut h, &mut at, "/b");
        visit(&mut h, &mut at, "/c");
        assert_eq!(h.back_target(1), Some(&b"/b"[..]));
        // Back to /b.
        let t = p("/b");
        h.settle(&at, &t, Via::Back(1));
        at = t;
        assert_eq!(at, p("/b"));
        assert!(h.can_forward());
        assert_eq!(h.forward_target(1), Some(&b"/c"[..]));
        // Forward to /c.
        let t = p("/c");
        h.settle(&at, &t, Via::Forward(1));
        at = t;
        assert_eq!(at, p("/c"));
        assert!(!h.can_forward());
        assert_eq!(h.back_target(1), Some(&b"/b"[..]));
    }

    #[test]
    fn new_folder_after_back_clears_forward() {
        let mut h = History::default();
        let mut at = p("/a");
        visit(&mut h, &mut at, "/b");
        visit(&mut h, &mut at, "/c");
        let t = p("/b");
        h.settle(&at, &t, Via::Back(1));
        at = t;
        assert!(h.can_forward());
        visit(&mut h, &mut at, "/d");
        assert!(!h.can_forward());
        assert_eq!(h.back_target(1), Some(&b"/b"[..]));
    }

    #[test]
    fn forward_follows_as_many_backs_as_were_taken() {
        let mut h = History::default();
        let mut at = p("/a");
        for dir in ["/b", "/c", "/d"] {
            visit(&mut h, &mut at, dir);
        }
        // Back three times to /a, as one jump of three.
        let t = p("/a");
        h.settle(&at, &t, Via::Back(3));
        at = t;
        assert!(!h.can_back());
        let steps: Vec<_> = h.forward_steps().map(|(n, p)| (n, p.to_vec())).collect();
        assert_eq!(steps, vec![(1, p("/b")), (2, p("/c")), (3, p("/d"))]);
        // Forward two at once lands on /c and keeps /d ahead.
        let t = p("/c");
        h.settle(&at, &t, Via::Forward(2));
        at = t;
        assert_eq!(at, p("/c"));
        assert_eq!(h.forward_target(1), Some(&b"/d"[..]));
        assert_eq!(h.back_target(1), Some(&b"/b"[..]));
        assert_eq!(h.back_target(2), Some(&b"/a"[..]));
    }

    #[test]
    fn same_folder_adds_nothing() {
        let mut h = History::default();
        let mut at = p("/a");
        visit(&mut h, &mut at, "/a");
        assert!(!h.can_back());
        visit(&mut h, &mut at, "/b");
        let t = p("/a");
        h.settle(&at, &t, Via::Back(1));
        at = t;
        // Re-entering the folder we are in does not clear Forward.
        h.settle(&at, &at.clone(), Via::New);
        assert!(h.can_forward());
    }

    #[test]
    fn mismatched_back_is_a_new_visit() {
        let mut h = History::default();
        let mut at = p("/a");
        visit(&mut h, &mut at, "/b");
        // A Back whose target is not where it landed is treated as a new folder.
        h.settle(&at, &p("/zzz"), Via::Back(1));
        assert_eq!(h.back_target(1), Some(&b"/b"[..]));
        assert!(!h.can_forward());
    }

    #[test]
    fn bounded_to_the_cap() {
        let mut h = History::default();
        let mut at = p("/0");
        for i in 1..=(HISTORY_CAP + 25) {
            visit(&mut h, &mut at, &format!("/{i}"));
        }
        assert_eq!(h.back_steps().count(), HISTORY_CAP);
        assert_eq!(
            h.back_target(1),
            Some(format!("/{}", HISTORY_CAP + 24).as_bytes())
        );
        assert_eq!(h.back_target(HISTORY_CAP + 1), None);
        assert_eq!(h.back_target(0), None);
    }

    #[test]
    fn steps_are_nearest_first() {
        let mut h = History::default();
        let mut at = p("/a");
        visit(&mut h, &mut at, "/b");
        visit(&mut h, &mut at, "/c");
        let v: Vec<_> = h.back_steps().map(|(n, p)| (n, p.to_vec())).collect();
        assert_eq!(v, vec![(1, p("/b")), (2, p("/a"))]);
    }

    #[test]
    fn browser_back_is_pending_until_the_listing_arrives() {
        let mut b = Browser::new(p("/a"));
        // The first listing shows /a and adds nothing.
        b.on_reply(Reply::DirSnapshot {
            path: p("/a"),
            dir: 1,
            generation: 1,
            entries: Vec::new(),
            order: Vec::new(),
            complete: true,
        });
        assert!(!b.history.can_back());
        b.go(p("/b"));
        b.on_reply(Reply::DirSnapshot {
            path: p("/b"),
            dir: 2,
            generation: 1,
            entries: Vec::new(),
            order: Vec::new(),
            complete: true,
        });
        assert!(b.history.can_back());
        // A Back that fails changes nothing.
        b.back();
        b.on_reply(Reply::Error {
            path: p("/a"),
            errno: 13,
        });
        assert_eq!(b.path, p("/b"));
        assert!(b.history.can_back());
        assert!(!b.history.can_forward());
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    fn listed(names: &[(&str, Kind)]) -> Browser {
        let mut b = Browser::new(b"/w".to_vec());
        let entries: Vec<Entry> = names
            .iter()
            .map(|&(n, k)| Entry::new(n.as_bytes().to_vec(), k))
            .collect();
        let order: Vec<u32> = (0..entries.len() as u32).collect();
        b.on_reply(Reply::DirSnapshot {
            path: b"/w".to_vec(),
            dir: 1,
            generation: 0,
            entries,
            order,
            complete: true,
        });
        b
    }

    fn hit(path: &str, kind: Kind) -> SearchHit {
        SearchHit {
            path: path.as_bytes().to_vec(),
            kind,
            size: Some(3),
            mtime_ns: None,
        }
    }

    fn names(b: &Browser) -> Vec<String> {
        (0..b.len())
            .map(|i| b.row(i).unwrap().display().into_owned())
            .collect()
    }

    fn batch(b: &mut Browser, id: u64, hits: Vec<SearchHit>) {
        b.on_reply(Reply::SearchBatch { id, hits });
    }

    fn phase(b: &Browser) -> Phase {
        b.search.as_ref().unwrap().phase
    }

    #[test]
    fn a_search_needs_text_and_asks_the_daemon_under_one_id() {
        let mut b = listed(&[("a.txt", Kind::File)]);
        assert_eq!(b.begin_search(3), Effect::None);
        b.push_filter("t");
        assert_eq!(
            b.begin_search(3),
            Effect::Search {
                id: 3,
                root: b"/w".to_vec(),
                query: "t".into(),
                show_hidden: false,
            }
        );
        assert!(b.searching());
    }

    #[test]
    fn hits_stream_in_walk_order_and_only_the_live_id_is_kept() {
        let mut b = listed(&[("a.txt", Kind::File)]);
        b.push_filter("t");
        b.begin_search(3);
        // A reply to an older search is not ours.
        batch(&mut b, 2, vec![hit("stale.txt", Kind::File)]);
        assert!(b.search.as_ref().unwrap().hits.is_empty());
        batch(
            &mut b,
            3,
            vec![
                hit("sub/zeta.txt", Kind::File),
                hit("alpha.txt", Kind::File),
            ],
        );
        // The walk's order is the display order: nothing is sorted here.
        assert_eq!(names(&b), ["sub/zeta.txt", "alpha.txt"]);
        batch(&mut b, 3, vec![hit("beta.txt", Kind::File)]);
        assert_eq!(names(&b), ["sub/zeta.txt", "alpha.txt", "beta.txt"]);
        b.on_reply(Reply::SearchDone {
            id: 3,
            truncated: false,
            cancelled: false,
        });
        assert_eq!(phase(&b), Phase::Done { truncated: false });
        assert!(!b.searching());
        // A batch after the end changes nothing.
        batch(&mut b, 3, vec![hit("late.txt", Kind::File)]);
        assert_eq!(names(&b).len(), 3);
    }

    #[test]
    fn truncated_and_cancelled_ends_are_phases() {
        let mut b = listed(&[("a", Kind::File)]);
        b.push_filter("a");
        b.begin_search(1);
        b.on_reply(Reply::SearchDone {
            id: 1,
            truncated: true,
            cancelled: false,
        });
        assert_eq!(phase(&b), Phase::Done { truncated: true });
        b.begin_search(2);
        b.on_reply(Reply::SearchDone {
            id: 2,
            truncated: false,
            cancelled: true,
        });
        assert_eq!(phase(&b), Phase::Cancelled);
    }

    #[test]
    fn a_refused_search_is_a_failure_and_not_a_folder_error() {
        let mut b = listed(&[("a", Kind::File)]);
        b.push_filter("a");
        b.begin_search(4);
        b.on_reply(Reply::Error {
            path: b"/w".to_vec(),
            errno: 13,
        });
        assert_eq!(phase(&b), Phase::Failed(13));
        assert_eq!(b.error, None);
        assert!(!b.searching());
    }

    #[test]
    fn navigating_cancels_the_search_and_reveal_selects_the_hit() {
        let mut b = listed(&[("a", Kind::File)]);
        b.push_filter("x");
        b.begin_search(5);
        batch(&mut b, 5, vec![hit("sub/x.txt", Kind::File)]);
        assert_eq!(
            b.reveal(),
            Effect::Many(vec![
                Effect::CancelSearch(5),
                Effect::List(b"/w/sub".to_vec()),
            ])
        );
        assert!(b.search.is_none());
        assert_eq!(b.pending.as_ref().unwrap().select, Some(b"x.txt".to_vec()));
    }

    #[test]
    fn going_elsewhere_cancels_a_running_search() {
        let mut b = listed(&[("a", Kind::File)]);
        b.push_filter("a");
        b.begin_search(6);
        assert_eq!(
            b.go(b"/elsewhere".to_vec()),
            Effect::Many(vec![
                Effect::CancelSearch(6),
                Effect::List(b"/elsewhere".to_vec()),
            ])
        );
        assert!(b.search.is_none());
        assert!(b.filter == "a", "the text stays until the listing arrives");
    }

    #[test]
    fn typing_drops_the_hits_back_to_the_live_filter() {
        let mut b = listed(&[("report.txt", Kind::File), ("notes.md", Kind::File)]);
        b.push_filter("rep");
        b.begin_search(6);
        batch(&mut b, 6, vec![hit("docs/report.pdf", Kind::File)]);
        assert_eq!(
            b.push_filter("o"),
            Effect::Many(vec![Effect::CancelSearch(6), Effect::Reveal(0)])
        );
        assert!(b.search.is_none());
        assert_eq!(names(&b), ["report.txt"]);
    }

    #[test]
    fn open_runs_a_file_hit_and_enters_a_folder_hit() {
        let mut b = listed(&[("a", Kind::File)]);
        b.push_filter("x");
        b.begin_search(7);
        batch(
            &mut b,
            7,
            vec![hit("docs/x.pdf", Kind::File), hit("docs/xdir", Kind::Dir)],
        );
        assert_eq!(b.open(), Effect::Open(b"/w/docs/x.pdf".to_vec()));
        b.step(1);
        assert_eq!(
            b.open(),
            Effect::Many(vec![
                Effect::CancelSearch(7),
                Effect::List(b"/w/docs/xdir".to_vec()),
            ])
        );
    }

    #[test]
    fn escape_clears_the_search_and_the_text() {
        let mut b = listed(&[("report", Kind::File)]);
        b.push_filter("re");
        b.begin_search(8);
        b.escape();
        assert!(b.search.is_none());
        assert!(b.filter.is_empty());
        assert_eq!(names(&b), ["report"]);
    }

    #[test]
    fn hidden_hits_stay_out_unless_asked_for() {
        let mut b = listed(&[]);
        b.push_filter("x");
        b.begin_search(9);
        batch(
            &mut b,
            9,
            vec![hit(".cache/x", Kind::File), hit("x.txt", Kind::File)],
        );
        assert_eq!(names(&b), ["x.txt"]);
    }

    #[test]
    fn the_request_carries_the_hidden_files_setting() {
        let mut b = listed(&[]);
        b.toggle_hidden();
        b.push_filter("x");
        assert!(matches!(
            b.begin_search(1),
            Effect::Search {
                show_hidden: true,
                ..
            }
        ));
    }

    #[test]
    fn a_reconnect_ends_a_running_search_locally() {
        let mut b = listed(&[]);
        b.push_filter("x");
        b.begin_search(10);
        b.reconnected();
        assert_eq!(phase(&b), Phase::Cancelled);
        assert!(!b.searching());
    }

    #[test]
    fn closing_a_tab_cancels_its_running_search() {
        let mut t = Tabs::new(listed(&[("a", Kind::File)]));
        t.open();
        // A new tab shows nothing until its listing arrives.
        t.active_mut().on_reply(Reply::DirSnapshot {
            path: b"/w".to_vec(),
            dir: 2,
            generation: 0,
            entries: vec![Entry::new(b"a".to_vec(), Kind::File)],
            order: vec![0],
            complete: true,
        });
        t.active_mut().push_filter("a");
        t.active_mut().begin_search(11);
        // Its listing is unsubscribed too.
        assert_eq!(
            t.close(),
            Some(Effect::Many(vec![
                Effect::CancelSearch(11),
                Effect::Unsubscribe(2),
            ]))
        );
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod band_tests {
    use super::*;

    fn listed(names: &[&str]) -> Browser {
        let mut b = Browser::new(b"/w".to_vec());
        let entries: Vec<Entry> = names
            .iter()
            .map(|n| Entry::new(n.as_bytes().to_vec(), Kind::File))
            .collect();
        let order: Vec<u32> = (0..entries.len() as u32).collect();
        b.on_reply(Reply::DirSnapshot {
            path: b"/w".to_vec(),
            dir: 1,
            generation: 0,
            entries,
            order,
            complete: true,
        });
        b
    }

    fn marked(b: &Browser) -> Vec<String> {
        b.selection()
            .iter()
            .map(|e| e.display().into_owned())
            .collect()
    }

    #[test]
    fn a_plain_band_replaces_the_marks_and_esc_puts_them_back() {
        let mut b = listed(&["a", "b", "c", "d", "e"]);
        b.click(1, Click::Toggle);
        b.band_begin(Mode::Replace);
        assert!(marked(&b).is_empty());
        b.band_cover(vec![1..4]);
        assert_eq!(marked(&b), ["b", "c", "d"]);
        b.band_cover(vec![0..2]);
        assert_eq!(marked(&b), ["a", "b"]);
        b.band_cancel();
        assert!(b.band.is_none());
        assert_eq!(marked(&b), ["b"]);
    }

    #[test]
    fn a_band_that_is_released_keeps_its_marks() {
        let mut b = listed(&["a", "b", "c"]);
        b.band_begin(Mode::Replace);
        b.band_cover(vec![0..3]);
        b.band_end();
        assert!(b.band.is_none());
        assert_eq!(marked(&b), ["a", "b", "c"]);
        // A cover after the end is ignored.
        b.band_cover(vec![0..1]);
        assert_eq!(marked(&b), ["a", "b", "c"]);
    }

    #[test]
    fn ctrl_band_toggles_what_it_covers() {
        let mut b = listed(&["a", "b", "c", "d"]);
        b.click(1, Click::Toggle);
        b.band_begin(Mode::Toggle);
        b.band_cover(vec![0..3]);
        // a and c join; b, marked before, is covered and so unmarked.
        assert_eq!(marked(&b), ["a", "c"]);
        // Shrinking back over b restores it, as it was before the band.
        b.band_cover(vec![0..1]);
        assert_eq!(marked(&b), ["a", "b"]);
        b.band_cancel();
        assert_eq!(marked(&b), ["b"]);
    }

    #[test]
    fn shift_band_extends_and_a_shrink_keeps_the_base() {
        let mut b = listed(&["a", "b", "c", "d"]);
        b.click(3, Click::Toggle);
        b.band_begin(Mode::Extend);
        b.band_cover(vec![1..3]);
        assert_eq!(marked(&b), ["b", "c", "d"]);
        // Shrinking off c leaves c unmarked, but d (the base) stays.
        b.band_cover(vec![1..2]);
        assert_eq!(marked(&b), ["b", "d"]);
        b.band_cover(vec![0..0]);
        assert_eq!(marked(&b), ["d"]);
    }

    #[test]
    fn a_listing_change_ends_the_band() {
        let mut b = listed(&["a", "b"]);
        b.band_begin(Mode::Replace);
        b.band_cover(vec![0..2]);
        b.on_reply(Reply::DirSnapshot {
            path: b"/w".to_vec(),
            dir: 1,
            generation: 1,
            entries: vec![Entry::new(b"a".to_vec(), Kind::File)],
            order: vec![0],
            complete: true,
        });
        assert!(b.band.is_none());
    }

    #[test]
    fn a_band_clears_the_visual_range_and_a_ground_click_clears_the_marks() {
        let mut b = listed(&["a", "b", "c"]);
        b.step(1);
        b.visual();
        b.band_begin(Mode::Extend);
        assert!(b.anchor.is_none());
        b.band_end();
        b.click(0, Click::Toggle);
        b.clear_marks();
        assert!(marked(&b).is_empty());
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod grid_view_tests {
    use super::*;

    #[test]
    fn across_stays_in_the_row_and_down_moves_a_row() {
        // Ten items, three to a row: rows of 0..3, 3..6, 6..9, 9..10.
        assert_eq!(cell_target(4, 10, 3, 1, 0), 5);
        assert_eq!(cell_target(5, 10, 3, 1, 0), 5, "the end of a row stops");
        assert_eq!(cell_target(3, 10, 3, -1, 0), 3, "the start of a row stops");
        assert_eq!(cell_target(9, 10, 3, 1, 0), 9, "the last item stops");
        assert_eq!(cell_target(4, 10, 3, 0, 1), 7);
        assert_eq!(cell_target(4, 10, 3, 0, -1), 1);
        // Down from the second-to-last row lands on the last item, which is
        // in a short row.
        assert_eq!(cell_target(7, 10, 3, 0, 1), 9);
        // Down in the last row stays; up in the first row goes to the top.
        assert_eq!(cell_target(9, 10, 3, 0, 1), 9);
        assert_eq!(cell_target(1, 10, 3, 0, -1), 0);
    }

    #[test]
    fn one_column_is_the_list() {
        assert_eq!(cell_target(2, 10, 1, 0, 1), 3);
        assert_eq!(cell_target(2, 10, 1, 0, -1), 1);
        assert_eq!(cell_target(2, 10, 1, 1, 0), 2, "no second column");
    }

    #[test]
    fn a_selection_past_the_end_or_an_empty_list_is_held_in_range() {
        assert_eq!(cell_target(50, 10, 3, 0, 0), 9);
        assert_eq!(cell_target(0, 0, 3, 1, 0), 0);
        assert_eq!(cell_target(0, 0, 0, 0, 1), 0);
    }

    #[test]
    fn grid_step_moves_the_cursor_and_asks_to_reveal_it() {
        let mut b = Browser::new(b"/d".to_vec());
        let names = ["a", "b", "c", "d", "e"];
        let entries: Vec<(&str, Kind)> = names.iter().map(|n| (*n, Kind::File)).collect();
        let _ = b.on_reply(Reply::DirSnapshot {
            path: b"/d".to_vec(),
            dir: 1,
            generation: 0,
            entries: entries
                .iter()
                .map(|&(n, k)| Entry::new(n.as_bytes().to_vec(), k))
                .collect(),
            order: (0..5).collect(),
            complete: true,
        });
        assert_eq!(b.len(), 5);
        assert_eq!(b.grid_step(0, 1, 2), Effect::Reveal(2));
        assert_eq!(b.selected, 2);
        assert_eq!(b.grid_step(1, 0, 2), Effect::Reveal(3));
        assert_eq!(b.grid_step(1, 0, 2), Effect::None, "row end");
        assert_eq!(b.grid_step(0, 1, 2), Effect::Reveal(4));
        assert_eq!(b.grid_step(0, 1, 2), Effect::None, "last row");
        assert_eq!(b.selected, 4);
    }

    #[test]
    fn a_band_over_runs_marks_each_run_and_unmarks_what_it_leaves() {
        let mut b = Browser::new(b"/d".to_vec());
        let _ = b.on_reply(Reply::DirSnapshot {
            path: b"/d".to_vec(),
            dir: 1,
            generation: 0,
            entries: (0..6)
                .map(|i| Entry::new(format!("f{i}").into_bytes(), Kind::File))
                .collect(),
            order: (0..6).collect(),
            complete: true,
        });
        b.band_begin(Mode::Replace);
        // Two rows of three: cells 0..2 and 4..5.
        b.band_cover(vec![0..2, 4..5]);
        assert_eq!(b.marked.len(), 3);
        // The band moves: 1 leaves, 3 enters.
        b.band_cover(vec![0..1, 3..4, 4..5]);
        let marked: Vec<&str> = b
            .marked
            .iter()
            .filter_map(|n| std::str::from_utf8(n).ok())
            .collect();
        assert_eq!(marked, ["f0", "f3", "f4"]);
    }
}
