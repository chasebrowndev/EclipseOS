// SPDX-License-Identifier: AGPL-3.0-only

//! The window's behaviour: `ec-fogd` replies routed to the tabs, keys resolved
//! through fog.kdl's bindings, mouse input, and custom actions
//! (FOG §UI and navigation). Drawing is in [`crate::view`].
//!
//! Keys are read with `keyboard::listen`, so every key reaches [`on_key`],
//! which gives them to the innermost mode first: a pending conflict, then
//! the overlay (palette, path editor, inline name, delete confirmation),
//! then the places sidebar or the job tray, then the list (where a filter,
//! once typed, takes printable keys before the bindings do).
//!
//! File operations (FOG §File operations) are jobs sent to `ec-fogd` through
//! [`Tray`]; the app never touches the filesystem.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::grid;
use crate::thumbs::{self, Read as ThumbRead, Thumbs};
use ec_fog_config::{Action, Chord, Config, CustomAction, Key as K, Mods, Target, ViewMode};
use ec_fog_proto::{
    ConflictPolicy, DriveOp, JobId, JobSpec, JobStatus, Kind, Place, PlaceKind, PreviewContent,
    Reply, Request, Resolution, SortKey, TrashItem, MAX_OPEN_PATHS, PREVIEW_EDGE_MAX,
};
use ec_fog_widgets::{scroll_into_view, Gesture};
use iced::futures::channel::oneshot;
use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::widget::operation::{scroll_by, scroll_to, AbsoluteOffset};
use iced::widget::Id;
use iced::{window, Point, Subscription, Task};
use jiff::tz::TimeZone;

use crate::anchored::Entry;
use crate::bench::Bench;
use crate::boxsel::Mode;
use crate::clip::{Clip, ClipOp};
use crate::conn::{self, Link};
use crate::context::{self, Act, AppsSheet, ContextMenu, MenuSpec, Node, Subject};
use crate::edit::{Edit, PathEdit};
use crate::motion::{self, Motion};
use crate::ops::{Confirm, Conflict, JobKind, NameEntry, Tray, TrayEvent};
use crate::palette::{Item, Palette};
use crate::pick::{self, PickMode, PickRequest};
use crate::picker::{self, Of, Ui};
use crate::quicklook::{self, Facts, Quick, Step};
use crate::sidebar::{self, DriveBook, Row, Section};
use crate::state::{join, Browser, Click, Effect, Notice, Tabs, Via};
use crate::theme::{self, size};
use crate::undo::UndoBar;
use crate::view::chords_of;

pub fn list_id() -> Id {
    Id::new("fog-list")
}

/// The places column's scroll content.
pub fn sidebar_id() -> Id {
    Id::new("fog-sidebar")
}

pub struct App {
    pub tabs: Tabs,
    /// The shortcuts: `abyss.kdl`'s `fog` block and custom actions' `key=`,
    /// loaded before iced starts.
    pub keys: BTreeMap<Chord, Target>,
    /// `action "…" { run … }` from fog.kdl.
    pub actions: Vec<CustomAction>,
    pub places: Vec<Place>,
    /// The removable drives and what is happening to each (sidebar.rs).
    pub drives: DriveBook,
    /// The drive row under the pointer: its eject cell shows.
    pub drive_hover: Option<String>,
    /// The window's width, for the sidebar's width on a tile.
    pub room_w: f32,
    /// The window's height: the grid's viewport before the widget reports it.
    pub room_h: f32,
    /// The grid view's thumbnails (thumbs.rs), shared by every grid tab.
    pub thumbs: Thumbs,
    /// Columns the grid holds at this width, as the widget last reported.
    pub grid_cols: usize,
    /// Which region has the keyboard, and so the accent.
    pub focus: Focus,
    /// Cursor in `places`, while the sidebar has focus.
    pub place_sel: usize,
    pub sidebar: bool,
    pub overlay: Overlay,
    /// For the modified column; read before iced starts.
    pub tz: TimeZone,
    /// `$HOME`, for `~` in the path bar.
    home: Vec<u8>,
    link: Option<Link>,
    pub fogd: Fogd,
    /// Held modifiers, for Ctrl+ and Shift+click.
    mods: Modifiers,
    /// What Copy or Cut took. A paste with this empty reads the Wayland
    /// clipboard instead.
    pub clip: Option<Clip>,
    /// The paths of the last cut pasted. The Wayland clipboard still lists
    /// them after the move, and a paste of that is refused, not a copy of
    /// sources that are gone.
    pasted_cut: Option<Vec<Vec<u8>>>,
    pub tray: Tray,
    /// The line under the listing: what our last operation did, and Undo.
    pub undo_bar: UndoBar,
    /// Jobs waiting on a conflict answer, oldest first; the first is shown.
    pub conflicts: Vec<Conflict>,
    /// `ListTrash`, by id (the item's path under `Trash/files`), for the
    /// trash view's original locations and deletion dates.
    pub trash: HashMap<Vec<u8>, TrashItem>,
    /// Keys replayed one per [`SCRIPT_TICK`], for screenshots and probing
    /// on hosts without input injection. Filled from `FOG_UI_SCRIPT` in
    /// debug builds only; always empty in release.
    script: VecDeque<Scripted>,
    /// Springs and the sheet's snapshot (FOG §Visual design).
    pub motion: Motion,
    /// `FOG_UI_BENCH_SCROLL`: a timed scroll for `ec-fog-bench frames`.
    bench: Option<Bench>,
    /// Rows in hand, dragged toward a folder or a place.
    pub drag: Option<Drag>,
    /// Escape dropped the drag in hand: the pointer's travel is ignored
    /// until the button comes up (D-05 §2).
    drag_escaped: bool,
    /// The sidebar place under the pointer.
    pub place_hover: Option<usize>,
    /// `--pick`: this window is a portal file picker (ADR 0100). Opening a
    /// file confirms it instead of launching a handler; see [`App::pick_open`].
    pub pick: Option<PickRequest>,
    /// Picker mode's bar: name, filter, choices. `Some` with `pick`.
    pub pickui: Option<Ui>,
    /// The toolbar's pointer.
    pub tool: Tool,
    /// The search field under the pointer.
    pub search_hover: bool,
    /// The last search id handed out; ids are unique across tabs, so a stale
    /// reply can never be taken for a live search.
    pub search_seq: u64,
    /// The row or place the last right press landed on, until its position
    /// arrives as [`Message::ContextAt`].
    ctx_target: Option<CtxTarget>,
    /// Where a menu last opened, for the menu key (the keyboard has no pointer).
    ctx_last: Option<(i32, i32)>,
    /// Empty trash was asked: the trash's listing will confirm it.
    empty_trash: bool,
    /// The last Quick Look request id handed out. Ids are unique for the
    /// window's life, so a late reply is never taken for the current one.
    quick_seq: u64,
}

/// A drag of rows: what they are, and what the ghost says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drag {
    pub paths: Vec<Vec<u8>>,
    /// The first row's name, and whether it is a folder.
    pub name: String,
    pub dir: bool,
}

/// Where a drag would land if released now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropAt {
    Place(usize),
    Row(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fogd {
    Connecting,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Places,
    /// The job tray.
    Jobs,
    /// The search field in the toolbar: its text is the live filter.
    Search,
}

/// What floats over the list and takes the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    None,
    Path(PathEdit),
    Palette(Palette),
    /// Renaming a row, or naming a new folder or file.
    Name(NameEntry),
    /// The permanent-delete confirmation.
    Confirm(Confirm),
    /// A floating list anchored under a toolbar button: the history, from
    /// Back or Forward. Esc or a click outside closes it.
    Menu {
        from: Action,
        entries: Vec<Entry<Via>>,
    },
    /// The right-click menu, or the menu key's: anchored at a point, with a
    /// keyboard cursor and an optional submenu (FOG §UI and navigation).
    Context(ContextMenu),
    /// "Choose another app": the installed applications, filtered by typing.
    Apps(AppsSheet),
    /// Quick Look: the cursor's file, floating over the window. Space or Esc
    /// closes it; the cursor moves under it (FOG §Performance model).
    Preview(Quick),
}

/// What a right press landed on: the row or the sidebar place, for the menu
/// that [`Message::ContextAt`] opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtxTarget {
    Row(usize),
    Place(usize),
    /// A drive row, by its index in [`DriveBook::list`].
    Drive(usize),
}

/// The toolbar's pointer: the button under it, and a press still held down.
/// A press that is held past [`theme::motion::HOLD`] opens the history list
/// and is not a click; one released before that runs the button.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tool {
    pub hover: Option<Action>,
    pub held: Option<(Action, Instant)>,
}

/// A tray button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobCtl {
    /// Pause if running, resume if paused.
    Pause,
    Cancel,
    Dismiss,
}

#[derive(Debug, Clone)]
pub enum Message {
    Key(keyboard::Event),
    Conn(conn::Event),
    /// The window was resized, to this size.
    Resized(iced::Size),
    /// The active tab is shown in this layout (the toolbar's switch).
    SetView(ViewMode),
    /// The grid holds this many columns; the widget reports changes.
    Columns(usize),
    /// The grid scrolled: its visible band, in content pixels.
    GridScrolled {
        top: f32,
        height: f32,
    },
    /// The thumbnail debounce of this generation ran out.
    ThumbsDue(u64),
    /// A cached thumbnail was decoded off the UI thread (`None`: it failed).
    ThumbDecoded {
        path: Vec<u8>,
        pixels: Option<(iced::widget::image::Handle, usize)>,
    },
    Script,
    /// A row was pressed.
    Row(usize),
    /// A row was double-clicked.
    OpenRow(usize),
    /// A gesture on the list's ground: a box selection, or a click on empty
    /// space or on a row's metadata.
    Band(Gesture),
    /// A breadcrumb or place: go there.
    Go(Vec<u8>),
    Header(SortKey),
    Tab(usize),
    /// A palette row was clicked.
    Run(Item),
    /// A click outside the overlay.
    Dismiss,
    Paste(Option<String>),
    /// A custom action was spawned, or could not be.
    Ran(String, Result<(), String>),
    /// The Wayland clipboard, read for a file paste.
    ClipRead(Option<String>),
    /// Clears finished jobs and refreshes ETAs while the tray is shown.
    Tick(Instant),
    /// The undo bar's Undo button was pressed.
    UndoNow,
    /// The pointer entered (`true`) or left the undo bar: its countdown pauses.
    UndoHover(bool),
    Job(JobId, JobCtl),
    /// A conflict dialog button.
    Resolve(Resolution),
    ApplyAll,
    /// The delete confirmation's buttons: `true` deletes.
    Confirm(bool),
    /// A clickable hint that runs an action (the trash bar).
    Act(Action),
    /// A frame is being drawn: step the springs.
    Frame(Instant),
    /// The window was opened: attach its glass (ec-ui's `glass`).
    GlassWindow(window::Id),
    /// The attach answered (the compositor took the window's glass or not;
    /// the panes check `ec_ui::glass::available` for themselves).
    GlassReady,
    /// The live theme changed, or the compositor's glass capability did:
    /// the desktop's values are read again.
    ThemeChanged,
    GlassCapability,
    /// The pointer entered a row, or left row `usize`.
    Hover(usize),
    Unhover(usize),
    /// Row `usize` is being dragged: the first of these starts the drag.
    Lift(usize),
    /// The drag's button came up.
    Release,
    /// The button went down again during a drag: its release was lost.
    DragLost,
    /// The pointer entered a place, or left place `usize`.
    PlaceHover(usize),
    PlaceUnhover(usize),
    /// Picker bar: the accept button.
    PickAccept,
    PickCancel,
    /// Open or close a dropdown.
    PickMenu(Of),
    /// A dropdown row was chosen.
    PickSet(Of, usize),
    /// A checkbox choice.
    PickToggle(usize),
    /// The name field was clicked.
    PickName,
    /// The overwrite question's buttons: `true` replaces.
    PickReplace(bool),
    /// The pointer entered or left a toolbar button.
    ToolEnter(Action),
    ToolExit(Action),
    /// A toolbar button was pressed, or released over.
    ToolDown(Action),
    ToolUp(Action),
    /// The history list opens from a toolbar button: right-click, or a hold.
    ToolMenu(Action),
    /// A tick while a toolbar button is held, to see whether it is a hold.
    Hold(Instant),
    /// A row of the history list was chosen.
    HistoryJump(Via),
    /// A row or a sidebar place was right-pressed. Its position comes next, as
    /// [`Message::ContextAt`]; the two are published in that order.
    ContextTarget(CtxTarget),
    /// A right press over the listing (`sidebar` false) or the places column,
    /// at window coordinates: opens the menu for the target before it, if any.
    ContextAt {
        at: Point,
        sidebar: bool,
    },
    /// A context menu row was chosen, by its path (see [`context::node_at`]).
    ContextPick(Vec<usize>),
    /// The Wayland clipboard, read to say whether Paste is enabled.
    ContextClip(Option<String>),
    /// A row of the "Choose another app" sheet was chosen.
    AppsPick(usize),
    /// The search field's "search below" hint was pressed.
    SearchBelow,
    /// The cached PNG of a Quick Look request, read in the background; `None`
    /// when the read failed.
    QuickBytes {
        id: u64,
        bytes: Option<Vec<u8>>,
    },
    /// The pointer entered or left the search field.
    SearchHover(bool),
    /// A drive row was pressed: open it, mounting it first if it is not mounted.
    DriveOpen(String),
    /// A drive's mount, unmount or eject was asked for (its eject cell or menu).
    DriveRun(String, DriveOp),
    /// The pointer entered or left a drive row.
    DriveHover(String),
    DriveUnhover(String),
}

const SCRIPT_TICK: Duration = Duration::from_millis(900);
/// Tray refresh while jobs are shown.
const TRAY_TICK: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
struct Scripted {
    key: Key,
    mods: Modifiers,
    text: Option<String>,
}

/// `FOG_UI_SCRIPT="j j l . ctrl+p s i z e Enter"`: space-separated keys. One
/// character is that key; `Enter`, `Backspace`, `Tab`, `Esc`, `Space`,
/// `Up`, `Down` are named keys; `ctrl+`, `alt+`, `shift+` prefix modifiers;
/// `.` waits a tick. Debug builds only.
fn script() -> VecDeque<Scripted> {
    if !cfg!(debug_assertions) {
        return VecDeque::new();
    }
    let raw = std::env::var("FOG_UI_SCRIPT").unwrap_or_default();
    raw.split_whitespace().filter_map(scripted).collect()
}

fn scripted(tok: &str) -> Option<Scripted> {
    let mut mods = Modifiers::empty();
    let mut rest = tok;
    while let Some((m, r)) = rest.split_once('+').filter(|(_, r)| !r.is_empty()) {
        mods |= match m {
            "ctrl" => Modifiers::CTRL,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            _ => break,
        };
        rest = r;
    }
    let (key, text) = match rest {
        "." => return None,
        "Enter" => (Key::Named(Named::Enter), None),
        "Backspace" => (Key::Named(Named::Backspace), None),
        "Tab" => (Key::Named(Named::Tab), None),
        "Esc" => (Key::Named(Named::Escape), None),
        "Space" => (Key::Named(Named::Space), Some(" ".to_owned())),
        "Up" => (Key::Named(Named::ArrowUp), None),
        "Down" => (Key::Named(Named::ArrowDown), None),
        "Left" => (Key::Named(Named::ArrowLeft), None),
        "Right" => (Key::Named(Named::ArrowRight), None),
        "Delete" => (Key::Named(Named::Delete), None),
        "F2" => (Key::Named(Named::F2), None),
        "F10" => (Key::Named(Named::F10), None),
        "Menu" => (Key::Named(Named::ContextMenu), None),
        t => (Key::Character(t.into()), Some(t.to_owned())),
    };
    Some(Scripted { key, mods, text })
}

impl App {
    pub fn new(path: Vec<u8>, config: Config, tz: TimeZone, home: Vec<u8>) -> Self {
        let mut first = Browser::new(path);
        first.show_hidden = config.view.show_hidden;
        first.view = config.view.default;
        Self {
            tabs: Tabs::new(first),
            keys: config.keys,
            actions: config.actions,
            places: Vec::new(),
            drives: DriveBook::default(),
            drive_hover: None,
            room_w: size::WINDOW_W,
            room_h: size::WINDOW_H,
            thumbs: Thumbs::new(),
            grid_cols: 1,
            focus: Focus::List,
            place_sel: 0,
            sidebar: true,
            overlay: Overlay::None,
            tz,
            home,
            link: None,
            fogd: Fogd::Connecting,
            mods: Modifiers::empty(),
            script: script(),
            clip: None,
            pasted_cut: None,
            tray: Tray::default(),
            undo_bar: UndoBar::default(),
            conflicts: Vec::new(),
            trash: HashMap::new(),
            motion: Motion::new(true),
            bench: Bench::from_env(),
            drag: None,
            drag_escaped: false,
            place_hover: None,
            pick: None,
            pickui: None,
            tool: Tool::default(),
            search_hover: false,
            search_seq: 0,
            ctx_target: None,
            ctx_last: None,
            empty_trash: false,
            quick_seq: 0,
        }
    }

    /// Where the drag in hand would land now: the place under the pointer,
    /// else the folder row under it. Never one of the dragged items, nor a
    /// folder inside one of them, nor the folder they are already in.
    pub fn drop_at(&self) -> Option<DropAt> {
        let d = self.drag.as_ref()?;
        let ok = |dest: &[u8]| {
            dest != self.tabs.active().path.as_slice()
                && !d.paths.iter().any(|p| {
                    dest == p.as_slice()
                        || (dest.starts_with(p) && dest.get(p.len()) == Some(&b'/'))
                })
        };
        if let Some(i) = self.place_hover {
            let p = self.places.get(i)?;
            return (!matches!(p.kind, PlaceKind::Trash | PlaceKind::Recent) && ok(&p.path))
                .then_some(DropAt::Place(i));
        }
        let i = self.motion.hovered?;
        let b = self.tabs.active();
        let e = b.row(i).filter(|e| e.kind == Kind::Dir)?;
        ok(&join(&b.path, &e.name)).then_some(DropAt::Row(i))
    }

    /// The folder a [`DropAt`] names.
    fn drop_dest(&self, at: &DropAt) -> Option<Vec<u8>> {
        match at {
            DropAt::Place(i) => self.places.get(*i).map(|p| p.path.clone()),
            DropAt::Row(i) => {
                let b = self.tabs.active();
                b.row(*i).map(|e| join(&b.path, &e.name))
            }
        }
    }

    /// Row `i` is dragged: the first call picks up the selection if the row
    /// is in it, else the row alone, selecting it.
    /// Become a portal file picker for `req` (ADR 0100): the bar's state, the
    /// listing narrowed to the filter and the mode's kind of row.
    pub fn start_pick(&mut self, req: PickRequest) {
        let ui = Ui::new(&req);
        let globs = ui.globs(&req);
        let _ = self.tabs.active_mut().set_mask(globs, req.mode.folders());
        self.pickui = Some(ui);
        self.pick = Some(req);
    }

    /// The name field or a dropdown has the keyboard: no list cursor is
    /// the gold one.
    pub fn pick_typing(&self) -> bool {
        self.pickui
            .as_ref()
            .is_some_and(|u| u.typing || u.menu.is_some() || u.replace.is_some())
    }

    fn lift(&mut self, i: usize) {
        if self.pick.is_some() {
            // A picker moves nothing.
            return;
        }
        if self.drag.is_some() || self.drag_escaped {
            return;
        }
        let b = self.tabs.active_mut();
        if !b.is_marked(i) {
            b.click(i, Click::Only);
        }
        let paths = b.targets();
        let Some(first) = b.row(i) else {
            return;
        };
        let mut name = first.display().into_owned();
        if paths.len() > 1 {
            name.push_str(&format!(" +{}", paths.len() - 1));
        }
        self.overlay = Overlay::None;
        self.focus = Focus::List;
        self.drag = Some(Drag {
            paths,
            name,
            dir: first.kind == Kind::Dir,
        });
    }

    /// The button came up: a drag over a target becomes a job there, a
    /// move, or a copy with Ctrl held (D-05 §2; FOG §File operations: every
    /// mutation is a job).
    fn release(&mut self) {
        self.drag_escaped = false;
        let at = self.drop_at();
        let Some(d) = self.drag.take() else {
            return;
        };
        let Some(dest) = at.and_then(|a| self.drop_dest(&a)) else {
            return;
        };
        let op = if self.mods.control() {
            ClipOp::Copy
        } else {
            ClipOp::Cut
        };
        let clip = Clip { op, paths: d.paths };
        if let Some(job) = clip.job(dest) {
            self.submit(job);
        }
    }

    /// The Trash place's folder (`…/Trash/files`), once places are known.
    pub fn trash_dir(&self) -> Option<&[u8]> {
        self.places
            .iter()
            .find(|p| p.kind == PlaceKind::Trash)
            .map(|p| p.path.as_slice())
    }

    /// Whether the active tab shows the trash.
    pub fn in_trash(&self) -> bool {
        self.trash_dir() == Some(self.tabs.active().path.as_slice())
    }

    /// fog.kdl or abyss.kdl changed under a running window (`ec-fogd` pushed
    /// the text it accepted and the shortcuts): take the bindings, custom
    /// actions and `appearance` at once. Parsing is CPU only; the files were
    /// read by `ec-fogd`.
    pub fn reconfigure(&mut self, text: &str, keys: &ec_fog_config::KeyPairs) {
        let c = match ec_fog_config::parse_with(text, keys) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("ec-fog-ui: reloaded {e}; keeping the current config");
                return;
            }
        };
        for w in &c.warnings {
            eprintln!("ec-fog-ui: {w}");
        }
        self.keys = c.keys;
        self.actions = c.actions;
        theme::set_appearance(c.appearance);
    }

    /// Hand `spec` to the tray, which sends it when nothing is in flight.
    fn submit(&mut self, spec: JobSpec) {
        // A new operation makes the offer to undo the last one stale.
        self.undo_bar.clear_offer();
        if let Some(req) = self.tray.submit(spec) {
            self.request(req);
        }
    }

    /// A drive operation: a job in the tray. It is not an undoable change, so
    /// the undo offer stays.
    fn submit_drive(&mut self, id: &str, op: DriveOp) {
        let spec = JobSpec::Drive {
            id: id.to_owned(),
            op,
        };
        if let Some(req) = self.tray.submit(spec) {
            self.request(req);
        }
    }

    /// Undo the journal's newest entry: the bar's button and the key.
    fn undo(&mut self) {
        let req = self.tray.undo();
        self.undo_bar.clear_offer();
        self.request(req);
    }

    fn notify(&mut self, n: Notice) {
        self.tabs.active_mut().notice = Some(n);
    }

    /// Carry out what the tray made of a reply.
    fn on_tray(&mut self, ev: TrayEvent) {
        match ev {
            TrayEvent::None => {}
            TrayEvent::Send(req) => self.request(req),
            TrayEvent::Conflict { id, src, dest } => {
                self.conflicts.retain(|c| c.id != id);
                let c = Conflict::new(id, src, dest);
                for req in c.stats() {
                    self.request(req);
                }
                self.conflicts.push(c);
            }
            TrayEvent::Journaled => self.undo_bar.clear_offer(),
            TrayEvent::Ended(job) => {
                self.conflicts.retain(|c| c.id != job.id);
                self.undo_bar.on_ended(&job, Instant::now());
                // An undone paste of a cut put the files back: that cut
                // can be pasted again.
                if job.kind == JobKind::Undo
                    && job.undoes == Some(JobKind::Move)
                    && job.status == JobStatus::Done
                    && self
                        .pasted_cut
                        .as_ref()
                        .is_some_and(|p| p.first() == Some(&job.subject))
                {
                    self.pasted_cut = None;
                }
                // The undo bar says what our operations did; the status line
                // keeps the one thing it does not: nothing changed.
                let n = match (&job.status, job.kind) {
                    (_, JobKind::Other | JobKind::Undo) => None,
                    (JobStatus::Failed { .. }, _) => None,
                    (_, k) if job.skipped_all() => Some(Notice::Skipped(k)),
                    _ => None,
                };
                if let Some(n) = n {
                    self.notify(n);
                }
                if self.in_trash() {
                    self.request(Request::ListTrash);
                }
            }
            TrayEvent::Undone { ok, reason, of } => {
                self.undo_bar
                    .on_undone(of.as_ref(), ok, reason.as_deref(), Instant::now());
            }
        }
    }

    /// Answer the shown conflict.
    fn resolve(&mut self, choice: Resolution) {
        let Some(req) = self.conflicts.first().and_then(|c| c.resolve(choice)) else {
            return;
        };
        self.conflicts.remove(0);
        self.request(req);
    }

    fn job_ctl(&mut self, id: JobId, ctl: JobCtl) {
        let req = match ctl {
            JobCtl::Pause => self.tray.toggle_pause(id),
            JobCtl::Cancel => self.tray.cancel(id),
            JobCtl::Dismiss => {
                self.tray.dismiss(id);
                None
            }
        };
        if let Some(req) = req {
            self.request(req);
        }
        if self.tray.jobs.is_empty() && self.focus == Focus::Jobs {
            self.focus = Focus::List;
        }
    }

    /// Ask to delete the picked rows permanently. In the trash they are
    /// named by where they came from.
    fn confirm_delete(&mut self) {
        let paths = self.tabs.active().targets();
        if paths.is_empty() {
            return;
        }
        let names = paths
            .iter()
            .map(|p| {
                let orig = self.trash.get(p).map(|t| t.original_path.as_slice());
                crate::view::basename(orig.unwrap_or(p))
            })
            .collect();
        self.overlay = Overlay::Confirm(Confirm::new(paths, names));
    }

    /// Paste `clip` into the active folder. A cut is pasted once; a cut
    /// into the folder it is already in is no paste at all.
    fn paste(&mut self, clip: Clip) {
        let dest = self.tabs.active().path.clone();
        let Some(job) = clip.job(dest) else {
            self.notify(Notice::Hint("already in this folder"));
            return;
        };
        self.submit(job);
        if clip.op == ClipOp::Cut {
            self.clip = None;
            self.pasted_cut = Some(clip.paths);
        }
    }

    /// A new Quick Look request id.
    fn next_quick_id(&mut self) -> u64 {
        self.quick_seq += 1;
        self.quick_seq
    }

    fn request(&mut self, req: Request) {
        if let Some(link) = &self.link {
            if link.send(req).is_err() {
                self.link = None;
            }
        }
        // Offline: every tab's target is re-requested when the link comes
        // up, and a new connection holds no subscriptions.
    }

    /// Carry out tab `tab`'s effect. Scrolling only ever touches the active
    /// tab: the list widget is shared.
    fn apply(&mut self, tab: usize, fx: Effect) -> Task<Message> {
        let active = tab == self.tabs.index();
        match fx {
            Effect::None => Task::none(),
            Effect::Reveal(i) if active => {
                let (row, h) = self.reveal_at(i);
                scroll_into_view(list_id(), row, h)
            }
            Effect::Entered(i) => {
                if let Some(b) = self.tabs.get(tab) {
                    let path = b.path.clone();
                    if Some(path.as_slice()) == self.trash_dir() {
                        self.request(Request::ListTrash);
                    }
                    self.request(Request::FsInfo { path });
                }
                if active {
                    // A new folder starts its thumbnails from the top.
                    if let Some(req) = self.thumbs.folder_changed() {
                        self.request(req);
                    }
                    rescroll(self, i).chain(self.thumbs_later())
                } else {
                    Task::none()
                }
            }
            Effect::Reveal(_) => Task::none(),
            Effect::List(path) => {
                self.request(Request::Subscribe { path });
                Task::none()
            }
            Effect::Unsubscribe(dir) => {
                self.request(Request::Unsubscribe { dir });
                Task::none()
            }
            Effect::Open(path) if self.pick.is_some() => {
                self.pick_open(tab, path);
                Task::none()
            }
            Effect::Open(path) => {
                self.request(Request::Open { path, app: None });
                Task::none()
            }
            Effect::SetSort(dir, sort) => {
                self.request(Request::SetSort { dir, sort });
                Task::none()
            }
            Effect::Search {
                id,
                root,
                query,
                show_hidden,
            } => {
                self.request(Request::Search {
                    id,
                    root,
                    query,
                    show_hidden,
                });
                Task::none()
            }
            Effect::CancelSearch(id) => {
                self.request(Request::CancelSearch { id });
                Task::none()
            }
            Effect::Many(fxs) => Task::batch(fxs.into_iter().map(|fx| self.apply(tab, fx))),
        }
    }

    /// Picker mode: the user opened file `path` in tab `tab`. In the file
    /// modes that confirms the pick (in open-multiple, the marked files if
    /// `path` is among them, else `path` alone); in save it names the file
    /// to write over; nothing is ever launched. The folder modes confirm
    /// through the bar's accept action, [`App::pick_accept`].
    fn pick_open(&mut self, tab: usize, path: Vec<u8>) {
        let (Some(req), Some(ui)) = (&self.pick, &mut self.pickui) else {
            return;
        };
        let Some(b) = self.tabs.get(tab) else {
            return;
        };
        let paths = match req.mode {
            PickMode::Open => vec![path],
            PickMode::OpenMultiple => {
                let marked: Vec<Vec<u8>> = b
                    .picked()
                    .iter()
                    .filter(|e| e.kind != Kind::Dir)
                    .map(|e| join(&b.path, &e.name))
                    .collect();
                if marked.contains(&path) {
                    marked
                } else {
                    vec![path]
                }
            }
            PickMode::Save => {
                ui.name = crate::edit::LineEdit::new(crate::view::basename(&path));
                ui.typing = true;
                ui.replace = None;
                return;
            }
            PickMode::Directory | PickMode::DirectoryMultiple | PickMode::SaveFiles => return,
        };
        // Returns only on a refusal; a confirmed pick exits the process.
        let notice = match pick::confirm(req, &ui.answer_of(paths)) {
            Err(r) => Notice::Hint(r.hint()),
            Ok(never) => match never {},
        };
        if let Some(b) = self.tabs.iter_mut().nth(tab) {
            b.opening = None;
            b.notice = Some(notice);
        }
    }

    /// The bar's accept button (or Ctrl+Enter). In save, a name that is
    /// already a file asks first; `replace` is the answer to that question.
    pub fn pick_accept(&mut self, replace: bool) {
        let (Some(req), Some(ui)) = (&self.pick, &mut self.pickui) else {
            return;
        };
        let b = self.tabs.active();
        ui.hint = None;
        if req.mode.named() && !replace {
            if ui.is_folder(b) {
                ui.hint = Some("a folder has that name");
                return;
            }
            if ui.exists(b) {
                ui.replace = ui.paths(req, b).ok().and_then(|p| p.into_iter().next());
                ui.menu = None;
                return;
            }
        }
        match ui.answer(req, b) {
            // Returns only on a refusal; a confirmed pick exits the process.
            Ok(a) => {
                let Err(r) = pick::confirm(req, &a);
                ui.hint = Some(r.hint());
            }
            Err(r) => ui.hint = Some(r.hint()),
        }
        ui.replace = None;
    }

    /// Row `i` of the shown folder was clicked: it is now a choice; in save
    /// a file's name fills the name field.
    fn pick_row(&mut self, i: usize) {
        let (Some(req), Some(ui)) = (&self.pick, &mut self.pickui) else {
            return;
        };
        let b = self.tabs.active();
        ui.menu = None;
        ui.replace = None;
        ui.hint = None;
        ui.touched = Some(b.path.clone());
        if !req.mode.named() {
            ui.typing = false;
        } else if let Some(e) = b.row(i).filter(|e| e.kind != Kind::Dir) {
            ui.name = crate::edit::LineEdit::new(e.display().into_owned());
        }
    }

    /// Dropdown `of`, row `n`, chosen: a filter re-masks the listing.
    fn pick_set(&mut self, of: Of, n: usize) {
        let (Some(req), Some(ui)) = (&self.pick, &mut self.pickui) else {
            return;
        };
        ui.menu = None;
        ui.hint = None;
        if n < ui.options(req, of).len() && ui.set(of, n) {
            let globs = ui.globs(req);
            let _ = self.tabs.active_mut().set_mask(globs, req.mode.folders());
        }
    }

    /// The row and row height that reveal item `i` in the active tab: a list
    /// row, or the tile row the grid puts it in.
    fn reveal_at(&self, i: usize) -> (usize, f32) {
        let b = self.tabs.active();
        if b.view == ViewMode::Grid {
            (
                grid::geometry(b.len(), self.grid_cols).row_of(i),
                grid::row_h(),
            )
        } else {
            (i, size::ROW_H)
        }
    }

    /// Show the active tab in `mode` and reveal its cursor there. Leaving the
    /// grid stops its thumbnail batch.
    fn set_view(&mut self, mode: ViewMode) -> Task<Message> {
        if self.tabs.active().view == mode {
            return Task::none();
        }
        self.tabs.active_mut().view = mode;
        if mode != ViewMode::Grid {
            if let Some(req) = self.thumbs.cancel() {
                self.request(req);
            }
        }
        let reveal = if self.tabs.active().len() > 0 {
            let sel = self.tabs.active().selected;
            rescroll(self, sel)
        } else {
            Task::none()
        };
        reveal.chain(self.thumbs_later())
    }

    /// Ask for the grid's thumbnails once scrolling settles: a timer whose
    /// message carries this generation, so a newer schedule supersedes it.
    /// Nothing is scheduled outside the grid.
    fn thumbs_later(&mut self) -> Task<Message> {
        if self.tabs.active().view != ViewMode::Grid {
            return Task::none();
        }
        let gen = self.thumbs.schedule();
        Task::future(async move {
            let (tx, rx) = oneshot::channel();
            std::thread::spawn(move || {
                std::thread::sleep(thumbs::DEBOUNCE);
                let _ = tx.send(());
            });
            let _ = rx.await;
            Message::ThumbsDue(gen)
        })
    }

    fn apply_active(&mut self, fx: Effect) -> Task<Message> {
        self.apply(self.tabs.index(), fx)
    }

    /// Another tab became active: its scroll position is not kept, so show
    /// it from the top with its cursor revealed, and refresh free space.
    fn switched(&mut self) -> Task<Message> {
        let b = self.tabs.active();
        let (path, sel) = (b.path.clone(), b.selected);
        self.request(Request::FsInfo { path });
        rescroll(self, sel)
    }

    /// Ask for completion's listing if the typed folder changed.
    fn complete(&mut self) {
        if let Overlay::Path(p) = &mut self.overlay {
            if let Some(path) = p.want() {
                self.request(Request::ListDir { path });
            }
        }
    }

    fn edit_path(&mut self, text: String) {
        let cwd = self.tabs.active().path.clone();
        self.overlay = Overlay::Path(PathEdit::new(text, self.home.clone(), cwd));
        self.complete();
    }
}

/// Every row of the sidebar in drawn order (sidebar.rs). The places cursor
/// walks this list, so the keys and the drawing agree.
fn sidebar_rows(app: &App) -> Vec<(Section, Row)> {
    sidebar::rows(&app.places, app.drives.list())
}

/// Scroll the sidebar so the places cursor's row is in view.
fn reveal_sidebar(app: &App) -> Task<Message> {
    let spans = sidebar::spans(&sidebar_rows(app));
    match spans.get(app.place_sel) {
        Some(s) => ec_fog_widgets::scroll_span_into_view(sidebar_id(), s.top, s.height),
        None => Task::none(),
    }
}

/// Open drive `id`: visit its mount point, else mount it and visit it once
/// it is mounted (FOG §Filesystem backend, Mounts).
fn drive_open(app: &mut App, id: &str) -> Task<Message> {
    let Some(d) = app.drives.find(id) else {
        app.notify(Notice::Hint("that drive is no longer there"));
        return Task::none();
    };
    if let Some(mp) = d.mount_point.clone() {
        let fx = app.tabs.active_mut().go(mp);
        return app.apply_active(fx);
    }
    if app.drives.start(id, DriveOp::Mount, true) {
        app.submit_drive(id, DriveOp::Mount);
    } else {
        app.notify(Notice::Hint("the drive is busy"));
    }
    Task::none()
}

/// Mount, unmount or eject drive `id`, one operation at a time.
fn drive_run(app: &mut App, id: &str, op: DriveOp) -> Task<Message> {
    if app.drives.start(id, op, false) {
        app.submit_drive(id, op);
    } else {
        app.notify(Notice::Hint("the drive is busy"));
    }
    Task::none()
}

/// Tabs inside a mount point that went away move to Home, with a hint.
fn leave_mounts(app: &mut App, gone: &[Vec<u8>]) -> Task<Message> {
    if gone.is_empty() {
        return Task::none();
    }
    let home = app.home.clone();
    let inside: Vec<usize> = (0..app.tabs.len())
        .filter(|&i| {
            app.tabs
                .get(i)
                .is_some_and(|b| gone.iter().any(|mp| sidebar::inside(b.target(), mp)))
        })
        .collect();
    let mut tasks = Vec::new();
    for i in inside {
        if let Some(b) = app.tabs.get_mut(i) {
            b.notice = Some(Notice::Hint("the drive went away: moved to Home"));
            let fx = b.go(home.clone());
            tasks.push(app.apply(i, fx));
        }
    }
    Task::batch(tasks)
}

/// The menu's subject for drive `id` as it is now, or `None` once it is gone.
fn drive_subject(app: &App, id: &str) -> Option<Subject> {
    let d = app.drives.find(id)?;
    Some(Subject::Drive {
        id: d.id.clone(),
        mounted: d.mount_point.is_some(),
        ejectable: d.ejectable,
        busy: app.drives.busy(id).map(|b| b.op),
    })
}

/// A drive menu that is open follows the drive: its items as they are now,
/// or closed when the drive is gone.
fn refresh_drive_menu(app: &mut App) {
    let id = match &app.overlay {
        Overlay::Context(m) => match &m.spec.subject {
            Subject::Drive { id, .. } => id.clone(),
            _ => return,
        },
        _ => return,
    };
    match drive_subject(app, &id) {
        Some(s) => {
            if let Overlay::Context(m) = &mut app.overlay {
                m.spec.subject = s;
            }
            rebuild_context(app);
        }
        None => app.overlay = Overlay::None,
    }
}

/// Scroll the list to the top, then to item `i`'s row.
fn rescroll(app: &App, i: usize) -> Task<Message> {
    let (row, h) = app.reveal_at(i);
    scroll_to(list_id(), AbsoluteOffset { x: 0.0, y: 0.0 }).chain(scroll_into_view(
        list_id(),
        row,
        h,
    ))
}

/// Decodes a cached thumbnail on a thread of its own: the UI thread gets the
/// pixels back, never the file.
fn decode_thumb(path: Vec<u8>, cached: Vec<u8>) -> Task<Message> {
    Task::future(async move {
        let (tx, rx) = oneshot::channel();
        let fallback = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(thumbs::decode(cached));
        });
        match rx.await {
            Ok(pixels) => Message::ThumbDecoded { path, pixels },
            Err(_) => Message::ThumbDecoded {
                path: fallback,
                pixels: None,
            },
        }
    })
}

pub fn update(app: &mut App, message: Message) -> Task<Message> {
    let task = match message {
        Message::Frame(now) => return frame(app, now),
        Message::Hover(i) => {
            app.motion.hover(Some(i));
            return Task::none();
        }
        Message::Unhover(i) => {
            if app.motion.hovered == Some(i) {
                app.motion.hover(None);
            }
            return Task::none();
        }
        Message::PlaceHover(i) => {
            app.place_hover = Some(i);
            return Task::none();
        }
        Message::PlaceUnhover(i) => {
            if app.place_hover == Some(i) {
                app.place_hover = None;
            }
            return Task::none();
        }
        Message::Lift(i) => {
            app.lift(i);
            Task::none()
        }
        Message::Release => {
            app.release();
            Task::none()
        }
        Message::DragLost => {
            app.drag = None;
            app.drag_escaped = false;
            Task::none()
        }
        Message::GlassWindow(id) => ec_ui::glass::attach_window(id).map(|_| Message::GlassReady),
        Message::GlassReady => Task::none(),
        Message::ThemeChanged | Message::GlassCapability => {
            theme::set_desktop(theme::Desktop::read());
            Task::none()
        }
        m => {
            let asked = match &app.overlay {
                Overlay::Preview(q) if q.loading() => Some(q.id),
                _ => None,
            };
            let task = handle(app, m);
            // The sheet closed while its file was still loading: stop the
            // daemon's render. A new cursor file is a new request instead,
            // and the daemon cancels the old one itself.
            if let Some(id) = asked {
                if !matches!(app.overlay, Overlay::Preview(_)) {
                    app.request(Request::CancelPreview { id });
                }
            }
            task
        }
    };
    motion::sync(app);
    task
}

/// Step the springs, and the benchmark's scroll.
fn frame(app: &mut App, now: Instant) -> Task<Message> {
    app.motion.frame(now);
    let rows = app.tabs.active().len();
    let Some(b) = &mut app.bench else {
        return Task::none();
    };
    if rows == 0 {
        return Task::none();
    }
    if b.sheet && matches!(app.overlay, Overlay::None) {
        app.overlay = Overlay::Palette(Palette::default());
        motion::sync(app);
        return Task::none();
    }
    let Some(b) = &mut app.bench else {
        return Task::none();
    };
    match b.frame(now, rows, size::ROW_H) {
        Some(y) => scroll_to(list_id(), AbsoluteOffset { x: 0.0, y }),
        None => {
            println!("{}", b.report());
            iced::exit()
        }
    }
}

fn handle(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Conn(conn::Event::Up(link)) => {
            app.link = Some(link);
            app.fogd = Fogd::Up;
            // A preview that was waiting when the daemon went away is asked again.
            let again = match &app.overlay {
                Overlay::Preview(q) => q.resend().map(|p| (q.id, p.to_vec())),
                _ => None,
            };
            if let Some((id, path)) = again {
                app.request(Request::Preview {
                    id,
                    path,
                    max_edge: PREVIEW_EDGE_MAX,
                });
            }
            let targets: Vec<Vec<u8>> = app
                .tabs
                .iter_mut()
                .map(|b| {
                    b.reconnected();
                    b.target().to_vec()
                })
                .collect();
            for path in targets {
                app.request(Request::Subscribe { path });
            }
            app.request(Request::Places);
            app.request(Request::SubscribeDrives);
            if let Overlay::Path(p) = &mut app.overlay {
                p.forget();
            }
            app.thumbs.reconnected();
            app.complete();
            app.thumbs_later()
        }
        Message::Conn(conn::Event::Down) => {
            app.link = None;
            app.fogd = Fogd::Down;
            // A new ec-fogd numbers jobs afresh; these can no longer be asked.
            app.tray.reset();
            app.conflicts.clear();
            app.drives.forget_in_flight();
            if app.focus == Focus::Jobs {
                app.focus = Focus::List;
            }
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::PlacesList(mut places))) => {
            // Kept in drawn order, so the cursor walks what is on screen.
            places.sort_by_key(|p| sidebar::rank(p.kind));
            app.places = places;
            let n = sidebar_rows(app).len();
            app.place_sel = app.place_sel.min(n.saturating_sub(1));
            if app.in_trash() {
                app.request(Request::ListTrash);
            }
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::Drives { drives })) => {
            let gone = app.drives.replace(drives);
            let t = leave_mounts(app, &gone);
            refresh_drive_menu(app);
            let n = sidebar_rows(app).len();
            app.place_sel = app.place_sel.min(n.saturating_sub(1));
            t
        }
        Message::Conn(conn::Event::Reply(Reply::DriveDone {
            id,
            op,
            mount_point,
        })) => {
            // Where the drive was mounted, before this operation takes it away.
            let before = app.drives.find(&id).and_then(|d| d.mount_point.clone());
            let open = app.drives.done(&id, op, mount_point.as_deref());
            refresh_drive_menu(app);
            let mut t = Task::none();
            if matches!(op, DriveOp::Unmount | DriveOp::Eject) {
                if let Some(mp) = before {
                    t = leave_mounts(app, &[mp]);
                }
            }
            if let Some(path) = open {
                let fx = app.tabs.active_mut().go(path);
                t = Task::batch([t, app.apply_active(fx)]);
            }
            t
        }
        Message::Conn(conn::Event::Reply(Reply::DriveFailed { id, op, reason })) => {
            app.drives.fail(&id, op, reason);
            refresh_drive_menu(app);
            Task::none()
        }
        Message::DriveOpen(id) => drive_open(app, &id),
        Message::DriveRun(id, op) => drive_run(app, &id, op),
        Message::DriveHover(id) => {
            app.drive_hover = Some(id);
            Task::none()
        }
        Message::DriveUnhover(id) => {
            if app.drive_hover.as_deref() == Some(id.as_str()) {
                app.drive_hover = None;
            }
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::ConfigReloaded { text, keys })) => {
            app.reconfigure(&text, &keys);
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::TrashList(items))) => {
            if std::mem::take(&mut app.empty_trash) {
                if items.is_empty() {
                    app.notify(Notice::Hint("the trash is empty"));
                } else {
                    let names = items
                        .iter()
                        .map(|t| crate::view::basename(&t.original_path))
                        .collect();
                    let paths = items.iter().map(|t| t.id.clone()).collect();
                    app.overlay = Overlay::Confirm(Confirm::emptying(paths, names));
                }
            }
            app.trash = items.into_iter().map(|t| (t.id.clone(), t)).collect();
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::OpenApps { apps })) => {
            if let Overlay::Context(m) = &mut app.overlay {
                if m.spec.apps.is_none() {
                    m.spec.apps = Some(apps);
                }
            }
            rebuild_context(app);
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::InstalledApps { apps })) => {
            if let Overlay::Apps(s) = &mut app.overlay {
                if s.apps.is_none() {
                    s.apps = Some(apps);
                }
            }
            Task::none()
        }
        Message::ContextTarget(t) => {
            app.ctx_target = Some(t);
            Task::none()
        }
        Message::ContextAt { at, sidebar } => {
            let target = app.ctx_target.take();
            // A menu, a sheet or a dialog is up: the press belongs to it.
            if !matches!(app.overlay, Overlay::None) {
                return Task::none();
            }
            let at = (at.x.round() as i32, at.y.round() as i32);
            app.ctx_last = Some(at);
            match (target, sidebar) {
                (Some(CtxTarget::Place(i)), true) => match app.places.get(i).map(|p| p.kind) {
                    Some(kind) => {
                        app.place_sel = i;
                        open_menu(app, at, Subject::Place { index: i, kind }, Vec::new())
                    }
                    None => Task::none(),
                },
                (Some(CtxTarget::Drive(j)), true) => {
                    let rows = sidebar_rows(app);
                    let id = app.drives.list().get(j).map(|d| d.id.clone());
                    let (Some(id), Some(pos)) =
                        (id, rows.iter().position(|(_, r)| *r == Row::Drive(j)))
                    else {
                        return Task::none();
                    };
                    app.place_sel = pos;
                    match drive_subject(app, &id) {
                        Some(s) => open_menu(app, at, s, Vec::new()),
                        None => Task::none(),
                    }
                }
                (Some(CtxTarget::Row(i)), false) => {
                    if app.pick.is_some() {
                        // A picker's file offers no menu; its row is the pick.
                        return Task::none();
                    }
                    app.focus = Focus::List;
                    let b = app.tabs.active_mut();
                    // A row inside the selection keeps it; any other row is
                    // selected first (the menu is about what was pressed).
                    if !b.is_marked(i) {
                        b.click(i, Click::Only);
                    }
                    let paths = b.targets();
                    let subject = selection_subject(app.tabs.active());
                    open_menu(app, at, subject, paths)
                }
                (None, false) => open_menu(app, at, Subject::Space, Vec::new()),
                _ => Task::none(),
            }
        }
        Message::ContextPick(path) => context_pick(app, path),
        Message::ContextClip(text) => {
            let ok = app.clip.is_some() || text.as_deref().and_then(Clip::parse).is_some();
            if let Overlay::Context(m) = &mut app.overlay {
                m.spec.can_paste = ok;
            }
            rebuild_context(app);
            Task::none()
        }
        Message::AppsPick(i) => {
            let choice = match &app.overlay {
                Overlay::Apps(s) => s.choose(i),
                _ => None,
            };
            open_with_choice(app, choice)
        }
        Message::Conn(conn::Event::Reply(Reply::Preview {
            id,
            path,
            size,
            mtime_ns,
            content,
        })) => quick_reply(app, id, &path, size, mtime_ns, content),
        Message::Conn(conn::Event::Reply(Reply::PreviewFailed { id, path, reason })) => {
            if let Overlay::Preview(q) = &mut app.overlay {
                q.on_failed(id, &path, reason);
            }
            Task::none()
        }
        Message::QuickBytes { id, bytes } => {
            if let Overlay::Preview(q) = &mut app.overlay {
                q.on_bytes(id, bytes);
            }
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::Thumbnail { id, path, cached })) => {
            match app.thumbs.on_thumbnail(id, path, cached) {
                Some(ThumbRead::Decode { path, cached }) => decode_thumb(path, cached),
                None => Task::none(),
            }
        }
        Message::Conn(conn::Event::Reply(Reply::ThumbnailFailed { id, path, .. })) => {
            app.thumbs.on_failed(id, path);
            Task::none()
        }
        Message::Conn(conn::Event::Reply(Reply::ThumbnailsDone { id, .. })) => {
            app.thumbs.on_done(id);
            Task::none()
        }
        Message::Conn(conn::Event::Reply(r)) => {
            let ev = app.tray.on_reply(&r, Instant::now());
            app.on_tray(ev);
            if let Reply::Stat(st) = &r {
                for c in &mut app.conflicts {
                    c.on_stat(st);
                }
            }
            // The trash folder changed: its items' origins may have too.
            let trash_diff = matches!(&r, Reply::DirDiff { dir, .. }
                if app.in_trash() && app.tabs.active().dir == Some(*dir));
            if let Overlay::Path(p) = &mut app.overlay {
                p.on_reply(&r);
            }
            let listing = matches!(&r, Reply::DirSnapshot { .. } | Reply::DirDiff { .. });
            let fxs = app.tabs.on_reply(r);
            if trash_diff {
                app.request(Request::ListTrash);
            }
            let later = if listing {
                app.thumbs_later()
            } else {
                Task::none()
            };
            Task::batch(fxs.into_iter().map(|(t, fx)| app.apply(t, fx))).chain(later)
        }
        Message::Key(keyboard::Event::ModifiersChanged(m)) => {
            app.mods = m;
            Task::none()
        }
        Message::Key(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            text,
            ..
        }) => on_key(app, &key, &modified_key, text.as_deref(), modifiers),
        Message::Key(_) => Task::none(),
        // A shrinking window can leave the selection below the fold.
        Message::Resized(size) => {
            app.room_w = size.width;
            app.room_h = size.height;
            let reveal = if app.tabs.active().len() > 0 {
                let sel = app.tabs.active().selected;
                app.apply_active(Effect::Reveal(sel))
            } else {
                Task::none()
            };
            reveal.chain(app.thumbs_later())
        }
        Message::SetView(mode) => app.set_view(mode),
        Message::Columns(n) => {
            app.grid_cols = n.max(1);
            let reveal = if app.tabs.active().view == ViewMode::Grid && app.tabs.active().len() > 0
            {
                let sel = app.tabs.active().selected;
                app.apply_active(Effect::Reveal(sel))
            } else {
                Task::none()
            };
            reveal.chain(app.thumbs_later())
        }
        Message::GridScrolled { top, height } => {
            app.thumbs.set_viewport(top, height);
            app.thumbs_later()
        }
        Message::ThumbsDue(gen) => {
            let req = {
                let b = app.tabs.active();
                if b.view != ViewMode::Grid {
                    None
                } else {
                    let geo = grid::geometry(b.len(), app.grid_cols);
                    app.thumbs.due(gen, &geo, |i| grid::thumb_path(b, i))
                }
            };
            if let Some(req) = req {
                app.request(req);
            }
            Task::none()
        }
        Message::ThumbDecoded { path, pixels } => {
            app.thumbs.decoded(path, pixels);
            Task::none()
        }
        Message::Script => match app.script.pop_front() {
            Some(s) => on_key(app, &s.key, &s.key, s.text.as_deref(), s.mods),
            None => Task::none(),
        },
        Message::Band(g) => band(app, g),
        Message::Row(i) => {
            app.overlay = Overlay::None;
            app.focus = Focus::List;
            let how = if app.mods.control() {
                Click::Toggle
            } else if app.mods.shift() {
                Click::Extend
            } else {
                Click::Only
            };
            app.tabs.active_mut().click(i, how);
            app.pick_row(i);
            Task::none()
        }
        Message::OpenRow(i) => {
            let b = app.tabs.active_mut();
            b.click(i, Click::Only);
            let fx = b.open();
            app.apply_active(fx)
        }
        Message::Go(path) => {
            app.overlay = Overlay::None;
            let fx = app.tabs.active_mut().go(path);
            app.apply_active(fx)
        }
        Message::Header(key) => {
            let fx = app.tabs.active_mut().sort_by(key);
            app.apply_active(fx)
        }
        Message::Tab(i) => {
            app.tabs.select(i);
            app.switched()
        }
        Message::Run(item) => {
            app.overlay = Overlay::None;
            run_item(app, item)
        }
        Message::Dismiss => {
            app.overlay = Overlay::None;
            Task::none()
        }
        Message::ToolEnter(a) => {
            app.tool.hover = Some(a);
            Task::none()
        }
        Message::ToolExit(a) => {
            if app.tool.hover == Some(a) {
                app.tool.hover = None;
            }
            if app.tool.held.is_some_and(|(h, _)| h == a) {
                app.tool.held = None;
            }
            Task::none()
        }
        Message::ToolDown(a) => {
            // Only Back and Forward hold: their list is worth a press.
            if matches!(a, Action::Back | Action::Forward) && tool_enabled(app, a) {
                app.tool.held = Some((a, Instant::now()));
            }
            Task::none()
        }
        Message::ToolUp(a) => match app.tool.held {
            Some((h, _)) if h == a => {
                app.tool.held = None;
                if tool_enabled(app, a) {
                    run_action(app, a)
                } else {
                    Task::none()
                }
            }
            // A held press that already opened its list was not a click.
            _ if matches!(a, Action::Parent | Action::NewFolder) => {
                if tool_enabled(app, a) {
                    run_action(app, a)
                } else {
                    Task::none()
                }
            }
            _ => Task::none(),
        },
        Message::ToolMenu(a) => {
            app.tool.held = None;
            if matches!(a, Action::Back | Action::Forward) && tool_enabled(app, a) {
                open_history(app, a);
            }
            Task::none()
        }
        Message::Hold(now) => {
            if let Some((a, since)) = app.tool.held {
                if now.duration_since(since) >= theme::motion::HOLD {
                    app.tool.held = None;
                    open_history(app, a);
                }
            }
            Task::none()
        }
        Message::HistoryJump(via) => {
            app.overlay = Overlay::None;
            let b = app.tabs.active_mut();
            let fx = match via {
                Via::Back(n) => b.back_by(n),
                Via::Forward(n) => b.forward_by(n),
                Via::New => Effect::None,
            };
            app.apply_active(fx)
        }
        Message::Paste(Some(s)) => {
            let line: String = s.lines().next().unwrap_or_default().to_owned();
            match &mut app.overlay {
                Overlay::Path(p) => {
                    p.edit(Edit::Insert(line));
                    app.complete();
                }
                Overlay::Palette(p) => p.edit(Edit::Insert(line)),
                Overlay::Name(n) => n.edit(Edit::Insert(line)),
                Overlay::None => {
                    if let Some(u) = app.pickui.as_mut().filter(|u| u.typing) {
                        u.name.apply(Edit::Insert(line));
                    }
                }
                Overlay::Apps(s) => s.edit(Edit::Insert(line)),
                Overlay::Confirm(_) | Overlay::Menu { .. } | Overlay::Context(_) => {}
                Overlay::Preview(_) => {}
            }
            Task::none()
        }
        Message::Paste(None) => Task::none(),
        Message::Ran(name, res) => {
            app.tabs.active_mut().notice = Some(match res {
                Ok(()) => Notice::Ran(name),
                Err(e) => Notice::RunFailed(name, e),
            });
            Task::none()
        }
        Message::ClipRead(text) => {
            match text.as_deref().and_then(Clip::parse) {
                Some(clip) if app.pasted_cut.as_ref() == Some(&clip.paths) => {
                    app.notify(Notice::Hint("that cut was already pasted"));
                }
                Some(clip) => app.paste(clip),
                None => app.notify(Notice::NothingToPaste),
            }
            Task::none()
        }
        Message::Tick(now) => {
            app.tray.tick(now);
            app.undo_bar.tick(now);
            if app.tray.jobs.is_empty() && app.focus == Focus::Jobs {
                app.focus = Focus::List;
            }
            Task::none()
        }
        Message::UndoNow => {
            app.undo();
            Task::none()
        }
        Message::UndoHover(on) => {
            app.undo_bar.set_hover(on);
            Task::none()
        }
        Message::Job(id, ctl) => {
            app.job_ctl(id, ctl);
            Task::none()
        }
        Message::Resolve(choice) => {
            app.resolve(choice);
            Task::none()
        }
        Message::ApplyAll => {
            if let Some(c) = app.conflicts.first_mut() {
                c.apply_all = !c.apply_all;
            }
            Task::none()
        }
        Message::Confirm(delete) => {
            if let Overlay::Confirm(c) = std::mem::replace(&mut app.overlay, Overlay::None) {
                if delete {
                    app.submit(c.job());
                }
            }
            Task::none()
        }
        Message::Act(a) => {
            app.overlay = Overlay::None;
            run_action(app, a)
        }
        Message::SearchBelow => search_below(app),
        Message::SearchHover(on) => {
            app.search_hover = on;
            Task::none()
        }
        Message::PickAccept => {
            app.pick_accept(false);
            Task::none()
        }
        Message::PickCancel => pick::cancel(),
        Message::PickMenu(of) => {
            if let Some(u) = &mut app.pickui {
                u.hint = None;
                u.replace = None;
                u.menu = match u.menu {
                    Some(m) if m.of == of => None,
                    _ => Some(picker::Menu {
                        of,
                        at: u.current(of),
                    }),
                };
            }
            Task::none()
        }
        Message::PickSet(of, n) => {
            app.pick_set(of, n);
            Task::none()
        }
        Message::PickToggle(i) => {
            if let Some(u) = &mut app.pickui {
                u.toggle(i);
            }
            Task::none()
        }
        Message::PickName => {
            if let Some(u) = &mut app.pickui {
                u.typing = true;
                u.menu = None;
            }
            Task::none()
        }
        Message::PickReplace(yes) => {
            if yes {
                app.pick_accept(true);
            } else if let Some(u) = &mut app.pickui {
                u.replace = None;
            }
            Task::none()
        }
        // Handled in `update`.
        Message::Frame(_)
        | Message::GlassWindow(_)
        | Message::GlassReady
        | Message::ThemeChanged
        | Message::GlassCapability
        | Message::Hover(_)
        | Message::Unhover(_)
        | Message::PlaceHover(_)
        | Message::PlaceUnhover(_)
        | Message::Lift(_)
        | Message::Release
        | Message::DragLost => Task::none(),
    }
}

/// A gesture from the list's ground (see `ec_fog_widgets::rubber`). A box
/// selection takes the modifiers held when it began: Ctrl toggles, Shift
/// extends, none replaces. A click on a row is a row click; on empty space
/// it clears the marks, as long as no modifier is held.
fn band(app: &mut App, g: Gesture) -> Task<Message> {
    match g {
        Gesture::Begin => {
            app.overlay = Overlay::None;
            app.focus = Focus::List;
            let mode = Mode::of(app.mods.control(), app.mods.shift());
            app.tabs.active_mut().band_begin(mode);
            Task::none()
        }
        Gesture::Cover(rows) => {
            app.tabs.active_mut().band_cover(rows);
            Task::none()
        }
        Gesture::End => {
            app.tabs.active_mut().band_end();
            Task::none()
        }
        Gesture::Tap {
            item: Some(i),
            double: false,
        } => handle(app, Message::Row(i)),
        Gesture::Tap {
            item: Some(i),
            double: true,
        } => handle(app, Message::OpenRow(i)),
        Gesture::Tap { item: None, .. } => {
            app.overlay = Overlay::None;
            app.focus = Focus::List;
            if !(app.mods.control() || app.mods.shift()) {
                app.tabs.active_mut().clear_marks();
            }
            Task::none()
        }
    }
}

/// Text a key typed, if it is printable and no Ctrl, Alt or Super is held.
fn typed(text: Option<&str>, m: Modifiers) -> Option<&str> {
    text.filter(|t| {
        !(m.control() || m.alt() || m.logo()) && !t.is_empty() && !t.chars().any(char::is_control)
    })
}

/// The line-editing meaning of a key, if it has one.
fn edit_of(key: &Key, text: Option<&str>, m: Modifiers) -> Option<Edit> {
    if let Some(t) = typed(text, m) {
        return Some(Edit::Insert(t.to_owned()));
    }
    Some(match key.as_ref() {
        Key::Named(Named::Backspace) if m.control() => Edit::DeleteWord,
        Key::Named(Named::Backspace) => Edit::Backspace,
        Key::Named(Named::Delete) => Edit::Delete,
        Key::Named(Named::ArrowLeft) => Edit::Left,
        Key::Named(Named::ArrowRight) => Edit::Right,
        Key::Named(Named::Home) => Edit::Home,
        Key::Named(Named::End) => Edit::End,
        Key::Character("w") if m.control() => Edit::DeleteWord,
        Key::Character("a") if m.control() => Edit::Home,
        Key::Character("e") if m.control() => Edit::End,
        _ => return None,
    })
}

fn is_paste(key: &Key, m: Modifiers) -> bool {
    m.control() && matches!(key.as_ref(), Key::Character("v"))
}

/// Up or Down (or Shift+Tab / Tab in the palette) as a step.
fn step_of(key: &Key, m: Modifiers) -> Option<isize> {
    match key.as_ref() {
        Key::Named(Named::ArrowUp) => Some(-1),
        Key::Named(Named::ArrowDown) => Some(1),
        Key::Character("p") if m.control() => Some(-1),
        Key::Character("n") if m.control() => Some(1),
        _ => None,
    }
}

pub fn on_key(
    app: &mut App,
    key: &Key,
    modified: &Key,
    text: Option<&str>,
    m: Modifiers,
) -> Task<Message> {
    let esc = matches!(key, Key::Named(Named::Escape));
    // Escape drops a drag in hand, before anything else sees the key.
    if esc && app.drag.take().is_some() {
        app.drag_escaped = true;
        return Task::none();
    }
    // Escape during a box selection puts the marks it started on back.
    if esc && app.tabs.active().band_active() {
        app.tabs.active_mut().band_cancel();
        return Task::none();
    }
    let enter = matches!(key, Key::Named(Named::Enter));
    let tab = matches!(key, Key::Named(Named::Tab));
    let sideways = match key.as_ref() {
        Key::Named(Named::ArrowLeft) => Some(-1),
        Key::Named(Named::ArrowRight) => Some(1),
        Key::Named(Named::Tab) => Some(if m.shift() { -1 } else { 1 }),
        _ => step_of(key, m),
    };

    // A job waiting on a conflict comes before everything else.
    if let Some(c) = app.conflicts.first_mut() {
        let answer = if esc {
            c.resolve(Resolution::Skip)
        } else if enter {
            c.resolve(c.pick)
        } else if let Some(d) = sideways {
            c.step(d);
            None
        } else {
            typed(text, m).and_then(|t| c.key(t))
        };
        if let Some(req) = answer {
            app.conflicts.remove(0);
            app.request(req);
        }
        return Task::none();
    }

    if matches!(app.overlay, Overlay::Context(_)) {
        return context_key(app, key, m);
    }
    if matches!(app.overlay, Overlay::Preview(_)) {
        return preview_key(app, key, modified, m);
    }
    if matches!(app.overlay, Overlay::Apps(_)) {
        return apps_key(app, key, text, m);
    }
    match &mut app.overlay {
        Overlay::Palette(p) => {
            let n = p.matches(&app.actions).len();
            if esc {
                app.overlay = Overlay::None;
            } else if enter {
                let chosen = p.chosen(&app.actions);
                app.overlay = Overlay::None;
                if let Some(item) = chosen {
                    return run_item(app, item);
                }
            } else if let Some(d) = step_of(key, m) {
                p.step(d, n);
            } else if tab {
                p.step(if m.shift() { -1 } else { 1 }, n);
            } else if is_paste(key, m) {
                return iced::clipboard::read().map(Message::Paste);
            } else if let Some(e) = edit_of(key, text, m) {
                p.edit(e);
            }
            return Task::none();
        }
        Overlay::Path(p) => {
            let hidden = app.tabs.active().show_hidden;
            if esc {
                app.overlay = Overlay::None;
            } else if enter {
                let path = p.target();
                app.overlay = Overlay::None;
                let fx = app.tabs.active_mut().go(path);
                return app.apply_active(fx);
            } else if tab {
                p.accept(hidden);
                app.complete();
            } else if let Some(d) = step_of(key, m) {
                let n = p.candidates(hidden).len();
                p.step(d, n);
            } else if is_paste(key, m) {
                return iced::clipboard::read().map(Message::Paste);
            } else if let Some(e) = edit_of(key, text, m) {
                p.edit(e);
                app.complete();
            }
            return Task::none();
        }
        Overlay::Name(n) => {
            if esc {
                app.overlay = Overlay::None;
            } else if enter {
                match n.submit() {
                    Ok(None) => app.overlay = Overlay::None,
                    Ok(Some((spec, name))) => {
                        app.overlay = Overlay::None;
                        app.tabs.active_mut().want = Some(name);
                        app.submit(spec);
                    }
                    // Refused: the entry stays open and says why.
                    Err(_) => {}
                }
            } else if is_paste(key, m) {
                return iced::clipboard::read().map(Message::Paste);
            } else if let Some(e) = edit_of(key, text, m) {
                n.edit(e);
            }
            return Task::none();
        }
        Overlay::Confirm(c) => {
            if esc {
                app.overlay = Overlay::None;
            } else if enter {
                let spec = c.enter();
                app.overlay = Overlay::None;
                if let Some(spec) = spec {
                    app.submit(spec);
                }
            } else if sideways.is_some() {
                c.toggle();
            }
            return Task::none();
        }
        Overlay::Menu { .. } => {
            if esc {
                app.overlay = Overlay::None;
                return Task::none();
            }
        }
        Overlay::Context(_) | Overlay::Apps(_) | Overlay::Preview(_) => {}
        Overlay::None => {}
    }

    if let Some(t) = pick_key(app, key, text, m) {
        return t;
    }

    let bound = chord(key, modified, m).and_then(|c| app.keys.get(&c).cloned());

    // The menu key and Shift+F10 open the selection's menu.
    if matches!(bound, Some(Target::Action(Action::ContextMenu))) {
        return open_key_menu(app);
    }

    if app.focus == Focus::Places {
        if esc {
            app.focus = Focus::List;
            return Task::none();
        }
        let rows = sidebar_rows(app);
        let n = rows.len();
        let moved = match bound {
            Some(Target::Action(Action::Down)) => {
                app.place_sel = (app.place_sel + 1).min(n.saturating_sub(1));
                true
            }
            Some(Target::Action(Action::Up)) => {
                app.place_sel = app.place_sel.saturating_sub(1);
                true
            }
            Some(Target::Action(Action::Top)) => {
                app.place_sel = 0;
                true
            }
            Some(Target::Action(Action::Bottom)) => {
                app.place_sel = n.saturating_sub(1);
                true
            }
            Some(Target::Action(Action::Open)) => {
                let row = rows.get(app.place_sel).map(|(_, r)| *r);
                match row {
                    Some(Row::Place(i)) => {
                        if let Some(p) = app.places.get(i) {
                            let path = p.path.clone();
                            app.focus = Focus::List;
                            let fx = app.tabs.active_mut().go(path);
                            return app.apply_active(fx);
                        }
                    }
                    Some(Row::Drive(j)) => {
                        if let Some(id) = app.drives.list().get(j).map(|d| d.id.clone()) {
                            app.focus = Focus::List;
                            return drive_open(app, &id);
                        }
                    }
                    None => {}
                }
                false
            }
            Some(t) => return run(app, t),
            None => false,
        };
        return if moved {
            reveal_sidebar(app)
        } else {
            Task::none()
        };
    }

    if app.focus == Focus::Jobs {
        if esc {
            app.focus = Focus::List;
            return Task::none();
        }
        // The tray's own letters come first: they are shown next to it.
        let ctl = match typed(text, m) {
            Some("p" | " ") => Some(JobCtl::Pause),
            Some("c") => Some(JobCtl::Cancel),
            Some("x") => Some(JobCtl::Dismiss),
            _ => None,
        };
        if let (Some(ctl), Some(id)) = (ctl, app.tray.at_cursor()) {
            app.job_ctl(id, ctl);
            return Task::none();
        }
        let n = app.tray.jobs.len() as isize;
        match bound {
            Some(Target::Action(Action::Down)) => app.tray.step(1),
            Some(Target::Action(Action::Up)) => app.tray.step(-1),
            Some(Target::Action(Action::Top)) => app.tray.step(-n),
            Some(Target::Action(Action::Bottom)) => app.tray.step(n),
            Some(t) => return run(app, t),
            None => {}
        }
        return Task::none();
    }

    if app.focus == Focus::Search {
        if let Some(t) = search_key(app, key, text, m) {
            return t;
        }
    }
    if esc {
        // A picker's Escape cancels; a typed filter goes first.
        if app.pick.is_some() && app.tabs.active().filter.is_empty() {
            pick::cancel();
        }
        let fx = app.tabs.active_mut().escape();
        return app.apply_active(fx);
    }
    let typed = typed(text, m);
    if let (Some(ui), true) = (&mut app.pickui, bound.is_some() || typed.is_some()) {
        // The cursor now rests where the user put it.
        ui.touched = Some(app.tabs.active().path.clone());
    }
    // The grid's sideways keys step a cell, not a row. Filtering keeps letters.
    if app.tabs.active().view == ViewMode::Grid
        && app.tabs.active().filter.is_empty()
        && !m.control()
        && !m.alt()
    {
        let step = match (key, typed) {
            (Key::Named(Named::ArrowLeft), _) | (_, Some("h")) => Some((-1, 0)),
            (Key::Named(Named::ArrowRight), _) | (_, Some("l")) => Some((1, 0)),
            (_, Some("k")) => Some((0, -1)),
            (_, Some("j")) => Some((0, 1)),
            _ => None,
        };
        if let Some((dx, dy)) = step {
            let cols = app.grid_cols;
            let fx = app.tabs.active_mut().grid_step(dx, dy, cols);
            return app.apply_active(fx);
        }
    }
    if !app.tabs.active().filter.is_empty() {
        // While filtering, typing extends the filter and Backspace edits it;
        // arrows, Enter and chorded bindings still work.
        if matches!(key, Key::Named(Named::Backspace)) && !m.control() {
            let fx = app.tabs.active_mut().pop_filter();
            return app.apply_active(fx);
        }
        if let Some(t) = typed {
            let fx = app.tabs.active_mut().push_filter(t);
            return app.apply_active(fx);
        }
    } else if let Some(t @ ("/" | "~")) = typed {
        let start = if t == "~" { "~/" } else { "/" };
        app.edit_path(start.to_owned());
        return Task::none();
    }
    match (bound, typed) {
        (Some(t), _) => run(app, t),
        // An unbound printable key starts the filter. Space never does: a
        // leading space is never what was meant.
        (None, Some(t)) if t != " " => {
            let fx = app.tabs.active_mut().push_filter(t);
            app.apply_active(fx)
        }
        (None, _) => Task::none(),
    }
}

/// The search field has the keyboard (FOG §UI and navigation, Search): its
/// text is the live filter; Enter searches below and hands the keys to the
/// results; Esc clears the field and returns to the list; Up and Down go to
/// the list and move it. `None` leaves the key to the general handling (a
/// chord such as Ctrl+P still runs).
fn search_key(app: &mut App, key: &Key, text: Option<&str>, m: Modifiers) -> Option<Task<Message>> {
    match key.as_ref() {
        Key::Named(Named::Escape) => {
            app.focus = Focus::List;
            let fx = app.tabs.active_mut().clear_filter();
            Some(app.apply_active(fx))
        }
        Key::Named(Named::Enter) => {
            app.focus = Focus::List;
            Some(search_below(app))
        }
        Key::Named(Named::ArrowUp | Named::ArrowDown) => {
            app.focus = Focus::List;
            None
        }
        Key::Named(Named::Backspace) if !m.control() => {
            let fx = app.tabs.active_mut().pop_filter();
            Some(app.apply_active(fx))
        }
        _ => {
            let t = typed(text, m)?;
            let fx = app.tabs.active_mut().push_filter(t);
            Some(app.apply_active(fx))
        }
    }
}

/// Search below the shown folder for the field's text, under a new id.
fn search_below(app: &mut App) -> Task<Message> {
    app.search_seq += 1;
    let id = app.search_seq;
    let fx = app.tabs.active_mut().begin_search(id);
    app.apply_active(fx)
}

/// Picker mode's keys: the overwrite question, an open dropdown and the name
/// field take them before the list does. `None` leaves the key to the list.
fn pick_key(app: &mut App, key: &Key, text: Option<&str>, m: Modifiers) -> Option<Task<Message>> {
    let esc = matches!(key, Key::Named(Named::Escape));
    let enter = matches!(key, Key::Named(Named::Enter));
    let tab = matches!(key, Key::Named(Named::Tab));
    let named = app.pick.as_ref()?.mode.named();
    let ui = app.pickui.as_mut()?;
    if ui.replace.is_some() {
        // Enter backs out: replacing a file is never the default.
        if esc || enter {
            ui.replace = None;
        } else if typed(text, m) == Some("y") {
            app.pick_accept(true);
        }
        return Some(Task::none());
    }
    if let Some(menu) = ui.menu {
        let n = ui.options(app.pick.as_ref()?, menu.of).len();
        if esc {
            ui.menu = None;
        } else if enter {
            app.pick_set(menu.of, menu.at);
        } else if let Some(d) = step_of(key, m) {
            let at = (menu.at as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
            ui.menu = Some(picker::Menu { at, ..menu });
        }
        return Some(Task::none());
    }
    if enter && m.control() {
        app.pick_accept(false);
        return Some(Task::none());
    }
    // Ctrl+T: the file type menu, for the keyboard.
    if m.control() && matches!(key.as_ref(), Key::Character("t")) {
        if !app.pick.as_ref()?.filters.is_empty() {
            ui.menu = Some(picker::Menu {
                of: Of::Filter,
                at: ui.current(Of::Filter),
            });
        }
        return Some(Task::none());
    }
    if ui.typing {
        ui.hint = None;
        if esc {
            pick::cancel();
        } else if enter {
            app.pick_accept(false);
        } else if tab {
            ui.typing = false;
        } else if is_paste(key, m) {
            return Some(iced::clipboard::read().map(Message::Paste));
        } else if let Some(e) = edit_of(key, text, m) {
            ui.name.apply(e);
        }
        return Some(Task::none());
    }
    if tab && named {
        ui.typing = true;
        return Some(Task::none());
    }
    None
}

/// Actions a picker does not offer: it chooses a path, it changes nothing.
/// Navigation, sorting, hidden files, the palette and New folder stay.
fn pick_blocks(a: Action) -> bool {
    matches!(
        a,
        Action::Copy
            | Action::Cut
            | Action::Paste
            | Action::Rename
            | Action::Trash
            | Action::Delete
            | Action::Undo
            | Action::NewFile
            | Action::Restore
            | Action::FocusJobs
            | Action::NewTab
            | Action::CloseTab
            | Action::NextTab
            | Action::PrevTab
            | Action::SplitToggle
            | Action::QuickLook
    )
}

fn run_item(app: &mut App, item: Item) -> Task<Message> {
    match item {
        Item::Action(a) => run_action(app, a),
        Item::Custom(_) if app.pick.is_some() => Task::none(),
        Item::Custom(i) => run_custom(app, i),
    }
}

/// Whether a toolbar button does anything now: Back and Forward need history
/// to move through, Up needs a parent (none at `/`), New folder is not for
/// the trash.
pub fn tool_enabled(app: &App, a: Action) -> bool {
    let b = app.tabs.active();
    match a {
        Action::Back => b.history.can_back(),
        Action::Forward => b.history.can_forward(),
        Action::Parent => join_parent(&b.path),
        Action::NewFolder => !app.in_trash(),
        _ => false,
    }
}

/// Whether `path` has a parent to go Up to.
fn join_parent(path: &[u8]) -> bool {
    crate::state::split_parent(path).is_some()
}

/// Open the history list of a toolbar button, if there is any history.
fn open_history(app: &mut App, from: Action) {
    let b = app.tabs.active();
    // A row names its folder; the full path is the tooltip's job, not the list's.
    let label = |p: &[u8]| crate::view::basename(p);
    let entries: Vec<Entry<Via>> = match from {
        Action::Back => b
            .history
            .back_steps()
            .map(|(n, p)| Entry::row(label(p), "", Via::Back(n)))
            .collect(),
        Action::Forward => b
            .history
            .forward_steps()
            .map(|(n, p)| Entry::row(label(p), "", Via::Forward(n)))
            .collect(),
        _ => Vec::new(),
    };
    if !entries.is_empty() {
        app.overlay = Overlay::Menu { from, entries };
    }
}

fn run(app: &mut App, t: Target) -> Task<Message> {
    match t {
        Target::Action(a) => run_action(app, a),
        Target::Custom(name) => match app.actions.iter().position(|c| c.name == name) {
            Some(i) => run_custom(app, i),
            None => Task::none(),
        },
    }
}

/// Run a built-in action on the active tab.
pub fn run_action(app: &mut App, a: Action) -> Task<Message> {
    if app.pick.is_some() && pick_blocks(a) {
        return Task::none();
    }
    if let Some(t) = file_action(app, a) {
        return t;
    }
    if a == Action::QuickLook {
        return quick_open(app);
    }
    match a {
        Action::ViewList => return app.set_view(ViewMode::List),
        Action::ViewGrid => return app.set_view(ViewMode::Grid),
        Action::ContextMenu => return open_key_menu(app),
        _ => {}
    }
    let (grid, cols) = (app.tabs.active().view == ViewMode::Grid, app.grid_cols);
    let b = app.tabs.active_mut();
    let fx = match a {
        Action::ViewList | Action::ViewGrid | Action::ContextMenu => Effect::None,
        Action::Down if grid => b.grid_step(0, 1, cols),
        Action::Up if grid => b.grid_step(0, -1, cols),
        Action::Down => b.step(1),
        Action::Up => b.step(-1),
        Action::Open => b.open(),
        Action::Parent => b.parent(),
        Action::Back => b.back(),
        Action::Forward => b.forward(),
        Action::Top => b.first(),
        Action::Bottom => b.last(),
        Action::Visual => {
            b.visual();
            Effect::None
        }
        Action::SelectAll => {
            b.select_all();
            Effect::None
        }
        Action::ToggleHidden => b.toggle_hidden(),
        Action::SortName => b.sort_by(SortKey::Name),
        Action::SortSize => b.sort_by(SortKey::Size),
        Action::SortModified => b.sort_by(SortKey::Modified),
        Action::SortType => b.sort_by(SortKey::Type),
        Action::SortReverse => b.sort_reverse(),
        Action::SortDirsFirst => b.sort_dirs_first(),
        Action::SplitToggle => {
            b.notice = Some(Notice::Unavailable(a.name()));
            Effect::None
        }
        // Opened above, before the listing is borrowed.
        Action::QuickLook => Effect::None,
        // Handled by `file_action`.
        Action::Copy
        | Action::Cut
        | Action::Paste
        | Action::Rename
        | Action::Trash
        | Action::Delete
        | Action::Undo
        | Action::NewFolder
        | Action::NewFile
        | Action::Restore
        | Action::FocusJobs => Effect::None,
        Action::Palette => {
            app.overlay = Overlay::Palette(Palette::default());
            return Task::none();
        }
        Action::PathEdit => {
            let mut text = String::from_utf8_lossy(&b.path).into_owned();
            if !text.ends_with('/') {
                text.push('/');
            }
            app.edit_path(text);
            return Task::none();
        }
        Action::NewTab => {
            let fx = app.tabs.open();
            let t = app.apply_active(fx);
            return t.chain(rescroll(app, 0));
        }
        Action::CloseTab => {
            return match app.tabs.close() {
                Some(fx) => {
                    let t = app.apply_active(fx);
                    t.chain(app.switched())
                }
                None => iced::exit(),
            };
        }
        Action::NextTab | Action::PrevTab => {
            app.tabs.cycle(if a == Action::NextTab { 1 } else { -1 });
            return app.switched();
        }
        Action::ToggleSidebar => {
            app.sidebar = !app.sidebar;
            if !app.sidebar {
                app.focus = Focus::List;
            }
            return Task::none();
        }
        Action::Search => {
            app.focus = Focus::Search;
            return Task::none();
        }
        Action::Reveal => {
            let fx = b.reveal();
            if fx == Effect::None && b.search.is_none() {
                b.notice = Some(Notice::Hint("reveal works on search results"));
            }
            fx
        }
        Action::FocusPlaces => {
            app.focus = match app.focus {
                Focus::List if !app.places.is_empty() => {
                    app.sidebar = true;
                    Focus::Places
                }
                _ => Focus::List,
            };
            return Task::none();
        }
    };
    app.apply_active(fx)
}

/// The file operations (FOG §File operations): each one ends as a job for
/// `ec-fogd`, a prompt that leads to one, or a clipboard write. `None` for
/// every other action.
fn file_action(app: &mut App, a: Action) -> Option<Task<Message>> {
    let trash = app.in_trash();
    let b = app.tabs.active_mut();
    match a {
        Action::Copy | Action::Cut => {
            let paths = b.targets();
            if paths.is_empty() {
                return Some(Task::none());
            }
            let op = if a == Action::Copy {
                ClipOp::Copy
            } else {
                ClipOp::Cut
            };
            b.notice = Some(Notice::Clipboard(op, paths.len()));
            let clip = Clip { op, paths };
            let text = clip.uri_list();
            app.clip = Some(clip);
            app.pasted_cut = None;
            return Some(iced::clipboard::write(text));
        }
        Action::Paste if trash => b.notice = Some(Notice::Hint("paste does not go into the trash")),
        Action::Paste => match app.clip.clone() {
            Some(clip) => app.paste(clip),
            None => return Some(iced::clipboard::read().map(Message::ClipRead)),
        },
        Action::Rename | Action::NewFolder | Action::NewFile if trash => {
            b.notice = Some(Notice::Hint(
                "the trash is changed by restore and delete only",
            ));
        }
        Action::Rename => {
            // One name is edited: the first picked row's.
            let first = b.targets().into_iter().next();
            if let Some(n) = first.and_then(NameEntry::rename) {
                app.overlay = Overlay::Name(n);
            }
        }
        Action::NewFolder | Action::NewFile => {
            let dir = b.path.clone();
            app.overlay = Overlay::Name(NameEntry::create(dir, a == Action::NewFolder));
        }
        // Trash is undoable, so it asks nothing. In the trash itself there
        // is nowhere further to go: it becomes the confirmed delete.
        Action::Trash if !trash => {
            let paths = b.targets();
            if !paths.is_empty() {
                app.submit(JobSpec::Trash {
                    paths,
                    on_conflict: ConflictPolicy::Fail,
                });
            }
        }
        Action::Trash | Action::Delete => app.confirm_delete(),
        Action::Restore if trash => {
            let trash_ids = b.targets();
            if !trash_ids.is_empty() {
                app.submit(JobSpec::Restore {
                    trash_ids,
                    on_conflict: ConflictPolicy::Ask,
                });
            }
        }
        Action::Restore => b.notice = Some(Notice::Hint("restore works in the trash")),
        Action::Undo => app.undo(),
        Action::FocusJobs => {
            app.focus = match app.focus {
                Focus::Jobs => Focus::List,
                _ if !app.tray.jobs.is_empty() => Focus::Jobs,
                f => f,
            };
        }
        _ => return None,
    }
    Some(Task::none())
}

/// The menu's place for a keyboard open: where a pointer last opened one, else
/// under the list's first row, past the places column.
fn key_menu_at(app: &App) -> (i32, i32) {
    app.ctx_last
        .unwrap_or((size::CONTEXT_AT_X as i32, size::CONTEXT_AT_Y as i32))
}

/// What a menu is about for the listing's picked rows: how many, and whether
/// one of them is a folder (which cannot be opened with an application).
fn selection_subject(b: &Browser) -> Subject {
    let picked = b.picked();
    Subject::Selection {
        n: picked.len(),
        folders: picked.iter().any(|e| context::navigable(e.kind)),
    }
}

/// The menu's inputs for `subject` in the active tab, from the app's state
/// and config.
fn menu_spec(app: &App, subject: Subject) -> MenuSpec {
    let customs = app
        .actions
        .iter()
        .enumerate()
        .map(|(index, a)| context::Custom {
            index,
            name: a.name.clone(),
            key: a
                .key
                .map(|k| k.to_string())
                .unwrap_or_else(|| chords_of(app, Target::Custom(a.name.clone())).join(" · ")),
            terminal: a.name.to_ascii_lowercase().contains("terminal"),
        })
        .collect();
    MenuSpec {
        subject,
        trash: app.in_trash(),
        picker: app.pick.is_some(),
        can_paste: app.clip.is_some(),
        apps: None,
        customs,
    }
}

/// Open the menu for `subject` at `at`, on `paths`. Nothing opens when the
/// context offers nothing. "Open with" asks `ec-fogd` for the applications
/// that open the paths; the clipboard is read to say whether Paste is live.
fn open_menu(
    app: &mut App,
    at: (i32, i32),
    subject: Subject,
    paths: Vec<Vec<u8>>,
) -> Task<Message> {
    let mut spec = menu_spec(app, subject);
    let items = context::build(&spec, &|a| chords_of(app, Target::Action(a)).join(" · "));
    if items.is_empty() {
        return Task::none();
    }
    let cursor = context::first_pick(&items).unwrap_or(0);
    let files = matches!(spec.subject, Subject::Selection { folders: false, .. })
        && !spec.trash
        && !spec.picker;
    if files && paths.len() <= MAX_OPEN_PATHS {
        app.request(Request::OpenApps {
            paths: paths.clone(),
        });
    } else {
        spec.apps = Some(Vec::new());
    }
    let read_clipboard = !spec.picker;
    app.overlay = Overlay::Context(ContextMenu {
        at,
        paths,
        spec,
        items,
        cursor,
        sub: None,
    });
    if read_clipboard {
        iced::clipboard::read().map(Message::ContextClip)
    } else {
        Task::none()
    }
}

/// Rebuild the open menu's items from its spec: the clipboard or the
/// applications answered. The keyboard keeps its row when it can.
fn rebuild_context(app: &mut App) {
    let Overlay::Context(m) = &app.overlay else {
        return;
    };
    let items = context::build(&m.spec, &|a| chords_of(app, Target::Action(a)).join(" · "));
    if let Overlay::Context(m) = &mut app.overlay {
        m.items = items;
        if !m.items.get(m.cursor).is_some_and(context::pickable) {
            m.cursor = context::first_pick(&m.items).unwrap_or(0);
        }
    }
}

/// Row `path` of the open menu was chosen: a submenu opens, a row runs.
fn context_pick(app: &mut App, path: Vec<usize>) -> Task<Message> {
    let (node, paths) = match &app.overlay {
        Overlay::Context(m) => (context::node_at(&m.items, &path).cloned(), m.paths.clone()),
        _ => return Task::none(),
    };
    match node {
        Some(Node::Sub { enabled: true, .. }) => {
            if let Overlay::Context(m) = &mut app.overlay {
                m.cursor = path[0];
                m.sub = None;
                m.open_sub();
            }
            Task::none()
        }
        Some(Node::Row {
            enabled: true, act, ..
        }) => {
            app.overlay = Overlay::None;
            run_act(app, act, paths)
        }
        _ => Task::none(),
    }
}

/// Keys while a context menu is open: Esc backs out of a submenu, then closes
/// the menu; the arrows move (Right opens a submenu, Left leaves it); Enter
/// chooses. Everything else is held by the menu.
fn context_key(app: &mut App, key: &Key, m: Modifiers) -> Task<Message> {
    if matches!(key, Key::Named(Named::Escape)) {
        let closed_sub = match &mut app.overlay {
            Overlay::Context(c) => c.close_sub(),
            _ => false,
        };
        if !closed_sub {
            app.overlay = Overlay::None;
        }
        return Task::none();
    }
    if matches!(key, Key::Named(Named::Enter)) {
        let path = match &app.overlay {
            Overlay::Context(c) => c.current(),
            _ => return Task::none(),
        };
        return context_pick(app, path);
    }
    if let Overlay::Context(c) = &mut app.overlay {
        match key.as_ref() {
            Key::Named(Named::ArrowRight) => {
                c.open_sub();
            }
            Key::Named(Named::ArrowLeft) => {
                c.close_sub();
            }
            _ => {
                if let Some(d) = step_of(key, m) {
                    c.step(d);
                }
            }
        }
    }
    Task::none()
}

/// Keys in "Choose another app": Esc closes, the arrows move the pick, Enter
/// opens with the pick, typing filters.
fn apps_key(app: &mut App, key: &Key, text: Option<&str>, m: Modifiers) -> Task<Message> {
    if matches!(key, Key::Named(Named::Escape)) {
        app.overlay = Overlay::None;
        return Task::none();
    }
    if matches!(key, Key::Named(Named::Enter)) {
        let choice = match &app.overlay {
            Overlay::Apps(s) => s.choose(s.pick),
            _ => None,
        };
        return open_with_choice(app, choice);
    }
    if let Some(d) = step_of(key, m) {
        if let Overlay::Apps(s) = &mut app.overlay {
            s.step(d);
        }
        return Task::none();
    }
    if is_paste(key, m) {
        return iced::clipboard::read().map(Message::Paste);
    }
    if let Some(e) = edit_of(key, text, m) {
        if let Overlay::Apps(s) = &mut app.overlay {
            s.edit(e);
        }
    }
    Task::none()
}

/// Open the selection with the chosen application, and close the sheet.
fn open_with_choice(app: &mut App, choice: Option<(Vec<Vec<u8>>, String)>) -> Task<Message> {
    if let Some((paths, id)) = choice {
        app.overlay = Overlay::None;
        app.request(Request::OpenWith { paths, app: id });
    }
    Task::none()
}

/// Quick Look (FOG §Performance model, Quick Look): the cursor's file in a
/// sheet. Each file is one request; the daemon answers it once.
fn quick_open(app: &mut App) -> Task<Message> {
    let Some(facts) = quick_facts(app) else {
        app.tabs.active_mut().notice = Some(Notice::Hint("nothing to preview"));
        return Task::none();
    };
    let id = app.next_quick_id();
    let path = facts.path.clone();
    app.overlay = Overlay::Preview(Quick::open(id, facts));
    app.request(Request::Preview {
        id,
        path,
        max_edge: PREVIEW_EDGE_MAX,
    });
    Task::none()
}

/// The cursor's file as the sheet holds it: its listing facts, no I/O.
fn quick_facts(app: &App) -> Option<Facts> {
    let b = app.tabs.active();
    let e = b.selected_entry()?;
    Some(Facts {
        path: join(&b.path, &e.name),
        name: e.name.clone(),
        kind: e.kind,
        mode: e.mode,
        size: e.size,
        mtime_ns: e.mtime_ns,
        at: (b.selected + 1, b.len()),
    })
}

/// The cursor moved: the sheet follows. Another file is a new request.
fn quick_follow(app: &mut App) -> Task<Message> {
    let Some(facts) = quick_facts(app) else {
        return Task::none();
    };
    let id = app.next_quick_id();
    let Overlay::Preview(q) = &mut app.overlay else {
        return Task::none();
    };
    if !q.follow(id, facts) {
        return Task::none();
    }
    let req = Request::Preview {
        id,
        path: q.facts.path.clone(),
        max_edge: PREVIEW_EDGE_MAX,
    };
    app.request(req);
    Task::none()
}

/// A daemon reply for the sheet. A cached PNG is read in the background.
fn quick_reply(
    app: &mut App,
    id: u64,
    path: &[u8],
    size: u64,
    mtime_ns: i128,
    content: PreviewContent,
) -> Task<Message> {
    let Overlay::Preview(q) = &mut app.overlay else {
        return Task::none();
    };
    match q.on_reply(id, path, size, mtime_ns, content) {
        Step::Ignore => Task::none(),
        // A new text starts at its top, not where the last one was scrolled.
        Step::Shown => scroll_to(quicklook::text_id(), AbsoluteOffset { x: 0.0, y: 0.0 }),
        Step::Read(cached) => read_cached(id, cached),
    }
}

/// Read the daemon's cached PNG on a thread of its own: the UI thread does no
/// file I/O. The bytes come back as [`Message::QuickBytes`].
fn read_cached(id: u64, cached: Vec<u8>) -> Task<Message> {
    Task::future(async move {
        let (tx, rx) = oneshot::channel();
        std::thread::spawn(move || {
            let path = PathBuf::from(OsString::from_vec(cached));
            let _ = tx.send(std::fs::read(path).ok());
        });
        let bytes = rx.await.ok().flatten();
        Message::QuickBytes { id, bytes }
    })
}

/// Keys while the sheet is up. Space (or whatever quick-look is bound to) and
/// Esc close it. The arrows, j and k move the cursor and the sheet follows;
/// g and G go to the ends. Enter opens the file as usual. The page keys scroll
/// a text. Everything else is held by the sheet.
fn preview_key(app: &mut App, key: &Key, modified: &Key, m: Modifiers) -> Task<Message> {
    let bound = chord(key, modified, m).and_then(|c| app.keys.get(&c).cloned());
    if matches!(key, Key::Named(Named::Escape))
        || matches!(bound, Some(Target::Action(Action::QuickLook)))
    {
        app.overlay = Overlay::None;
        return Task::none();
    }
    if matches!(key, Key::Named(Named::Enter)) {
        app.overlay = Overlay::None;
        return run_action(app, Action::Open);
    }
    match key {
        Key::Named(Named::ArrowDown | Named::ArrowRight) => return preview_move(app, 1),
        Key::Named(Named::ArrowUp | Named::ArrowLeft) => return preview_move(app, -1),
        Key::Named(Named::PageDown) => {
            return scroll_by(
                quicklook::text_id(),
                AbsoluteOffset {
                    x: 0.0,
                    y: size::QUICK_PAGE,
                },
            );
        }
        Key::Named(Named::PageUp) => {
            return scroll_by(
                quicklook::text_id(),
                AbsoluteOffset {
                    x: 0.0,
                    y: -size::QUICK_PAGE,
                },
            );
        }
        _ => {}
    }
    match bound {
        Some(Target::Action(Action::Down)) => preview_move(app, 1),
        Some(Target::Action(Action::Up)) => preview_move(app, -1),
        Some(Target::Action(Action::Top)) => preview_jump(app, false),
        Some(Target::Action(Action::Bottom)) => preview_jump(app, true),
        _ => Task::none(),
    }
}

/// Move the cursor by `d` rows, and the sheet with it.
fn preview_move(app: &mut App, d: isize) -> Task<Message> {
    let fx = app.tabs.active_mut().step(d);
    let t = app.apply_active(fx);
    Task::batch([t, quick_follow(app)])
}

/// Move the cursor to the first or the last row, and the sheet with it.
fn preview_jump(app: &mut App, end: bool) -> Task<Message> {
    let b = app.tabs.active_mut();
    let fx = if end { b.last() } else { b.first() };
    let t = app.apply_active(fx);
    Task::batch([t, quick_follow(app)])
}

/// The menu key or Shift+F10: the selection's menu in the list (the empty
/// space's when nothing is picked), the place's in the sidebar.
fn open_key_menu(app: &mut App) -> Task<Message> {
    let at = key_menu_at(app);
    match app.focus {
        Focus::Jobs | Focus::Search => Task::none(),
        Focus::Places => match sidebar_rows(app).get(app.place_sel).map(|(_, r)| *r) {
            Some(Row::Place(index)) => match app.places.get(index).map(|p| p.kind) {
                Some(kind) => open_menu(app, at, Subject::Place { index, kind }, Vec::new()),
                None => Task::none(),
            },
            Some(Row::Drive(j)) => {
                let id = app.drives.list().get(j).map(|d| d.id.clone());
                match id.and_then(|id| drive_subject(app, &id)) {
                    Some(s) => open_menu(app, at, s, Vec::new()),
                    None => Task::none(),
                }
            }
            None => Task::none(),
        },
        Focus::List => {
            let b = app.tabs.active();
            let paths = b.targets();
            if paths.is_empty() {
                return open_menu(app, at, Subject::Space, Vec::new());
            }
            let subject = selection_subject(b);
            open_menu(app, at, subject, paths)
        }
    }
}

/// Run what a menu row means, on the paths the menu was opened on. Every
/// change goes through the same action or job the keys use.
fn run_act(app: &mut App, act: Act, paths: Vec<Vec<u8>>) -> Task<Message> {
    match act {
        Act::Open => run_action(app, Action::Open),
        Act::QuickLook => run_action(app, Action::QuickLook),
        Act::OpenWith(id) => {
            app.request(Request::OpenWith { paths, app: id });
            Task::none()
        }
        Act::ChooseApp => {
            app.overlay = Overlay::Apps(AppsSheet::new(paths));
            app.request(Request::InstalledApps);
            Task::none()
        }
        Act::Cut => run_action(app, Action::Cut),
        Act::Copy => run_action(app, Action::Copy),
        Act::Paste => run_action(app, Action::Paste),
        Act::Rename => run_action(app, Action::Rename),
        Act::Trash => run_action(app, Action::Trash),
        Act::Delete => run_action(app, Action::Delete),
        Act::Restore => run_action(app, Action::Restore),
        Act::NewFolder => run_action(app, Action::NewFolder),
        Act::NewFile => run_action(app, Action::NewFile),
        Act::ToggleHidden => run_action(app, Action::ToggleHidden),
        Act::Sort(key) => run_action(
            app,
            match key {
                SortKey::Name => Action::SortName,
                SortKey::Size => Action::SortSize,
                SortKey::Modified => Action::SortModified,
                SortKey::Type => Action::SortType,
            },
        ),
        Act::Duplicate => {
            // A copy into the folder it is in: the copy job keeps both names.
            let dest = app.tabs.active().path.clone();
            let clip = Clip {
                op: ClipOp::Copy,
                paths,
            };
            if let Some(job) = clip.job(dest) {
                app.submit(job);
            }
            Task::none()
        }
        Act::CopyPath => {
            let text = paths
                .iter()
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect::<Vec<_>>()
                .join("\n");
            app.notify(Notice::Hint("path copied"));
            iced::clipboard::write(text)
        }
        Act::Custom(i) => run_custom(app, i),
        Act::DriveOpen(id) => drive_open(app, &id),
        Act::DriveRun(id, op) => drive_run(app, &id, op),
        Act::NewTab(i) => {
            let Some(path) = app.places.get(i).map(|p| p.path.clone()) else {
                return Task::none();
            };
            let fx = app.tabs.open();
            let opened = app.apply_active(fx);
            let fx = app.tabs.active_mut().go(path);
            opened.chain(app.apply_active(fx))
        }
        Act::EmptyTrash => {
            // The trash's listing names what to delete; its reply confirms.
            app.empty_trash = true;
            app.request(Request::ListTrash);
            Task::none()
        }
    }
}

/// Spawn custom action `i` on the executor, never the UI thread, with
/// `FOG_CWD` and `FOG_SELECTION` (newline-separated paths) set and `{cwd}`
/// expanded in its arguments.
fn run_custom(app: &mut App, i: usize) -> Task<Message> {
    let Some(a) = app.actions.get(i) else {
        return Task::none();
    };
    let b = app.tabs.active();
    let cwd = b.path.clone();
    let selection = b.targets().join(&b'\n');
    let (name, argv) = (a.name.clone(), a.run.clone());
    Task::perform(spawn(argv, cwd, selection), move |r| {
        Message::Ran(name.clone(), r)
    })
}

async fn spawn(argv: Vec<String>, cwd: Vec<u8>, selection: Vec<u8>) -> Result<(), String> {
    let Some((prog, args)) = argv.split_first() else {
        return Err("empty run".into());
    };
    let mut cmd = std::process::Command::new(prog);
    for a in args {
        cmd.arg(expand_cwd(a, &cwd));
    }
    cmd.env("FOG_CWD", OsString::from_vec(cwd.clone()))
        .env("FOG_SELECTION", OsString::from_vec(selection))
        .current_dir(OsString::from_vec(cwd))
        .stdin(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    // Reap it whenever it exits; nothing waits on the result.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// `{cwd}` in an argument replaced by the raw folder path.
fn expand_cwd(arg: &str, cwd: &[u8]) -> OsString {
    let mut out = Vec::with_capacity(arg.len());
    let mut parts = arg.split("{cwd}");
    if let Some(first) = parts.next() {
        out.extend_from_slice(first.as_bytes());
    }
    for p in parts {
        out.extend_from_slice(cwd);
        out.extend_from_slice(p.as_bytes());
    }
    OsString::from_vec(out)
}

/// The config chord for a key press. With Ctrl, Alt or Super held the
/// unmodified key names it (`ctrl+shift+n`, not a control character);
/// otherwise the produced character does, so `G` and `:` read as typed.
pub fn chord(key: &Key, modified: &Key, m: Modifiers) -> Option<Chord> {
    let mods = Mods {
        ctrl: m.control(),
        alt: m.alt(),
        shift: m.shift(),
        logo: m.logo(),
    };
    let k = match (
        mods.ctrl || mods.alt || mods.logo,
        key.as_ref(),
        modified.as_ref(),
    ) {
        (true, Key::Character(s), _) | (false, _, Key::Character(s)) => {
            let mut cs = s.chars();
            match (cs.next(), cs.next()) {
                (Some(c), None) => K::Char(c),
                _ => return None,
            }
        }
        (_, Key::Named(n), _) | (_, _, Key::Named(n)) => match n {
            Named::Enter => K::Enter,
            Named::Backspace => K::Backspace,
            Named::Tab => K::Tab,
            Named::Space => K::Space,
            Named::Delete => K::Delete,
            Named::Insert => K::Insert,
            Named::Home => K::Home,
            Named::End => K::End,
            Named::PageUp => K::PageUp,
            Named::PageDown => K::PageDown,
            Named::ArrowUp => K::Up,
            Named::ArrowDown => K::Down,
            Named::ArrowLeft => K::Left,
            Named::ArrowRight => K::Right,
            Named::F1 => K::F(1),
            Named::F2 => K::F(2),
            Named::F3 => K::F(3),
            Named::F4 => K::F(4),
            Named::F5 => K::F(5),
            Named::F6 => K::F(6),
            Named::F7 => K::F(7),
            Named::F8 => K::F(8),
            Named::F9 => K::F(9),
            Named::F10 => K::F(10),
            Named::F11 => K::F(11),
            Named::F12 => K::F(12),
            Named::ContextMenu => K::Menu,
            _ => return None,
        },
        _ => return None,
    };
    Some(Chord::new(mods, k))
}

pub fn subscription(app: &App) -> Subscription<Message> {
    let mut subs = vec![
        keyboard::listen().map(Message::Key),
        conn::subscription().map(Message::Conn),
        window::resize_events().map(|(_, size)| Message::Resized(size)),
        ec_ui::ipc::theme_subscription(|| Message::ThemeChanged),
        ec_ui::glass::capability_changes(|| Message::GlassCapability),
        ec_ui::glass::xdg_window().map(Message::GlassWindow),
    ];
    if !app.tray.jobs.is_empty() || app.undo_bar.line().is_some() {
        subs.push(ec_fog_widgets::tick::every(TRAY_TICK).map(Message::Tick));
    }
    if app.tool.held.is_some() {
        subs.push(ec_fog_widgets::tick::every(theme::motion::HOLD_TICK).map(Message::Hold));
    }
    // The mouse's Back and Forward side buttons, wherever the pointer is.
    subs.push(iced::event::listen_with(|e, _, _| match e {
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Back)) => {
            Some(Message::Act(Action::Back))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Forward)) => {
            Some(Message::Act(Action::Forward))
        }
        _ => None,
    }));
    if !app.script.is_empty() {
        subs.push(ec_fog_widgets::tick::every(SCRIPT_TICK).map(|_| Message::Script));
    }
    if app.drag.is_some() || app.drag_escaped {
        // The button may come up outside the row that took the press. A
        // new press means its release was lost: the drag is dropped, not
        // landed.
        subs.push(iced::event::listen_with(|e, _, _| match e {
            iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                Some(Message::Release)
            }
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)) => {
                Some(Message::DragLost)
            }
            _ => None,
        }));
    }
    if app.motion.busy() || app.bench.is_some() {
        subs.push(window::frames().map(Message::Frame));
    }
    Subscription::batch(subs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ec_fog_proto::{Entry, Kind};

    fn app() -> App {
        App::new(
            b"/w".to_vec(),
            ec_fog_config::defaults(),
            TimeZone::UTC,
            b"/home/u".to_vec(),
        )
    }

    fn listed(app: &mut App, names: &[&str]) {
        let _ = update(
            app,
            Message::Conn(conn::Event::Reply(Reply::DirSnapshot {
                path: b"/w".to_vec(),
                dir: 1,
                generation: 0,
                entries: names
                    .iter()
                    .map(|n| Entry::new(n.as_bytes().to_vec(), Kind::File))
                    .collect(),
                order: (0..names.len() as u32).collect(),
                complete: true,
            })),
        );
    }

    fn press(app: &mut App, s: &str) {
        let k = scripted(s).unwrap();
        let _ = on_key(app, &k.key, &k.key, k.text.as_deref(), k.mods);
    }

    #[test]
    fn key_presses_resolve_through_the_default_bindings() {
        let keys = ec_fog_config::defaults().keys;
        let hit = |k: Key, m: Key, mods| keys.get(&chord(&k, &m, mods).unwrap()).cloned();
        let act = |a| Some(Target::Action(a));
        let ch = |s: &str| Key::Character(s.into());
        assert_eq!(hit(ch("g"), ch("G"), Modifiers::SHIFT), act(Action::Bottom));
        assert_eq!(hit(ch("g"), ch("g"), Modifiers::empty()), act(Action::Top));
        assert_eq!(
            hit(ch(";"), ch(":"), Modifiers::SHIFT),
            act(Action::Palette)
        );
        let n = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(hit(ch("n"), ch("\u{e}"), n), act(Action::NewFolder));
        let del = Key::Named(Named::Delete);
        assert_eq!(
            hit(del.clone(), del.clone(), Modifiers::SHIFT),
            act(Action::Delete)
        );
        let down = Key::Named(Named::ArrowDown);
        assert_eq!(
            hit(down.clone(), down, Modifiers::empty()),
            act(Action::Down)
        );
        let tab = Key::Named(Named::Tab);
        assert_eq!(
            hit(tab.clone(), tab, Modifiers::CTRL | Modifiers::SHIFT),
            act(Action::PrevTab)
        );
    }

    #[test]
    fn unbound_keys_filter_and_bound_ones_still_act() {
        let mut a = app();
        listed(&mut a, &["alpha", "beta", "delta", "gamma"]);
        // `j` is bound: it moves.
        press(&mut a, "j");
        assert_eq!(a.tabs.active().selected, 1);
        // `e` is not: it starts the filter; then `l` joins it, bound or not.
        press(&mut a, "e");
        press(&mut a, "l");
        assert_eq!(a.tabs.active().filter, "el");
        assert_eq!(a.tabs.active().len(), 1);
        press(&mut a, "Backspace");
        assert_eq!(a.tabs.active().filter, "e");
        press(&mut a, "Down");
        assert_eq!(a.tabs.active().selected, 1);
        press(&mut a, "Esc");
        assert_eq!(a.tabs.active().filter, "");
        assert_eq!(a.tabs.active().len(), 4);
    }

    #[test]
    fn slash_and_ctrl_l_edit_the_path_and_esc_leaves() {
        let mut a = app();
        listed(&mut a, &["x"]);
        press(&mut a, "~");
        let Overlay::Path(p) = &a.overlay else {
            panic!("no path edit")
        };
        assert_eq!(p.line.text(), "~/");
        // Bound keys type while editing.
        press(&mut a, "j");
        let Overlay::Path(p) = &a.overlay else {
            panic!("no path edit")
        };
        assert_eq!(p.target(), b"/home/u/j");
        press(&mut a, "Esc");
        assert_eq!(a.overlay, Overlay::None);
        press(&mut a, "ctrl+l");
        let Overlay::Path(p) = &a.overlay else {
            panic!("no path edit")
        };
        assert_eq!(p.line.text(), "/w/");
        press(&mut a, "Enter");
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.tabs.active().target(), b"/w");
    }

    #[test]
    fn palette_runs_what_it_matches() {
        let mut a = app();
        listed(&mut a, &["a", "b"]);
        press(&mut a, ":");
        assert!(matches!(a.overlay, Overlay::Palette(_)));
        for c in "toggle-hid".chars() {
            press(&mut a, &c.to_string());
        }
        press(&mut a, "Enter");
        assert_eq!(a.overlay, Overlay::None);
        assert!(a.tabs.active().show_hidden);
        press(&mut a, "ctrl+p");
        for c in "botto".chars() {
            press(&mut a, &c.to_string());
        }
        press(&mut a, "Enter");
        assert_eq!(a.tabs.active().selected, 1);
    }

    #[test]
    fn tabs_open_cycle_and_close() {
        let mut a = app();
        listed(&mut a, &["a"]);
        press(&mut a, "ctrl+t");
        assert_eq!((a.tabs.len(), a.tabs.index()), (2, 1));
        press(&mut a, "ctrl+Tab");
        assert_eq!(a.tabs.index(), 0);
        press(&mut a, "ctrl+w");
        assert_eq!(a.tabs.len(), 1);
    }

    #[test]
    fn places_take_focus_and_open() {
        let mut a = app();
        listed(&mut a, &["a"]);
        let _ = update(
            &mut a,
            Message::Conn(conn::Event::Reply(Reply::PlacesList(vec![
                Place {
                    kind: ec_fog_proto::PlaceKind::Home,
                    label: "Home".into(),
                    path: b"/home/u".to_vec(),
                },
                Place {
                    kind: ec_fog_proto::PlaceKind::Trash,
                    label: "Trash".into(),
                    path: b"/home/u/.local/share/Trash/files".to_vec(),
                },
            ]))),
        );
        press(&mut a, "Tab");
        assert_eq!(a.focus, Focus::Places);
        press(&mut a, "j");
        assert_eq!(a.place_sel, 1);
        press(&mut a, "k");
        press(&mut a, "Enter");
        assert_eq!(a.focus, Focus::List);
        assert_eq!(a.tabs.active().target(), b"/home/u");
        press(&mut a, "ctrl+b");
        assert!(!a.sidebar);
    }

    fn reply(app: &mut App, r: Reply) {
        let _ = update(app, Message::Conn(conn::Event::Reply(r)));
    }

    #[test]
    fn a_reloaded_config_rebinds_keys_live() {
        let mut a = app();
        listed(&mut a, &["a", "b", "c"]);
        press(&mut a, "ctrl+y");
        assert_eq!(a.tabs.active().selected, 0, "ctrl+y is unbound by default");
        // What ec-fogd pushes after a valid edit of fog.kdl.
        reply(
            &mut a,
            Reply::ConfigReloaded {
                text: String::new(),
                keys: vec![("down".into(), "ctrl+y".into())],
            },
        );
        press(&mut a, "ctrl+y");
        assert_eq!(a.tabs.active().selected, 1);
        // Text that does not parse changes nothing.
        reply(
            &mut a,
            Reply::ConfigReloaded {
                text: "bogus\n".into(),
                keys: Vec::new(),
            },
        );
        press(&mut a, "ctrl+y");
        assert_eq!(a.tabs.active().selected, 2);
    }

    /// `view-list` and `view-grid` are ctrl+1 and ctrl+2; the old toggle key
    /// (ctrl+g) is gone.
    #[test]
    fn ctrl_1_and_ctrl_2_choose_the_view() {
        let mut a = app();
        listed(&mut a, &["a", "b", "c"]);
        press(&mut a, "ctrl+2");
        assert_eq!(a.tabs.active().view, ViewMode::Grid);
        press(&mut a, "ctrl+2");
        assert_eq!(
            a.tabs.active().view,
            ViewMode::Grid,
            "grid again is a no-op"
        );
        press(&mut a, "ctrl+1");
        assert_eq!(a.tabs.active().view, ViewMode::List);
        press(&mut a, "ctrl+g");
        assert_eq!(a.tabs.active().view, ViewMode::List, "toggle-view is gone");
    }

    /// The context menu is the `context-menu` action: the menu key and
    /// Shift+F10 by default, and the defaults bind both.
    #[test]
    fn the_menu_key_and_shift_f10_open_the_selection_menu() {
        let keys = ec_fog_config::defaults().keys;
        let menu = keys.get(
            &chord(
                &Key::Named(Named::ContextMenu),
                &Key::Named(Named::ContextMenu),
                Modifiers::empty(),
            )
            .unwrap(),
        );
        assert_eq!(menu, Some(&Target::Action(Action::ContextMenu)));
        let mut a = app();
        listed(&mut a, &["a"]);
        press(&mut a, "Menu");
        assert!(
            matches!(a.overlay, Overlay::Context(_)),
            "the menu key opens the menu"
        );
        a.overlay = Overlay::None;
        press(&mut a, "shift+F10");
        assert!(
            matches!(a.overlay, Overlay::Context(_)),
            "shift+F10 opens the menu"
        );
    }

    #[test]
    fn the_search_field_takes_text_then_enter_searches_and_esc_clears() {
        let mut a = app();
        listed(&mut a, &["report.txt", "notes.md"]);
        press(&mut a, "ctrl+f");
        assert_eq!(a.focus, Focus::Search);
        // Unbound letters go to the field, not the list.
        press(&mut a, "r");
        press(&mut a, "e");
        press(&mut a, "p");
        assert_eq!(a.tabs.active().filter, "rep");
        assert_eq!(a.tabs.active().len(), 1);
        assert!(a.tabs.active().search.is_none());
        // Enter searches below and hands the keys to the results.
        press(&mut a, "Enter");
        assert_eq!(a.focus, Focus::List);
        let b = a.tabs.active();
        assert_eq!(b.search.as_ref().map(|s| s.query.as_str()), Some("rep"));
        assert!(b.searching());
        // Esc clears the text and the search, and the list keeps the keys.
        press(&mut a, "Esc");
        let b = a.tabs.active();
        assert!(b.search.is_none());
        assert!(b.filter.is_empty());
        press(&mut a, "j");
        assert_eq!(a.tabs.active().selected, 1);
    }

    #[test]
    fn a_bare_letter_in_the_list_still_filters_and_slash_still_edits_the_path() {
        let mut a = app();
        listed(&mut a, &["x"]);
        press(&mut a, "x");
        assert_eq!(a.tabs.active().filter, "x");
        press(&mut a, "Esc");
        press(&mut a, "~");
        assert!(matches!(a.overlay, Overlay::Path(_)));
    }

    fn kinds(app: &App) -> Vec<JobKind> {
        app.tray.jobs.iter().map(|j| j.kind).collect()
    }

    #[test]
    fn trash_goes_at_once_and_delete_only_after_a_confirm() {
        let mut a = app();
        listed(&mut a, &["a", "b"]);
        press(&mut a, "Delete");
        reply(&mut a, Reply::JobAccepted { id: 1 });
        assert_eq!(kinds(&a), [JobKind::Trash]);
        // Shift+Delete asks; Enter on the default is cancel.
        press(&mut a, "shift+Delete");
        assert!(matches!(&a.overlay, Overlay::Confirm(c) if !c.delete));
        press(&mut a, "Enter");
        assert!(matches!(a.overlay, Overlay::None));
        // Esc cancels too; only moving to "delete" and Enter deletes.
        press(&mut a, "shift+Delete");
        press(&mut a, "Esc");
        press(&mut a, "shift+Delete");
        press(&mut a, "Right");
        press(&mut a, "Enter");
        reply(&mut a, Reply::JobAccepted { id: 2 });
        assert_eq!(kinds(&a), [JobKind::Trash, JobKind::Delete]);
    }

    #[test]
    fn f2_renames_inline_and_refuses_a_slash() {
        let mut a = app();
        listed(&mut a, &["a", "b"]);
        press(&mut a, "F2");
        assert!(matches!(&a.overlay, Overlay::Name(n) if n.line.text() == "a"));
        press(&mut a, "/");
        press(&mut a, "Enter");
        assert!(matches!(&a.overlay, Overlay::Name(n) if n.error.is_some()));
        press(&mut a, "Backspace");
        press(&mut a, "x");
        press(&mut a, "Enter");
        assert!(matches!(a.overlay, Overlay::None));
        assert_eq!(a.tabs.active().want.as_deref(), Some(&b"ax"[..]));
        reply(&mut a, Reply::JobAccepted { id: 1 });
        assert_eq!(kinds(&a), [JobKind::Rename]);
        // Esc leaves without a job.
        press(&mut a, "ctrl+shift+n");
        press(&mut a, "d");
        press(&mut a, "Esc");
        assert!(matches!(a.overlay, Overlay::None));
    }

    /// `/w` holding folders `d`, `dd` and a file `f`.
    fn listed_with_dirs(app: &mut App) {
        let e = |n: &str, k| Entry::new(n.as_bytes().to_vec(), k);
        let _ = update(
            app,
            Message::Conn(conn::Event::Reply(Reply::DirSnapshot {
                path: b"/w".to_vec(),
                dir: 1,
                generation: 0,
                entries: vec![e("d", Kind::Dir), e("dd", Kind::Dir), e("f", Kind::File)],
                order: vec![0, 1, 2],
                complete: true,
            })),
        );
    }

    #[test]
    fn a_row_dropped_on_a_folder_moves_and_with_ctrl_copies() {
        let mut a = app();
        listed_with_dirs(&mut a);
        // Drag `f` over `d`: a move, the default.
        let _ = update(&mut a, Message::Lift(2));
        assert_eq!(a.drag.as_ref().unwrap().paths, [b"/w/f".to_vec()]);
        let _ = update(&mut a, Message::Hover(0));
        assert_eq!(a.drop_at(), Some(DropAt::Row(0)));
        let _ = update(&mut a, Message::Release);
        reply(&mut a, Reply::JobAccepted { id: 1 });
        assert_eq!(kinds(&a), [JobKind::Move]);
        assert!(a.drag.is_none());
        // With Ctrl held, onto a place: a copy.
        a.places = vec![Place {
            kind: PlaceKind::UserDir,
            label: "Docs".into(),
            path: b"/docs".to_vec(),
        }];
        a.mods = Modifiers::CTRL;
        let _ = update(&mut a, Message::Lift(2));
        let _ = update(&mut a, Message::PlaceHover(0));
        assert_eq!(a.drop_at(), Some(DropAt::Place(0)));
        let _ = update(&mut a, Message::Release);
        reply(&mut a, Reply::JobAccepted { id: 2 });
        assert_eq!(kinds(&a), [JobKind::Move, JobKind::Copy]);
    }

    #[test]
    fn a_drag_never_lands_on_itself_a_file_or_its_own_folder() {
        let mut a = app();
        listed_with_dirs(&mut a);
        let _ = update(&mut a, Message::Lift(0));
        // Over itself, over a file: nowhere.
        let _ = update(&mut a, Message::Hover(0));
        assert_eq!(a.drop_at(), None);
        let _ = update(&mut a, Message::Hover(2));
        assert_eq!(a.drop_at(), None);
        // A place inside the dragged folder, or the folder it is in.
        a.places = vec![
            Place {
                kind: PlaceKind::Bookmark,
                label: "in".into(),
                path: b"/w/d/sub".to_vec(),
            },
            Place {
                kind: PlaceKind::Bookmark,
                label: "here".into(),
                path: b"/w".to_vec(),
            },
        ];
        for i in 0..2 {
            let _ = update(&mut a, Message::PlaceHover(i));
            assert_eq!(a.drop_at(), None, "place {i}");
            let _ = update(&mut a, Message::PlaceUnhover(i));
        }
        // A sibling whose name only starts the same is fine.
        let _ = update(&mut a, Message::Hover(1));
        assert_eq!(a.drop_at(), Some(DropAt::Row(1)));
        let _ = update(&mut a, Message::Hover(2));
        let _ = update(&mut a, Message::Release);
        assert!(kinds(&a).is_empty(), "no job was sent");
    }

    #[test]
    fn escape_drops_the_drag_until_the_button_comes_up() {
        let mut a = app();
        listed_with_dirs(&mut a);
        let _ = update(&mut a, Message::Lift(2));
        let _ = update(&mut a, Message::Hover(0));
        press(&mut a, "Esc");
        assert!(a.drag.is_none());
        // Travel with the button still down does not pick it up again.
        let _ = update(&mut a, Message::Lift(2));
        assert!(a.drag.is_none());
        let _ = update(&mut a, Message::Release);
        assert!(kinds(&a).is_empty(), "no job was sent");
        // The next press can drag again.
        let _ = update(&mut a, Message::Lift(2));
        assert!(a.drag.is_some());
    }

    #[test]
    fn a_lost_release_drops_the_drag_instead_of_landing_it() {
        let mut a = app();
        listed_with_dirs(&mut a);
        let _ = update(&mut a, Message::Lift(2));
        let _ = update(&mut a, Message::Hover(0));
        // The button went down again: the drag's release never came.
        let _ = update(&mut a, Message::DragLost);
        let _ = update(&mut a, Message::Release);
        assert!(kinds(&a).is_empty(), "no job was sent");
    }

    #[test]
    fn copy_then_paste_asks_fogd_to_copy_here() {
        let mut a = app();
        listed(&mut a, &["a", "b"]);
        press(&mut a, "ctrl+c");
        assert_eq!(
            a.clip,
            Some(Clip {
                op: ClipOp::Copy,
                paths: vec![b"/w/a".to_vec()]
            })
        );
        press(&mut a, "ctrl+v");
        reply(&mut a, Reply::JobAccepted { id: 1 });
        assert_eq!(kinds(&a), [JobKind::Copy]);
        // A cut is pasted once.
        press(&mut a, "ctrl+x");
        a.clip.as_mut().unwrap().paths = vec![b"/x/a".to_vec()];
        press(&mut a, "ctrl+v");
        assert_eq!(a.clip, None);
    }

    #[test]
    fn a_cut_into_its_own_folder_sends_no_job_and_stays_cut() {
        let mut a = app();
        listed(&mut a, &["a", "b"]);
        press(&mut a, "ctrl+x");
        press(&mut a, "ctrl+v");
        reply(&mut a, Reply::JobAccepted { id: 1 });
        assert!(kinds(&a).is_empty(), "no job was sent");
        assert_eq!(
            a.tabs.active().notice,
            Some(Notice::Hint("already in this folder"))
        );
        assert_eq!(
            a.clip,
            Some(Clip {
                op: ClipOp::Cut,
                paths: vec![b"/w/a".to_vec()]
            })
        );
    }

    #[test]
    fn a_pasted_cut_is_not_pasted_again_from_the_system_clipboard() {
        let mut a = app();
        listed(&mut a, &["a"]);
        press(&mut a, "ctrl+x");
        a.clip.as_mut().unwrap().paths = vec![b"/x/a".to_vec()];
        let text = a.clip.as_ref().unwrap().uri_list();
        press(&mut a, "ctrl+v");
        reply(&mut a, Reply::JobAccepted { id: 1 });
        assert_eq!(kinds(&a), [JobKind::Move]);
        // Fog's clip is spent; the system clipboard still lists /x/a.
        let _ = update(&mut a, Message::ClipRead(Some(text)));
        assert_eq!(
            a.tabs.active().notice,
            Some(Notice::Hint("that cut was already pasted"))
        );
        assert_eq!(kinds(&a), [JobKind::Move]);
        // Anything else on it still pastes.
        let _ = update(&mut a, Message::ClipRead(Some("/y/b\n".into())));
        reply(&mut a, Reply::JobAccepted { id: 2 });
        assert_eq!(kinds(&a), [JobKind::Move, JobKind::Copy]);
    }

    #[test]
    fn a_new_listing_leaves_no_hover_behind() {
        let mut a = app();
        listed_with_dirs(&mut a);
        let _ = update(&mut a, Message::Hover(2));
        // The folder shrank past the hovered row.
        listed(&mut a, &["a"]);
        assert_eq!(a.motion.hovered, None);
        listed_with_dirs(&mut a);
        let _ = update(&mut a, Message::Hover(0));
        let _ = update(&mut a, Message::OpenRow(0));
        reply(
            &mut a,
            Reply::DirSnapshot {
                path: b"/w/d".to_vec(),
                dir: 2,
                generation: 0,
                entries: vec![Entry::new(b"x".to_vec(), Kind::File)],
                order: vec![0],
                complete: true,
            },
        );
        assert_eq!(a.tabs.active().path, b"/w/d");
        assert_eq!(a.motion.hovered, None);
    }

    #[test]
    fn an_undone_cut_paste_can_be_pasted_again() {
        let mut a = app();
        listed(&mut a, &["a"]);
        press(&mut a, "ctrl+x");
        a.clip.as_mut().unwrap().paths = vec![b"/x/a".to_vec()];
        let text = a.clip.as_ref().unwrap().uri_list();
        press(&mut a, "ctrl+v");
        reply(&mut a, Reply::JobAccepted { id: 1 });
        reply(
            &mut a,
            Reply::Journaled {
                id: 1,
                undoable: true,
            },
        );
        reply(
            &mut a,
            Reply::JobState {
                id: 1,
                state: JobStatus::Done,
            },
        );
        press(&mut a, "ctrl+z");
        for state in [JobStatus::Running, JobStatus::Done] {
            reply(&mut a, Reply::JobState { id: 2, state });
        }
        // The files are back at /x: the cut pastes again.
        let _ = update(&mut a, Message::ClipRead(Some(text)));
        reply(&mut a, Reply::JobAccepted { id: 3 });
        assert_eq!(kinds(&a).len(), 3);
        assert_ne!(
            a.tabs.active().notice,
            Some(Notice::Hint("that cut was already pasted"))
        );
    }

    #[test]
    fn a_conflict_takes_the_keys_until_answered() {
        let mut a = app();
        listed(&mut a, &["a"]);
        press(&mut a, "ctrl+c");
        press(&mut a, "ctrl+v");
        reply(&mut a, Reply::JobAccepted { id: 7 });
        let conflict = |a: &mut App| {
            reply(
                a,
                Reply::JobState {
                    id: 7,
                    state: JobStatus::Conflict {
                        src: b"/w/a".to_vec(),
                        dest: b"/w/a".to_vec(),
                    },
                },
            )
        };
        conflict(&mut a);
        assert_eq!(a.conflicts.len(), 1);
        // `j` is not a list move while the dialog is up.
        press(&mut a, "j");
        press(&mut a, "a");
        assert!(a.conflicts[0].apply_all);
        press(&mut a, "k");
        assert!(a.conflicts.is_empty());
        conflict(&mut a);
        press(&mut a, "Esc");
        assert!(a.conflicts.is_empty());
    }

    #[test]
    fn places_are_walked_in_the_order_they_are_drawn() {
        let mut a = app();
        listed(&mut a, &["a"]);
        let place = |kind, label: &str| Place {
            kind,
            label: label.into(),
            path: format!("/{label}").into_bytes(),
        };
        // ec-fogd's order: bookmarks before trash before mounts.
        let _ = update(
            &mut a,
            Message::Conn(conn::Event::Reply(Reply::PlacesList(vec![
                place(PlaceKind::Home, "home"),
                place(PlaceKind::Bookmark, "mark"),
                place(PlaceKind::Trash, "trash"),
                place(PlaceKind::Mount, "usb"),
                place(PlaceKind::UserDir, "docs"),
            ]))),
        );
        let labels: Vec<&str> = a.places.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["home", "docs", "mark", "usb", "trash"]);
        press(&mut a, "Tab");
        for _ in 0..3 {
            press(&mut a, "j");
        }
        press(&mut a, "Enter");
        assert_eq!(a.tabs.active().target(), b"/usb");
    }

    fn drive(id: &str, mount: Option<&str>) -> ec_fog_proto::Drive {
        ec_fog_proto::Drive {
            id: id.into(),
            label: "Stick".into(),
            size: 8 << 30,
            mount_point: mount.map(|m| m.as_bytes().to_vec()),
            ejectable: true,
        }
    }

    #[test]
    fn a_click_on_an_unmounted_drive_mounts_it_then_visits_it() {
        let mut a = app();
        listed(&mut a, &["a"]);
        reply(
            &mut a,
            Reply::Drives {
                drives: vec![drive("/dev/a", None)],
            },
        );
        let _ = update(&mut a, Message::DriveOpen("/dev/a".into()));
        assert_eq!(a.drives.busy("/dev/a").map(|b| b.op), Some(DriveOp::Mount));
        // A second click while it mounts sends nothing new.
        let _ = update(&mut a, Message::DriveOpen("/dev/a".into()));
        reply(
            &mut a,
            Reply::DriveDone {
                id: "/dev/a".into(),
                op: DriveOp::Mount,
                mount_point: Some(b"/run/media/u/A".to_vec()),
            },
        );
        assert_eq!(a.tabs.active().target(), b"/run/media/u/A");
        assert!(a.drives.busy("/dev/a").is_none());
    }

    #[test]
    fn a_tab_inside_a_drive_that_goes_away_moves_home() {
        let mut a = app();
        listed(&mut a, &["a"]);
        reply(
            &mut a,
            Reply::Drives {
                drives: vec![drive("/dev/a", Some("/run/media/u/A"))],
            },
        );
        let fx = a.tabs.active_mut().go(b"/run/media/u/A/docs".to_vec());
        let _ = a.apply_active(fx);
        assert_eq!(a.tabs.active().target(), b"/run/media/u/A/docs");
        reply(
            &mut a,
            Reply::Drives {
                drives: vec![drive("/dev/a", None)],
            },
        );
        assert_eq!(a.tabs.active().target(), b"/home/u");
    }

    #[test]
    fn the_keyboard_opens_a_drive_row_and_a_failure_is_said_in_words() {
        let mut a = app();
        listed(&mut a, &["a"]);
        let _ = update(
            &mut a,
            Message::Conn(conn::Event::Reply(Reply::PlacesList(vec![Place {
                kind: ec_fog_proto::PlaceKind::Home,
                label: "Home".into(),
                path: b"/home/u".to_vec(),
            }]))),
        );
        reply(
            &mut a,
            Reply::Drives {
                drives: vec![drive("/dev/a", None)],
            },
        );
        press(&mut a, "Tab");
        press(&mut a, "j");
        assert_eq!(a.place_sel, 1);
        press(&mut a, "Enter");
        assert_eq!(a.focus, Focus::List);
        assert!(a.drives.busy("/dev/a").is_some());
        reply(
            &mut a,
            Reply::DriveFailed {
                id: "/dev/a".into(),
                op: DriveOp::Mount,
                reason: ec_fog_proto::DriveFailure::NotAuthorized,
            },
        );
        assert_eq!(
            a.drives.status("/dev/a").map(|s| s.text()),
            Some("Mount failed: an administrator has to allow it".to_owned())
        );
    }

    #[test]
    fn a_drive_that_vanishes_closes_its_open_menu() {
        let mut a = app();
        listed(&mut a, &["a"]);
        reply(
            &mut a,
            Reply::Drives {
                drives: vec![drive("/dev/a", None)],
            },
        );
        let at = (10, 10);
        let subject = drive_subject(&a, "/dev/a").expect("listed");
        let _ = open_menu(&mut a, at, subject, Vec::new());
        assert!(matches!(a.overlay, Overlay::Context(_)));
        reply(&mut a, Reply::Drives { drives: Vec::new() });
        assert_eq!(a.overlay, Overlay::None);
    }

    #[test]
    fn custom_action_args_expand_cwd() {
        assert_eq!(expand_cwd("--cwd={cwd}", b"/a b"), "--cwd=/a b");
        assert_eq!(expand_cwd("x", b"/a"), "x");
        assert_eq!(expand_cwd("{cwd}{cwd}", b"/a"), "/a/a");
    }
}
