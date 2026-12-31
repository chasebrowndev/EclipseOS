// SPDX-License-Identifier: AGPL-3.0-only
//! Bar state and the update loop.
//!
//! The model is a single [`Snapshot`]. Every event the compositor pushes
//! triggers one refetch of the three lists rather than a delta merge: the
//! events carry enough to reconstruct the state, but a refetch is one round
//! trip on a socket we already hold and keeps the model single-sourced.
//!
//! One process draws a bar on every output. [`App`] holds what every bar
//! shares — the snapshot, the services' readings, the configuration — and
//! [`App::bars`] one [`Bar`] per output: its surface, fold, layout and
//! motion. The set follows the compositor's output list ([`reconcile`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use iced::window::Id;
use iced::{Subscription, Task};
use iced_layershell::actions::IcedNewPopupSettings;
use iced_layershell::reexport::PopupGravity;
use iced_layershell::to_layer_message;

use ec_services::status::{Battery, Network, Update};
use ec_ui::tokens::{self, bar, drawer};

use crate::conn::{BarConfig, BarPosition, Conn, FoldCurve, FoldStyle, LauncherStyle};
use crate::gpanel::Nav;
use crate::icons::Icons;
use crate::layout::{self, Pin};
use crate::model::Snapshot;
use crate::motion::{detent, settle, Drag};
use crate::program::Programs;
use crate::widgets::{self, GripEv};

/// The launcher binary the launcher button starts. The same name the
/// compositor's default keybind spawns (`abyss` config `Action::Spawn`), so
/// the button and the chord are one path and cannot drift.
pub const LAUNCHER: &str = "ec-launcher";

/// The longest the event thread waits between passes when the compositor is
/// quiet. Short enough that the clock's minute boundary is never more than
/// this late, long enough that an idle bar costs nothing. A compositor event
/// ends the wait at once.
const POLL: std::time::Duration = std::time::Duration::from_millis(500);

/// One turn of a drawer's spinner.
const SPIN_PERIOD: std::time::Duration = std::time::Duration::from_millis(ec_ui::tokens::motion::SPINNER_MS);

/// How long the event thread waits out a full channel before offering the
/// same message again. A paint, roughly.
const BACKPRESSURE: std::time::Duration = std::time::Duration::from_millis(8);

/// One line of the right-click menu.
///
/// The menu's contents are decided once, when it opens, and carried here
/// rather than recomputed in the view: the popup's height is a function of how
/// many lines there are, and a view that could disagree with the height the
/// popup was created at would clip its own last row. `Mute` in particular is
/// conditional — it is absent entirely for a window with no playback stream —
/// and asking the audio service again from the draw path would be a frame hitch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Close,
    Minimize,
    Unminimize,
    Mute,
    Unmute,
    NewInstance,
    /// "Pin to taskbar", on a window of an app that is not pinned yet.
    Pin,
    /// "Unpin", on a pinned app's chip, idle or running.
    Unpin,
}

/// Which tray applet a drawer is showing.
///
/// The drawer is a *container*, not one applet's popup: `Overflow` is the
/// general tray drawer — the home for every tray entry that is neither pinned
/// to the bar nor hidden — and `Network` and `Bluetooth` are the two radios'
/// own. Adding a tenant is a variant plus a body builder, never a new popup
/// path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawer {
    /// The wifi applet, opened from the signal cell.
    Network,
    /// The bluetooth applet.
    Bluetooth,
    /// The tray overflow, opened from the disclosure arrow.
    Overflow,
    /// The audio picker, opened from the volume cell.
    Audio,
    /// The month calendar, opened from the clock cell.
    Calendar,
    /// The battery reading and its power profile, opened from the battery cell.
    Battery,
    /// The bar's quick actions, opened from their cell.
    QuickActions,
    /// Every job in flight, opened from the progress cell (ADR 0065 amendment).
    Progress,
    /// The session actions and the pending Eclipse update, opened from the
    /// power glyph (ADR 0065 amendment, ADR 0085).
    Power,
    /// The notification history, opened from the bell (`mode "de"`).
    History,
    /// A group chip's window cards, opened from the chip (`mode "de"`).
    Group,
}

/// The keys the calendar drawer answers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalKey {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    /// Home or T: back to today.
    Today,
    Enter,
}

/// A group's drawer, while it is out (`mode "de"`): which group on which bar,
/// the cards' geometry it was opened at, and the state its handlers move.
/// The panel itself is the bar's drawer ([`crate::drawer::DrawerKind::Group`]);
/// this is what the drawer holds that the others do not.
#[derive(Debug)]
pub struct GroupOpen {
    pub owner: Id,
    /// The group's key (its case-folded app id).
    pub key: String,
    /// How many windows it was opened for; a different count reopens it.
    pub count: usize,
    pub geom: crate::gpanel::Geom,
    /// Where the grid is scrolled to.
    pub scroll: f32,
    /// The keyboard's card and the pointer's, by window handle.
    pub highlight: Option<u64>,
    /// The keyboard's card as an index, so a close leaves it on the same place.
    pub highlight_index: Option<usize>,
    pub hot: Option<u64>,
    /// The output's global top-left and logical height, when known.
    pub frame: Option<(f32, f32, f32)>,
    /// Which windows the compositor drew a thumbnail for, as its last reply
    /// said. `None`: no reply (no compositor, or not asked yet), so every card
    /// shows its placeholder.
    pub drawn: Option<Vec<u64>>,
    /// What the compositor was last asked to draw (and the hovered card), so the
    /// same set is never sent twice.
    pub sent: Option<(crate::gpanel::Thumbs, Option<u64>)>,
    /// Until then a lost focus does not close the drawer: a window closed from
    /// it moves the focus, and the drawer stays for the next close.
    pub keep_until: Option<Instant>,
}

/// How long after a close the drawer ignores the focus moving away.
const GROUP_KEEP: Duration = Duration::from_secs(3);
/// The thumbnails' heartbeat, well inside the compositor's 30 s timer.
pub const GROUP_BEAT: Duration = Duration::from_secs(10);

/// What an open popup is.
#[derive(Debug)]
pub enum Kind {
    /// A window's right-click menu.
    Menu { handle: u64, items: Vec<Item> },
    /// The tray overflow drawer, and the height its surface was created at.
    /// The view draws from live data; when that data would need a different
    /// height the popup is reopened at the new one rather than clipped (see
    /// [`reflow`]). The wifi and bluetooth drawers are not popups: they grow
    /// the bar's own surface (see [`crate::drawer`]).
    Drawer { which: Drawer, height: u32 },
    /// A StatusNotifierItem's own menu, fetched once when it opened.
    TrayMenu {
        id: String,
        entries: Vec<crate::radio::MenuEntry>,
    },
}

/// The one open popup. One at a time, as on any desktop: opening a second
/// closes the first, whichever kind each of them is and whichever bar it
/// hangs from.
#[derive(Debug)]
pub struct Popup {
    /// The popup surface. Also the key `view` branches on.
    pub id: Id,
    /// The bar it hangs from: its parent surface, and the bar a message from
    /// inside it acts for.
    pub owner: Id,
    pub kind: Kind,
}

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    /// The compositor's theme moved and the palette was re-applied (ADR 0084);
    /// nothing to do but let the views rebuild.
    ThemeChanged,
    /// The glass capability flipped (`decoration.blur.mode`). Nothing to do
    /// here: the message itself makes every bar redraw and pick up the new
    /// ground (GLASS-04).
    GlassCapability,
    /// Something changed; re-read the compositor.
    Refresh,
    /// A workspace pill was clicked. 1-based wire index.
    Switch(usize),
    /// A window chip was clicked while its window is up but not focused:
    /// bring it forward rather than send it away.
    Focus(u64),
    /// A window entry was middle-clicked, or `Close` was picked in the menu.
    Close(u64),
    /// A chip was middle-clicked. Under `de` a group closes the window its
    /// right-click would act on (the focused one), not its representative.
    CloseChip(u64),
    /// Send a window away, or bring it back — the chip's left click.
    ToggleMinimize(u64),
    /// A window entry was right-clicked: open its menu.
    Menu(u64),
    /// A tray applet was clicked: open (or, if it is already open, close) its
    /// drawer.
    Open(Drawer),
    /// Mute or unmute every playback stream the window's process owns.
    Mute(u64, bool),
    /// Start a second copy of the window's application.
    NewInstance(u64),
    /// An idle pinned chip was clicked: launch the app (ADR 0074), or bring
    /// the window forward if it is running somewhere this strip is not
    /// showing.
    LaunchPin(String),
    /// Add the window's app to `bar.pinned-apps`.
    Pin(u64),
    /// Remove the chip's app from `bar.pinned-apps`.
    Unpin(u64),
    /// Close the menu without acting: Escape, or a press on the bar that
    /// no cell took ([`Message::BarPress`]).
    Dismiss,
    /// A press on a surface that no widget took, and where it landed when it
    /// was a finger. On the bar it closes the open popup: abyss counts the
    /// parent bar as inside the popup's grab (`shell::popup_grab_button_press`),
    /// so the compositor will not dismiss it for us.
    BarPress(iced::window::Id, Option<iced::Point>),
    /// A press a cell took (a chip, a pager tile, a widget). The cell acts
    /// as usual; the start menu, if open and the press was outside its
    /// panel, closes alongside.
    CellPress(iced::window::Id, Option<iced::Point>),
    /// The pointer moved over a surface. The bar tracks it because a popup is
    /// positioned by a rectangle in its parent's coordinates, and the press
    /// that opens the menu is the only thing that knows where that is.
    Pointer(iced::window::Id, iced::Point),
    /// A surface went away — the compositor dismissed the popup, say.
    Closed(iced::window::Id),
    /// The bar's surface was sized. The task strip's whole ladder hangs off
    /// the width; the height says how far out the start menu's panel is, and
    /// is where its input region is kept in step (see [`sync_region`]).
    Sized(iced::window::Id, iced::Size),
    /// The launcher button was clicked: the start menu, or with
    /// `bar.launcher-style "centered"` the separate launcher.
    Launch,
    /// The compositor's `launcher` event (`open_launcher`, which the
    /// launcher keybind calls in menu style): toggle the start menu on the
    /// bar of this output.
    MenuOpen(u64),
    /// The compositor's `power` event: toggle the power drawer on the bar of
    /// this output, whether or not the power widget is on the bar.
    PowerOpen(u64),
    /// The start menu's search field changed.
    MenuQuery(String),
    /// An arrow key on a surface, and which: moves the start menu's
    /// selection by that many rows.
    MenuMove(iced::window::Id, i32),
    /// A window the compositor did not hold at launch now exists: the start
    /// menu that was waiting for an app closes.
    StartWindow(std::collections::BTreeSet<u64>),
    /// Enter in the search field: run the selected entry.
    MenuActivate,
    /// A result row was clicked. An index into the matches.
    MenuLaunch(usize),
    /// A surface lost the keyboard. A bar that loses it closes its menu.
    Unfocused(iced::window::Id),
    /// The system bus said something about network, bluetooth or battery.
    Status(Update),
    /// The compositor restated the focused output (ADR 0042). Everything the
    /// fold decision takes is here: the bar can see neither input nor the
    /// window stack, so idleness and fullscreen have to be told to it.
    OutputState {
        focused: u64,
        fullscreen: bool,
        idle: bool,
    },
    /// A fold waiting out its grace window with no slide yet to ride the
    /// frame clock on. Only sent while one is live.
    FoldTick,
    /// Oracle-Eyes' beacon moved (ADR 0055): `(debug, eye)`.
    Eye(bool, crate::eye::Eye),
    /// One frame of the eclipse mark's pupil, or the end of a hold between
    /// darts. Only sent while the pupil is moving or waiting to.
    EyeTick,
    /// A configuration reload succeeded. The `bar.*` keys may have moved, so
    /// re-read them; the event itself is payload-free by design.
    Reconfigured,
    /// The wi-fi drawer's switch.
    WifiEnable(bool),
    /// A network row was clicked. A secured network with no saved profile
    /// hands off to `ec-secret-prompt` instead of joining.
    WifiConnect(String),
    /// The current network's Disconnect.
    WifiDisconnect,
    /// The bluetooth drawer's switch.
    BtPower(bool),
    /// A device row was clicked: connect a paired device, pair a new one.
    BtConnect(String),
    BtDisconnect(String),
    /// The battery drawer's selector: ask the power-profiles daemon for one.
    PowerSet(ec_services::power_profiles::Profile),
    /// The battery drawer's "Smart power management" toggle: write
    /// `power.smart` and follow it.
    SmartPowerSet(bool),
    /// The power-profiles service said something.
    Power(ec_services::power_profiles::Event),
    /// The progress service's list changed: every job in flight, oldest first.
    Progress(Vec<ec_services::progress::Job>),
    /// A power row was pressed: a destructive one asks first, the rest run.
    PowerRow(ec_services::session::Action),
    /// The destructive row's Cancel.
    PowerCancel,
    /// An update row was pressed: ask for its inline Confirm.
    PowerUpdate(ec_services::updates::After),
    /// The update's Confirm: start the full upgrade, then the power action.
    PowerApply(ec_services::updates::After),
    /// logind's answer to the drawer's probe, or its refusal of an action.
    PowerAnswer(Vec<(ec_services::session::Action, ec_services::session::Availability)>),
    PowerRefused(String),
    /// The Eclipse update service said something: a pending count or an event.
    Updates(ec_services::updates::Update),
    /// A quick action's tile was pressed: its index in `quick_actions`.
    QuickAction(usize),
    /// A drawer's way out: start Settings on the named pane.
    OpenSettings(&'static str),
    /// A tray item was left-clicked.
    TrayActivate(String),
    /// A tray item was right-clicked: open its own menu.
    TrayMenu(String),
    /// A line of a tray item's menu was picked.
    TrayMenuClick(String, i32),
    /// The wifi, bluetooth or tray service said something.
    Radio(crate::radio::Feed),
    /// A widget's service reported, or the human used a widget (ADR 0065).
    Widget(widgets::Feed),
    /// The playback streams, which the per-window mute reads.
    Streams(Vec<ec_services::audio::Stream>),
    /// The audio service's sinks, and the default one's name.
    Outputs(Vec<ec_services::audio::Device>, Option<String>),
    /// Its sources (no monitors), and the default one's name.
    Inputs(Vec<ec_services::audio::Device>, Option<String>),
    /// An output row was picked: make it the default and move the streams.
    AudioOutput(String),
    AudioInput(String),
    /// The input level slider, `1.0` = 100%.
    InputVolume(f32),
    InputMute(bool),
    /// The calendar drawer: month back, month forward, back to today.
    CalPrev,
    CalNext,
    CalToday,
    /// A day cell was picked.
    CalSelect(i32, u32, u32),
    /// "Open in calendar": hand the selected day to the provider.
    CalOpenDay,
    /// An event row was picked: hand it to the provider.
    CalOpenEvent(String),
    /// The wheel over the grid: a month per notch, up is earlier.
    CalScroll(iced::mouse::ScrollDelta),
    /// A key while the calendar drawer is out.
    CalKey(CalKey),
    /// The calendar provider's feed.
    CalendarFeed(crate::calendar::Feed),
    /// A widget's grip, by widget key.
    Grip(String, GripEv),
    /// One frame of the bar's motion, stamped with the instant the compositor
    /// frame was drawn ([`iced::window::frames`]): every animation ticks to it,
    /// so a late frame catches up instead of skipping a step. Only sent while
    /// something moves.
    Frame(Instant),
    /// Debug previews: the next step of `HYPERION_PREVIEW_SCRIPT`.
    Script(u32),
    /// A group chip with several windows was clicked: list them (`mode "de"`).
    /// The chip's representative window.
    GroupOpen(u64),
    /// A row of a group's list was right-clicked: the window and its row.
    GroupMenu(u64, usize),
    /// The pointer came onto (`Some`) or left (`None`) a row of the group
    /// list, which takes its hover card and its close cross.
    GroupRowHover(Option<u64>),
    /// A window of the group list is to be closed: its middle click, its
    /// cross, or the Delete key on the keyboard's row.
    GroupClose(u64),
    /// The Delete key: closes the keyboard's row in a group list, and is the
    /// notification drawer's delete otherwise.
    GroupDelete,
    /// The group list's rows were scrolled to this offset (its own content
    /// space), so a row's card and its menu can be placed where it is drawn.
    GroupScroll(f32),
    /// The pointer came onto (`Some`) or left (`None`) a window chip, or the
    /// bar (`mode "de"`'s hover preview).
    ChipHover(Option<u64>),
    /// One tick of the hover debounce, alive only while a chip waits.
    HoverTick,
    /// The group drawer's heartbeat: the compositor drops thumbnails that are
    /// not refreshed within 30 s, so the current set is sent again.
    GroupBeat,
    /// The wheel over the desktop grid.
    PagerScroll(iced::mouse::ScrollDelta),
    /// What the notification service reported.
    History(crate::history::Report),
    /// The mode switch. The drawer stays open and follows the new mode live.
    HistoryMode(ec_services::notifications::Mode),
    /// Fold or unfold the history section.
    HistoryFold,
    /// List another step of the history.
    HistoryMore,
    /// A row was clicked: reveal its body, or hide it.
    HistoryToggle(u32),
    /// The pointer is on (`Some`) or left (`None`) a row.
    HistoryHot(Option<u32>),
    /// The Delete key: remove the row the keyboard is on.
    HistoryDelete,
    /// Dismiss one entry; clear them all; press a live entry's button.
    HistoryRemove(u32),
    /// The notification run was scrolled to this offset.
    HistoryScrolled(f32),
    HistoryClear,
    HistoryAction(u32, String),
    /// A message a surface's view produced, and that surface. The view is
    /// one function for every bar; this is how a click knows which bar it
    /// was on. See [`owner`].
    On(Id, Box<Message>),
    /// Look at the output list again: an output seen for the first time has
    /// waited out [`SETTLE`].
    Screens,
}

pub struct App {
    pub conn: Conn,
    pub snapshot: Snapshot,
    pub network: Network,
    /// `None` on a machine with no battery, and before the first reading. The
    /// bar draws nothing in both cases rather than inventing a 0%.
    pub battery: Option<Battery>,
    /// `app_id` → icon file, resolved when a snapshot arrives and never from
    /// the view. A directory walk in the draw path would be a frame hitch per
    /// window.
    pub icons: Icons,
    /// Terminal → foreground program, re-read from `/proc` with every
    /// snapshot; only the desktop-file name lookup is cached.
    pub programs: Programs,
    /// One bar per output, keyed by its layer surface.
    pub bars: HashMap<Id, Bar>,
    /// `--output NAME`: one bar on that connector and no reconciling. A
    /// debug path; the unit runs without it.
    pub pin: Option<String>,
    /// Outputs listed but not yet given a bar, and when each was first
    /// seen. See [`reconcile`].
    pub seen: HashMap<String, Instant>,
    /// A [`Message::Screens`] is already on its way.
    pub checking: bool,
    /// The one open popup, on whichever bar opened it.
    pub popup: Option<Popup>,
    /// The `bar.*` settings, re-read on every successful config reload.
    pub bar: BarConfig,
    /// The edge the surface is anchored to. A reload that changes
    /// `bar.position` moves it and re-asks every bar's anchor in the same
    /// pass, so the float-gap margin never lands on the other edge.
    pub edge: BarPosition,
    /// The last `output` event's payload, kept because the fold decision is
    /// recomputed on ticks and reloads, not only when the event arrives.
    pub focused_output: u64,
    pub fullscreen: bool,
    pub idle: bool,
    /// What the beacon last said, and where that has the pupil right now;
    /// [`Eye::Off`](crate::eye::Eye::Off) while `bar.eye` is off or nothing is
    /// listening.
    pub iris: crate::eye::Iris,
    /// Radio lists and tray items — what the drawers draw beyond the one-line
    /// status feed. See [`crate::radio`].
    pub radios: crate::radio::Radios,
    /// The tray item whose menu a right-click asked for, and the bar it was
    /// asked on. The entries arrive later; they open a sheet only if this
    /// still names the item, so a menu that answers after the user moved on
    /// never pops up.
    pub pending_menu: Option<(Id, String)>,
    /// `bar.tray.*`: which tray entries are pinned, in what order, and which
    /// are hidden.
    pub tray: crate::conn::TrayConfig,
    /// `bar.pinned-apps` resolved against the installed desktop entries
    /// (ADR 0074): the ids that have one, in list order. An id with no entry
    /// is not here and not drawn, but stays in `tray.pinned_apps`.
    pub pins: Vec<crate::pins::Pinned>,
    /// Pinned apps clicked and still without a window: their chip reads
    /// "Starting…" until the window is there or the wait runs out.
    pub starting_pins: Vec<crate::pins::Launch>,
    /// `mode` (ADR 0062), refetched on every `config` event. Decides whether
    /// the task strip draws window chips at all.
    pub mode: crate::model::Mode,
    /// Debug builds only: the popup `HYPERION_PREVIEW` asked for, opened on
    /// the first event that names the bar's surface. Always `None` in release.
    pub preview: Option<Preview>,
    /// Debug builds only: `HYPERION_PREVIEW_MENU`'s query, for the start
    /// menu to open with on the first bar that is sized. Always `None` in
    /// release.
    pub menu_preview: Option<String>,
    /// The bar sheet's own glass radius, live-synced to `bar.rounding`
    /// (BLUR-06) — distinct from [`menu_radius`] because the bar's corner is
    /// its own setting, not `decoration.rounding`.
    ///
    /// [`menu_radius`]: App::menu_radius
    pub bar_radius: f32,
    /// Every popup's glass radius (a context menu, the tray menu, a drawer),
    /// live-synced to `decoration.rounding` (BLUR-06) — the same value the
    /// rest of the desktop's glass uses, kept apart from [`bar_radius`].
    ///
    /// [`bar_radius`]: App::bar_radius
    pub menu_radius: f32,
    /// The compositor blurs under the bar (`decoration.blur.mode` is not
    /// `"off"`): the bar lays only a light tint on its material. Off, or
    /// with nothing answering, the bar paints the opaque fallback ground.
    pub blur: bool,
    /// The live eye's gold: `annotations.accent`, the colour the compositor
    /// draws Oracle-Eyes' picks in, so the eye and the picks are one yellow.
    /// [`color::accent()`](ec_ui::tokens::color::accent()) until the compositor
    /// says otherwise. Re-read on every config reload.
    pub eye_accent: iced::Color,
    /// The air around every bar's pill, from `general.gaps-out` (see
    /// [`Air`]). Re-read on every config reload.
    pub air: Air,
    /// `bar.widgets.*`, the `widget` blocks and the `animations` events, re-read on
    /// every successful config reload.
    pub widget_cfg: widgets::Config,
    /// What the widgets' services last said. Shared: every bar draws the
    /// same readings, and a click on any of them acts once.
    pub widgets: widgets::State,
    /// The audio service's playback streams, for the per-window mute.
    pub streams: Vec<ec_services::audio::Stream>,
    /// The audio picker's device lists.
    pub audio: crate::audio::Devices,
    /// The calendar drawer: the month in view, the selected day, the
    /// provider's events.
    pub calendar: crate::calendar::Calendar,
    /// The battery drawer's view of the power-profiles service.
    pub power: crate::widgets::battery::Power,
    /// `power.smart`: smart power management (game and low battery).
    pub smart_power: bool,
    /// The other four `power.*` settings.
    pub power_cfg: crate::auto_power::PowerCfg,
    auto_power_state: crate::auto_power::AutoPower,
    /// `bar { action … }`: the configured quick actions, gated. Read at start
    /// and on every reload, never from a draw.
    pub quick_actions: Vec<crate::widgets::quick_actions::Slot>,
    /// Every job the progress service reports, oldest first. Empty means the
    /// progress cell is zero width and draws nothing.
    pub progress: Vec<ec_services::progress::Job>,
    /// The highest estimated fill drawn per job id, so an estimate never goes
    /// backwards. Dropped with the job.
    pub progress_marks: HashMap<String, f32>,
    /// The power drawer's view: logind's answers, the pending Eclipse update and
    /// the apply in flight. Reset whenever the drawer closes.
    pub power_menu: crate::widgets::power::Menu,
    /// Debug previews only: when a widget fixture started. A fixture bar
    /// neither refetches nor starts services — the fixture stands in for
    /// both.
    pub fixture: Option<Instant>,
    /// `ui.show-key-hints`: the start menu draws its key-hint footer, and
    /// its panel is tall enough for it. Change it through [`set_key_hints`],
    /// which resizes an open panel to match.
    pub show_key_hints: bool,
    /// `launcher.menu.*` and `launcher.search.*`: the start menu's rows and
    /// what it indexes. Read at startup and on every `config` event.
    pub launcher_menu: crate::conn::MenuConfig,
    /// When the app started: the spinner's phase is read off it.
    pub epoch: Instant,
    /// `get_desktop_grid`, refetched with the snapshot while `mode` is `de`.
    /// `None` outside `de`, and when the compositor does not answer.
    pub grid: Option<ec_ipc::DesktopGrid>,
    /// The chip the pointer rests on, for the hover preview (`de`).
    pub hover: crate::hover::Hover,
    /// The open group drawer's state.
    pub group: Option<GroupOpen>,
    /// Windows that want the human's attention. The compositor does not report
    /// urgency yet, so this is only ever filled by a debug fixture.
    pub urgent: Vec<u64>,
    /// The notification history panel (`de`).
    pub history: crate::history::Panel,
    /// What the service was last told about the drawer being in front of the
    /// human, so a change is sent once and from one place ([`sync_viewing`]).
    pub history_viewing: bool,
    /// The wheel over the desktop grid, counted in notches.
    pub pager_wheel: widgets::Notches,
}

/// One output's bar: everything that depends on *where* it is drawn.
pub struct Bar {
    /// The bar's layer surface, chosen when it was asked for. Also a popup's
    /// parent.
    pub id: Id,
    /// The connector this bar is bound to (`DP-1`).
    pub output_name: String,
    /// The numeric id of that output, re-resolved by name against
    /// `get_outputs`. The compositor's workspace and window rows are keyed
    /// by this, not by the connector, so it is what the views filter on. `0`
    /// while unresolved: nothing is filtered and nothing folds.
    pub output_id: u64,
    /// Last known pointer position on the bar, in bar-local coordinates.
    pub cursor: iced::Point,
    /// The bar's own width in logical pixels, as the compositor last sized the
    /// surface. Zero until the first event names it.
    ///
    /// This is what makes the task strip's condensation a function of *room*
    /// rather than of a window count: the strip subtracts the fixed zones from
    /// it and divides what is left. A bar that did not know its own width
    /// could only ever guess, which is how chips came to run off the end.
    pub width: f32,
    /// The surface has been configured. A fold is pushed to it only after.
    pub mapped: bool,
    /// The height last asked of a top bar's surface ([`push_size`]), so a
    /// frame that moved only the drawn extent asks nothing.
    pub asked_h: u32,
    /// The margin on the anchored edge last sent ([`push_geometry`]), which
    /// says which way the bar is moving.
    pub asked_margin: i32,
    /// Where the bar is between shown, folded and hidden.
    pub fold: FoldState,
    /// The live eye's own layer surface, while there is one. See
    /// [`sync_eye`].
    pub eye_surface: Option<Id>,
    /// The solver's widget inputs as of the last [`relayout`], one per
    /// `widget_cfg.order` entry: what a cell's shell is drawn against.
    pub widget_inputs: Vec<layout::WidgetIn>,
    /// Where everything is going.
    pub layout: layout::Layout,
    /// How far everything has got there.
    pub motion: crate::motion::Bar,
    /// The start menu, with `bar.launcher-style "menu"`.
    pub menu: crate::menu::Menu,
    /// The wifi or bluetooth drawer, rolled out of the pill under its cell.
    pub drawer: crate::drawer::Drawer,
}

impl Bar {
    pub fn new(id: Id, output_name: String, output_id: u64, motion: ec_ui::motion::Motion) -> Self {
        let mut m = crate::motion::Bar::default();
        m.set_motion(motion);
        Bar {
            id,
            output_name,
            output_id,
            cursor: iced::Point::ORIGIN,
            width: 0.0,
            mapped: false,
            asked_h: 0,
            asked_margin: 0,
            fold: FoldState::default(),
            eye_surface: None,
            widget_inputs: Vec::new(),
            layout: layout::Layout::default(),
            motion: m,
            menu: crate::menu::Menu::new(motion),
            drawer: crate::drawer::Drawer::new(motion),
        }
    }
}

/// A popup a debug preview opens by itself, since nothing can click.
#[derive(Debug, Clone)]
pub enum Preview {
    Drawer(Drawer),
    /// A tray item's menu: the item's address and the fixture entries.
    TrayMenu(String, Vec<crate::radio::MenuEntry>),
    /// The context menu of the fixture's first window.
    ChipMenu,
    /// The window list of the first group with several windows (`de`).
    Group,
}

/// What the bar should be right now.
///
/// `Hidden` is not "folded further": a folded bar is still a bar and still
/// reserves its sliver, while a hidden one claims no exclusive zone at all so
/// a fullscreen video owns the whole output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldTarget {
    Shown,
    Folded,
    Hidden,
}

/// The fold state machine: a committed target, an in-flight slide, and a
/// decision still waiting out its grace window.
pub struct FoldState {
    pub target: FoldTarget,
    /// `bar.fold-style`: whether a fold moves the sheet or shrinks it.
    pub style: FoldStyle,
    /// How far the bar reaches from its screen edge, in logical pixels: the
    /// sheet plus the air between it and the edge. A folded `slide` bar is at
    /// zero, wholly off screen; a bouncing unfold passes the shown height.
    pub height: u32,
    to_h: u32,
    /// The slide itself, in fractional pixels so a reversal starts from where
    /// the bar really is rather than from the rounded `height`.
    slide: Slide,
    /// A fold decided but not yet committed, and when it was first seen. Only
    /// ever a fold: unfolding is immediate, because that is the direction a
    /// human is waiting on.
    pending: Option<(FoldTarget, std::time::Instant)>,
    /// The air around the pill, following the compositor's outer gap.
    pub air: Air,
}

impl Default for FoldState {
    fn default() -> Self {
        FoldState::with_air(Air::default())
    }
}

/// The air around the bar's pill, as layer-shell margin: `x` beside it and
/// `y` between it and the screen edge it is anchored to.
///
/// Both follow the compositor's outer gap — `general.gaps-out` across and the
/// effective `general.gaps-out-vertical` down — so the pill sits exactly as
/// far from the screen edge as a window would. `inner` is the effective
/// `general.gaps-in-vertical`: the bar is a neighbour, so the gap below the
/// pill is the gap between stacked windows. With nothing answering, the
/// compile-time [`bar::MARGIN_X`]/[`bar::MARGIN_Y`] stand in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Air {
    pub x: i32,
    pub y: i32,
    pub inner: i32,
}

impl Default for Air {
    fn default() -> Self {
        Air {
            x: bar::MARGIN_X as i32,
            y: bar::MARGIN_Y as i32,
            inner: bar::MARGIN_Y as i32,
        }
    }
}

impl Air {
    /// The strip a shown pill takes from its screen edge: the pill plus the
    /// air between it and the edge. What the fold slide lands on, so the
    /// last frame of an unfold and the settled pill reserve the same rows.
    pub fn shown_height(self) -> u32 {
        bar::PILL_H as u32 + self.edge()
    }

    /// The air between the sheet and its screen edge, never negative.
    pub(crate) fn edge(self) -> u32 {
        self.top() as u32
    }

    /// Where the pill's top edge sits: [`bar::RAISE`] closer to the screen
    /// edge than the outer gap. The pill is that much taller, so its far edge
    /// and the zone-plus-margin sum are where they were.
    pub(crate) fn top(self) -> i32 {
        (self.y - bar::RAISE as i32).max(0)
    }
}

/// What is moving the fold height.
///
/// A leg that starts from rest follows the configured `bar.fold-curve`. The
/// `spring` curve, and any leg that interrupts a slide still in flight, is a
/// spring seeded with the speed the bar had, so a reversal has neither a
/// position jump nor a velocity kink.
#[derive(Debug, Clone, Copy)]
enum Slide {
    Rest,
    Curve {
        from: f32,
        started: std::time::Instant,
    },
    Spring {
        from: f32,
        speed: f32,
        /// Damping ratio; below 1.0 it overshoots.
        zeta: f32,
        started: std::time::Instant,
    },
}

/// The overshoot `bar.fold-bounce 100` reaches, as a fraction of the travel.
const BOUNCE_MAX: f32 = 0.3;

/// The damping ratio whose first overshoot is `bounce` percent of
/// [`BOUNCE_MAX`].
fn damping(bounce: u32) -> f32 {
    if bounce == 0 {
        return 1.0;
    }
    let ln = (bounce.min(100) as f32 / 100.0 * BOUNCE_MAX).ln();
    -ln / (std::f32::consts::PI.powi(2) + ln * ln).sqrt()
}

/// Position and speed, `t` seconds into a spring released at `from` with
/// `speed`, settled on `to` by about `dur` seconds.
fn spring_at(from: f32, speed: f32, to: f32, zeta: f32, dur: f32, t: f32) -> (f32, f32) {
    let d = from - to;
    if zeta >= 1.0 {
        // (1 + k)·e^-k is half a percent at k = 7.43.
        let w = 7.43 / dur;
        let c = speed + w * d;
        let e = (-w * t).exp();
        return (to + (d + c * t) * e, (speed - w * c * t) * e);
    }
    let w = 6.0 / (zeta * dur);
    let wd = w * (1.0 - zeta * zeta).sqrt();
    let b = (speed + zeta * w * d) / wd;
    let (sin, cos) = (wd * t).sin_cos();
    let e = (-zeta * w * t).exp();
    let x = e * (d * cos + b * sin);
    (to + x, -zeta * w * x + e * wd * (b * cos - d * sin))
}

/// What the bar's layer surface is asked for: its height, its exclusive zone
/// and its layer-shell margin `(top, right, bottom, left)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub height: u32,
    pub zone: i32,
    pub margin: (i32, i32, i32, i32),
}

impl FoldState {
    /// A shown bar at rest with `air` around its pill.
    pub fn with_air(air: Air) -> Self {
        FoldState {
            target: FoldTarget::Shown,
            style: FoldStyle::default(),
            height: air.shown_height(),
            to_h: air.shown_height(),
            slide: Slide::Rest,
            pending: None,
            air,
        }
    }

    /// Take new air (a config reload moved `gaps-out`). A shown bar at rest
    /// moves straight to the new strip; one mid-slide lands on it.
    pub fn set_air(&mut self, air: Air) {
        let at_rest = self.height == self.to_h && matches!(self.slide, Slide::Rest);
        match self.target {
            FoldTarget::Shown => {
                if at_rest {
                    self.height = air.shown_height();
                }
                self.to_h = air.shown_height();
            }
            // Off screen is off screen in any air.
            _ if self.style == FoldStyle::Slide => {}
            // The folded strip floats in the same air, so it moves with it.
            FoldTarget::Folded => {
                let to_h = (self.to_h - self.air.edge()) + air.edge();
                if at_rest {
                    self.height = to_h;
                }
                self.to_h = to_h;
            }
            FoldTarget::Hidden => {}
        }
        self.air = air;
    }

    /// Take a new `bar.fold-style`, landing on the current target at once:
    /// the two styles' heights mean different things.
    pub fn restyle(&mut self, cfg: &BarConfig) {
        self.style = cfg.fold_style;
        self.to_h = target_height(cfg, self.target, self.air);
        self.height = self.to_h;
        self.slide = Slide::Rest;
    }

    /// True when the pill is in place: shown, and the slide has landed.
    pub fn pill(&self) -> bool {
        self.target == FoldTarget::Shown && !self.sliding() && self.height == self.air.shown_height()
    }

    /// The height of the drawn sheet: the strip less the air between it and
    /// its screen edge. What the view fills and the surface is sized to.
    pub fn sheet_height(&self) -> u32 {
        if self.style == FoldStyle::Slide {
            bar::PILL_H as u32
        } else if self.target == FoldTarget::Hidden {
            self.height
        } else {
            self.height.saturating_sub(self.air.edge()).max(1)
        }
    }

    /// The surface this state needs, anchored to `edge`.
    ///
    /// The drawn sheet fills its surface exactly: the compositor blurs the
    /// whole surface at `bar.rounding`, and any air left inside it would show
    /// as a blurred rim around the pill. So the float gap is layer-shell
    /// margin — [`Air::x`] on both sides and [`Air::y`] on the anchored edge,
    /// the pill and the folded strip alike.
    ///
    /// The strip floats in the pill's air rather than sitting flush against
    /// the screen edge: flush, its capsule ends were cut in half by the edge
    /// and it read as a straight rule. And because the margin never changes,
    /// the fold is one capsule shrinking in place — the height and the
    /// compositor's `min(bar.rounding, h / 2)` mask radius both move
    /// continuously through the slide, with no jump to the edge where the
    /// pill gives way to the strip. Only a hidden bar, which draws nothing,
    /// drops its air.
    ///
    /// wlr-layer-shell adds the anchored edge's margin to the zone (abyss:
    /// `shell::accumulate_non_exclusive_zone`), and abyss then insets the
    /// tiling area by `gaps-out-vertical` on every edge. The pill's zone
    /// trades that inset for [`Air::inner`], so screen → pill is
    /// `gaps-out-vertical` and pill → window is `gaps-in-vertical`, the same
    /// rhythm as window → window. A hidden bar reserves nothing.
    pub fn geometry(&self, edge: BarPosition) -> Geometry {
        if self.style == FoldStyle::Slide {
            return self.slide_geometry(edge);
        }
        let side = self.air.x;
        let height = self.sheet_height();
        let air = if self.target == FoldTarget::Hidden {
            0
        } else {
            self.air.edge() as i32
        };
        // Only the landed pill trades the tiling inset for `gaps-in`; the
        // folded strip keeps the plain edge rhythm.
        let below = if self.pill() {
            self.air.inner - self.air.y
        } else {
            0
        };
        let zone = if self.target == FoldTarget::Hidden && self.height == self.to_h {
            0
        } else {
            (height as i32 + below).max(0)
        };
        let margin = match edge {
            BarPosition::Top => (air, side, 0, side),
            BarPosition::Bottom => (0, side, air, side),
        };
        Geometry { height, zone, margin }
    }

    /// `bar.fold-style "slide"`: the sheet keeps its size and the margin on
    /// its edge carries it off screen. The zone shrinks in proportion, so
    /// windows take the space, and stops at the shown reservation: a bounce
    /// moves the bar and never the windows.
    fn slide_geometry(&self, edge: BarPosition) -> Geometry {
        let side = self.air.x;
        let height = self.sheet_height();
        let shown = self.air.shown_height() as i32;
        let h = self.height as i32;
        let margin = h - height as i32;
        let reserve = ((shown + self.air.inner - self.air.y) * h.min(shown) / shown).max(0);
        // Wholly off, `-1`: placed against the output itself, so no other
        // bar's zone can push it back into view.
        let zone = if h == 0 && !self.sliding() {
            -1
        } else {
            reserve - margin
        };
        let margin = match edge {
            BarPosition::Top => (margin, side, 0, side),
            BarPosition::Bottom => (0, side, margin, side),
        };
        Geometry { height, zone, margin }
    }

    /// True while something still needs a tick: an unfinished slide, or a fold
    /// sitting out its grace. Drives whether the tick subscription exists at
    /// all, so a settled bar costs no wakeups.
    pub fn animating(&self) -> bool {
        self.sliding() || self.pending.is_some()
    }

    /// A slide is in flight: it rides the frame clock.
    pub fn sliding(&self) -> bool {
        !matches!(self.slide, Slide::Rest)
    }
}

/// How long a fold decision has to hold before it is committed. Unfolds skip
/// this entirely. Long enough to swallow the double event of a pointer
/// crossing an output boundary, short enough not to read as lag.
const FOLD_GRACE: std::time::Duration = std::time::Duration::from_millis(120);

/// The bar's frame clock: 30 fps (about 33 ms). Every animation tick in the bar
/// runs at this rate: the fold slide, the motion clock (chips, drawers, the
/// start menu, the calendar) and the visualizer's tap. Motion is time-based
/// (`tick(now)`), so a slower tick only means fewer frames; durations and
/// curves are unchanged. Bar-local on purpose: the shared `FRAME_MS` token is
/// also read by the launcher and the toasts.
const FRAME_TICK: std::time::Duration = std::time::Duration::from_millis(33);

/// The clock while a bar is folding or unfolding: the whole sheet moving
/// shows 30 fps as judder.
const SLIDE_TICK: std::time::Duration = std::time::Duration::from_millis(16);

/// A hidden bar still owns a surface; layer-shell has no zero-height one. One
/// transparent pixel with no exclusive zone is the closest thing to gone.
const HIDDEN_HEIGHT: u32 = 1;

/// The pure half of the fold decision: no `App`, no clock, no socket.
///
/// `output_id == 0` is the single-output dev run (no `--output`), which never
/// folds. `fullscreen` is reported for the *focused* output, so it only hides
/// this bar when this bar is on it.
pub fn decide(bar: &BarConfig, output_id: u64, focused: u64, fullscreen: bool, idle: bool) -> FoldTarget {
    if output_id == 0 {
        return FoldTarget::Shown;
    }
    if fullscreen && focused == output_id {
        return FoldTarget::Hidden;
    }
    let inactive = bar.fold_when_inactive && focused != output_id;
    if inactive || (bar.fold_when_idle && idle) {
        return FoldTarget::Folded;
    }
    FoldTarget::Shown
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// The spinner's turn, in revolutions: one every [`SPIN_PERIOD`], so every
    /// spinner on screen is at the same angle. The frame tick runs while
    /// something spins (see [`App::spinning`]).
    pub fn spin_phase(&self) -> f32 {
        (self.epoch.elapsed().as_secs_f32() / SPIN_PERIOD.as_secs_f32()).fract()
    }

    /// The progress ring's turn, in revolutions of `PROGRESS_SPIN_MS`. Read by
    /// every ring on screen, so they agree, like [`App::spin_phase`].
    pub fn progress_phase(&self) -> f32 {
        let period = std::time::Duration::from_millis(tokens::motion::PROGRESS_SPIN_MS);
        (self.epoch.elapsed().as_secs_f32() / period.as_secs_f32()).fract()
    }

    /// An indeterminate job is in flight, the progress cell is in the bar and
    /// motion is on: the frame clock turns the ring. `false` otherwise, so a
    /// bar with no progress, or only determinate jobs, wakes nothing.
    pub fn progress_turning(&self) -> bool {
        !self.widget_cfg.motion.snaps()
            && self.widget_cfg.order.contains(&widgets::WidgetId::Progress)
            && self.progress.iter().any(|job| job.fraction.is_none())
    }

    /// Something in an open drawer is waiting on the radio: a wifi scan, or a
    /// join. The frame clock stays alive for it.
    pub fn spinning(&self) -> bool {
        ((self.radios.wifi_scanning || self.radios.connecting.is_some())
            && self.bars.values().any(|b| b.drawer.showing()))
            || !self.starting_pins.is_empty()
    }

    pub fn new() -> Self {
        let mut conn = Conn::new();
        let snapshot = conn.snapshot();
        let bar = conn.bar_config();
        let tray = conn.tray_config();
        let mode = conn.mode();
        let bar_radius = conn
            .glass_radius("bar.rounding")
            .unwrap_or(ec_ui::tokens::bar::RADIUS_SHEET);
        let menu_radius = conn
            .glass_radius("decoration.rounding")
            .unwrap_or(ec_ui::tokens::radius::WINDOW);
        let blur = conn.blur().unwrap_or(false);
        let eye_accent = conn.eye_accent().unwrap_or(ec_ui::tokens::color::accent());
        let air = conn.air().unwrap_or_default();
        // The focused output now, so a bar opened on any other one folds
        // from its first frame rather than on the next output event.
        let (_, focused) = conn.outputs();
        let widget_cfg = conn.widgets_config();
        let (launcher_menu, hints) = conn.menu_config();
        let (smart_power, power_cfg) = conn.power_config();
        let mut app = App {
            conn,
            snapshot,
            network: Network::default(),
            battery: None,
            icons: Icons::new(),
            programs: Programs::new(),
            bars: HashMap::new(),
            pin: None,
            seen: HashMap::new(),
            checking: false,
            popup: None,
            edge: bar.position,
            bar,
            focused_output: focused.unwrap_or(0),
            fullscreen: false,
            idle: false,
            iris: crate::eye::Iris::default(),
            radios: crate::radio::Radios::default(),
            pending_menu: None,
            tray,
            pins: Vec::new(),
            starting_pins: Vec::new(),
            mode,
            preview: None,
            menu_preview: None,
            bar_radius,
            menu_radius,
            blur,
            eye_accent,
            air,
            widget_cfg,
            widgets: widgets::State::default(),
            streams: Vec::new(),
            audio: crate::audio::Devices::default(),
            calendar: crate::calendar::Calendar::default(),
            power: crate::widgets::battery::Power::default(),
            smart_power,
            power_cfg,
            auto_power_state: crate::auto_power::AutoPower::default(),
            quick_actions: crate::widgets::quick_actions::load(),
            progress: Vec::new(),
            progress_marks: HashMap::new(),
            power_menu: crate::widgets::power::Menu::default(),
            fixture: None,
            show_key_hints: true,
            launcher_menu,
            epoch: Instant::now(),
            grid: None,
            hover: crate::hover::Hover::default(),
            group: None,
            urgent: Vec::new(),
            history: crate::history::Panel::default(),
            history_viewing: false,
            pager_wheel: widgets::Notches::default(),
        };
        // No bar exists yet, so there is nothing to resize: the task is empty.
        let _ = set_key_hints(&mut app, hints);
        refresh_pins(&mut app);
        app.icons.warm(&app.snapshot.windows);
        app.programs.fill(&mut app.snapshot.windows);
        #[cfg(debug_assertions)]
        preview(&mut app);
        let _ = apply_mode(&mut app);
        if app.fixture.is_none() {
            crate::services::configure(&app.widget_cfg);
            crate::services::remind(app.bar.update_reminders);
            // The power drawer's rows are answered before its first open, so
            // it opens formed. The probe runs on a thread; its answers come
            // back through the services' drain.
            crate::services::probe_session();
        }
        if app.mode == crate::model::Mode::De && app.fixture.is_none() && !fixture_pinned() {
            app.grid = app.conn.desktop_grid();
        }
        app
    }
}

/// Start the launcher, detached.
///
/// The bar holds no capability of its own (ADR 0038) — this is an ordinary
/// `execvp` of a sibling binary, exactly what the keybind does, and a failure
/// to spawn is the launcher's absence and not the bar's business to narrate
/// in a 44px row.
///
/// One launcher at a time: the child is kept so a second click on a launcher
/// that is still up does nothing rather than stacking a second window, and so
/// a launcher that has since exited is reaped instead of left a zombie.
///
/// The same holds for every sibling the bar starts — Settings from a drawer's
/// link, the secret prompt from a secured network — so the slot is keyed by
/// binary: one of each, never two password prompts stacked.
/// The siblings the bar has started and not yet reaped, by binary.
#[cfg(not(test))]
fn children() -> &'static std::sync::Mutex<std::collections::HashMap<&'static str, std::process::Child>> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CHILDREN: OnceLock<Mutex<HashMap<&'static str, std::process::Child>>> = OnceLock::new();
    CHILDREN.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Reap every sibling that has exited. A child nobody waits for stays
/// `<defunct>` under the bar until the next `spawn_once` of the same binary,
/// which for a launcher that closed is however long until it is next opened.
#[cfg(not(test))]
fn reap_children() {
    let mut slots = match children().lock() {
        Ok(slots) => slots,
        Err(poisoned) => poisoned.into_inner(),
    };
    slots.retain(|_, child| matches!(child.try_wait(), Ok(None)));
}

#[cfg(not(test))]
fn spawn_once(bin: &'static str, args: &[&str]) {
    let mut slots = match children().lock() {
        Ok(slots) => slots,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(child) = slots.get_mut(bin) {
        match child.try_wait() {
            // Still up. That window is already the user's answer.
            Ok(None) => return,
            // Exited: reaped by this very call, so the slot is free again.
            Ok(Some(_)) | Err(_) => {
                slots.remove(bin);
            }
        }
    }
    match std::process::Command::new(bin).args(args).spawn() {
        Ok(child) => {
            slots.insert(bin, child);
        }
        // The bar cannot narrate this in a 44px row, but it must not swallow
        // it either: stderr is the bar's journal unit. Only the binary is
        // named — the arguments may carry an SSID.
        Err(e) => eprintln!("ec-hyperion-bar: cannot start {bin}: {e}"),
    }
}

#[cfg(test)]
fn spawn_once(_bin: &'static str, _args: &[&str]) {}

/// Where the resident launcher listens: `ec-launcher`'s `resident::socket_path`,
/// restated because the bar must not depend on that crate. Change one, change
/// the other.
#[cfg(not(test))]
fn launcher_socket() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let display = display.rsplit('/').next().unwrap_or("");
    let mut path = std::path::PathBuf::from(dir);
    path.push(format!("ec-launcher-{display}.sock"));
    Some(path)
}

/// Show or hide the centred launcher.
///
/// A resident launcher (`ec-launcher --resident`, started by
/// [`prewarm_launcher`]) answers on its socket and does the rest: the process,
/// the GPU device and the pipelines are already there. With none listening —
/// not started yet, crashed, a stale socket — this is the old path, a one-shot
/// launcher through [`spawn_once`], and a new resident is armed so the next
/// open is warm.
#[cfg(not(test))]
fn open_launcher() {
    use std::io::Write;
    let delivered = launcher_socket()
        .and_then(|path| std::os::unix::net::UnixStream::connect(path).ok())
        .and_then(|mut stream| {
            stream
                .set_write_timeout(Some(std::time::Duration::from_millis(250)))
                .ok()?;
            writeln!(stream, "toggle").ok()
        })
        .is_some();
    if !delivered {
        spawn_once(LAUNCHER, &[CENTERED]);
        PREWARM.store(PREWARM_IDLE, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
fn open_launcher() {}

#[cfg(not(test))]
const PREWARM_IDLE: u8 = 0;
#[cfg(not(test))]
const PREWARM_DONE: u8 = 1;
#[cfg(not(test))]
static PREWARM: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(PREWARM_IDLE);

/// Start the resident launcher once the bar has been up a few seconds, so
/// the first open after login is no colder than the tenth, and reap exited
/// children. Called after every message, so it rate-limits itself to one
/// check a second: no timer of its own, one `waitpid(WNOHANG)` per child per
/// second at most while the bar is busy, nothing while it is idle.
///
/// A resident that dies is noticed here (its slot is reaped) and replaced,
/// unless it lived under [`RESIDENT_MIN_LIFE`]: one that dies on start-up is
/// not restarted in a loop, and is only re-armed by [`open_launcher`] falling
/// back.
#[cfg(not(test))]
fn prewarm_launcher() {
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// Long enough that the bar's own first frames and the compositor's
    /// start-up burst are not competing with a second wgpu init.
    const SETTLE: Duration = Duration::from_secs(3);
    const CHECK_EVERY: Duration = Duration::from_secs(1);
    static BORN: OnceLock<Instant> = OnceLock::new();
    static LAST_CHECK: Mutex<Option<Instant>> = Mutex::new(None);
    static CHILD: Mutex<Option<(std::process::Child, Instant)>> = Mutex::new(None);

    let born = *BORN.get_or_init(Instant::now);
    let now = Instant::now();
    if now.duration_since(born) < SETTLE {
        return;
    }
    {
        let mut last = match LAST_CHECK.lock() {
            Ok(l) => l,
            Err(p) => p.into_inner(),
        };
        if last.is_some_and(|t| now.duration_since(t) < CHECK_EVERY) {
            return;
        }
        *last = Some(now);
    }
    reap_children();
    let mut slot = match CHILD.lock() {
        Ok(slot) => slot,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some((child, started)) = slot.as_mut() {
        if matches!(child.try_wait(), Ok(None)) {
            return;
        }
        // Exited, and try_wait reaped it. A quick death is not retried here.
        let lived = now.duration_since(*started);
        *slot = None;
        if lived < RESIDENT_MIN_LIFE {
            PREWARM.store(PREWARM_DONE, Ordering::Relaxed);
            return;
        }
        PREWARM.store(PREWARM_IDLE, Ordering::Relaxed);
    }
    if PREWARM.load(Ordering::Relaxed) == PREWARM_DONE {
        return;
    }
    match std::process::Command::new(LAUNCHER).arg("--resident").spawn() {
        Ok(child) => *slot = Some((child, now)),
        Err(e) => eprintln!("ec-hyperion-bar: cannot start the resident {LAUNCHER}: {e}"),
    }
    PREWARM.store(PREWARM_DONE, Ordering::Relaxed);
}

/// A resident that exits sooner than this after starting is not restarted
/// by the bar's own check.
#[cfg(not(test))]
const RESIDENT_MIN_LIFE: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(test)]
fn prewarm_launcher() {}

/// The Settings binary a drawer's link starts, with the pane as its argument.
pub const SETTINGS: &str = "ec-settings";

/// The password prompt: a separate process whose whole surface is `secret`
/// (ADR 0053), so the passphrase never passes through the bar.
pub const SECRET_PROMPT: &str = "ec-secret-prompt";

/// `HYPERION_PREVIEW=network|bluetooth|overflow|audio|calendar|traymenu|widgets-menu|bar`
/// fills the radios and the tray with a fixture and, for a drawer, opens it
/// as soon as the bar has a surface — so a drawer can be screenshotted on a
/// machine with no service behind it and no way to click. `widgets-menu` is
/// the widget strip with the first window's context menu open. Debug builds
/// only.
#[cfg(debug_assertions)]
fn preview(app: &mut App) {
    // `HYPERION_PREVIEW_MENU=<query>`: the start menu, open on that query
    // (empty for the A-to-Z list), since nothing can click the button.
    app.menu_preview = std::env::var("HYPERION_PREVIEW_MENU").ok();
    let Ok(which) = std::env::var("HYPERION_PREVIEW") else {
        return;
    };
    app.radios = crate::radio::Radios::preview();
    crate::widgets::battery::preview(&mut app.power);
    app.smart_power = crate::widgets::battery::preview_auto_power();
    app.network = Network::Wifi {
        id: "abyss-5g".to_owned(),
        strength: 82,
    };
    app.progress = crate::preview::preview_progress(if which == "progress" { "several" } else { "none" });
    crate::widgets::progress::track(&app.progress, &mut app.progress_marks, Instant::now());
    if which == "power" {
        crate::widgets::power::preview(&mut app.power_menu);
    }
    app.preview = match which.as_str() {
        "network" => Some(Preview::Drawer(Drawer::Network)),
        "progress" => Some(Preview::Drawer(Drawer::Progress)),
        "power" => Some(Preview::Drawer(Drawer::Power)),
        "bluetooth" => Some(Preview::Drawer(Drawer::Bluetooth)),
        "overflow" => Some(Preview::Drawer(Drawer::Overflow)),
        "audio" => Some(Preview::Drawer(Drawer::Audio)),
        "calendar" => Some(Preview::Drawer(Drawer::Calendar)),
        "battery" => {
            app.battery = Some(crate::preview::preview_battery());
            Some(Preview::Drawer(Drawer::Battery))
        }
        "quick-actions" => {
            app.quick_actions = crate::widgets::quick_actions::preview_slots();
            Some(Preview::Drawer(Drawer::QuickActions))
        }
        "traymenu" => Some(Preview::TrayMenu(
            "org.syncthing".to_owned(),
            crate::radio::preview_menu(),
        )),
        "widgets" | "widgets-idle" | "widgets-menu" => {
            let output = app.conn.outputs().0.first().map_or(0, |o| o.0);
            crate::preview::widgets(app, which == "widgets-idle", output);
            (which == "widgets-menu").then_some(Preview::ChipMenu)
        }
        "groups" | "history" | "history-open" | "history-quiet" | "history-dnd" | "history-long"
        | "history-bell" | "history-empty" | "history-flood" => {
            let output = app.conn.outputs().0.first().map_or(0, |o| o.0);
            crate::preview::widgets(app, true, output);
            crate::preview::de(app, output);
            match which.as_str() {
                "history-empty" => {
                    use crate::history::Report;
                    app.history.apply(Report::Unread {
                        count: 0,
                        entries: Vec::new(),
                        read_total: 0,
                    });
                    app.history.begin_open();
                    app.history.apply(Report::Read {
                        entries: Vec::new(),
                        total: 0,
                        offset: 0,
                    });
                }
                "history-open" => app.history.set_expanded(true),
                "history-quiet" => app.history.set_mode(ec_services::notifications::Mode::Quiet),
                "history-dnd" => app.history.set_mode(ec_services::notifications::Mode::Dnd),
                "history-long" => {
                    use crate::history::Report;
                    app.history.set_expanded(true);
                    let at = crate::history::now();
                    let many = (10..22)
                        .rev()
                        .map(|id| ec_services::notifications::HistoryEntry {
                            id,
                            app_name: "updater".to_owned(),
                            app_icon: String::new(),
                            summary: format!("Update {id} installed"),
                            body: String::new(),
                            urgency: ec_services::notifications::Urgency::Normal,
                            timestamp: at.saturating_sub(u64::from(id) * 3600),
                            actions: Vec::new(),
                            live: false,
                        })
                        .collect();
                    app.history.apply(Report::Read {
                        entries: many,
                        total: 22,
                        offset: 4,
                    });
                    app.history.grow();
                    app.history.toggle(7);
                }
                "history-flood" => {
                    // 26 arrived while open (the service reports a page of
                    // four and the count), then the history unfolded.
                    use crate::history::Report;
                    let at = crate::history::now();
                    let e = |id: u32, body: &str| ec_services::notifications::HistoryEntry {
                        id,
                        app_name: "updater".to_owned(),
                        app_icon: String::new(),
                        summary: format!("Update {id} installed"),
                        body: body.to_owned(),
                        urgency: ec_services::notifications::Urgency::Normal,
                        timestamp: at.saturating_sub(u64::from(id) * 600),
                        actions: Vec::new(),
                        live: false,
                    };
                    app.history.begin_open();
                    app.history.apply(Report::Unread {
                        count: 26,
                        entries: (23..=26)
                            .rev()
                            .map(|i| {
                                e(
                                    i,
                                    if i == 25 {
                                        "Installed 3 packages\nRestart to apply"
                                    } else {
                                        ""
                                    },
                                )
                            })
                            .collect(),
                        read_total: 0,
                    });
                    app.history.absorb();
                    // The service has marked them all read since.
                    app.history.apply(Report::Unread {
                        count: 0,
                        entries: Vec::new(),
                        read_total: 26,
                    });
                    app.history.set_expanded(true);
                    app.history.apply(Report::Read {
                        entries: (1..=22).rev().map(|i| e(i, "")).collect(),
                        total: 26,
                        offset: 4,
                    });
                    while app.history.can_grow() && app.history.left() > 0 {
                        app.history.grow();
                    }
                    app.history.toggle(25);
                }
                "history-bell" => {
                    // The closed bell with three waiting: the badge.
                    use crate::history::Report;
                    app.history.apply(Report::Unread {
                        count: 3,
                        entries: Vec::new(),
                        read_total: 12,
                    });
                }
                _ => {}
            }
            match which.as_str() {
                "history-bell" => None,
                "groups" => Some(Preview::Group),
                _ => Some(Preview::Drawer(Drawer::History)),
            }
        }
        _ => None,
    };
    if let Ok(mode) = std::env::var("HYPERION_PREVIEW_MODE") {
        app.mode = crate::model::parse_mode(&serde_json::json!({"keys": [{"value": mode}]}));
        let window = |handle: u64, app_id: &str, title: &str| crate::model::Window {
            handle,
            app_id: app_id.to_owned(),
            title: title.to_owned(),
            workspace: Some(1),
            output: Some(0),
            focused: handle == 2,
            minimized: false,
            pid: None,
            program: None,
            trust: crate::model::Trust::Normal,
        };
        let workspace = |index: usize, active: bool, windows: usize| crate::model::Workspace {
            index,
            output: 0,
            output_name: String::new(),
            active,
            windows,
        };
        app.snapshot = crate::model::Snapshot {
            connected: true,
            workspaces: vec![
                workspace(1, true, 3),
                workspace(2, false, 1),
                workspace(3, false, 0),
            ],
            windows: vec![
                window(1, "foot", "~/syncedprojects/EclipseOS"),
                window(2, "firefox", "Eclipse"),
                window(3, "micro", "hyperion/src/view.rs"),
            ],
            focused: Some(2),
        };
        app.icons.warm(&app.snapshot.windows);
    }
    if which == "bar" {
        app.tray.pinned = Some(
            [
                "org.syncthing",
                "com.vendor.app",
                "bluetooth",
                "network",
                "battery",
            ]
            .map(str::to_owned)
            .to_vec(),
        );
    }
    // `HYPERION_PREVIEW_PINS=steam,discord,…`: `bar.pinned-apps` for a
    // screenshot, resolved against the host's real desktop entries.
    if let Ok(ids) = std::env::var("HYPERION_PREVIEW_PINS") {
        app.tray.pinned_apps = ids
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let entries = ec_services::apps::scan(None);
        app.pins = crate::pins::resolve(&app.tray.pinned_apps, &entries);
        let idle: Vec<crate::model::Window> = app.pins.iter().map(|p| p.idle.clone()).collect();
        app.icons.warm(&idle);
    }
}

/// `HYPERION_PREVIEW_MODE=wm|hybrid|de` (debug builds only) pins the model to
/// [`preview`]'s fixture — mode and windows — so a taskbar can be screenshotted
/// headless per mode with no compositor to answer. Live refreshes leave it be.
fn fixture_pinned() -> bool {
    cfg!(debug_assertions) && std::env::var_os("HYPERION_PREVIEW_MODE").is_some()
}

/// Hand one message to the UI thread.
///
/// A full channel is backpressure, not a fault — the UI is simply behind, and
/// the answer is to wait for it. Only a closed channel (the surface is gone)
/// ends the event thread; treating "full" as fatal is how the clock used to
/// stop for good after one busy moment.
pub(crate) fn send(sender: &mut iced::futures::channel::mpsc::Sender<Message>, message: Message) -> bool {
    let mut message = message;
    loop {
        match sender.try_send(message) {
            Ok(()) => return true,
            Err(e) if e.is_full() => {
                message = e.into_inner();
                std::thread::sleep(BACKPRESSURE);
            }
            Err(_) => return false,
        }
    }
}

/// Sleep until the compositor has something to say, or `timeout` passes.
/// Without a connection there is nothing to wake on, so it is a plain sleep.
fn wait(client: Option<&ec_ipc::Client>, timeout: std::time::Duration) {
    let Some(c) = client else {
        std::thread::sleep(timeout);
        return;
    };
    let mut fd = libc::pollfd {
        fd: c.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd on the stack, count 1; the fd outlives the call.
    let n = unsafe { libc::poll(&mut fd, 1, timeout.as_millis() as libc::c_int) };
    if n < 0 {
        // EINTR or worse: do not spin.
        std::thread::sleep(BACKPRESSURE);
    }
}

/// How long an output seen for the first time waits before it gets a bar.
///
/// A bar asks for its surface by connector name, which the toolkit resolves
/// against the `xdg_output` names it has been told. A hotplugged output's
/// name arrives a round trip after the output itself; a surface asked for
/// before then lands on whichever output is focused — a second bar there and
/// none on the new one. At boot the names are already in, so nothing waits.
pub const SETTLE: Duration = Duration::from_millis(250);

/// What to do about the output list. See [`reconcile`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Connectors to open a bar on.
    pub open: Vec<String>,
    /// Bars whose output is gone.
    pub close: Vec<Id>,
    /// An output is still settling: look again after [`SETTLE`].
    pub wait: bool,
}

/// The pure half of following the outputs: no `App`, no clock, no socket.
///
/// `open` is the bars there are, by connector; `live` is the compositor's
/// output list; `seen` carries each unbarred output's first sighting from
/// one call to the next, and an output gets its bar once it has been listed
/// for `settle`.
///
/// An empty `live` is no answer — the socket is not up yet, or has just
/// dropped — and never reads as "every monitor went away". A renamed output
/// is its old name's removal and its new name's addition.
pub fn reconcile(
    open: &[(Id, &str)],
    live: &[(u64, String)],
    seen: &mut HashMap<String, Instant>,
    now: Instant,
    settle: Duration,
) -> Plan {
    let mut plan = Plan::default();
    if live.is_empty() {
        return plan;
    }
    let listed = |name: &str| live.iter().any(|(_, n)| n == name);
    for (id, name) in open {
        if !listed(name) {
            plan.close.push(*id);
        }
    }
    // An output that came and went while settling starts over next time.
    seen.retain(|name, _| listed(name));
    for (_, name) in live {
        if open.iter().any(|(_, n)| n == name) || plan.open.contains(name) {
            seen.remove(name);
            continue;
        }
        let first = *seen.entry(name.clone()).or_insert(now);
        if now.saturating_duration_since(first) >= settle {
            seen.remove(name);
            plan.open.push(name.clone());
        } else {
            plan.wait = true;
        }
    }
    plan
}

/// Point every bar at its output's current numeric id. Outputs are
/// hotplugged and renumbered; an id resolved once goes stale and strands the
/// bar folded forever. An empty list is no answer and changes nothing.
fn resolve(bars: &mut HashMap<Id, Bar>, live: &[(u64, String)]) {
    for bar in bars.values_mut() {
        if let Some((id, _)) = live.iter().find(|(_, name)| *name == bar.output_name) {
            bar.output_id = *id;
        }
    }
}

/// The daemon's boot: the shared state, and a bar on every output there is —
/// or, with `--output`, on that one alone.
pub fn boot(pin: Option<String>) -> (App, Task<Message>) {
    let mut app = App::new();
    let task = match pin.clone() {
        Some(name) => {
            let (live, _) = app.conn.outputs();
            let output_id = live.iter().find(|(_, n)| *n == name).map_or(0, |(id, _)| *id);
            open_bar(&mut app, name, output_id)
        }
        None => screens(&mut app, Duration::ZERO),
    };
    app.pin = pin;
    (app, task)
}

/// Bring the bars in line with the compositor's outputs: a bar opens on an
/// output that has settled, and closes on one that has gone, and no other
/// bar is touched.
fn screens(app: &mut App, settle: Duration) -> Task<Message> {
    let (live, _) = app.conn.outputs();
    resolve(&mut app.bars, &live);
    if app.pin.is_some() {
        return Task::none();
    }
    let names: Vec<(Id, String)> = app.bars.values().map(|b| (b.id, b.output_name.clone())).collect();
    let open: Vec<(Id, &str)> = names.iter().map(|(id, n)| (*id, n.as_str())).collect();
    let plan = reconcile(&open, &live, &mut app.seen, Instant::now(), settle);
    let mut tasks = Vec::new();
    for id in plan.close {
        tasks.push(close_bar(app, id));
    }
    for name in plan.open {
        let output_id = live.iter().find(|(_, n)| *n == name).map_or(0, |(id, _)| *id);
        tasks.push(open_bar(app, name, output_id));
    }
    if plan.wait && !app.checking {
        app.checking = true;
        tasks.push(recheck());
    }
    Task::batch(tasks)
}

/// A [`Message::Screens`] after [`SETTLE`]. A thread and a oneshot: the
/// runtime has no timer of its own in our feature set.
fn recheck() -> Task<Message> {
    let (tx, rx) = iced::futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(SETTLE);
        let _ = tx.send(());
    });
    Task::future(async move {
        let _ = rx.await;
        Message::Screens
    })
}

/// Ask for a bar on `name` and start its state.
///
/// The first frame's geometry is the one every fold step asks for, so the
/// first frame and a settled unfold cannot disagree. The anchor is
/// [`bar_anchor`]; a reload that moves the edge re-asks it in
/// [`push_geometry`].
pub fn open_bar(app: &mut App, name: String, output_id: u64) -> Task<Message> {
    use iced_layershell::reexport::{KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
    let id = Id::unique();
    let mut bar = Bar::new(id, name.clone(), output_id, app.widget_cfg.motion);
    bar.motion
        .set_chip_anims(app.widget_cfg.chip_add, app.widget_cfg.chip_remove);
    bar.fold = FoldState::with_air(app.air);
    bar.fold.style = app.bar.fold_style;
    let geometry = bar.fold.geometry(app.edge);
    let height = surface_h(app, &bar);
    bar.asked_h = height;
    bar.asked_margin = edge_margin(app.edge, geometry);
    app.bars.insert(id, bar);
    Task::done(Message::NewLayerShell {
        settings: NewLayerShellSettings {
            // Width 0 means "as wide as the output, less the side margins".
            // The pill fills the surface and the float gap is margin (see
            // `FoldState::geometry`); the zone plus the edge margin is the
            // full strip, so a window opened afterwards starts below the bar
            // rather than under it.
            size: Some((0, height)),
            layer: Layer::Top,
            anchor: bar_anchor(app.edge),
            exclusive_zone: Some(geometry.zone),
            margin: Some(geometry.margin),
            // The bar is pointer-driven. It must never take the keyboard
            // away from the window the human is typing into.
            keyboard_interactivity: KeyboardInteractivity::None,
            // By name: a null output would be resolved to whichever monitor
            // happens to be focused.
            output_option: OutputOption::OutputName(name),
            events_transparent: false,
            namespace: None,
        },
        id,
    })
}

/// Forget a bar and close its surface, and with it its popup and its eye.
fn close_bar(app: &mut App, id: Id) -> Task<Message> {
    let Some(bar) = app.bars.remove(&id) else {
        return Task::none();
    };
    let mut tasks = vec![Task::done(Message::RemoveWindow(id))];
    tasks.extend(bar.eye_surface.map(|eye| Task::done(Message::RemoveWindow(eye))));
    tasks.push(orphan(app, id));
    Task::batch(tasks)
}

/// Drop what hung from a bar that is gone: its popup and a menu it asked for.
fn orphan(app: &mut App, id: Id) -> Task<Message> {
    if app.pending_menu.as_ref().is_some_and(|(owner, _)| *owner == id) {
        app.pending_menu = None;
    }
    match app.popup.take() {
        Some(p) if p.owner == id => Task::done(Message::RemoveWindow(p.id)),
        other => {
            app.popup = other;
            Task::none()
        }
    }
}

/// The bar a surface belongs to: the bar itself, or the bar its popup or eye
/// hangs from.
pub fn owner(app: &App, id: Id) -> Option<Id> {
    if app.bars.contains_key(&id) {
        return Some(id);
    }
    if let Some(p) = app.popup.as_ref().filter(|p| p.id == id) {
        return Some(p.owner);
    }
    app.bars
        .values()
        .find(|b| b.eye_surface == Some(id))
        .map(|b| b.id)
}

/// Run `f` on every bar. The bars are lifted out of the map for the
/// duration, so `f` may read the rest of the app freely.
fn each_bar(app: &mut App, mut f: impl FnMut(&App, &mut Bar) -> Task<Message>) -> Task<Message> {
    let mut bars = std::mem::take(&mut app.bars);
    let tasks: Vec<Task<Message>> = bars.values_mut().map(|bar| f(app, bar)).collect();
    let added = std::mem::replace(&mut app.bars, bars);
    app.bars.extend(added);
    Task::batch(tasks)
}

/// Run `f` on one bar, lifted out of the map as in [`each_bar`].
fn with_bar<R>(app: &mut App, id: Id, f: impl FnOnce(&App, &mut Bar) -> R) -> Option<R> {
    let mut bar = app.bars.remove(&id)?;
    let r = f(app, &mut bar);
    app.bars.insert(id, bar);
    Some(r)
}

/// Handle one message, then re-solve every bar against whatever it changed.
///
/// Every message ends in [`relayout`]: the solver is pure and cheap, and
/// retargeting an animation at the target it already has is a no-op, so one
/// unconditional pass is simpler than knowing which messages move a cell.
pub fn update(app: &mut App, message: Message) -> Task<Message> {
    let task = step(app, message, None);
    let task = Task::batch([task, settle_panels(app)]);
    if !fixture_or_preview(app) {
        prewarm_launcher();
    }
    sync_bt_lease(app);
    relayout_all(app, Instant::now());
    if let Some(cmd) = viewing_change(app) {
        crate::services::history_act(cmd);
    }
    task
}

/// The command that tells the notification service the drawer opened or
/// closed, if that changed since the last message. Every way out of the
/// drawer (Escape, a click outside, the bell, another drawer, leaving `de`)
/// ends in some message, so one check after it covers them all. Never in a
/// preview or fixture, which have no service to tell.
fn viewing_change(app: &mut App) -> Option<crate::services::HistoryCmd> {
    let now = history_out(app) && !fixture_or_preview(app);
    if now == app.history_viewing {
        return None;
    }
    app.history_viewing = now;
    Some(crate::services::HistoryCmd::Viewing(now))
}

/// One message. `at` is the bar it came from, when a view produced it.
/// Re-ask the surface's size and the input region of every bar whose panels
/// are at rest.
///
/// While a panel moves the frame clock does this each frame, and notices when
/// the panel stops showing ([`Message::Frame`]). A close under a snapping
/// motion (`animations.bar-layout.duration-ms 0`, or motion off) lands the
/// reveal at zero within the message that closed it: no frame ever runs, so
/// without this the surface stayed at its full height with the last region and
/// a ghost panel ate the clicks. Both asks dedupe, so a bar that has nothing
/// to change costs two comparisons, and nothing here starts a clock.
fn settle_panels(app: &mut App) -> Task<Message> {
    each_bar(app, |app, bar| {
        if bar.menu.reveal.animating() || bar.menu.fold.animating() || bar.drawer.reveal.animating() {
            Task::none()
        } else {
            size_and_region(app, bar)
        }
    })
}

fn step(app: &mut App, message: Message, at: Option<Id>) -> Task<Message> {
    let task = step_inner(app, message, at);
    reconcile_hover(app);
    sync_group(app);
    task
}

/// Drop a hover whose chip is no longer a chip of one window: it became a
/// group, went to another desktop or closed. The chip's own exit event never
/// comes in those cases, so the card (and the debounce) are taken down here.
fn reconcile_hover(app: &mut App) {
    if app.hover.over().is_none() && app.hover.shown().is_none() {
        return;
    }
    let stale = |h: u64| app.mode != crate::model::Mode::De || !lone_chip(app, h);
    if app.hover.over().is_some_and(stale) || app.hover.shown().is_some_and(stale) {
        let call = app.hover.dismiss();
        hover_call(app, call);
    }
}

/// Whether `handle` is the chip of exactly one window on some bar.
fn lone_chip(app: &App, handle: u64) -> bool {
    app.bars.values().any(|b| {
        crate::view::strip_groups(app, b)
            .iter()
            .any(|g| g.rep.handle == handle && g.members.len() == 1)
    })
}

fn step_inner(app: &mut App, message: Message, at: Option<Id>) -> Task<Message> {
    match message {
        Message::ThemeChanged | Message::GlassCapability => return Task::none(),
        Message::On(id, inner) => {
            let at = owner(app, id);
            return step(app, *inner, at);
        }
        Message::Refresh => {
            refetch(app);
            let regrouped = regroup(app);
            // `HYPERION_PREVIEW_OPEN_GROUP` (debug only): once the compositor
            // reports a group of several real windows, open its cards, once. For
            // a capture against a real compositor, where nothing can click.
            #[cfg(debug_assertions)]
            let opened = preview_open_group(app);
            #[cfg(not(debug_assertions))]
            let opened = Task::none();
            return Task::batch([screens(app, SETTLE), regrouped, opened]);
        }
        Message::Screens => {
            app.checking = false;
            return screens(app, SETTLE);
        }
        Message::Switch(index) => app.conn.switch_workspace(index),
        Message::Focus(handle) => {
            let dismiss = dismiss(app);
            app.conn.focus_window(handle);
            refetch(app);
            return dismiss;
        }
        Message::CloseChip(handle) => {
            let handle = match at {
                Some(at) if app.mode == crate::model::Mode::De => group_target(app, at, handle),
                _ => handle,
            };
            let dismiss = dismiss(app);
            app.conn.close_window(handle);
            refetch(app);
            return dismiss;
        }
        Message::Close(handle) => {
            let dismiss = dismiss(app);
            app.conn.close_window(handle);
            refetch(app);
            return dismiss;
        }
        Message::ToggleMinimize(handle) => {
            let dismiss = dismiss(app);
            let minimized = window(app, handle).is_some_and(|w| w.minimized);
            app.conn.set_minimized(handle, !minimized);
            refetch(app);
            return dismiss;
        }
        Message::Menu(handle) => {
            let Some(at) = at else { return Task::none() };
            // Under `de` the compositor draws the full window menu at the
            // pointer; the bar's own menu stays for `wm`, `hybrid`, an idle
            // pinned chip (nothing to act on but unpin) and a refusal.
            if app.mode == crate::model::Mode::De
                && window(app, handle).is_some_and(|w| !crate::pins::is_idle(w))
            {
                let target = group_target(app, at, handle);
                match window_menu(app, at, target, None) {
                    Ok(done) => return done,
                    Err(closed) => return Task::batch([closed, open_menu(app, at, handle)]),
                }
            }
            return open_menu(app, at, handle);
        }
        Message::GroupOpen(handle) => {
            return match at {
                Some(at) => open_group(app, at, handle, true),
                None => Task::none(),
            }
        }
        Message::GroupMenu(handle, index) => {
            let Some(at) = at else { return Task::none() };
            let anchor = group_row_anchor(app, index);
            return match window_menu(app, at, handle, anchor) {
                Ok(done) => done,
                // Refused: the list is closed, so fall back to the bar's own
                // menu rather than leave the click answered by nothing.
                Err(closed) => Task::batch([closed, open_menu(app, at, handle)]),
            };
        }
        Message::GroupRowHover(over) => {
            if let Some(open) = app.group.as_mut() {
                open.hot = over;
            }
            return Task::none();
        }
        Message::GroupClose(handle) => return group_close(app, handle),
        Message::GroupDelete => {
            if group_popup(app) {
                return group_close_highlight(app);
            }
            return step(app, Message::HistoryDelete, at);
        }
        Message::GroupScroll(y) => {
            if let Some(open) = app.group.as_mut() {
                open.scroll = y;
            }
            return Task::none();
        }
        Message::ChipHover(over) => {
            if app.mode != crate::model::Mode::De {
                return Task::none();
            }
            let call = match over {
                Some(handle) => app.hover.enter(handle, Instant::now()),
                None => app.hover.leave(),
            };
            hover_call(app, call);
            return Task::none();
        }
        Message::GroupBeat => {
            if let Some(open) = app.group.as_mut() {
                open.sent = None;
            }
            return Task::none();
        }
        Message::HoverTick => {
            let call = app.hover.due(Instant::now());
            hover_call(app, call);
            return Task::none();
        }
        Message::PagerScroll(delta) => {
            let notches = app.pager_wheel.count(delta, Instant::now());
            if let Some(dir) = crate::pager::scroll_step(notches) {
                // A fast spin is a few steps, not a few dozen.
                for _ in 0..notches.unsigned_abs().min(4) {
                    app.conn.switch_desktop(dir);
                }
                refetch(app);
            }
            return Task::none();
        }
        Message::History(report) => {
            let report_kind = if matches!(report, crate::history::Report::Read { .. }) {
                ReportKind::Read
            } else {
                ReportKind::Other
            };
            app.history.apply(report);
            // The drawer is out: what arrives while it is, is read as it
            // lands, so the badge stays at nothing under the human's eyes.
            if matches!(report_kind, ReportKind::Read) && !app.history.expanded() {
                // Asked for only to backfill the quick view: done with it.
                crate::services::history_act(crate::services::HistoryCmd::Read(None));
            }
            if history_out(app) && app.history.absorb() {
                crate::services::history_act(crate::services::HistoryCmd::MarkAllRead);
                if app.history.expanded() {
                    // The newest read entries moved; the section starts past them.
                    let (first, limit) = (app.history.first_offset(), app.history.limit());
                    crate::services::history_act(crate::services::HistoryCmd::Read(Some((first, limit))));
                }
            }
            return reflow(app);
        }
        Message::HistoryMode(mode) => {
            app.history.set_mode(mode);
            crate::services::history_act(crate::services::HistoryCmd::SetMode(mode));
            return Task::none();
        }
        Message::HistoryFold => {
            let on = !app.history.expanded();
            app.history.set_expanded(on);
            let first = app.history.first_offset();
            let limit = app.history.limit();
            crate::services::history_act(crate::services::HistoryCmd::Read(on.then_some((first, limit))));
            return reflow(app);
        }
        Message::HistoryMore => {
            let limit = app.history.grow();
            let first = app.history.first_offset();
            crate::services::history_act(crate::services::HistoryCmd::Read(Some((first, limit))));
            return reflow(app);
        }
        Message::HistoryToggle(id) => {
            app.history.toggle(id);
            return reflow(app);
        }
        Message::HistoryScrolled(y) => {
            app.history.set_scroll(y);
            return Task::none();
        }
        Message::HistoryHot(id) => {
            // The pointer moved: it owns the cross now, not the keyboard.
            app.history.set_hot(id);
            return Task::none();
        }
        Message::HistoryDelete => {
            if history_out(app) {
                // Only a row the human can see lit goes: one scrolled out of
                // view is brought into it first, and the key does nothing.
                if !crate::widgets::history::lit_in_view(app) {
                    return history_follow(app);
                }
                if let Some(id) = app.history.remove_selected() {
                    crate::services::history_act(crate::services::HistoryCmd::Remove(id));
                    return Task::batch([backfill(app), reflow(app), history_follow(app)]);
                }
            }
            return Task::none();
        }
        Message::HistoryRemove(id) => {
            // Removing is not leaving: the drawer stays out.
            app.history.remove(id);
            crate::services::history_act(crate::services::HistoryCmd::Remove(id));
            return Task::batch([backfill(app), reflow(app), history_follow(app)]);
        }
        Message::HistoryClear => {
            app.history.clear();
            crate::services::history_act(crate::services::HistoryCmd::Clear);
            return reflow(app);
        }
        Message::HistoryAction(id, key) => {
            crate::services::history_act(crate::services::HistoryCmd::Invoke(id, key));
            return dismiss(app);
        }
        Message::Open(drawer) => {
            return match at {
                Some(at) => open_drawer(app, at, drawer, true),
                None => Task::none(),
            }
        }
        Message::Mute(handle, mute) => {
            let dismiss = dismiss(app);
            // A browser plays from a child process, so every stream the
            // window's process tree owns is muted, not only its own pid's.
            if let Some(pid) = window(app, handle).and_then(|w| w.pid) {
                for stream in crate::audio::streams_for(&app.streams, pid) {
                    crate::services::set_app_muted(stream.pid, mute);
                }
            }
            return dismiss;
        }
        Message::NewInstance(handle) => {
            let dismiss = dismiss(app);
            #[cfg(not(test))]
            new_instance(window(app, handle).map(|w| w.app_id.clone()));
            #[cfg(test)]
            let _ = handle;
            return dismiss;
        }
        Message::LaunchPin(id) => {
            let dismiss = dismiss(app);
            // Already starting: the chip says so, and a second click must not
            // start a second copy.
            if app.starting_pins.iter().any(|l| l.id.eq_ignore_ascii_case(&id)) {
                return dismiss;
            }
            // Running on another workspace or output: that window is the
            // answer, a second copy is not.
            let running = app
                .snapshot
                .windows
                .iter()
                .find(|w| crate::pins::matches(&id, &w.app_id))
                .map(|w| w.handle);
            match running {
                Some(handle) => {
                    app.conn.focus_window(handle);
                    refetch(app);
                }
                None => {
                    // Before the launch, so the new window cannot be in it.
                    let baseline = window_handles();
                    if launch_pin(&id) {
                        app.starting_pins.push(crate::pins::Launch {
                            id,
                            wait: ec_services::window_wait::Wait::new(baseline, Instant::now()),
                        });
                    }
                }
            }
            return dismiss;
        }
        Message::Pin(handle) => {
            let dismiss = dismiss(app);
            let id = window(app, handle).and_then(|w| entry_id_for(&w.app_id));
            if let Some(next) = id.and_then(|id| crate::pins::pinned(&app.tray.pinned_apps, &id)) {
                write_pins(app, &next);
            }
            return dismiss;
        }
        Message::Unpin(handle) => {
            let dismiss = dismiss(app);
            let id = window(app, handle)
                .and_then(|w| crate::pins::id_for(&app.tray.pinned_apps, w))
                .map(str::to_owned);
            if let Some(next) = id.and_then(|id| crate::pins::unpinned(&app.tray.pinned_apps, &id)) {
                write_pins(app, &next);
            }
            return dismiss;
        }
        Message::Dismiss => return dismiss(app),
        Message::CellPress(id, point) => {
            if let Some(point) = point {
                let _ = step(app, Message::Pointer(id, point), at);
            }
            let now = Instant::now();
            return each_bar(app, |app, bar| {
                // The search cell and the rows are the menu's own cells.
                let in_menu = bar.id == id && bar.cursor.x < bar::PANEL_W;
                let start = if bar.menu.open && !in_menu {
                    close_start(bar, now)
                } else {
                    Task::none()
                };
                // The drawer's own rows, and the cell that opened it (whose
                // click is the toggle), are not outside.
                let keep = bar.id == id && (on_drawer_panel(app, bar) || on_drawer_cell(app, bar));
                let drawer = if bar.drawer.open && !keep {
                    close_drawer(bar, now)
                } else {
                    Task::none()
                };
                Task::batch([start, drawer])
            });
        }
        Message::BarPress(id, point) => {
            if let Some(point) = point {
                let _ = step(app, Message::Pointer(id, point), at);
            }
            // A press inside the popup (its padding, a separator) is not a
            // press outside it; neither is one on an eye. A press on any bar
            // is: there is one popup, whichever bar it hangs from.
            let on_popup = app.popup.as_ref().is_some_and(|p| p.id == id);
            let on_eye = app.bars.values().any(|b| b.eye_surface == Some(id));
            if on_popup || on_eye {
                return Task::none();
            }
            // Bare glass inside the start menu — between rows, on the footer
            // — is still the menu; anywhere else on a bar closes it.
            let in_menu = app
                .bars
                .get(&id)
                .is_some_and(|b| b.menu.open && b.cursor.x < bar::PANEL_W);
            if in_menu {
                return dismiss_popup(app);
            }
            // Bare glass inside an open drawer's panel is still the drawer.
            if app
                .bars
                .get(&id)
                .is_some_and(|b| b.drawer.open && on_drawer_panel(app, b))
            {
                return dismiss_popup(app);
            }
            return dismiss(app);
        }
        Message::Pointer(id, position) => {
            // Only a bar's own surface: a popup and an eye have their own
            // coordinates, and a popup is anchored in its bar's.
            if let Some(bar) = app.bars.get_mut(&id) {
                bar.cursor = position;
            }
            return Task::none();
        }
        Message::Closed(id) => {
            if app.bars.contains_key(&id) {
                // The compositor took the bar away — its output went, most
                // likely. Its popup and eye go with it; if the output is in
                // fact still listed, it gets a fresh bar once it settles.
                let closed = close_bar(app, id);
                return Task::batch([closed, screens(app, SETTLE)]);
            }
            if app.popup.as_ref().map(|p| p.id) == Some(id) {
                app.popup = None;
            }
            for bar in app.bars.values_mut() {
                if bar.eye_surface == Some(id) {
                    bar.eye_surface = None;
                }
            }
            return Task::none();
        }
        // A popup is its own surface and its own width, and so is an eye;
        // only a bar's counts.
        Message::Sized(id, size) => {
            let Some((first, region)) = with_bar(app, id, |app, bar| {
                bar.width = size.width;
                let first = !std::mem::replace(&mut bar.mapped, true);
                (first, sync_region(app, bar))
            }) else {
                return Task::none();
            };
            let mut tasks = vec![region];
            #[cfg(debug_assertions)]
            if let Some(query) = app.menu_preview.take() {
                tasks.push(toggle_start(app, id));
                if let Some(bar) = app.bars.get_mut(&id) {
                    bar.menu.set_query(query);
                }
            }
            // A fold committed before the surface was configured has not
            // reached it yet; the surface is still the one it was asked as.
            let asked = FoldState::with_air(app.air).geometry(app.edge);
            let moved = app
                .bars
                .get(&id)
                .is_some_and(|b| first && b.fold.geometry(app.edge) != asked);
            if moved {
                tasks.extend(with_bar(app, id, push_geometry));
            }
            if let Some(which) = app.preview.take() {
                // A popup hangs from its cell, and the cell's place is the
                // solver's: this is the first message that knows the width.
                let _ = with_bar(app, id, |app, bar| relayout(app, bar, Instant::now()));
                tasks.push(match which {
                    Preview::Drawer(drawer) => open_drawer(app, id, drawer, false),
                    Preview::TrayMenu(item, entries) => show_tray_menu(app, id, item, entries),
                    Preview::Group => {
                        let rep = app.bars.get(&id).and_then(|bar| {
                            crate::view::strip_groups(app, bar)
                                .iter()
                                .find(|g| g.members.len() > 1)
                                .map(|g| g.rep.handle)
                        });
                        match rep {
                            Some(rep) => {
                                let opened = open_group(app, id, rep, false);
                                #[cfg(debug_assertions)]
                                crate::preview::group_states(app);
                                opened
                            }
                            None => Task::none(),
                        }
                    }
                    Preview::ChipMenu => match app.snapshot.windows.first().map(|w| w.handle) {
                        Some(handle) => open_menu(app, id, handle),
                        None => Task::none(),
                    },
                });
            }
            tasks.extend(with_bar(app, id, fold_and_eye));
            return Task::batch(tasks);
        }
        // Nothing on the socket changed, so this one does not refetch.
        Message::Launch => {
            return match at {
                Some(at) if app.bar.launcher == LauncherStyle::Menu => toggle_start(app, at),
                _ => {
                    open_launcher();
                    Task::none()
                }
            };
        }
        // A stray `open_launcher` under the centred style is not ours:
        // `ec-launcher` only sends it when the style is the menu.
        Message::MenuOpen(_) if app.bar.launcher != LauncherStyle::Menu => {}
        Message::MenuOpen(output) => {
            // The bar on the output the keybind was pressed on; an
            // unresolved bar (`output_id` 0) is anyone's.
            let on = app
                .bars
                .values()
                .find(|b| b.output_id == output)
                .or_else(|| app.bars.values().find(|b| b.output_id == 0))
                .map(|b| b.id);
            return match on {
                Some(id) => toggle_start(app, id),
                None => {
                    open_launcher();
                    Task::none()
                }
            };
        }
        Message::PowerOpen(output) => {
            let on = app
                .bars
                .values()
                .find(|b| b.output_id == output)
                .or_else(|| app.bars.values().find(|b| b.output_id == 0))
                .map(|b| b.id);
            return match on {
                Some(id) => toggle_drawer(app, id, Drawer::Power, crate::drawer::DrawerKind::Power),
                None => Task::none(),
            };
        }
        Message::MenuQuery(query) => {
            if let Some(bar) = at.and_then(|at| app.bars.get_mut(&at)) {
                bar.menu.set_query(query);
            }
            return Task::none();
        }
        Message::MenuMove(id, delta) => {
            // The group drawer's keyboard: Up and Down move a row of cards.
            if group_popup(app) {
                return group_move(app, if delta < 0 { Nav::Up } else { Nav::Down });
            }
            if let Some(bar) = owner(app, id).and_then(|at| app.bars.get_mut(&at)) {
                if bar.menu.open {
                    bar.menu.step(delta);
                }
            }
            if app
                .bars
                .values()
                .any(|b| b.drawer.is_open(crate::drawer::DrawerKind::Calendar))
            {
                cal_step(app, |c| c.step_days(7 * i64::from(delta)));
            }
            if history_out(app) {
                app.history.step(delta);
                return history_follow(app);
            }
            return Task::none();
        }
        Message::CalPrev => {
            cal_step(app, |c| c.step_months(-1));
            return Task::none();
        }
        Message::CalNext => {
            cal_step(app, |c| c.step_months(1));
            return Task::none();
        }
        Message::CalToday => {
            cal_step(app, crate::calendar::Calendar::reset);
            return Task::none();
        }
        Message::CalSelect(y, m, d) => {
            cal_step(app, |c| c.select(y, m, d));
            return Task::none();
        }
        Message::CalScroll(delta) => {
            let notches = app.calendar.wheel.count(delta, Instant::now());
            if notches != 0 {
                cal_step(app, |c| c.step_months(-notches));
            }
            return Task::none();
        }
        Message::CalOpenDay => {
            if app.calendar.provider {
                let (y, m, d) = app.calendar.selected;
                if let Some(a) = crate::services::calendar_actions() {
                    a.open_day(crate::calendar::local_midnight(y, m, d));
                }
            }
            return dismiss(app);
        }
        Message::CalOpenEvent(id) => {
            if let Some(a) = crate::services::calendar_actions() {
                a.open(&id);
            }
            return dismiss(app);
        }
        Message::CalKey(key) => {
            use crate::calendar::Calendar;
            // Enter on the group list activates the keyboard's row, as a click
            // on it does; the other keys are the calendar's and do nothing here.
            if group_popup(app) {
                return match key {
                    CalKey::Enter => group_activate(app),
                    CalKey::Left => group_move(app, Nav::Left),
                    CalKey::Right => group_move(app, Nav::Right),
                    _ => Task::none(),
                };
            }
            // Enter on the notification drawer reveals the row the keyboard is
            // on; every other key there is someone else's.
            if history_out(app) {
                use crate::history::Stop;
                if key != CalKey::Enter {
                    return Task::none();
                }
                return match app.history.stop() {
                    Some(Stop::Row(id)) => {
                        app.history.toggle(id);
                        Task::batch([reflow(app), history_follow(app)])
                    }
                    Some(Stop::Hidden | Stop::Fold) => Task::done(Message::HistoryFold),
                    Some(Stop::More) => Task::done(Message::HistoryMore),
                    Some(Stop::Foot) if crate::widgets::history::foot_clears(&app.history) => {
                        Task::done(Message::HistoryClear)
                    }
                    Some(Stop::Foot) => Task::done(Message::OpenSettings("notifications")),
                    None => Task::none(),
                };
            }
            // Only while the calendar is out; everywhere else the keys are
            // someone else's.
            if !app
                .bars
                .values()
                .any(|b| b.drawer.is_open(crate::drawer::DrawerKind::Calendar))
            {
                return Task::none();
            }
            match key {
                CalKey::Left => cal_step(app, |c| c.step_days(-1)),
                CalKey::Right => cal_step(app, |c| c.step_days(1)),
                CalKey::Up => cal_step(app, |c| c.step_days(-7)),
                CalKey::Down => cal_step(app, |c| c.step_days(7)),
                CalKey::PageUp => cal_step(app, |c| c.step_months(-1)),
                CalKey::PageDown => cal_step(app, |c| c.step_months(1)),
                CalKey::Today => cal_step(app, Calendar::reset),
                CalKey::Enter => {
                    if app.calendar.provider {
                        let (y, m, d) = app.calendar.selected;
                        if let Some(a) = crate::services::calendar_actions() {
                            a.open_day(crate::calendar::local_midnight(y, m, d));
                        }
                        return dismiss(app);
                    }
                }
            }
            return Task::none();
        }
        // The grid is six weeks and the detail scrolls: the sheet is always
        // the same height, so there is nothing to resize.
        Message::CalendarFeed(feed) => {
            app.calendar.apply(feed);
            return Task::none();
        }
        // The watch that saw this window belongs to the launches that took
        // their snapshot then; another launch's wait goes on.
        Message::StartWindow(baseline) => {
            let now = Instant::now();
            app.starting_pins
                .retain(|l| l.wait.baseline.as_ref() != Some(&baseline));
            return each_bar(app, |_, bar| {
                let ours = bar
                    .menu
                    .waiting()
                    .is_some_and(|s| s.wait.baseline.as_ref() == Some(&baseline));
                if ours {
                    close_start(bar, now)
                } else {
                    Task::none()
                }
            });
        }
        Message::MenuActivate => {
            let Some(at) = at else { return Task::none() };
            let selected = app.bars.get(&at).map_or(0, |b| b.menu.selected);
            return run_entry(app, at, selected);
        }
        Message::MenuLaunch(index) => {
            let Some(at) = at else { return Task::none() };
            return run_entry(app, at, index);
        }
        // With the keyboard held exclusively this comes only when the bar
        // gives it back, or the compositor takes it for something that
        // outranks a layer surface (a trusted prompt, the lock).
        Message::Unfocused(id) => {
            let now = Instant::now();
            let app_group_keep = app.group.as_ref().map(|g| (g.owner, g.keep_until));
            return with_bar(app, id, |_, bar| {
                let start = if bar.menu.open {
                    close_start(bar, now)
                } else {
                    Task::none()
                };
                let kept = group_kept(app_group_keep, id, now);
                let drawer = if bar.drawer.open && !kept {
                    close_drawer(bar, now)
                } else {
                    Task::none()
                };
                Task::batch([start, drawer])
            })
            .unwrap_or_else(Task::none);
        }
        // The system bus is not the compositor: fold the reading in and stop,
        // rather than falling through to a refetch the socket never asked for.
        // A fixture's or a preview's readings are the thing being screenshotted.
        Message::Status(_) if app.fixture.is_some() || app.preview.is_some() => return Task::none(),
        Message::Status(update) => {
            match update {
                Update::Network(network) => app.network = network,
                // The Bluetooth daemon's picture (`radio`) is the bluetooth
                // source now; the status service's summary is not shown.
                Update::Bluetooth(_) => {}
                Update::Battery(battery) => {
                    app.battery = battery;
                    auto_power_step(app);
                }
            }
            return reflow(app);
        }
        // Focus moved, a window went fullscreen, or the session went idle or
        // stopped being idle. All three are one event and one decision, taken
        // by every bar for itself.
        Message::OutputState {
            focused,
            fullscreen,
            idle,
        } => {
            app.focused_output = focused;
            app.fullscreen = fullscreen;
            app.idle = idle;
            // The output event is also the one that says monitors came or went.
            let screens = screens(app, SETTLE);
            return Task::batch([screens, each_bar(app, fold_and_eye)]);
        }
        Message::FoldTick => return each_bar(app, fold_and_eye),
        // The beacon and the eye's frames are not the compositor: nothing to
        // refetch, only the eyes' surfaces to raise or drop.
        Message::Eye(debug, eye) => {
            // The namespace differs in debug, so a surface up under the old
            // one is dropped and `sync_eye` raises it again under the new.
            let flipped = debug != app.iris.debug;
            // With `bar.eye` off only debug may open the eye.
            let eye = if app.bar.eye || debug {
                eye
            } else {
                crate::eye::Eye::Off
            };
            app.iris.set_beacon(debug, eye, std::time::Instant::now());
            let mut tasks = Vec::new();
            if flipped {
                for bar in app.bars.values_mut() {
                    tasks.extend(
                        bar.eye_surface
                            .take()
                            .map(|id| Task::done(Message::RemoveWindow(id))),
                    );
                }
            }
            tasks.push(each_bar(app, sync_eye));
            return Task::batch(tasks);
        }
        Message::EyeTick => {
            app.iris.tick(std::time::Instant::now());
            return each_bar(app, sync_eye);
        }
        Message::Reconfigured => {
            app.bar = app.conn.bar_config();
            if app.fixture.is_none() {
                crate::services::remind(app.bar.update_reminders);
                app.quick_actions = crate::widgets::quick_actions::load();
            }
            if !app.bar.eye && !app.iris.debug {
                app.iris.set(crate::eye::Eye::Off, std::time::Instant::now());
            }
            app.tray = app.conn.tray_config();
            refresh_pins(app);
            if !fixture_pinned() {
                let before = app.mode;
                app.mode = app.conn.mode();
                if app.mode != before {
                    // The grid and the groups follow the mode at once.
                    app.grid = None;
                    refetch(app);
                }
            }
            if let Some(radius) = app.conn.glass_radius("bar.rounding") {
                app.bar_radius = radius;
            }
            if let Some(radius) = app.conn.glass_radius("decoration.rounding") {
                app.menu_radius = radius;
            }
            if let Some(blur) = app.conn.blur() {
                app.blur = blur;
            }
            // A key that went away goes back to the token, not to the last
            // colour a reload saw.
            app.eye_accent = app.conn.eye_accent().unwrap_or(ec_ui::tokens::color::accent());
            // A new outer gap or edge moves every pill now, not on its next
            // fold: the surface is re-asked, and a raised eye is dropped so
            // the fold pass below raises it again at the new offset. A popup
            // hangs from the old edge, so an edge move closes it.
            let mut moved = Task::none();
            // Back to the centred launcher: an open start menu goes.
            if app.bar.launcher != LauncherStyle::Menu {
                moved = dismiss(app);
            }
            // `ui.show-key-hints` resizes an open menu; the rows and search
            // options reach the next open.
            let (launcher_menu, hints) = app.conn.menu_config();
            app.launcher_menu = launcher_menu;
            (app.smart_power, app.power_cfg) = app.conn.power_config();
            auto_power_step(app);
            moved = Task::batch([moved, set_key_hints(app, hints)]);
            let air = app.conn.air().filter(|air| *air != app.air);
            let edge_moved = app.bar.position != app.edge;
            let restyled = app.bars.values().any(|b| b.fold.style != app.bar.fold_style);
            if air.is_some() || edge_moved || restyled {
                if let Some(air) = air {
                    app.air = air;
                }
                if edge_moved {
                    app.edge = app.bar.position;
                    moved = Task::batch([moved, dismiss(app)]);
                }
                let each = each_bar(app, |app, bar| {
                    bar.fold.set_air(app.air);
                    if bar.fold.style != app.bar.fold_style {
                        bar.fold.restyle(&app.bar);
                    }
                    // Boxes for the old edge or the old air: the next open
                    // sends fresh ones.
                    bar.menu.region = None;
                    bar.drawer.region = None;
                    let eye = match bar.eye_surface.take() {
                        Some(id) => Task::done(Message::RemoveWindow(id)),
                        None => Task::none(),
                    };
                    Task::batch([push_geometry(app, bar), eye])
                });
                moved = Task::batch([moved, each]);
            }
            // Whatever the reload moved of what a bar's surface is made of —
            // the edge, the launcher style, the panel's rows — it is asked
            // for again; a size and a region that did not change cost nothing.
            let resurfaced = each_bar(app, |app, bar| {
                Task::batch([push_size(app, bar), sync_region(app, bar)])
            });
            moved = Task::batch([moved, resurfaced]);
            if app.fixture.is_none() {
                app.widget_cfg = app.conn.widgets_config();
                let closed = apply_mode(app);
                moved = Task::batch([moved, closed]);
                let motion = app.widget_cfg.motion;
                let (add, remove) = (app.widget_cfg.chip_add, app.widget_cfg.chip_remove);
                for bar in app.bars.values_mut() {
                    bar.motion.set_motion(motion);
                    bar.motion.set_chip_anims(add, remove);
                    bar.menu.reveal.set_motion(motion);
                    bar.menu.fold.set_motion(motion);
                    bar.drawer.reveal.set_motion(motion);
                }
                crate::services::configure(&app.widget_cfg);
            }
            // A reload can turn folding off while a bar is folded, so the
            // decision is re-run rather than left until the next event.
            let (_, focused) = app.conn.outputs();
            if let Some(focused) = focused {
                app.focused_output = focused;
            }
            let screens = screens(app, SETTLE);
            return Task::batch([moved, screens, each_bar(app, fold_and_eye)]);
        }
        // The radio verbs. Each is an action on the service and nothing else:
        // the drawer redraws from the `Update` the service answers with, not
        // from a guess. The two switches are the exception — a toggle that
        // springs back until the bus answers reads as broken — and are set
        // here and corrected by the next reading if the radio disagrees.
        Message::WifiEnable(on) => {
            app.radios.set_wifi_enabled(on);
            crate::radio::actions::set_wifi_enabled(on);
            return reflow(app);
        }
        Message::WifiConnect(ssid) => {
            let needs_secret = app.radios.network(&ssid).is_some_and(|n| n.secured && !n.known);
            if needs_secret {
                // The bar never sees the passphrase: the prompt asks for it
                // and hands it straight to the service.
                let dismiss = dismiss(app);
                spawn_once(SECRET_PROMPT, &["wifi", &ssid]);
                return dismiss;
            }
            // Connecting from the click, until the feed confirms or fails.
            if crate::radio::actions::available() {
                app.radios.begin_join(&ssid);
            }
            crate::radio::actions::connect(&ssid);
            return Task::none();
        }
        Message::WifiDisconnect => {
            crate::radio::actions::disconnect();
            return Task::none();
        }
        Message::BtPower(on) => {
            // The switch is drawn flipped at once; the daemon's next picture
            // corrects it if it disagrees.
            if let Some(picture) = app.radios.bluetooth.as_mut() {
                picture.adapter.powered = on;
            }
            crate::radio::bt(ec_services::bluetooth::Command::SetPowered(on));
            return reflow(app);
        }
        // The power drawer. A fixture or a preview is the thing on screen: it
        // answers nothing and runs nothing, so no logind call, pkexec or pacman.
        Message::PowerRow(action) => {
            if !app.power_menu.press(action) {
                return reflow(app);
            }
            let closed = dismiss(app);
            if !fixture_or_preview(app) {
                crate::services::session_perform(action);
            }
            return closed;
        }
        Message::PowerCancel => {
            app.power_menu.reset();
            return reflow(app);
        }
        Message::PowerUpdate(then) => {
            app.power_menu.ask_update(then);
            return reflow(app);
        }
        Message::PowerApply(then) => {
            if !app.power_menu.apply_confirmed(then) {
                return reflow(app);
            }
            if !fixture_or_preview(app) {
                crate::services::apply_update(then);
            }
            return reflow(app);
        }
        Message::PowerAnswer(_) | Message::PowerRefused(_) | Message::Updates(_)
            if fixture_or_preview(app) =>
        {
            return Task::none();
        }
        Message::PowerAnswer(answers) => {
            app.power_menu.set_answers(answers);
            return reflow(app);
        }
        Message::PowerRefused(reason) => {
            app.power_menu.refused = Some(reason);
            return reflow(app);
        }
        Message::Updates(update) => {
            app.power_menu.fold_update(update);
            return reflow(app);
        }
        Message::PowerSet(profile) => {
            app.power.ask(profile);
            if !fixture_or_preview(app) {
                crate::services::set_profile(profile);
            }
            return Task::none();
        }
        Message::SmartPowerSet(on) => {
            app.smart_power = on;
            if !fixture_or_preview(app) {
                app.conn.set_config_bool("power.smart", on);
            }
            auto_power_step(app);
            return Task::none();
        }
        // A fixture's or a preview's power reading is the thing being screenshotted.
        Message::Power(_) if app.fixture.is_some() || app.preview.is_some() => return Task::none(),
        Message::Power(event) => {
            app.power.apply(event);
            auto_power_step(app);
            return reflow(app);
        }
        // Debug fixtures own the list, as they own the readings above.
        Message::Progress(_) if app.fixture.is_some() || app.preview.is_some() => return Task::none(),
        Message::Progress(jobs) => {
            let idle = jobs.is_empty();
            app.progress = jobs;
            crate::widgets::progress::track(&app.progress, &mut app.progress_marks, Instant::now());
            // The drawer hangs from the cell, which is gone with the last job:
            // it closes with it rather than hanging from nothing.
            let closing = if idle {
                let now = Instant::now();
                each_bar(app, |_, bar| {
                    if bar.drawer.is_open(crate::drawer::DrawerKind::Progress) {
                        close_drawer(bar, now)
                    } else {
                        Task::none()
                    }
                })
            } else {
                Task::none()
            };
            return Task::batch([closing, reflow(app)]);
        }
        Message::QuickAction(index) => {
            let closed = dismiss(app);
            // A fixture or a preview launches and execs nothing.
            if !fixture_or_preview(app) {
                let term = app.conn.terminal_command();
                if let Some(slot) = app.quick_actions.get(index) {
                    crate::widgets::quick_actions::run(slot, term);
                }
            }
            return closed;
        }
        // One tap: a paired device connects; a nearby one is paired first. The
        // daemon's next picture shows the result, healing included.
        Message::BtConnect(addr) => {
            use ec_services::bluetooth::Command;
            let paired = app
                .radios
                .bluetooth
                .as_ref()
                .is_some_and(|s| s.devices.iter().any(|d| d.addr == addr && d.paired));
            let command = if paired {
                Command::Connect(addr)
            } else {
                Command::Pair(addr)
            };
            crate::radio::bt(command);
            return Task::none();
        }
        Message::BtDisconnect(addr) => {
            crate::radio::bt(ec_services::bluetooth::Command::Disconnect(addr));
            return Task::none();
        }
        Message::OpenSettings(pane) => {
            let dismiss = dismiss(app);
            spawn_once(SETTINGS, &[pane]);
            return dismiss;
        }
        Message::TrayActivate(id) => {
            let dismiss = dismiss(app);
            let cursor = at
                .and_then(|at| app.bars.get(&at))
                .map_or(iced::Point::ORIGIN, |b| b.cursor);
            crate::radio::actions::tray_activate(&id, cursor.x as i32, cursor.y as i32);
            return dismiss;
        }
        Message::TrayMenu(id) => {
            return match at {
                Some(at) => open_tray_menu(app, at, id),
                None => Task::none(),
            }
        }
        Message::TrayMenuClick(id, entry) => {
            let dismiss = dismiss(app);
            crate::radio::actions::tray_menu_click(&id, entry);
            return dismiss;
        }
        // A fixture's drawers are the thing being screenshotted; the live
        // service's lists must not replace them.
        Message::Radio(_) if app.fixture.is_some() || app.preview.is_some() => return Task::none(),
        Message::Radio(feed) => return radio(app, feed),
        // Shared state, so one action however many bars draw the widget.
        Message::Widget(feed) => {
            if let Some(action) = widgets::update(&mut app.widgets, feed) {
                if app.fixture.is_none() {
                    crate::services::act(action);
                }
            }
            return Task::none();
        }
        Message::Streams(streams) => {
            app.streams = streams;
            return Task::none();
        }
        // A fixture's devices are the thing being screenshotted.
        Message::Outputs(..) | Message::Inputs(..) if app.fixture.is_some() => return Task::none(),
        Message::Outputs(devices, default) => {
            app.audio.outputs = devices;
            app.audio.default_output = default;
            return reflow(app);
        }
        Message::Inputs(devices, default) => {
            app.audio.inputs = devices;
            app.audio.default_input = default;
            return reflow(app);
        }
        // Set here as well as asked for, like the wi-fi switch: the row
        // moves now, and the next report corrects it.
        Message::AudioOutput(name) => {
            app.audio.pick_output(&name);
            if app.fixture.is_none() {
                if let Some(a) = crate::services::audio_actions() {
                    a.set_default_output(&name);
                }
            }
            return reflow(app);
        }
        Message::AudioInput(name) => {
            app.audio.pick_input(&name);
            if app.fixture.is_none() {
                if let Some(a) = crate::services::audio_actions() {
                    a.set_default_input(&name);
                }
            }
            return reflow(app);
        }
        Message::InputVolume(v) => {
            app.audio.set_input_volume(v);
            if app.fixture.is_none() {
                if let Some(a) = crate::services::audio_actions() {
                    a.set_input_volume(v);
                }
            }
            return Task::none();
        }
        Message::InputMute(m) => {
            app.audio.set_input_muted(m);
            if app.fixture.is_none() {
                if let Some(a) = crate::services::audio_actions() {
                    a.set_input_muted(m);
                }
            }
            return Task::none();
        }
        // A grip is a gesture on one bar: the pins and the drag are that
        // bar's own.
        Message::Grip(key, ev) => {
            if let Some(at) = at {
                with_bar(app, at, |app, bar| grip(app, bar, key, ev, Instant::now()));
            }
            return Task::none();
        }
        Message::Frame(now) => {
            crate::widgets::progress::track(&app.progress, &mut app.progress_marks, now);
            let mut sized = Vec::new();
            let hints = app.show_key_hints;
            for bar in app.bars.values_mut() {
                bar.motion.tick(now);
                // The panel's extent drives the drawing and the input
                // region, not the surface's size: a frame that moved it
                // re-sends the region, and the size only when the surface
                // itself changed (`push_size` dedupes).
                let before = bar.menu.extent(hints);
                let showing = bar.menu.showing();
                bar.menu.reveal.tick(now);
                bar.menu.fold.tick(now);
                if bar.menu.extent(hints) != before || bar.menu.showing() != showing {
                    sized.push(bar.id);
                }
            }
            // The drawers: the same rule, with the sheet's own height.
            let mut bars = std::mem::take(&mut app.bars);
            for bar in bars.values_mut() {
                let before = (drawer_extent(app, bar), bar.drawer.showing());
                bar.drawer.reveal.tick(now);
                if (drawer_extent(app, bar), bar.drawer.showing()) != before && !sized.contains(&bar.id) {
                    sized.push(bar.id);
                }
            }
            app.bars = bars;
            #[cfg(debug_assertions)]
            crate::preview::frame(app, now);
            // The focus asked for in `toggle_start` runs against the tree
            // from before the menu opened, so the search field never takes
            // it on a bottom bar. The slide's frames have the field in the
            // tree; ask again.
            let focus = sized
                .iter()
                .any(|id| app.bars.get(id).is_some_and(|b| b.menu.open))
                .then(|| iced::widget::operation::focus(crate::menu::INPUT_ID));
            // A start menu whose app never showed a window gives up waiting.
            let expired: Vec<_> = app
                .bars
                .values()
                .filter(|b| b.menu.waiting().is_some_and(|s| s.wait.expired()))
                .map(|b| b.id)
                .collect();
            // A pinned app that never shows a window gives its chip back.
            app.starting_pins.retain(|l| !l.wait.expired());
            let closing: Vec<_> = expired
                .into_iter()
                .filter_map(|id| with_bar(app, id, |_, bar| close_start(bar, now)))
                .collect();
            let tasks: Vec<_> = sized
                .into_iter()
                .filter_map(|id| with_bar(app, id, size_and_region))
                .chain(focus)
                .chain(closing)
                .collect();
            // The fold's slide rides the same clock.
            let slides = app.bars.values().any(|b| b.fold.sliding());
            let fold = if slides {
                each_bar(app, move |app, bar| fold_and_eye_at(app, bar, now))
            } else {
                Task::none()
            };
            return Task::batch(tasks.into_iter().chain([fold]));
        }
        Message::Script(n) => {
            // `open-wifi` / `open-bt` roll the drawer out at step 1 and back
            // at step 2, for frame captures of the reveal.
            #[cfg(debug_assertions)]
            {
                let which = match std::env::var("HYPERION_PREVIEW_SCRIPT").as_deref() {
                    Ok("open-wifi") => Some((Drawer::Network, crate::drawer::DrawerKind::Wifi)),
                    Ok("open-bt") => Some((Drawer::Bluetooth, crate::drawer::DrawerKind::Bluetooth)),
                    Ok("open-audio") => Some((Drawer::Audio, crate::drawer::DrawerKind::Audio)),
                    Ok("open-calendar") => Some((Drawer::Calendar, crate::drawer::DrawerKind::Calendar)),
                    Ok("open-power") => Some((Drawer::Power, crate::drawer::DrawerKind::Power)),
                    // The `power` event with the widget left off the bar.
                    Ok("open-power-nocell") => {
                        app.widget_cfg
                            .order
                            .retain(|w| *w != crate::widgets::WidgetId::Power);
                        Some((Drawer::Power, crate::drawer::DrawerKind::Power))
                    }
                    Ok("open-calendar-empty") => {
                        app.calendar.provider = false;
                        app.calendar.events.clear();
                        Some((Drawer::Calendar, crate::drawer::DrawerKind::Calendar))
                    }
                    _ => None,
                };
                if let Some((drawer, kind)) = which {
                    let ids: Vec<Id> = app.bars.keys().copied().collect();
                    return Task::batch(ids.into_iter().map(|id| toggle_drawer(app, id, drawer, kind)));
                }
            }
            #[cfg(debug_assertions)]
            crate::preview::step(app, n);
            #[cfg(not(debug_assertions))]
            let _ = n;
            return Task::none();
        }
        // `to_layer_message` injects the layer-control variants. The bar only
        // ever sends them; the match must still be total.
        _ => return Task::none(),
    }
    // Every branch above either changed compositor state or was told state
    // changed, so all of them end the same way.
    refetch(app);
    Task::none()
}

/// The height a target settles at: the strip from the screen edge, sheet
/// plus air.
fn target_height(bar: &BarConfig, target: FoldTarget, air: Air) -> u32 {
    match target {
        FoldTarget::Shown => air.shown_height(),
        _ if bar.fold_style == FoldStyle::Slide => 0,
        FoldTarget::Folded => bar.fold_height + air.edge(),
        FoldTarget::Hidden => HIDDEN_HEIGHT,
    }
}

/// Run the state machine one step: decide, apply hysteresis, advance the
/// slide, and push the surface if the height moved.
///
/// The exclusive zone moves with the size on every frame, not just at the
/// ends: shrinking only the paint would leave tiled windows avoiding a
/// full-height bar, and reflowing only at the end is the jump the user saw.
#[cfg(test)]
fn fold(app: &App, bar: &mut Bar) -> Task<Message> {
    fold_at(app, bar, Instant::now())
}

/// [`fold`] at the instant of the frame that asked.
fn fold_at(app: &App, bar: &mut Bar, now: Instant) -> Task<Message> {
    let want = decide(
        &app.bar,
        bar.output_id,
        app.focused_output,
        app.fullscreen,
        app.idle,
    );
    let fold = &mut bar.fold;
    // Taken before a commit: a zero duration lands inside it.
    let before = fold.geometry(app.edge);

    if want != fold.target {
        // Unfolding is immediate; folding waits out `FOLD_GRACE` with the
        // decision unchanged, which is what kills the two-bar flicker when the
        // pointer crosses an output boundary.
        let immediate = want == FoldTarget::Shown;
        match fold.pending {
            Some((pending, since)) if pending == want => {
                if immediate || now.duration_since(since) >= FOLD_GRACE {
                    commit(&app.bar, fold, want, now);
                }
            }
            _ => {
                if immediate {
                    fold.pending = None;
                    commit(&app.bar, fold, want, now);
                } else {
                    fold.pending = Some((want, now));
                }
            }
        }
    } else {
        fold.pending = None;
    }

    // Compared as a whole geometry, not a height: the margin and the zone
    // move too.
    advance(&app.bar, fold, now);
    if fold.geometry(app.edge) == before {
        return Task::none();
    }
    // A bottom bar's sheet is a region on a surface that holds still, so the
    // fold moves the region where a top bar's moves the surface.
    Task::batch([push_geometry(app, bar), sync_region(app, bar)])
}

/// Ask the compositor for the surface the fold state needs. Nothing before
/// the surface is configured: [`Message::Sized`] pushes the state it reached
/// by then.
///
/// A bar's size is not the fold's to ask for ([`surface_h`]), so the fold
/// never re-asks it; whoever changes what the size is made of ([`push_size`])
/// does.
fn push_geometry(app: &App, bar: &mut Bar) -> Task<Message> {
    let g = bar.fold.geometry(app.edge);
    if !bar.mapped {
        return Task::none();
    }
    let id = bar.id;
    let anchor = Task::done(Message::AnchorChange {
        id,
        anchor: bar_anchor(app.edge),
    });
    let margin = Task::done(Message::MarginChange { id, margin: g.margin });
    let zone = Task::done(Message::ExclusiveZoneChange {
        id,
        zone_size: g.zone,
    });
    let on_edge = edge_margin(app.edge, g);
    let inward = on_edge > std::mem::replace(&mut bar.asked_margin, on_edge);
    // Two commits, and the compositor reserves the sum after each. Whichever
    // shrinks the sum goes first, or floating windows are nudged by the sum
    // of an old value and a new one, and stay there.
    let (first, second) = if inward { (zone, margin) } else { (margin, zone) };
    Task::batch([anchor, first, second])
}

/// The margin on the bar's own edge.
fn edge_margin(edge: BarPosition, g: Geometry) -> i32 {
    match edge {
        BarPosition::Top => g.margin.0,
        BarPosition::Bottom => g.margin.2,
    }
}

/// The height the bar's layer surface is asked for.
///
/// Asked for once, at the most the sheet and a panel together ever reach, and
/// never again while a panel slides or the bar folds. Both edges: a surface
/// that changes size reconfigures iced's wgpu surface, and Mesa's Wayland WSI
/// opens a handful of `wl_registry` objects per configure that the
/// compositor can only free when the client exits (about 290 kB per drawer
/// open and close, measured).
///
/// The compositor also lays a layer out by the size it was last asked for the
/// moment that is committed, but draws the buffer it was last given, from the
/// box's top: on a bottom-anchored surface that is the wrong end, so each
/// resize shows the pill displaced by the size change until the frame sized
/// to the new box arrives — a wobble for every step of a slide, both ways.
///
/// What the human sees is the input region instead ([`sync_region`]): the
/// sheet, and the panel out of it, on the surface's anchored edge. A panel
/// never adds to the exclusive zone — it floats over the windows, it does not
/// push them.
fn surface_h(app: &App, bar: &Bar) -> u32 {
    FoldState::with_air(bar.fold.air).sheet_height() + panel_reach(app).max(bar.drawer.height.ceil() as u32)
}

/// The tallest panel a bar's surface is made to hold: the start menu
/// fully out, or the drawers' reserve. A drawer that needs more than the
/// reserve (a very long list) raises the surface once, by [`surface_h`].
fn panel_reach(app: &App) -> u32 {
    let menu = if app.bar.launcher == LauncherStyle::Menu {
        bar::panel_h(app.show_key_hints, app.launcher_menu.rows.max(1)).round() as u32
    } else {
        0
    };
    menu.max(ec_ui::tokens::drawer::RESERVE_H as u32)
}

/// The surface's height alone. See [`surface_h`].
///
/// Nothing when the surface was already asked for this height: the panels'
/// slides move the extent every frame, and the extent is not the size. Only a
/// drawer taller than the reserve, or the key hints changing the menu's full
/// height, raises it.
fn push_size(app: &App, bar: &mut Bar) -> Task<Message> {
    if !bar.mapped {
        return Task::none();
    }
    let height = surface_h(app, bar);
    if height == bar.asked_h {
        return Task::none();
    }
    bar.asked_h = height;
    Task::done(Message::SizeChange {
        id: bar.id,
        size: (0, height),
    })
}

/// What a slide step of a panel changes: the region, and only a surface that
/// a drawer taller than the reserve has to raise. The region goes first, so
/// the glass has its shape before the surface grows.
fn size_and_region(app: &App, bar: &mut Bar) -> Task<Message> {
    let region = sync_region(app, bar);
    Task::batch([region, push_size(app, bar)])
}

/// Apply `ui.show-key-hints`, live. The panel's full height depends on it,
/// so a change re-asks every bar's size — an open menu grows or shrinks to
/// the new panel at once — and drops the last input region, which was sent
/// at the old full height (see [`sync_region`]); the next configure at the
/// new one sends it again.
pub fn set_key_hints(app: &mut App, on: bool) -> Task<Message> {
    if app.show_key_hints == on {
        return Task::none();
    }
    app.show_key_hints = on;
    for bar in app.bars.values_mut() {
        bar.menu.region = None;
    }
    each_bar(app, |app, bar| {
        Task::batch([push_size(app, bar), sync_region(app, bar)])
    })
}

/// `--centered`: the launcher draws itself even with `bar.launcher-style
/// "menu"`. The bar passes it whenever it starts the launcher, because the
/// bar has already decided — without it a menu-style launcher would ask the
/// bar for its menu, and the bar that could not show one would start it
/// again.
pub const CENTERED: &str = "--centered";

/// Send a bar's input region, and only if the boxes differ from the last ones
/// sent.
///
/// The region is the pointer's and the glass's at once: abyss draws a layer
/// whose input region is 2..=4 boxes as their smooth union, so the blur
/// follows the pill and the panel rather than filling the surface's whole
/// width under the panel. Without a region (or with one whose boxes all fall
/// outside the surface) abyss blurs the layer's whole rect, so the region has
/// to be there before the surface grows and has to track it while it does.
///
/// `iced_layershell` keeps one `wl_region` for the life of the process, and
/// before each callback subtracts the surface's size *as of its last
/// configure*. That does not poison later sends: the callback's own
/// `subtract(0, 0, BIG, BIG)` runs after it, so the history always ends in a
/// subtract that covers the surface, and abyss skips everything before the
/// last covering subtract (`render::blur::Shape::from_region`). Any height is
/// therefore safe to send at.
///
/// The boxes are the sheet and the panel on the surface's anchored edge
/// (`menu::region_top`/`region_bottom`, `drawer::region_top`/`region_bottom`),
/// so they follow the fold and the slides: this is called on every step of
/// either, and the surface holds still ([`surface_h`]). The region is always
/// there, since the surface is taller than the sheet.
fn sync_region(app: &App, bar: &mut Bar) -> Task<Message> {
    let top = app.edge == BarPosition::Top;
    // A drawer owns the region while it is out, and until the start menu
    // takes it over: the last send was its.
    let drawer = bar.drawer.open || (!bar.menu.open && bar.drawer.region.is_some());
    let surface = surface_h(app, bar);
    let sheet = bar.fold.geometry(app.edge).height;
    let drawer_out = drawer_extent(app, bar);
    let rects = if drawer && drawer_out > 0 {
        let left = bar.drawer.anchor_x().round() as i32;
        let w = bar.drawer.width().round() as i32;
        if top {
            crate::drawer::region_top(left, w, drawer_out)
        } else {
            crate::drawer::region_bottom(left, w, surface, drawer_out)
        }
    } else {
        let extent = bar.menu.extent(app.show_key_hints);
        if top {
            crate::menu::region_top(app.bar_radius, surface, sheet, extent)
        } else {
            crate::menu::region_bottom(app.bar_radius, surface, sheet, extent)
        }
    };
    let sent = if drawer {
        &bar.drawer.region
    } else {
        &bar.menu.region
    };
    if sent.as_ref() == Some(&rects) {
        return Task::none();
    }
    // One region on the surface: whichever sent last owns the dedupe.
    if drawer {
        bar.drawer.region = Some(rects.clone());
        bar.menu.region = None;
    } else {
        bar.menu.region = Some(rects.clone());
        bar.drawer.region = None;
    }
    let callback = iced_layershell::actions::ActionCallback::new(move |region| {
        // The whole plane first, not just the surface: a box from an
        // earlier, taller send must not survive into this one.
        region.subtract(0, 0, crate::menu::BIG, crate::menu::BIG);
        for &(x, y, w, h) in &rects {
            region.add(x, y, w, h);
        }
    });
    Task::done(Message::SetInputRegion { id: bar.id, callback })
}

/// The launcher button, or the launcher keybind in menu style: open this
/// bar's start menu, or close it if it is the one already open.
fn toggle_start(app: &mut App, id: Id) -> Task<Message> {
    let now = Instant::now();
    if app.bars.get(&id).is_some_and(|b| b.menu.open) {
        return with_bar(app, id, |_, bar| close_start(bar, now)).unwrap_or_else(Task::none);
    }
    // Only a bar showing its pill has a button to grow from; a folded or
    // hidden one hands the request to the centred launcher.
    if !app.bars.get(&id).is_some_and(|b| b.fold.pill()) {
        open_launcher();
        return Task::none();
    }
    // One menu at a time, and never a popup over it. A drawer that is out
    // makes way without giving the keyboard back (`dismiss_with`).
    let closed = dismiss_with(app, true, Some(id));
    let term = app.conn.terminal_command();
    let entries = ec_services::apps::scan_with(term.as_deref(), &app.launcher_menu.search);
    let open = with_bar(app, id, |app, bar| {
        // The region goes out ahead of the resize, so the glass has its
        // shape from the first frame of the slide.
        bar.menu.open(entries, term, app.launcher_menu, now);
        let region = sync_region(app, bar);
        Task::batch([
            region,
            // The keyboard, held until the menu closes: the query is typed
            // here, and Escape and the arrows must reach it. On-demand, so
            // a click on a window takes it back and the leave closes us;
            // hover never does (abyss `shell::focus`).
            Task::done(Message::KeyboardInteractivityChange {
                id,
                keyboard_interactivity: iced_layershell::reexport::KeyboardInteractivity::OnDemand,
            }),
            iced::widget::operation::focus(crate::menu::INPUT_ID),
            size_and_region(app, bar),
        ])
    })
    .unwrap_or_else(Task::none);
    Task::batch([closed, open])
}

/// A debug fixture or preview is on screen: its state is the thing being
/// shown, and no service may be asked to act.
fn fixture_or_preview(app: &App) -> bool {
    app.fixture.is_some() || app.preview.is_some()
}

/// `HYPERION_PREVIEW_CAL=YYYY-MM-DD` (debug builds only): the day the calendar
/// opens on, and so the month it shows, instead of today. Lets a fixture show a
/// month that starts on any weekday and a selection other than today.
fn preview_calendar_day() -> Option<(i32, u32, u32)> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let day = std::env::var("HYPERION_PREVIEW_CAL").ok()?;
    let fields: Vec<i64> = day.split('-').filter_map(|p| p.parse().ok()).collect();
    match fields[..] {
        [y, m, d] => Some((
            i32::try_from(y).ok()?,
            u32::try_from(m).ok()?,
            u32::try_from(d).ok()?,
        )),
        _ => None,
    }
}

/// The notification drawer is out on some bar.
fn history_out(app: &App) -> bool {
    app.bars
        .values()
        .any(|b| b.drawer.is_open(crate::drawer::DrawerKind::History))
}

/// The drawer a cell's `Message::Open` names, if it is one of the reveal
/// drawers. The tray overflow is a popup.
fn drawer_kind(drawer: Drawer) -> Option<crate::drawer::DrawerKind> {
    match drawer {
        Drawer::Network => Some(crate::drawer::DrawerKind::Wifi),
        Drawer::Bluetooth => Some(crate::drawer::DrawerKind::Bluetooth),
        Drawer::Audio => Some(crate::drawer::DrawerKind::Audio),
        Drawer::Calendar => Some(crate::drawer::DrawerKind::Calendar),
        Drawer::Battery => Some(crate::drawer::DrawerKind::Battery),
        Drawer::QuickActions => Some(crate::drawer::DrawerKind::QuickActions),
        Drawer::Progress => Some(crate::drawer::DrawerKind::Progress),
        Drawer::Power => Some(crate::drawer::DrawerKind::Power),
        Drawer::History => Some(crate::drawer::DrawerKind::History),
        Drawer::Group => Some(crate::drawer::DrawerKind::Group),
        Drawer::Overflow => None,
    }
}

/// The height the sheet of `kind` needs right now.
fn drawer_full(app: &App, kind: crate::drawer::DrawerKind) -> u32 {
    use crate::drawer::DrawerKind;
    match kind {
        DrawerKind::Wifi => crate::view::drawer_height(app, Drawer::Network),
        DrawerKind::Bluetooth => crate::view::drawer_height(app, Drawer::Bluetooth),
        DrawerKind::Audio => crate::view::drawer_height(app, Drawer::Audio),
        DrawerKind::Calendar => crate::view::drawer_height(app, Drawer::Calendar),
        DrawerKind::Battery => crate::view::drawer_height(app, Drawer::Battery),
        DrawerKind::QuickActions => crate::view::drawer_height(app, Drawer::QuickActions),
        DrawerKind::Progress => crate::view::drawer_height(app, Drawer::Progress),
        DrawerKind::Power => crate::view::drawer_height(app, Drawer::Power),
        DrawerKind::History => crate::view::drawer_height(app, Drawer::History),
        DrawerKind::Group => crate::view::drawer_height(app, Drawer::Group),
    }
}

/// How much of the drawer's panel the bar's surface holds, in pixels.
fn drawer_extent(app: &App, bar: &Bar) -> u32 {
    match bar.drawer.which() {
        Some(kind) if bar.drawer.showing() => bar.drawer.extent(drawer_full(app, kind)),
        _ => 0,
    }
}

/// The pointer is over the open drawer's panel: below the pill on a top bar,
/// above it on a bottom one.
fn on_drawer_panel(app: &App, bar: &Bar) -> bool {
    if !bar.drawer.showing() {
        return false;
    }
    let left = bar.drawer.anchor_x();
    let x = bar.cursor.x;
    if x < left || x >= left + bar.drawer.width() {
        return false;
    }
    match app.edge {
        BarPosition::Top => bar.cursor.y >= bar::PILL_H,
        BarPosition::Bottom => bar.cursor.y < surface_h(app, bar) as f32 - bar::PILL_H,
    }
}

/// The cells a drawer hangs from.
const DRAWER_CELLS: [Drawer; 9] = [
    Drawer::Network,
    Drawer::Bluetooth,
    Drawer::Audio,
    Drawer::Calendar,
    Drawer::Battery,
    Drawer::QuickActions,
    Drawer::Progress,
    Drawer::Power,
    Drawer::History,
];

/// The pointer is over a cell a drawer hangs from. Its click is the toggle or
/// the switch, so the press that comes first must not close the open drawer:
/// a quick click would otherwise close it on the press and lose the release.
fn on_drawer_cell(app: &App, bar: &Bar) -> bool {
    DRAWER_CELLS.iter().any(|&drawer| {
        crate::view::drawer_span(app, bar, drawer)
            .is_some_and(|(left, right)| bar.cursor.x >= left && bar.cursor.x < right)
    })
}

/// Tell the calendar service which months the drawer shows: the one in
/// view and one either side.
fn cal_range(app: &App) {
    if let Some(a) = crate::services::calendar_actions() {
        let (start, end) = app.calendar.range();
        a.set_range(start, end);
    }
}

/// Change what the calendar shows and keep the service on the visible months.
fn cal_step(app: &mut App, f: impl FnOnce(&mut crate::calendar::Calendar)) {
    let before = (app.calendar.view_y, app.calendar.view_m);
    f(&mut app.calendar);
    if before != (app.calendar.view_y, app.calendar.view_m) {
        cal_range(app);
    }
}

/// The bluetooth drawer holds discovery while it is open, and gives it up the
/// moment it shuts. Run after every message, so a drawer that closes by any
/// route (a click, a dismiss, the keyboard going) releases the lease.
fn sync_bt_lease(app: &App) {
    let open = app
        .bars
        .values()
        .any(|b| b.drawer.is_open(crate::drawer::DrawerKind::Bluetooth));
    crate::radio::bt_lease(open);
}

/// Start the drawer's slide back into the pill and give the keyboard back.
fn close_drawer(bar: &mut Bar, now: Instant) -> Task<Message> {
    bar.drawer.close(now);
    Task::done(Message::KeyboardInteractivityChange {
        id: bar.id,
        keyboard_interactivity: iced_layershell::reexport::KeyboardInteractivity::None,
    })
}

/// A wifi or bluetooth cell's click: roll its drawer out of the pill, or
/// close it if it is the one already out. Opening closes the start menu, a
/// popup and the other drawer.
fn toggle_drawer(app: &mut App, id: Id, drawer: Drawer, kind: crate::drawer::DrawerKind) -> Task<Message> {
    let now = Instant::now();
    if app.bars.get(&id).is_some_and(|b| b.drawer.is_open(kind)) {
        if kind == crate::drawer::DrawerKind::Power {
            app.power_menu.reset();
        }
        return with_bar(app, id, |_, bar| close_drawer(bar, now)).unwrap_or_else(Task::none);
    }
    // Only a bar showing its pill has a cell to grow from.
    if !app.bars.get(&id).is_some_and(|b| b.fold.pill()) {
        return Task::none();
    }
    let switching = app.bars.get(&id).is_some_and(|b| b.drawer.open);
    let closed = dismiss_with(app, !switching, Some(id));
    if kind == crate::drawer::DrawerKind::Wifi && crate::radio::actions::available() {
        // The picker opening is the moment a fresh list matters.
        app.radios.start_wifi_scan();
        crate::radio::actions::scan();
    }
    if kind == crate::drawer::DrawerKind::Calendar {
        // Opens on today's month with today selected, or on the day a debug
        // fixture asked for (`HYPERION_PREVIEW_CAL`).
        app.calendar.reset();
        if let Some((y, m, d)) = preview_calendar_day() {
            app.calendar.view_y = y;
            app.calendar.view_m = m;
            app.calendar.selected = (y, m, d);
        }
        cal_range(app);
    }
    if kind == crate::drawer::DrawerKind::Power {
        // logind is asked what it will do as the drawer opens, never in a draw.
        crate::services::probe_session();
    }
    if kind == crate::drawer::DrawerKind::History && !fixture_or_preview(app) {
        // The drawer is about to be in front of the human: what was unread is
        // its list, and everything is read from here on.
        app.history.begin_open();
        crate::services::history_act(crate::services::HistoryCmd::Read(None));
        crate::services::history_act(crate::services::HistoryCmd::MarkAllRead);
    }
    let full = drawer_full(app, kind) as f32;
    let open = with_bar(app, id, |app, bar| {
        let left = match crate::view::drawer_span(app, bar, drawer) {
            Some((l, r)) => crate::drawer::panel_left(kind, (l + r) / 2.0, bar.width),
            // No cell (the `power` event, widget unequipped): the pill's end.
            None if kind == crate::drawer::DrawerKind::Power => {
                crate::drawer::panel_left_at_end(kind, bar.width)
            }
            None => crate::drawer::panel_left(kind, bar.cursor.x, bar.width),
        };
        // The region goes out ahead of the resize.
        bar.drawer.open(kind, left, full, now);
        let region = sync_region(app, bar);
        Task::batch([
            region,
            // On-demand, so Escape reaches the bar; a click on a window takes
            // it back and the leave closes us (abyss `shell::focus`).
            Task::done(Message::KeyboardInteractivityChange {
                id,
                keyboard_interactivity: iced_layershell::reexport::KeyboardInteractivity::OnDemand,
            }),
            size_and_region(app, bar),
        ])
    })
    .unwrap_or_else(Task::none);
    Task::batch([closed, open])
}

/// Start the menu's slide back into the button and give the keyboard back.
fn close_start(bar: &mut Bar, now: Instant) -> Task<Message> {
    bar.menu.close(now);
    Task::done(Message::KeyboardInteractivityChange {
        id: bar.id,
        keyboard_interactivity: iced_layershell::reexport::KeyboardInteractivity::None,
    })
}

/// Run the `index`th match on the bar's menu: close on success, and on a
/// refusal stay open with the reason on the footer.
fn run_entry(app: &mut App, at: Id, index: usize) -> Task<Message> {
    with_bar(app, at, |app, bar| {
        let menu = &mut bar.menu;
        if !menu.open {
            return Task::none();
        }
        menu.selected = index.min(menu.matched.len().saturating_sub(1));
        if menu.waiting().is_some() {
            return Task::none();
        }
        let Some(entry) = menu.current() else {
            return Task::none();
        };
        // Before the launch, so the new window cannot be in the snapshot.
        let baseline = window_handles();
        match launch_entry(entry, menu.term.as_deref()) {
            Ok(()) => {
                menu.record_launch();
                // The menu stays, folded into the pill, until the window is
                // there (`StartWindow`), the wait runs out (`Frame`), or the
                // human closes it.
                let name = entry.name.clone();
                menu.problem = None;
                menu.starting = Some(crate::menu::Starting {
                    name,
                    wait: ec_services::window_wait::Wait::new(baseline, Instant::now()),
                });
                // The panel folds into the pill on the menu's own motion;
                // the frame clock carries it and re-sizes the surface.
                menu.fold_in(Instant::now());
                size_and_region(app, bar)
            }
            Err(e) => {
                menu.problem = Some(format!("cannot start {}: {e}", entry.name));
                Task::none()
            }
        }
    })
    .unwrap_or_else(Task::none)
}

/// The compositor's window handles, for the start menu's "Starting" wait.
/// `None` under test: a test must never read a live session.
fn window_handles() -> Option<std::collections::BTreeSet<u64>> {
    #[cfg(test)]
    return None;
    #[cfg(not(test))]
    ec_services::window_wait::window_handles()
}

#[cfg(not(test))]
fn launch_entry(entry: &ec_services::apps::Entry, term: Option<&str>) -> std::io::Result<()> {
    ec_services::apps::launch(entry, term)
}

#[cfg(test)]
fn launch_entry(_entry: &ec_services::apps::Entry, _term: Option<&str>) -> std::io::Result<()> {
    Ok(())
}

/// The bar's edge plus both sides: as wide as the output.
fn bar_anchor(edge: BarPosition) -> iced_layershell::reexport::Anchor {
    use iced_layershell::reexport::Anchor;
    let edge = match edge {
        BarPosition::Top => Anchor::Top,
        BarPosition::Bottom => Anchor::Bottom,
    };
    edge | Anchor::Left | Anchor::Right
}

/// A fold step, then the eye brought in line with it: the eye rides only on
/// a full pill, so a fold drops it and an unfold that lands raises it again.
fn fold_and_eye(app: &App, bar: &mut Bar) -> Task<Message> {
    fold_and_eye_at(app, bar, Instant::now())
}

/// [`fold_and_eye`] at the instant of the frame that asked.
fn fold_and_eye_at(app: &App, bar: &mut Bar, now: Instant) -> Task<Message> {
    let fold = fold_at(app, bar, now);
    // The menu grows out of the pill; a bar folding or hiding takes it in.
    let menu = if bar.menu.open && bar.fold.target != FoldTarget::Shown {
        close_start(bar, now)
    } else {
        Task::none()
    };
    let drawer = if bar.drawer.open && bar.fold.target != FoldTarget::Shown {
        close_drawer(bar, now)
    } else {
        Task::none()
    };
    Task::batch([fold, menu, drawer, sync_eye(app, bar)])
}

/// Where the eye's surface sits: the launcher button's own box, anchored to
/// the bar's edge and the output's left, so the disc drawn centred in it lands
/// pixel for pixel on the ring the bar draws centred in the button.
///
/// The offsets are the pill's layer-shell margin plus the row's inset to the
/// button: `air.x + EDGE` across, and down (or up) `air.y` plus half the
/// room the `PILL_H` row leaves around the `TASK_H` button.
fn eye_placement(
    edge: BarPosition,
    air: Air,
) -> (
    iced_layershell::reexport::Anchor,
    (i32, i32, i32, i32),
    (u32, u32),
) {
    use iced_layershell::reexport::Anchor;
    let left = air.x + bar::EDGE as i32;
    let off = air.top() + ((bar::PILL_H - bar::TASK_H) / 2.0) as i32;
    let size = (bar::TASK_MIN as u32, bar::TASK_H as u32);
    match edge {
        BarPosition::Top => (Anchor::Top | Anchor::Left, (off, 0, 0, left), size),
        BarPosition::Bottom => (Anchor::Bottom | Anchor::Left, (0, 0, off, left), size),
    }
}

/// Raise or drop a bar's eye surface to match the iris (ADR 0056).
///
/// The bar only ever draws the plain ring. The live eye is a second layer
/// surface, namespace [`crate::eye::NAMESPACE`], laid over the mark, which
/// abyss leaves out of screenshots and recordings (`capture { hide-layer
/// "ec-hyperion-bar:eclipse-eye" }`) — so a capture shows the still ring beneath and
/// the person at the screen sees the eye. It exists only while there is an
/// eye to show on a full pill: a settled Off, a folded or hidden bar, or
/// `bar.eye = false` costs no surface at all. Each bar has its own, on its
/// own output.
///
/// Exclusive zone `-1`, not unset: an unset zone is `0`, which wlr-layer-shell
/// places clear of the bar's own reserved strip, i.e. under the bar rather
/// than on it. An empty input region, so a click falls through to the
/// launcher button beneath.
fn sync_eye(app: &App, bar: &mut Bar) -> Task<Message> {
    use iced_layershell::reexport::{KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
    let want = (app.bar.eye || app.iris.debug) && !app.iris.is_plain() && bar.fold.pill();
    match (want, bar.eye_surface) {
        (true, None) => {
            let (anchor, margin, size) = eye_placement(app.edge, bar.fold.air);
            let id = Id::unique();
            bar.eye_surface = Some(id);
            Task::done(Message::NewLayerShell {
                settings: NewLayerShellSettings {
                    size: Some(size),
                    layer: Layer::Top,
                    anchor,
                    exclusive_zone: Some(-1),
                    margin: Some(margin),
                    keyboard_interactivity: KeyboardInteractivity::None,
                    output_option: OutputOption::OutputName(bar.output_name.clone()),
                    events_transparent: true,
                    namespace: Some(
                        if app.iris.debug {
                            crate::eye::NAMESPACE_DEBUG
                        } else {
                            crate::eye::NAMESPACE
                        }
                        .to_owned(),
                    ),
                },
                id,
            })
        }
        (false, Some(id)) => {
            bar.eye_surface = None;
            Task::done(Message::RemoveWindow(id))
        }
        _ => Task::none(),
    }
}

/// Accept a new target and start the slide toward it from wherever the bar
/// currently is. From rest the leg follows `bar.fold-curve`; a reversal
/// mid-slide becomes a spring that keeps the bar's current speed, so it
/// neither jumps back to the old end nor stops dead before turning.
fn commit(cfg: &BarConfig, fold: &mut FoldState, target: FoldTarget, now: std::time::Instant) {
    let (at, speed) = slide_at(cfg, fold, now);
    fold.pending = None;
    fold.target = target;
    fold.style = cfg.fold_style;
    let to_h = target_height(cfg, target, fold.air);
    fold.to_h = to_h;
    fold.slide = if cfg.fold_duration_ms == 0 || at == to_h as f32 {
        fold.height = to_h;
        Slide::Rest
    } else if matches!(fold.slide, Slide::Rest) && cfg.fold_curve != FoldCurve::Spring {
        Slide::Curve {
            from: at,
            started: now,
        }
    } else {
        // Only a sliding bar coming on screen bounces: off screen nobody
        // sees it, and a strip has no room past the pill.
        let bounces = cfg.fold_curve == FoldCurve::Spring
            && cfg.fold_style == FoldStyle::Slide
            && target == FoldTarget::Shown;
        Slide::Spring {
            from: at,
            speed,
            zeta: if bounces { damping(cfg.fold_bounce) } else { 1.0 },
            started: now,
        }
    };
}

/// Where the slide is at `now`, in fractional pixels, and how fast it is
/// moving there (pixels per second).
fn slide_at(cfg: &BarConfig, fold: &FoldState, now: std::time::Instant) -> (f32, f32) {
    let dur = cfg.fold_duration_ms.max(1) as f32 / 1000.0;
    let since = |started| now.saturating_duration_since(started).as_secs_f32();
    let to = fold.to_h as f32;
    match fold.slide {
        Slide::Rest => (fold.height as f32, 0.0),
        Slide::Curve { from, started } => {
            let t = since(started) / dur;
            if t >= 1.0 {
                return (to, 0.0);
            }
            let curve = cfg.fold_curve;
            let span = to - from;
            // The curves are quadratics: a central difference is exact.
            let (lo, hi) = ((t - 1e-3).max(0.0), t + 1e-3);
            let slope = (curve.ease(hi) - curve.ease(lo)) / (hi - lo);
            (from + span * curve.ease(t), span * slope / dur)
        }
        Slide::Spring {
            from,
            speed,
            zeta,
            started,
        } => {
            let t = since(started);
            if t >= dur {
                return (to, 0.0);
            }
            spring_at(from, speed, to, zeta, dur, t)
        }
    }
}

/// Advance one frame. Lands exactly on `to_h`.
fn advance(cfg: &BarConfig, fold: &mut FoldState, now: std::time::Instant) {
    let (at, _) = slide_at(cfg, fold, now);
    let landed = match fold.slide {
        Slide::Rest => true,
        Slide::Curve { started, .. } | Slide::Spring { started, .. } => {
            now.saturating_duration_since(started).as_millis() >= cfg.fold_duration_ms as u128
        }
    };
    if landed {
        fold.slide = Slide::Rest;
        fold.height = fold.to_h;
    } else {
        let h = at.round().max(0.0) as u32;
        // A strip never outgrows the pill it unfolds into.
        fold.height = match fold.style {
            FoldStyle::Slide => h,
            FoldStyle::Strip => h.clamp(1, fold.air.shown_height()),
        };
    }
}

/// Run smart power management against the current window list, battery and
/// power reading, and send the profile it asks for through the usual request
/// path. Secret windows are never looked at. Does nothing without a ready
/// power service, or in a fixture or preview.
fn auto_power_step(app: &mut App) {
    use ec_services::power_profiles::PowerState;
    if fixture_or_preview(app) {
        return;
    }
    let Some(PowerState::Ready(snap)) = app.power.reading.as_ref() else {
        return;
    };
    let game_open = app
        .snapshot
        .windows
        .iter()
        .any(|w| w.trust != crate::model::Trust::Secret && crate::auto_power::is_game(&w.app_id));
    let battery = app.battery.map(|b| crate::auto_power::BatteryReading {
        percent: b.percent,
        discharging: b.state == ec_services::status::Charge::Discharging,
    });
    let inputs = crate::auto_power::Inputs {
        smart: app.smart_power,
        cfg: app.power_cfg,
        game_open,
        active: app.power.shown(snap.active),
        profiles: &snap.profiles,
        degraded: snap.degraded.is_some(),
        battery,
    };
    if let Some(profile) = app.auto_power_state.update(inputs) {
        app.power.ask(profile);
        crate::services::set_profile(profile);
    }
}

/// Re-read the three lists and re-resolve any icon we have not seen.
fn refetch(app: &mut App) {
    if fixture_pinned() || app.fixture.is_some() {
        return;
    }
    app.snapshot = app.conn.snapshot();
    app.icons.warm(&app.snapshot.windows);
    app.programs.fill(&mut app.snapshot.windows);
    auto_power_step(app);
    app.grid = if app.mode == crate::model::Mode::De {
        app.conn.desktop_grid()
    } else {
        None
    };
}

/// Re-solve every bar, then open or close the monitor tap for all of them.
pub fn relayout_all(app: &mut App, now: Instant) {
    prune_starting(app);
    let _ = each_bar(app, |app, bar| {
        relayout(app, bar, now);
        Task::none()
    });
    if app.fixture.is_none() {
        crate::services::set_tap(tap_wanted(app));
        report_chips(app);
    }
}

/// Tell the compositor where each window's chip is, in its output's logical
/// pixels, so minimize can shrink into the real chip (`set_window_chip_rect`).
/// From the solver's targets and the pill's own placement (the same maths as
/// [`eye_placement`]); nothing is drawn differently. A bar that is folded,
/// hidden or unmapped has no chips to aim at and reports none, so the
/// compositor falls back to the bar's centre.
fn report_chips(app: &mut App) {
    // (window, output, x, inset from the anchored edge, width)
    let mut rows: Vec<(u64, String, f32, f32, f32)> = Vec::new();
    for bar in app.bars.values() {
        if !bar.mapped || !bar.fold.pill() {
            continue;
        }
        let air = bar.fold.air;
        let inset = air.top() as f32 + (bar::PILL_H - bar::TASK_H) / 2.0;
        let groups = crate::view::strip_groups(app, bar);
        for (g, c) in groups.iter().zip(&bar.layout.chips) {
            // An idle pinned chip has no window to shrink into it.
            if crate::pins::is_idle(g.rep) {
                continue;
            }
            // Every member of a group shrinks toward the group's one chip.
            let handles: Vec<u64> = if g.members.is_empty() {
                vec![g.rep.handle]
            } else {
                g.members.iter().map(|m| m.handle).collect()
            };
            for handle in handles {
                rows.push((
                    handle,
                    bar.output_name.clone(),
                    air.x as f32 + c.x,
                    inset,
                    c.width,
                ));
            }
        }
    }
    let mut heights: HashMap<String, Option<f32>> = HashMap::new();
    let mut boxes: Vec<(u64, String, crate::conn::ChipBox)> = Vec::with_capacity(rows.len());
    for (handle, output, x, inset, width) in rows {
        let y = match app.edge {
            BarPosition::Top => inset,
            BarPosition::Bottom => {
                let conn = &mut app.conn;
                let Some(h) = *heights
                    .entry(output.clone())
                    .or_insert_with(|| conn.output_height(&output))
                else {
                    continue;
                };
                h - inset - bar::TASK_H
            }
        };
        boxes.push((
            handle,
            output,
            (
                x.round() as i32,
                y.round() as i32,
                width.round() as i32,
                bar::TASK_H.round() as i32,
            ),
        ));
    }
    let now: Vec<(u64, &str, crate::conn::ChipBox)> =
        boxes.iter().map(|(h, o, r)| (*h, o.as_str(), *r)).collect();
    app.conn.report_chips(&now);
}

/// Re-solve one bar and point its animations at the answer.
///
/// The widgets' inputs are rebuilt from their state, a pin whose widget has
/// changed category is dropped (ADR 0065), and a grip under the finger is
/// taken at exactly the width the finger asks for. Nothing is placed until
/// the surface has a width: the first real layout must land, not grow in
/// from a zero-width bar.
pub fn relayout(app: &App, bar: &mut Bar, now: Instant) {
    let order = &app.widget_cfg.order;
    let mut inputs = Vec::with_capacity(order.len());
    for id in order {
        let key = id.key();
        let category = widgets::category(app, id);
        if bar.motion.pins.get(&key).is_some_and(|(_, c)| *c != category) {
            bar.motion.pins.remove(&key);
        }
        let spans = widgets::spans(app, id);
        let mut input = layout::WidgetIn {
            core: spans.core,
            revealed: spans.revealed,
            lead: spans.lead,
            important: app.widget_cfg.important.contains(id),
            present: spans.present,
            pin: bar.motion.pins.get(&key).map(|(pin, _)| *pin),
            live: None,
        };
        // Open is a detent under the finger: see `motion::detent`.
        input.live = bar
            .motion
            .drag
            .as_ref()
            .filter(|d| d.key == key)
            .map(|d| detent(d.live(), input.core_run()));
        inputs.push(input);
    }
    bar.widget_inputs = inputs;
    if bar.width <= 0.0 {
        return;
    }

    let groups = crate::view::strip_groups(app, bar);
    let windows: Vec<&crate::model::Window> = groups.iter().map(|g| g.rep).collect();
    let tallies: Vec<crate::group::Tally> = groups
        .iter()
        .map(|g| g.tally(|m| crate::view::focused(app, m)))
        .collect();
    let chips: Vec<layout::ChipIn> = windows
        .iter()
        .zip(&tallies)
        .map(|(w, t)| {
            // A group has no one title: it is as wide as "app · N".
            let (whole, name) = if t.is_group() {
                let text = crate::group::chip_text(w, t.count);
                (layout::whole_width(&text), layout::whole_width(&text))
            } else {
                // A starting chip also has the spinner to make room for.
                let spin = if crate::pins::is_starting(w) {
                    drawer::SPIN + 2.0 * bar::GAP
                } else {
                    0.0
                };
                (
                    layout::whole_width(w.label()) + spin,
                    layout::whole_width(w.name()),
                )
            };
            layout::ChipIn {
                whole,
                name,
                minimized: t.minimized,
                // An idle pin is an icon; one that is starting opens to say so.
                icon_only: crate::pins::is_idle(w) && !crate::pins::is_starting(w),
            }
        })
        .collect();
    bar.layout = layout::solve(layout::Input {
        width: bar.width,
        lead: crate::view::strip_left(app, bar),
        chips: &chips,
        widgets: &bar.widget_inputs,
    });

    // Before the chips: their retarget marks the bar laid out, and a cover
    // already on hand at the first layout must land, not fade.
    let cover = app.widgets.now_playing.art_key();
    bar.motion.retarget_art(cover, now);

    let workspace = crate::view::strip_workspace(app, bar);
    let snap = bar.motion.snaps(workspace);
    bar.motion
        .retarget_chips(&windows, &bar.layout.chips, workspace, now);
    let counts: Vec<(u64, usize)> = windows
        .iter()
        .zip(&tallies)
        .map(|(w, t)| (w.handle, t.count))
        .collect();
    bar.motion.tag_counts(&counts);
    let targets: Vec<(String, bool, layout::WidgetOut)> = order
        .iter()
        .zip(&bar.widget_inputs)
        .zip(&bar.layout.widgets)
        .map(|((id, input), out)| (id.key(), input.present, *out))
        .collect();
    bar.motion.retarget_widgets(&targets, snap, now);
}

/// The monitor tap costs a capture stream, so it runs only while a bar can
/// show it: playing, visualizer on, and on at least one bar that has not
/// compressed it away and is itself up. A folded strip draws no widgets and
/// a hidden bar (fullscreen) draws nothing, so neither holds the stream
/// open; a fold still sitting out its grace window has not happened yet and
/// keeps it.
fn tap_wanted(app: &App) -> bool {
    let np = widgets::WidgetId::NowPlaying;
    app.widget_cfg.now_playing.visualizer
        && app.widget_cfg.order.contains(&np)
        && app.widgets.now_playing.playing()
        && app.bars.values().any(|bar| {
            bar.fold.target == FoldTarget::Shown
                && bar
                    .motion
                    .widgets
                    .get(&np.key())
                    .is_some_and(|w| w.extent.target() > 0.0)
        })
}

/// A grip gesture.
///
/// Press starts a drag from wherever the body is; drag follows the finger
/// 1:1 (the solver takes the live width exactly, so the chips re-ladder
/// under it); release settles on the rest nearest to where the finger's
/// velocity was carrying it, and pins it there. A press that barely moved is
/// a tap and toggles instead.
pub(crate) fn grip(app: &App, bar: &mut Bar, key: String, ev: GripEv, now: Instant) {
    match ev {
        GripEv::Hover(on) => bar.motion.hover(&key, on, now),
        GripEv::Press => {
            let start = bar.motion.widgets.get(&key).map_or(0.0, |w| w.extent.value());
            bar.motion.drag = Some(Drag::new(key, start, now));
        }
        GripEv::Drag(dx) => {
            if let Some(d) = bar.motion.drag.as_mut().filter(|d| d.key == key) {
                d.follow(dx, now);
            }
        }
        GripEv::Release => {
            let Some(drag) = bar.motion.drag.take().filter(|d| d.key == key) else {
                return;
            };
            let Some(index) = app.widget_cfg.order.iter().position(|id| id.key() == key) else {
                return;
            };
            let Some(input) = bar.widget_inputs.get(index).copied() else {
                return;
            };
            let pin = if drag.is_tap() {
                tap_pin(&input, drag.start)
            } else {
                let mut rests = vec![
                    (Pin::Collapsed, input.min_extent()),
                    (Pin::Open, input.core_run()),
                ];
                if input.revealed > 0.0 {
                    rests.push((Pin::Revealed, input.max_extent()));
                }
                settle(drag.live(), drag.velocity, input.core_run(), &rests).unwrap_or(Pin::Open)
            };
            let category = widgets::category(app, &app.widget_cfg.order[index]);
            bar.motion.pins.insert(key.clone(), (pin, category));
            relayout(app, bar, now);
            if let Some(out) = bar.layout.widgets.get(index) {
                bar.motion.fling(&key, out.extent, drag.velocity, now);
            }
        }
    }
}

/// What a tap on a grip asks for, one rung at a time: Revealed closes to
/// Open, Open collapses, and a collapsed or squeezed widget opens again. An
/// important one — which never collapses — toggles Open ↔ Revealed.
fn tap_pin(input: &layout::WidgetIn, extent: f32) -> Pin {
    let revealed = input.reveals() && extent >= input.max_extent() - 0.5;
    let open = extent >= input.core_run() - 0.5;
    if input.important {
        if revealed {
            Pin::Open
        } else {
            Pin::Revealed
        }
    } else if revealed {
        Pin::Open
    } else if open {
        Pin::Collapsed
    } else {
        Pin::Open
    }
}

fn window(app: &App, handle: u64) -> Option<&crate::model::Window> {
    app.snapshot
        .windows
        .iter()
        .find(|w| w.handle == handle)
        .or_else(|| app.pins.iter().map(|p| &p.idle).find(|w| w.handle == handle))
}

/// Re-resolve `bar.pinned-apps` against the installed entries and warm the
/// idle chips' icons. Runs when the config is (re)read, never per frame.
fn refresh_pins(app: &mut App) {
    if fixture_pinned() || app.fixture.is_some() {
        return;
    }
    #[cfg(not(test))]
    let entries = ec_services::apps::scan(None);
    #[cfg(test)]
    let entries: Vec<ec_services::apps::Entry> = Vec::new();
    app.pins = crate::pins::resolve(&app.tray.pinned_apps, &entries);
    let idle: Vec<crate::model::Window> = app.pins.iter().map(|p| p.idle.clone()).collect();
    app.icons.warm(&idle);
}

/// The list id a window's app would be pinned under: its desktop entry, which
/// must exist (the same join "Open in new window" makes). `None` for a window
/// that was not started from one.
#[cfg(not(test))]
fn entry_id_for(app_id: &str) -> Option<String> {
    let entries = ec_services::apps::scan(None);
    crate::pins::entry_for(&entries, app_id).map(|e| crate::pins::id_of(e).to_owned())
}

#[cfg(test)]
fn entry_id_for(app_id: &str) -> Option<String> {
    (!app_id.is_empty()).then(|| app_id.to_owned())
}

/// Write the pin list through the control socket and re-read it, so the
/// chips move on the answer and not on a guess. Nothing is kept locally.
fn write_pins(app: &mut App, list: &[String]) {
    app.conn.set_config_list("bar.pinned-apps", list);
    app.tray = app.conn.tray_config();
    refresh_pins(app);
}

/// Start a pinned app: the entry `launch` runs for "Open in new window", on
/// the human's own click, so no capability check or approval gate.
///
/// `true` when the app was started, so its chip can say so while it waits
/// for a window.
#[cfg(not(test))]
fn launch_pin(id: &str) -> bool {
    let entries = ec_services::apps::scan(None);
    let Some(entry) = crate::pins::entry_for(&entries, id) else {
        eprintln!("ec-hyperion-bar: no desktop entry for pinned app {id}");
        return false;
    };
    if let Err(e) = ec_services::apps::launch(entry, None) {
        eprintln!("ec-hyperion-bar: cannot start {}: {e}", entry.id);
        return false;
    }
    true
}

#[cfg(test)]
fn launch_pin(_id: &str) -> bool {
    true
}

/// Close the open popup, whichever bar it hangs from, and forget a menu
/// still on its way. `RemoveWindow` is the macro's own name for closing a
/// surface it created.
///
/// The start menu and any drawer go with it: every path here is the human doing something
/// else — Escape, a click on bare bar, a chip's action, a popup opening.
fn dismiss(app: &mut App) -> Task<Message> {
    dismiss_with(app, true, None)
}

/// [`dismiss`], and with `drawers` false the open drawers stay out. A switch
/// on bar `keep` (one drawer to another, a drawer to the start menu or back)
/// keeps that bar's keyboard: the release a close would send is read back as
/// an unfocus, and that closes what the switch just opened.
fn dismiss_with(app: &mut App, drawers: bool, keep: Option<Id>) -> Task<Message> {
    // Whatever the human does next, a hover card is no longer wanted.
    let call = app.hover.dismiss();
    hover_call(app, call);
    // Only a power drawer that is out closes here; resetting unconditionally
    // would wipe a menu state that is about to be drawn as it opens.
    if app
        .bars
        .values()
        .any(|b| b.drawer.is_open(crate::drawer::DrawerKind::Power))
    {
        app.power_menu.reset();
    }
    let popup = dismiss_popup(app);
    let now = Instant::now();
    let menus = each_bar(app, |_, bar| {
        let held = keep == Some(bar.id);
        let start = if bar.menu.open {
            let release = close_start(bar, now);
            if held {
                Task::none()
            } else {
                release
            }
        } else {
            Task::none()
        };
        let drawer = if drawers && bar.drawer.open {
            let release = close_drawer(bar, now);
            if held {
                Task::none()
            } else {
                release
            }
        } else {
            Task::none()
        };
        Task::batch([start, drawer])
    });
    Task::batch([popup, menus])
}

/// [`dismiss`] for the popup alone.
fn dismiss_popup(app: &mut App) -> Task<Message> {
    app.pending_menu = None;
    match app.popup.take() {
        Some(popup) => Task::done(Message::RemoveWindow(popup.id)),
        None => Task::none(),
    }
}

/// What the menu offers for one window.
///
/// `Mute` is present only when the window's process actually owns a playback
/// stream: an entry that is meaningless for most windows is worse than no
/// entry, and "does this play audio" is exactly what the audio streams answer.
fn items(app: &App, handle: u64) -> Vec<Item> {
    let Some(w) = window(app, handle) else {
        return Vec::new();
    };
    // An idle pinned chip has no window to act on: it can only be unpinned.
    if crate::pins::is_idle(w) {
        return vec![Item::Unpin];
    }
    let mut items = vec![if w.minimized {
        Item::Unminimize
    } else {
        Item::Minimize
    }];
    if let Some(muted) = crate::audio::state_of(&app.streams, w.pid) {
        items.push(if muted { Item::Unmute } else { Item::Mute });
    }
    items.push(Item::NewInstance);
    // Pin only what has an entry to launch it from.
    if crate::pins::id_for(&app.tray.pinned_apps, w).is_some() {
        items.push(Item::Unpin);
    } else if entry_id_for(&w.app_id).is_some() {
        items.push(Item::Pin);
    }
    items.push(Item::Close);
    items
}

/// The rectangle a popup grows from, honouring `bar.popup-anchor`
/// ([`BarConfig::popup_anchor`], defaulting to [`tokens::popup::ANCHOR`]).
///
/// One function for every popup the bar owns, so that the context menu and the
/// tray drawers cannot drift apart, and so that flipping the setting flips all
/// of them. `span` is the clicked cell's horizontal extent and `edge` picks
/// which end of it the popup hangs from — the end the popup's gravity grows
/// *away* from, so the sheet stays on screen.
///
/// The result is a 1x1 rect rather than the cell itself: a zero-size anchor
/// has an unambiguous anchor point, where a rect's is the positioner's
/// business and differs between compositors. Popup *size* is still fixed at
/// creation; this only moves it.
fn anchor(app: &App, bar: &Bar, span: Option<(f32, f32)>, edge: Edge) -> (i32, i32, i32, i32) {
    let point = match (app.bar.popup_anchor, span) {
        (tokens::popup::Anchor::Cell, Some((left, right))) => {
            let x = match edge {
                Edge::Left => left,
                Edge::Right => right,
            };
            // The pill's far side from the screen edge: its bottom under a
            // top bar, its top (surface y 0 when no menu is out) over a
            // bottom one.
            let y = match app.edge {
                BarPosition::Top => bar::SHEET_BOTTOM,
                BarPosition::Bottom => (surface_h(app, bar) - bar.fold.sheet_height()) as f32,
            };
            (x, y)
        }
        // Either the human asked for click-point popups, or the cell has no
        // computable position (a chip in the `+N` tail, a bar that has not
        // been sized yet). The pointer is always somewhere.
        _ => (bar.cursor.x, bar.cursor.y),
    };
    (point.0 as i32, point.1 as i32, 1, 1)
}

/// The gravity a popup grows with: down from a top bar, up from a bottom one
/// (a bottom bar's popup below its anchor would sit off the screen), and
/// right or left by `side`.
fn popup_gravity(edge: BarPosition, side: Edge) -> PopupGravity {
    match (edge, side) {
        (BarPosition::Top, Edge::Left) => PopupGravity::BottomRight,
        (BarPosition::Top, Edge::Right) => PopupGravity::BottomLeft,
        (BarPosition::Bottom, Edge::Left) => PopupGravity::TopRight,
        (BarPosition::Bottom, Edge::Right) => PopupGravity::TopLeft,
    }
}

/// Which end of a cell a popup hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
}

fn open_menu(app: &mut App, at: Id, handle: u64) -> Task<Message> {
    let closed = dismiss(app);
    let Some(bar) = app.bars.get(&at) else {
        return closed;
    };
    let items = items(app, handle);
    if items.is_empty() {
        return closed;
    }
    let size = (crate::view::MENU_W, crate::view::menu_height(&items));
    // Gravity down-and-right, so the menu hangs from the chip's left edge.
    let rect = anchor(app, bar, crate::view::chip_span(app, bar, handle), Edge::Left);
    let settings = IcedNewPopupSettings::new(at, size, rect).gravity(popup_gravity(app.edge, Edge::Left));
    let (id, open) = Message::popup_open(settings);
    app.popup = Some(Popup {
        id,
        owner: at,
        kind: Kind::Menu { handle, items },
    });
    Task::batch([closed, open])
}

/// A point of a bar's surface in the compositor's global logical pixels, which
/// is what the desktop methods (`open_window_menu`, `show_window_preview`) take.
///
/// `air` is the layer-shell margin the surface sits in, `frame` the output's
/// global top-left and logical height. A top bar's surface starts `air.y` below
/// the output's top; a bottom bar's ends `air.y` above its bottom.
pub(crate) fn global_point(
    edge: BarPosition,
    air: Air,
    surface_h: f32,
    frame: (f32, f32, f32),
    local: (f32, f32),
) -> (f32, f32) {
    let x = frame.0 + air.x as f32 + local.0;
    let y = match edge {
        BarPosition::Top => frame.1 + air.top() as f32 + local.1,
        BarPosition::Bottom => frame.1 + frame.2 - air.top() as f32 - surface_h + local.1,
    };
    (x, y)
}

/// A chip's box in global logical pixels, from its horizontal `span` on the
/// bar: the same rows [`report_chips`] sends, plus the output's origin.
pub(crate) fn chip_box(
    edge: BarPosition,
    air: Air,
    frame: (f32, f32, f32),
    span: (f32, f32),
) -> (f64, f64, f64, f64) {
    let inset = air.top() as f32 + (bar::PILL_H - bar::TASK_H) / 2.0;
    let y = match edge {
        BarPosition::Top => frame.1 + inset,
        BarPosition::Bottom => frame.1 + frame.2 - inset - bar::TASK_H,
    };
    (
        f64::from(frame.0 + air.x as f32 + span.0),
        f64::from(y),
        f64::from(span.1 - span.0),
        f64::from(bar::TASK_H),
    )
}

/// Carry out what the hover debounce decided.
fn hover_call(app: &mut App, call: Option<crate::hover::Call>) {
    use crate::hover::Call;
    match call {
        None => {}
        Some(Call::Hide) => app.conn.hide_window_preview(),
        Some(Call::Show(handle)) => {
            // The chip may have turned into a group since the pointer came:
            // a group shows its list, never a card.
            if !lone_chip(app, handle) {
                let call = app.hover.dismiss();
                if call.is_some() {
                    app.conn.hide_window_preview();
                }
                return;
            }
            let found = app.bars.values().find_map(|b| {
                crate::view::chip_span(app, b, handle).map(|span| (b.output_name.clone(), b.fold.air, span))
            });
            let Some((name, air, span)) = found else {
                return;
            };
            let Some(frame) = app.conn.output_frame(&name) else {
                return;
            };
            // `false` is "no card for this window" (protected from capture):
            // nothing to track, and the eventual hide is a no-op.
            let _ = app
                .conn
                .show_window_preview(handle, chip_box(app.edge, air, frame, span));
        }
    }
}

/// The window a right-click on the chip of `handle` acts on: under `de`, the
/// focused window of its group, else the group's representative.
fn group_target(app: &App, at: Id, handle: u64) -> u64 {
    let Some(bar) = app.bars.get(&at) else {
        return handle;
    };
    crate::view::strip_groups(app, bar)
        .iter()
        .find(|g| g.rep.handle == handle)
        .map_or(handle, |g| g.menu_target(|m| crate::view::focused(app, m)))
}

/// Ask the compositor for the full window menu of `handle`, its corner at
/// `anchor` (global pixels) or, with none, at the pointer. Either way the open
/// popup has come down first (the menu takes the pointer's grab) and the
/// task that closes it is returned; `Err` says the menu did not open
/// (`denied`, an output that does not answer), for a caller with a fallback.
fn window_menu(
    app: &mut App,
    at: Id,
    handle: u64,
    anchor: Option<(f32, f32)>,
) -> Result<Task<Message>, Task<Message>> {
    let point = match anchor {
        Some(p) => Some(p),
        None => {
            let local = app.bars.get(&at).map(|bar| {
                (
                    bar.output_name.clone(),
                    bar.fold.air,
                    surface_h(app, bar) as f32,
                    (bar.cursor.x, bar.cursor.y),
                )
            });
            local.and_then(|(name, air, surface, cursor)| {
                let frame = app.conn.output_frame(&name)?;
                Some(global_point(app.edge, air, surface, frame, cursor))
            })
        }
    };
    let Some(point) = point else {
        return Err(Task::none());
    };
    let closed = dismiss(app);
    if app
        .conn
        .open_window_menu(handle, f64::from(point.0), f64::from(point.1))
    {
        Ok(closed)
    } else {
        Err(closed)
    }
}

/// The group drawer is out: the one the human is looking at, not one sliding
/// back in.
fn group_live(app: &App) -> bool {
    app.group.as_ref().is_some_and(|g| {
        app.bars
            .get(&g.owner)
            .is_some_and(|b| b.drawer.is_open(crate::drawer::DrawerKind::Group))
    })
}

/// Whether the open drawer is a group's cards.
fn group_popup(app: &App) -> bool {
    group_live(app)
}

/// The keyboard's card of the open group drawer, by window handle.
fn group_highlight(app: &App) -> Option<u64> {
    app.group.as_ref().and_then(|g| g.highlight)
}

/// The group panel's top-left in global logical pixels, fully out. `None` when
/// the output's frame is not known.
fn group_origin(app: &App) -> Option<(f32, f32)> {
    let open = app.group.as_ref()?;
    let bar = app.bars.get(&open.owner)?;
    Some(crate::gpanel::panel_origin(
        app.edge == BarPosition::Top,
        (bar.fold.air.x as f32, bar.fold.air.y as f32),
        open.frame?,
        surface_h(app, bar) as f32,
        bar::PILL_H,
        bar.drawer.anchor_x(),
        open.geom.height as f32,
    ))
}

/// The global top-left of card `index`'s content, for its window menu.
fn group_row_anchor(app: &App, index: usize) -> Option<(f32, f32)> {
    let open = app.group.as_ref()?;
    let (ox, oy) = group_origin(app)?;
    let (x, y, _, _) = open.geom.card(index, open.scroll);
    Some((
        ox + x + tokens::group_list::CARD_PAD,
        oy + y + tokens::group_list::CARD_PAD,
    ))
}

/// Keep the compositor's thumbnails in step with the group drawer, after every
/// message. It is the one place thumbnails are sent or taken down, so every way
/// out of the drawer (Escape, a click outside, another drawer, the compositor
/// closing the surface, the group going) ends in the same `hide_window_thumbs`.
///
/// Sent only once the panel is fully out (a card sliding in would have its
/// picture ahead of it), and only when what the compositor was last asked
/// differs: the set, the slots, the scroll or the hovered card.
fn sync_group(app: &mut App) {
    let Some(open) = app.group.as_ref() else {
        return;
    };
    let owner = open.owner;
    let height = open.geom.height;
    let (live, showing, revealed) = app.bars.get(&owner).map_or((false, false, false), |b| {
        (
            b.drawer.is_open(crate::drawer::DrawerKind::Group),
            b.drawer.showing(),
            b.drawer.extent(height) >= height,
        )
    });
    if !live || !revealed {
        let sent = app.group.as_mut().is_some_and(|g| g.sent.take().is_some());
        if sent {
            app.conn.hide_window_thumbs();
        }
        if !live {
            if let Some(g) = app.group.as_mut() {
                g.hot = None;
                g.highlight = None;
                g.highlight_index = None;
            }
            // Held while the panel slides back in, so it has its cards to draw.
            if !showing {
                app.group = None;
            }
        }
        return;
    }
    let Some(origin) = group_origin(app) else {
        return;
    };
    let Some(open) = app.group.as_ref() else {
        return;
    };
    let Some(bar) = app.bars.get(&owner) else {
        return;
    };
    let windows: Vec<(u64, bool)> = crate::view::group_rows(app, bar, &open.key)
        .iter()
        .map(|r| (r.handle, r.minimized))
        .collect();
    let thumbs = crate::gpanel::thumbs(&open.geom, &windows, open.scroll, origin);
    let sig = (thumbs.clone(), open.hot);
    if open.sent.as_ref() == Some(&sig) {
        return;
    }
    let drawn = app.conn.show_window_thumbs(&thumbs);
    if let Some(open) = app.group.as_mut() {
        open.drawn = drawn;
        open.sent = Some(sig);
    }
}

/// Whether a lost focus on bar `id` is ignored: its group drawer was just used
/// to close a window.
fn group_kept(keep: Option<(Id, Option<Instant>)>, id: Id, now: Instant) -> bool {
    matches!(keep, Some((owner, Some(until))) if owner == id && now < until)
}

/// The keyboard moves the group drawer's selection by a key; the grid scrolls
/// the card into view when it is cut off.
fn group_move(app: &mut App, key: Nav) -> Task<Message> {
    let Some(open) = app.group.as_ref() else {
        return Task::none();
    };
    let Some(bar) = app.bars.get(&open.owner) else {
        return Task::none();
    };
    let rows = crate::view::group_rows(app, bar, &open.key);
    let geom = open.geom;
    let current = open
        .highlight
        .and_then(|h| rows.iter().position(|r| r.handle == h));
    let Some(next) = crate::gpanel::navigate(current, key, geom.cols, rows.len()) else {
        return Task::none();
    };
    let handle = rows[next].handle;
    let target = if geom.scrolls {
        crate::group::scroll_for(geom.card_top(next), geom.card_h, open.scroll, geom.view_h)
    } else {
        None
    };
    if let Some(open) = app.group.as_mut() {
        open.highlight = Some(handle);
        open.highlight_index = Some(next);
        // A scroll the keyboard makes is not reported back by the scrollable
        // (only the wheel is), so the offset is recorded here: the next key must
        // know the cards have moved, and the thumbnails are placed from it.
        if let Some(y) = target {
            open.scroll = y;
        }
    }
    match target {
        Some(y) => iced::widget::operation::scroll_to(
            iced::widget::Id::new(crate::view::GROUP_LIST),
            iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(y) },
        ),
        None => Task::none(),
    }
}

/// Enter on the keyboard's card: what a click on it does.
fn group_activate(app: &mut App) -> Task<Message> {
    let Some(handle) = group_highlight(app) else {
        return Task::none();
    };
    let Some(row) = group_row(app, handle) else {
        return Task::none();
    };
    let msg = crate::view::press(&row);
    step(app, msg, None)
}

/// The row of window `handle` in the open group drawer.
fn group_row(app: &App, handle: u64) -> Option<crate::group::Row> {
    let open = app.group.as_ref()?;
    let bar = app.bars.get(&open.owner)?;
    crate::view::group_rows(app, bar, &open.key)
        .into_iter()
        .find(|r| r.handle == handle)
}

/// Close window `handle` from its group drawer. The drawer stays up: it is the
/// group's, and it shrinks or closes as the snapshot that follows says.
fn group_close(app: &mut App, handle: u64) -> Task<Message> {
    if let Some(open) = app.group.as_mut() {
        open.keep_until = Some(Instant::now() + GROUP_KEEP);
    }
    app.conn.close_window(handle);
    refetch(app);
    Task::none()
}

/// The Delete key on the keyboard's card of the group drawer.
fn group_close_highlight(app: &mut App) -> Task<Message> {
    match group_highlight(app) {
        Some(handle) => group_close(app, handle),
        None => Task::none(),
    }
}

/// See `Message::Refresh`: open the first group once, when asked to.
#[cfg(debug_assertions)]
fn preview_open_group(app: &mut App) -> Task<Message> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    // The value is how many windows the group must have: a window mapping
    // afterwards moves the focus and the drawer would close under it.
    let want = std::env::var("HYPERION_PREVIEW_OPEN_GROUP")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if want == 0 || DONE.load(Ordering::Relaxed) || app.mode != crate::model::Mode::De {
        return Task::none();
    }
    let found = app.bars.iter().find_map(|(id, bar)| {
        if bar.width <= 0.0 || !bar.mapped {
            return None;
        }
        crate::view::strip_groups(app, bar)
            .iter()
            .find(|g| g.members.len() >= want)
            .map(|g| (*id, g.rep.handle))
    });
    match found {
        Some((id, rep)) => {
            DONE.store(true, Ordering::Relaxed);
            open_group(app, id, rep, false)
        }
        None => Task::none(),
    }
}

/// Open the window cards of the group the chip of `rep` stands for, rolled out
/// of the bar under that chip. A chip with fewer than two windows has none.
/// `toggle`: a second click on the chip whose cards are out closes them; a
/// reflow reopening them at a new size must not read as that click.
fn open_group(app: &mut App, at: Id, rep: u64, toggle: bool) -> Task<Message> {
    let key = window(app, rep).and_then(crate::group::key_of);
    let same = group_live(app)
        && app
            .group
            .as_ref()
            .is_some_and(|g| g.owner == at && Some(&g.key) == key.as_ref());
    if same && toggle {
        return dismiss(app);
    }
    let Some(key) = key else {
        return dismiss(app);
    };
    let Some(bar) = app.bars.get(&at) else {
        return dismiss(app);
    };
    // Only a bar showing its pill has a chip to grow from.
    if !bar.fold.pill() {
        return dismiss(app);
    }
    let count = crate::view::list_of(app, bar, &key).map_or(0, |l| l.items.len());
    if count < 2 {
        return dismiss(app);
    }
    let name = bar.output_name.clone();
    let span = crate::view::chip_span(app, bar, rep);
    // Hung from the chip's left edge, so the cards sit under what they are of;
    // only a panel that would run off the surface is pushed back in.
    let chip_left = span.map_or(bar.cursor.x, |(l, _)| l);
    let surface_w = bar.width;
    let switching = bar.drawer.open;
    let frame = app.conn.output_frame(&name);
    let bar = &app.bars[&at];
    let (room_w, room_h) = crate::view::group_room(bar, frame.map(|f| f.2));
    let geom = crate::gpanel::geom(count, room_w, room_h);
    let left = crate::drawer::panel_left_from(geom.width, chip_left, surface_w);
    let closed = dismiss_with(app, !switching, Some(at));
    app.group = Some(GroupOpen {
        owner: at,
        key,
        count,
        geom,
        scroll: 0.0,
        highlight: None,
        highlight_index: None,
        hot: None,
        frame,
        drawn: None,
        sent: None,
        keep_until: None,
    });
    let now = Instant::now();
    let open = with_bar(app, at, |app, bar| {
        // The region goes out ahead of the resize.
        bar.drawer.open_wide(
            crate::drawer::DrawerKind::Group,
            left,
            geom.width,
            geom.height as f32,
            now,
        );
        let region = sync_region(app, bar);
        Task::batch([
            region,
            // On-demand, so the arrows, Enter, Delete and Escape reach the bar; a
            // click on a window takes it back and the leave closes us.
            Task::done(Message::KeyboardInteractivityChange {
                id: at,
                keyboard_interactivity: iced_layershell::reexport::KeyboardInteractivity::OnDemand,
            }),
            size_and_region(app, bar),
        ])
    })
    .unwrap_or_else(Task::none);
    Task::batch([closed, open])
}

/// Keep an open group drawer the size of its group: closed when the group is
/// down to one window, reopened when it gained or lost windows.
fn regroup(app: &mut App) -> Task<Message> {
    if !group_live(app) {
        return Task::none();
    }
    let Some(open) = app.group.as_ref() else {
        return Task::none();
    };
    let (owner, key, count) = (open.owner, open.key.clone(), open.count);
    let now = app
        .bars
        .get(&owner)
        .map_or(0, |b| crate::view::group_rows(app, b, &key).len());
    if now < 2 {
        return dismiss(app);
    }
    // Titles and states change under an open drawer all the time; only a change
    // of how many windows it holds moves its size, so only that reopens it.
    if now == count {
        return Task::none();
    }
    let rep = app.bars.get(&owner).and_then(|b| {
        crate::view::strip_groups(app, b)
            .iter()
            .find(|g| crate::group::key_of(g.rep).as_deref() == Some(key.as_str()))
            .map(|g| g.rep.handle)
    });
    // The set shrank or grew under the human's hand: the drawer stays, on the
    // same index (clamped), and keeps ignoring the focus that closing moved.
    let index = app.group.as_ref().and_then(|g| {
        let bar = app.bars.get(&owner)?;
        let rows = crate::view::group_rows(app, bar, &key);
        g.highlight_index.map(|i| i.min(rows.len().saturating_sub(1)))
    });
    let keep = app.group.as_ref().and_then(|g| g.keep_until);
    let task = match rep {
        Some(rep) => open_group(app, owner, rep, false),
        None => return dismiss(app),
    };
    let rows = app
        .bars
        .get(&owner)
        .map(|b| crate::view::group_rows(app, b, &key))
        .unwrap_or_default();
    if let Some(open) = app.group.as_mut() {
        open.keep_until = keep;
        if let Some(i) = index {
            open.highlight = rows.get(i).map(|r| r.handle);
            open.highlight_index = Some(i);
        }
    }
    task
}

/// What `mode` adds to the widget area and the services behind it: under `de`
/// the notification bell (before the clock) and the history thread; elsewhere
/// neither, and no desktop grid. Called wherever the mode or the configured
/// widget order is set, so a reload's order never loses or keeps the bell.
pub(crate) fn apply_mode(app: &mut App) -> Task<Message> {
    use widgets::WidgetId;
    let de = app.mode == crate::model::Mode::De;
    let order = &mut app.widget_cfg.order;
    let has = order.contains(&WidgetId::History);
    if de && !has {
        let at = order
            .iter()
            .position(|w| *w == WidgetId::Clock)
            .unwrap_or(order.len());
        order.insert(at, WidgetId::History);
    } else if !de && has {
        order.retain(|w| *w != WidgetId::History);
    }
    if de {
        crate::services::history_start();
    } else {
        app.grid = None;
        // A card that is up comes down with the mode that drew it.
        let call = app.hover.dismiss();
        hover_call(app, call);
        // So do the things only `de` has: a group list, the notification drawer.
        let de_drawer = group_popup(app);
        let drawer = if history_out(app) || de_drawer {
            dismiss(app)
        } else {
            Task::none()
        };
        return drawer;
    }
    Task::none()
}

/// A tray applet's click. The wifi and bluetooth cells roll their drawer out
/// of the bar ([`toggle_drawer`]); the overflow arrow opens its popup, under
/// the pointer, on exactly the machinery the context menu uses — one anchored
/// popup, sized before layout, dismissed by the compositor when the pointer
/// leaves it.
///
/// Clicking the applet whose drawer is already open closes it and opens
/// nothing: an applet button is a toggle, the way a tray is on every other
/// desktop. The same applet on another bar is another button: its click
/// moves the drawer there.
///
/// `toggle` is false when the popup is being *re*opened at a new height by
/// [`reflow`], which must never read as a second click.
fn open_drawer(app: &mut App, at: Id, drawer: Drawer, toggle: bool) -> Task<Message> {
    if let Some(kind) = drawer_kind(drawer) {
        return toggle_drawer(app, at, drawer, kind);
    }
    let same = matches!(
        app.popup.as_ref(),
        Some(Popup { owner, kind: Kind::Drawer { which, .. }, .. }) if *which == drawer && *owner == at
    );
    let closed = dismiss(app);
    if same && toggle {
        return closed;
    }
    let Some(bar) = app.bars.get(&at) else {
        return closed;
    };
    let height = crate::view::drawer_height(app, drawer);
    let size = (crate::view::DRAWER_W, height);
    // Gravity down-and-*left*: the tray lives at the right end of the bar, so
    // a drawer growing to the right would hang off the edge of the screen —
    // which is also why it hangs from the cell's right edge and not its left.
    let rect = anchor(app, bar, crate::view::drawer_span(app, bar, drawer), Edge::Right);
    let settings = IcedNewPopupSettings::new(at, size, rect).gravity(popup_gravity(app.edge, Edge::Right));
    let (id, open) = Message::popup_open(settings);
    app.popup = Some(Popup {
        id,
        owner: at,
        kind: Kind::Drawer {
            which: drawer,
            height,
        },
    });
    Task::batch([closed, open])
}

/// Keep what is open the height its content now needs.
///
/// A reveal drawer moves its extent to the new height ([`resize_drawers`]):
/// the same animation, no close and reopen. The overflow popup's size is
/// fixed when it is created, so it is closed and reopened at the new height on
/// the same bar — one frame of churn, against a sheet that would otherwise
/// clip its own last row or hang empty glass under it.
/// Scroll the notification run so the keyboard's stop is in it.
fn history_follow(app: &mut App) -> Task<Message> {
    match crate::widgets::history::follow(app) {
        Some(y) => {
            app.history.set_scroll(y);
            iced::widget::operation::scroll_to(
                crate::widgets::history::SCROLL,
                iced::widget::scrollable::AbsoluteOffset { x: None, y: Some(y) },
            )
        }
        None => Task::none(),
    }
}

/// After a removal from the quick view: ask for the entries that step up.
fn backfill(app: &mut App) -> Task<Message> {
    if app.history.needs_backfill() {
        let first = app.history.first_offset();
        let limit = if app.history.expanded() {
            app.history.limit()
        } else {
            ec_ui::tokens::history::MAX_ROWS as u32
        };
        crate::services::history_act(crate::services::HistoryCmd::Read(Some((first, limit))));
    }
    Task::none()
}

/// What a history report was, for the arm that handles it.
enum ReportKind {
    Read,
    Other,
}

fn reflow(app: &mut App) -> Task<Message> {
    let sized = resize_drawers(app);
    let Some(Popup {
        owner,
        kind: Kind::Drawer { which, height },
        ..
    }) = app.popup.as_ref()
    else {
        return sized;
    };
    let (owner, which) = (*owner, *which);
    if crate::view::drawer_height(app, which) == *height {
        return sized;
    }
    Task::batch([sized, open_drawer(app, owner, which, false)])
}

/// Retarget every open reveal drawer to the height its sheet needs now.
fn resize_drawers(app: &mut App) -> Task<Message> {
    let now = Instant::now();
    let mut sized = Vec::new();
    let mut bars = std::mem::take(&mut app.bars);
    for bar in bars.values_mut() {
        if let Some(kind) = bar.drawer.which().filter(|_| bar.drawer.open) {
            let full = drawer_full(app, kind) as f32;
            if bar.drawer.retarget_height(full, now) {
                sized.push(bar.id);
            }
        }
    }
    app.bars = bars;
    Task::batch(
        sized
            .into_iter()
            .filter_map(|id| with_bar(app, id, size_and_region)),
    )
}

/// Ask for a tray item's own menu. It opens in [`radio`], when the entries
/// arrive, on the bar that asked.
fn open_tray_menu(app: &mut App, at: Id, id: String) -> Task<Message> {
    let closed = dismiss(app);
    crate::radio::actions::tray_menu(&id);
    app.pending_menu = Some((at, id));
    closed
}

/// Open a tray item's menu under the mark or drawer it was asked from.
///
/// An item with no menu opens nothing: an empty sheet is a worse answer to a
/// right-click than no sheet.
fn show_tray_menu(app: &mut App, at: Id, id: String, entries: Vec<crate::radio::MenuEntry>) -> Task<Message> {
    let Some(bar) = app.bars.get(&at) else {
        return Task::none();
    };
    if entries.is_empty() {
        return Task::none();
    }
    let size = (crate::view::MENU_W, crate::view::tray_menu_height(&entries));
    // Down-and-left from the right end, like the drawer it may have come
    // from: the tray sits at the bar's right end.
    let rect = anchor(app, bar, crate::view::tray_item_span(app, bar, &id), Edge::Right);
    let settings = IcedNewPopupSettings::new(at, size, rect).gravity(popup_gravity(app.edge, Edge::Right));
    let (id_, open) = Message::popup_open(settings);
    app.popup = Some(Popup {
        id: id_,
        owner: at,
        kind: Kind::TrayMenu { id, entries },
    });
    open
}

/// Fold one service report into the model.
fn radio(app: &mut App, feed: crate::radio::Feed) -> Task<Message> {
    use crate::radio::Feed;
    // The optimistic state (connecting, scanning) settles first.
    app.radios.note(&feed);
    match feed {
        Feed::WifiEnabled(_) | Feed::Joined(_) | Feed::JoinFailed { .. } => {}
        // A debug preview's fixture room is not replaced by the live scan.
        Feed::Networks(_) if cfg!(debug_assertions) && std::env::var_os("HYPERION_PREVIEW").is_some() => {}
        Feed::Networks(networks) => app.radios.networks = networks,
        Feed::Bluetooth(picture) => app.radios.bluetooth = picture,
        // A preview's fixture tray is the thing being screenshotted: the
        // session's live items would replace it on their first update.
        Feed::Tray(_) if cfg!(debug_assertions) && std::env::var_os("HYPERION_PREVIEW").is_some() => {}
        Feed::Tray(items) => app.radios.tray = items,
        Feed::NeedsSecret(ssid) => {
            let dismiss = dismiss(app);
            spawn_once(SECRET_PROMPT, &["wifi", &ssid]);
            return dismiss;
        }
        Feed::Menu { item, entries } => {
            let Some((at, _)) = app.pending_menu.as_ref().filter(|(_, pending)| *pending == item) else {
                return Task::none();
            };
            let at = *at;
            let closed = dismiss(app);
            return Task::batch([closed, show_tray_menu(app, at, item, entries)]);
        }
    }
    reflow(app)
}

/// Start a second copy of the application a window belongs to.
///
/// The join is the desktop entry: `ec-services` already scans and launches
/// them, and an `app_id` is by convention the entry's own basename, so the
/// match is `<app_id>.desktop` against `Entry::id`. No entry means the window
/// was not started from one — nothing to repeat, and guessing at an argv from a
/// window title is how a taskbar ends up running the wrong binary.
#[cfg(not(test))]
fn new_instance(app_id: Option<String>) {
    let Some(app_id) = app_id else { return };
    let wanted = format!("{app_id}.desktop");
    // No terminal command sourced here: a second instance is started without
    // asking the compositor anything, same as before `misc.terminal-command`
    // existed, so a `Terminal=true` entry still does not relaunch from the
    // taskbar (TERM-01 only changes what `ec-launcher` offers to run).
    let entries = ec_services::apps::scan(None);
    let Some(entry) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(&wanted)) else {
        eprintln!("ec-hyperion-bar: no desktop entry for {app_id}");
        return;
    };
    if let Err(e) = ec_services::apps::launch(entry, None) {
        eprintln!("ec-hyperion-bar: cannot start {}: {e}", entry.id);
    }
}

/// Compositor events and the clock tick, on one thread.
///
/// `iced::time::every` is not in our feature set, and would not help here
/// anyway: the same thread that blocks on the socket is the one that has to
/// notice the minute roll over.
pub fn subscription(app: &App) -> Subscription<Message> {
    // Keep the palette on the compositor's theme (ADR 0084).
    Subscription::batch([
        subscription_inner(app),
        ec_ui::ipc::theme_subscription(|| Message::ThemeChanged),
        ec_ui::glass::capability_changes(|| Message::GlassCapability),
    ])
}

fn subscription_inner(app: &App) -> Subscription<Message> {
    let mut subs = vec![pointer(), surfaces(), compositor()];
    // Only while something is actually moving: a settled bar has no ticker at
    // all, so the idle cost of the animation is zero.
    // A fold only waiting out its grace has no frames to ride (the surface
    // may be hidden and draw none), so it keeps a plain timer; a slide is
    // carried by the frame clock below.
    if app.bars.values().any(|b| b.fold.animating() && !b.fold.sliding())
        && !app.bars.values().any(|b| b.fold.sliding())
    {
        subs.push(fold_ticks());
    }
    // The bars' own motion clock, on the same rule: frames only while a
    // chip or a widget is moving or a grip is held, on any bar.
    if frames_wanted(app) {
        let sliding = app.bars.values().any(|b| b.fold.sliding());
        subs.push(frames(if sliding { SLIDE_TICK } else { FRAME_TICK }));
    }
    // The wait for the window of an app the start menu launched.
    for baseline in start_baselines(app).into_iter().flatten() {
        subs.push(Subscription::run_with(baseline, watch_start));
    }
    // The hover debounce's clock, alive only while a chip waits for its card.
    if app.hover.pending() {
        subs.push(hover_ticks());
    }
    // The group drawer's thumbnail heartbeat, alive only while it is out.
    if group_live(app) {
        subs.push(group_beats());
    }
    #[cfg(debug_assertions)]
    if app.fixture.is_some() {
        subs.push(crate::preview::script());
    }
    // Always listening: a debug daemon's red eye shows even with `bar.eye` off.
    subs.push(crate::eye::watch());
    // Same rule for the eye: frames only mid-dart or mid-resize, one deadline
    // while holding, nothing at all once it has settled back to the ring.
    if app.iris.animating() {
        subs.push(crate::eye::frames());
    } else if let Some(at) = app.iris.dart_at() {
        subs.push(crate::eye::after(at));
    }
    Subscription::batch(subs)
}

/// A plain timer for a fold sitting out its grace, alive only until a slide
/// starts (the frame clock carries that).
fn fold_ticks() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(8, async move |mut sender| {
            std::thread::spawn(move || loop {
                std::thread::sleep(FRAME_TICK);
                if !send(&mut sender, Message::FoldTick) {
                    return;
                }
            });
        })
    })
}

/// Whether the frame clock runs: something on a bar is moving or waiting. A
/// charging battery is not in the list: its bolt is static and wakes nothing.
fn frames_wanted(app: &App) -> bool {
    app.bars.values().any(|b| {
        b.motion.animating() || b.menu.reveal.animating() || b.drawer.reveal.animating() || b.fold.sliding()
    }) || app.spinning()
        || !start_baselines(app).is_empty()
        || b_fold_animating(app)
        || app.progress_turning()
        || fixture_moves(app)
}

/// A clock for the hover debounce: a tick well inside [`crate::hover::DELAY`],
/// so a card is asked for within a tick of the delay.
fn hover_ticks() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(8, async move |mut sender| {
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(50));
                if !send(&mut sender, Message::HoverTick) {
                    return;
                }
            });
        })
    })
}

/// See [`Message::GroupBeat`].
fn group_beats() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(8, async move |mut sender| {
            std::thread::spawn(move || loop {
                std::thread::sleep(GROUP_BEAT);
                if !send(&mut sender, Message::GroupBeat) {
                    return;
                }
            });
        })
    })
}

/// A preview fixture's visualizer is its own clock: it moves while its
/// player plays, with no service behind it.
fn fixture_moves(app: &App) -> bool {
    app.fixture.is_some() && app.widgets.now_playing.playing()
}

/// The bar's motion clock, alive only while something animates.
/// The window snapshot of every launch being waited on, the start menu's and
/// each starting pin's. A `None` is a wait with no socket to watch: it only
/// times out. Empty when nothing is waiting.
fn start_baselines(app: &App) -> Vec<Option<std::collections::BTreeSet<u64>>> {
    let menus = app
        .bars
        .values()
        .filter_map(|b| b.menu.waiting())
        .map(|s| s.wait.baseline.clone());
    let pins = app.starting_pins.iter().map(|l| l.wait.baseline.clone());
    let mut all: Vec<_> = menus.chain(pins).collect();
    all.dedup();
    all
}

/// A start menu's fold into the pill is still moving.
fn b_fold_animating(app: &App) -> bool {
    app.bars.values().any(|b| b.menu.fold.animating())
}

/// Drop the starting state of every pin that has its window now: the chip is
/// the window from here on, and a later close must not bring "Starting…"
/// back. Runs after every message, so the chip never shows both.
fn prune_starting(app: &mut App) {
    if app.starting_pins.is_empty() {
        return;
    }
    let windows = &app.snapshot.windows;
    app.starting_pins
        .retain(|l| !windows.iter().any(|w| crate::pins::matches(&l.id, &w.app_id)));
}

impl App {
    /// The ids of the pins whose app is starting, for the strip's order.
    pub fn starting_pin_ids(&self) -> Vec<String> {
        self.starting_pins.iter().map(|l| l.id.clone()).collect()
    }
}

/// Blocks on the compositor's window events until a window outside
/// `baseline` exists, then tells the bar once.
fn watch_start(baseline: &std::collections::BTreeSet<u64>) -> impl iced::futures::Stream<Item = Message> {
    let baseline = baseline.clone();
    iced::stream::channel(1, async move |mut sender| {
        std::thread::spawn(move || {
            if watch_for_window(&baseline) {
                let _ = send(&mut sender, Message::StartWindow(baseline));
            }
        });
    })
}

fn watch_for_window(baseline: &std::collections::BTreeSet<u64>) -> bool {
    #[cfg(test)]
    return {
        let _ = baseline;
        false
    };
    #[cfg(not(test))]
    ec_services::window_wait::wait_for_new_window(baseline)
}

/// The bar's frame clock: one event per frame the surface draws, carrying
/// the frame's instant. The layer-shell host asks for the next frame after
/// every message, so while this is subscribed each frame begets the next, and
/// dropping it (nothing animates) stops the loop.
fn frames(tick: Duration) -> Subscription<Message> {
    Subscription::run_with(tick, |&tick| {
        iced::stream::channel(8, async move |mut sender| {
            std::thread::spawn(move || loop {
                std::thread::sleep(tick);
                if !send(&mut sender, Message::Frame(Instant::now())) {
                    return;
                }
            });
        })
    })
}

/// Where the pointer (or a finger) is, and on which surface. The only source
/// of a popup's anchor.
fn pointer() -> Subscription<Message> {
    iced::event::listen_with(pointer_event)
}

/// What a window event means to the bar: [`pointer`]'s mapping, as a function
/// so the keys can be checked without a window. `status` is whether a widget
/// took the event first.
fn pointer_event(event: iced::Event, status: iced::event::Status, id: iced::window::Id) -> Option<Message> {
    use iced::event::Status;
    use iced::keyboard::key::Named;
    match event {
        // A press no cell took is a press on bare bar: it closes the popup.
        // Only uncaptured ones — a press a cell took has already acted, and
        // may have just opened the popup this would close.
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) if status == Status::Ignored => {
            Some(Message::BarPress(id, None))
        }
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_)) => Some(Message::CellPress(id, None)),
        // The pointer left a surface: a hover card is no longer wanted. (The
        // chip's own exit covers leaving the chip; this is the bar itself.)
        iced::Event::Mouse(iced::mouse::Event::CursorLeft) => Some(Message::ChipHover(None)),
        iced::Event::Touch(iced::touch::Event::FingerPressed { position, .. })
            if status == Status::Ignored =>
        {
            Some(Message::BarPress(id, Some(position)))
        }
        iced::Event::Touch(iced::touch::Event::FingerPressed { position, .. }) => {
            Some(Message::CellPress(id, Some(position)))
        }
        // A finger is the pointer too; its press moves it above, with the
        // press, so a tap still anchors the popup it opens.
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position })
        | iced::Event::Touch(iced::touch::Event::FingerMoved { position, .. }) => {
            Some(Message::Pointer(id, position))
        }
        // The popup's grab holds the keyboard, so Escape arrives on the
        // popup's own surface.
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            ..
        }) => Some(Message::Dismiss),
        // The calendar's keys; `update` drops them unless its drawer is out.
        // Only keys no widget took: the start menu's field keeps its own.
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(named),
            ..
        }) if status == Status::Ignored
            && matches!(
                named,
                Named::ArrowLeft
                    | Named::ArrowRight
                    | Named::PageUp
                    | Named::PageDown
                    | Named::Home
                    | Named::Enter
            ) =>
        {
            Some(Message::CalKey(match named {
                Named::ArrowLeft => CalKey::Left,
                Named::ArrowRight => CalKey::Right,
                Named::PageUp => CalKey::PageUp,
                Named::PageDown => CalKey::PageDown,
                Named::Enter => CalKey::Enter,
                _ => CalKey::Today,
            }))
        }
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Character(c),
            ..
        }) if status == Status::Ignored && c.eq_ignore_ascii_case("t") => {
            Some(Message::CalKey(CalKey::Today))
        }
        // Delete closes the group list's keyboard row, and is the notification
        // drawer's delete otherwise; `update` decides which. Backspace is only
        // ever the drawer's, so it can never close a window.
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(Named::Delete),
            ..
        }) if status == Status::Ignored => Some(Message::GroupDelete),
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(Named::Backspace),
            ..
        }) if status == Status::Ignored => Some(Message::HistoryDelete),
        // The start menu's selection. Whichever surface has the keyboard, the
        // message names it, and only a bar with its menu open acts on it.
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(named @ (Named::ArrowUp | Named::ArrowDown)),
            ..
        }) => Some(Message::MenuMove(
            id,
            if named == Named::ArrowUp { -1 } else { 1 },
        )),
        iced::Event::Window(iced::window::Event::Unfocused) => Some(Message::Unfocused(id)),
        // The surface's own size, which is where the task strip's condensation
        // ladder gets its "what fits" from.
        iced::Event::Window(iced::window::Event::Opened { size, .. })
        | iced::Event::Window(iced::window::Event::Resized(size)) => Some(Message::Sized(id, size)),
        _ => None,
    }
}

/// The compositor dismisses a popup on its own — a click outside it, a focus
/// change — and the bar must forget the surface when it does, or the next
/// right-click would try to draw into a menu that is gone.
fn surfaces() -> Subscription<Message> {
    iced::window::close_events().map(Message::Closed)
}

fn compositor() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(32, async move |mut sender| {
            std::thread::spawn(move || {
                let mut client = None;
                // One system-bus connection for all three watchers. A machine
                // without a system bus simply never sends a status message;
                // the compositor half of this thread is unaffected.
                let status = ec_services::status::spawn().ok();
                // Wifi, bluetooth and the tray: the services behind the
                // drawers' actions, whose answers come back here.
                // They report from threads of their own, the moment they
                // have something (see `Feeds::pump`), not at the next poll.
                if let Some(feeds) = crate::radio::take_feeds() {
                    let out = sender.clone();
                    feeds.pump(move |feed| send(&mut out.clone(), Message::Radio(feed)));
                }
                let mut minute = String::new();
                loop {
                    if client.is_none() {
                        if let Ok(mut c) = ec_ipc::Client::connect() {
                            if c.subscribe(crate::conn::KINDS).is_ok() {
                                client = Some(c);
                                // A fresh connection means the bar may have
                                // been started before the compositor was.
                                if !send(&mut sender, Message::Refresh) {
                                    return;
                                }
                            }
                        }
                    }
                    if let Some(c) = client.as_mut() {
                        // A workspace switch or a new window arrives as a burst
                        // of events; the whole burst is one refetch, not one each.
                        let mut dirty = false;
                        loop {
                            match c.poll_event() {
                                Ok(Some(event)) => {
                                    // Two kinds carry a decision of their own;
                                    // every other kind means "state moved",
                                    // which is one refetch.
                                    let message = match event.kind {
                                        ec_ipc::EventKind::Output => event
                                            .data
                                            .get("focused")
                                            .and_then(serde_json::Value::as_u64)
                                            .map(|focused| Message::OutputState {
                                                focused,
                                                fullscreen: event
                                                    .data
                                                    .get("fullscreen")
                                                    .and_then(serde_json::Value::as_bool)
                                                    .unwrap_or(false),
                                                idle: event
                                                    .data
                                                    .get("idle")
                                                    .and_then(serde_json::Value::as_bool)
                                                    .unwrap_or(false),
                                            })
                                            .unwrap_or(Message::Refresh),
                                        ec_ipc::EventKind::Config => Message::Reconfigured,
                                        // `open_launcher`: the start menu on
                                        // the named output.
                                        ec_ipc::EventKind::Launcher => match (
                                            event.data.get("action").and_then(serde_json::Value::as_str),
                                            event.data.get("output").and_then(serde_json::Value::as_u64),
                                        ) {
                                            (Some("open"), Some(output)) => Message::MenuOpen(output),
                                            _ => continue,
                                        },
                                        // `open_power`: the power drawer on
                                        // the named output.
                                        ec_ipc::EventKind::Power => match (
                                            event.data.get("action").and_then(serde_json::Value::as_str),
                                            event.data.get("output").and_then(serde_json::Value::as_u64),
                                        ) {
                                            (Some("open"), Some(output)) => Message::PowerOpen(output),
                                            _ => continue,
                                        },
                                        _ => Message::Refresh,
                                    };
                                    if matches!(message, Message::Refresh) {
                                        dirty = true;
                                    } else if !send(&mut sender, message) {
                                        return;
                                    }
                                }
                                Ok(None) => break,
                                Err(_) => {
                                    client = None;
                                    break;
                                }
                            }
                        }
                        if dirty && !send(&mut sender, Message::Refresh) {
                            return;
                        }
                    }
                    if let Some(status) = status.as_ref() {
                        while let Some(update) = status.try_recv() {
                            if !send(&mut sender, Message::Status(update)) {
                                return;
                            }
                        }
                    }
                    // The widgets' services: media, audio, usage, custom.
                    for message in crate::services::drain() {
                        if !send(&mut sender, message) {
                            return;
                        }
                    }
                    // Only the minute rollover matters here, so the format
                    // is whichever; the view formats per `bar.clock.*`.
                    let now = crate::clock::time(false);
                    if now != minute {
                        minute = now;
                        if !send(&mut sender, Message::Refresh) {
                            return;
                        }
                    }
                    // The visualizer's levels arrive a frame apart, so while
                    // the tap is open the wait is a frame, not a poll.
                    let wait_for = if crate::services::tapping() {
                        FRAME_TICK
                    } else {
                        POLL
                    };
                    wait(client.as_ref(), wait_for);
                }
            });
        })
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::{Trust, Window, Workspace};
    use ec_services::status::Charge;

    /// An app whose bars are the test's own. `App::new` talks to the
    /// session's control socket, which on a machine running abyss lists real
    /// outputs; pinned, the app never reconciles its bars against them.
    pub(crate) fn app() -> App {
        let mut a = App::new();
        a.pin = Some("test".to_owned());
        a
    }

    /// The charging bolt is static: a charging battery with nothing else
    /// moving holds no frame clock, the same as a discharging one.
    #[test]
    fn a_charging_battery_alone_holds_no_frame_clock() {
        let mut a = app();
        let battery = |state| Battery {
            percent: 50,
            state,
            remaining: None,
        };
        for state in [Charge::Charging, Charge::Discharging, Charge::Full] {
            a.battery = Some(battery(state));
            assert!(!frames_wanted(&a), "{state:?} must not tick frames");
        }
    }

    /// A bar on `name` as [`open_bar`] makes it, already configured at a
    /// laptop's width.
    pub(crate) fn bar_on(a: &mut App, name: &str, output_id: u64) -> Id {
        let _ = open_bar(a, name.to_owned(), output_id);
        let bar = a
            .bars
            .values_mut()
            .find(|b| b.output_name == name)
            .expect("open_bar keeps the bar");
        bar.width = 1440.0;
        bar.mapped = true;
        bar.id
    }

    fn now_playing(a: &mut App) {
        use crate::widgets::{now_playing, Feed};
        use ec_services::media::{NowPlaying, Playback};
        widgets::update(
            &mut a.widgets,
            Feed::NowPlaying(now_playing::Feed::Player(Some(NowPlaying {
                player: "player".into(),
                title: "Track".into(),
                artist: None,
                album: None,
                art: None,
                status: Playback::Playing,
                can_prev: true,
                can_next: true,
                can_pause: true,
            }))),
        );
    }

    #[test]
    fn the_eye_surface_exists_only_while_there_is_an_eye_on_a_full_pill() {
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 0);
        let eye = |a: &mut App| {
            let _ = with_bar(a, id, sync_eye);
            a.bars[&id].eye_surface
        };
        a.bar.eye = true;
        assert!(a.iris.is_plain());
        assert_eq!(eye(&mut a), None, "a settled Off costs no surface");
        a.iris.set(crate::eye::Eye::Watch, std::time::Instant::now());
        let raised = eye(&mut a).expect("a watching eye raises its surface");
        assert_eq!(eye(&mut a), Some(raised), "raised once, not once per frame");
        a.bars.get_mut(&id).unwrap().fold.target = FoldTarget::Folded;
        assert_eq!(eye(&mut a), None, "a folded bar has no mark to cover");
        a.bars.get_mut(&id).unwrap().fold.target = FoldTarget::Shown;
        a.bar.eye = false;
        assert_eq!(eye(&mut a), None);
    }

    #[test]
    fn a_debug_eye_shows_with_bar_eye_off_and_is_not_hidden_from_capture() {
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 0);
        a.bar.eye = false;
        a.iris
            .set_beacon(true, crate::eye::Eye::Off, std::time::Instant::now());
        let _ = with_bar(&mut a, id, sync_eye);
        assert!(
            a.bars[&id].eye_surface.is_some(),
            "debug raises the eye whatever bar.eye says"
        );
        // abyss's shipped rule hides exactly `hyperion:eclipse-eye`.
        assert_ne!(crate::eye::NAMESPACE_DEBUG, crate::eye::NAMESPACE);
        a.iris
            .set_beacon(false, crate::eye::Eye::Off, std::time::Instant::now());
        let _ = with_bar(&mut a, id, sync_eye);
        assert_eq!(a.bars[&id].eye_surface, None, "leaving debug drops it again");
    }

    #[test]
    fn a_bottom_bars_popups_grow_up_and_a_top_bars_down() {
        assert_eq!(
            popup_gravity(BarPosition::Top, Edge::Left),
            PopupGravity::BottomRight
        );
        assert_eq!(
            popup_gravity(BarPosition::Top, Edge::Right),
            PopupGravity::BottomLeft
        );
        assert_eq!(
            popup_gravity(BarPosition::Bottom, Edge::Left),
            PopupGravity::TopRight
        );
        assert_eq!(
            popup_gravity(BarPosition::Bottom, Edge::Right),
            PopupGravity::TopLeft
        );
    }

    #[test]
    fn the_eye_surface_is_small_enough_to_leave_out_of_captures() {
        // abyss omits a `hide-layer` surface only up to 64x64 logical px
        // (render/capture.rs `HIDE_LAYER_MAX`); past that it is captured.
        for edge in [BarPosition::Top, BarPosition::Bottom] {
            let (_, _, (w, h)) = eye_placement(edge, Air::default());
            assert!(w <= 64 && h <= 64);
        }
    }

    /// A preview or fixture is on screen and no service may act on a click:
    /// the power profile and the quick action both stop at the guard. The
    /// effects are process-global calls with no seam, so this pins the guard
    /// the arms consult and drives both arms through `update` to show they
    /// return without reaching a service.
    #[test]
    fn a_preview_session_acts_on_no_power_or_quick_action_click() {
        let mut a = app();
        assert!(!fixture_or_preview(&a));
        a.preview = Some(Preview::ChipMenu);
        assert!(fixture_or_preview(&a));
        a.quick_actions = crate::widgets::quick_actions::preview_slots();
        let profile = ec_services::power_profiles::Profile::Balanced;
        let _ = update(&mut a, Message::PowerSet(profile));
        let _ = update(&mut a, Message::QuickAction(0));
    }

    #[test]
    fn an_injected_layer_variant_is_a_no_op_not_a_panic() {
        let mut a = app();
        // Not `Snapshot::default()`: `App::new` talks to the session's IPC
        // socket, so on a machine with abyss running the initial snapshot is
        // populated. What this asserts is that the injected variant changes
        // nothing, whatever the starting state was.
        let before = a.snapshot.clone();
        let _ = update(
            &mut a,
            Message::SizeChange {
                id: Id::unique(),
                size: (100, 34),
            },
        );
        assert_eq!(a.snapshot, before);
    }

    #[test]
    fn a_refresh_without_a_compositor_yields_an_empty_snapshot() {
        let mut a = app();
        a.snapshot.workspaces.push(Workspace {
            index: 1,
            output: 0,
            output_name: "DP-1".into(),
            active: true,
            windows: 0,
        });
        let _ = update(&mut a, Message::Refresh);
        // No socket in the test environment, so the refetch must degrade to
        // "nothing connected" rather than keeping a stale list around.
        if !a.snapshot.connected {
            assert!(a.snapshot.workspaces.is_empty());
        }
    }

    /// The status cells come off the system bus, not the control socket, so a
    /// reading must not drag a compositor refetch along with it.
    #[test]
    fn a_status_reading_does_not_touch_the_compositor() {
        let mut a = app();
        a.snapshot.connected = true;
        let _ = update(
            &mut a,
            Message::Status(Update::Network(Network::Wifi {
                id: "House".into(),
                strength: 49,
            })),
        );
        assert!(a.snapshot.connected);
        assert_eq!(
            a.network,
            Network::Wifi {
                id: "House".into(),
                strength: 49
            }
        );
    }

    /// An absent battery and a flat battery are different pictures, and only
    /// one of them gets a cell.
    #[test]
    fn an_absent_battery_clears_the_cell() {
        let mut a = app();
        let _ = update(&mut a, Message::Status(Update::Battery(None)));
        assert!(a.battery.is_none());
    }

    #[test]
    fn the_bar_renders_a_secret_window_by_its_label_only() {
        let w = Window {
            handle: 3,
            app_id: "org.x.Vault".into(),
            title: "seed phrase".into(),
            workspace: Some(1),
            output: Some(0),
            focused: true,
            minimized: false,
            pid: None,
            program: None,
            trust: Trust::Secret,
        };
        assert_eq!(w.label(), "Protected window");
    }

    /// A tap walks one rung at a time: Revealed closes to Open, Open
    /// collapses, and collapsed (or squeezed) opens again. An important
    /// widget never collapses: it toggles Open and Revealed.
    #[test]
    fn a_tap_walks_revealed_open_collapsed_open() {
        let w = layout::WidgetIn {
            core: 14.0,
            revealed: 92.0,
            lead: 0.0,
            important: false,
            present: true,
            pin: None,
            live: None,
        };
        let at = |pin: Pin| match pin {
            Pin::Revealed => w.max_extent(),
            Pin::Open => w.core_run(),
            Pin::Collapsed => 0.0,
        };
        let mut pin = Pin::Revealed;
        let mut walked = vec![pin];
        for _ in 0..3 {
            pin = tap_pin(&w, at(pin));
            walked.push(pin);
        }
        assert_eq!(walked, [Pin::Revealed, Pin::Open, Pin::Collapsed, Pin::Open]);
        assert_eq!(
            tap_pin(&w, w.core_run() / 2.0),
            Pin::Open,
            "squeezed: a tap opens it"
        );
        let important = layout::WidgetIn { important: true, ..w };
        assert_eq!(tap_pin(&important, important.core_run()), Pin::Revealed);
        assert_eq!(tap_pin(&important, important.max_extent()), Pin::Open);
    }

    /// The grip's three gestures: a tap on an open widget compresses it, a
    /// leftward drag opens it at least to its core, and a rightward drag
    /// compresses it again — each pinned, and each the solver's answer.
    #[test]
    fn a_grip_taps_shut_and_drags_open_and_shut() {
        use crate::widgets::{volume, Feed, WidgetId};
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 0);
        widgets::update(
            &mut a.widgets,
            Feed::Volume(volume::Feed::Sink(Some(ec_services::audio::Sink {
                volume: 0.5,
                muted: false,
                description: "Speakers".into(),
            }))),
        );
        let t0 = Instant::now();
        relayout_all(&mut a, t0);
        let mut b = a.bars.remove(&id).unwrap();
        let i = a
            .widget_cfg
            .order
            .iter()
            .position(|id| *id == WidgetId::Volume)
            .expect("volume is in the default order");
        let key = WidgetId::Volume.key();
        let input = b.widget_inputs[i];
        assert!(
            b.layout.widgets[i].extent >= input.core_run(),
            "room to spare: open"
        );

        let later = |n: u64| t0 + std::time::Duration::from_secs(n);
        grip(&a, &mut b, key.clone(), GripEv::Press, later(1));
        grip(&a, &mut b, key.clone(), GripEv::Release, later(1));
        assert_eq!(b.motion.pins.get(&key).map(|p| p.0), Some(Pin::Collapsed));
        assert_eq!(b.layout.widgets[i].extent, 0.0);
        b.motion.tick(later(3));

        grip(&a, &mut b, key.clone(), GripEv::Press, later(4));
        grip(
            &a,
            &mut b,
            key.clone(),
            GripEv::Drag(-input.max_extent()),
            later(4),
        );
        relayout(&a, &mut b, later(4));
        assert_eq!(
            b.layout.widgets[i].extent,
            input.max_extent(),
            "the width follows the finger"
        );
        grip(&a, &mut b, key.clone(), GripEv::Release, later(4));
        assert_ne!(b.motion.pins.get(&key).map(|p| p.0), Some(Pin::Collapsed));
        assert!(b.layout.widgets[i].extent >= input.core_run());
        b.motion.tick(later(6));

        grip(&a, &mut b, key.clone(), GripEv::Press, later(7));
        grip(
            &a,
            &mut b,
            key.clone(),
            GripEv::Drag(input.max_extent()),
            later(7),
        );
        grip(&a, &mut b, key.clone(), GripEv::Release, later(7));
        assert_eq!(b.motion.pins.get(&key).map(|p| p.0), Some(Pin::Collapsed));
    }

    /// A grip is one bar's gesture: its pin lands on the bar it was on and
    /// no other.
    #[test]
    fn a_grip_pins_only_the_bar_it_was_on() {
        use crate::widgets::WidgetId;
        let mut a = app();
        let (one, two) = (bar_on(&mut a, "DP-1", 1), bar_on(&mut a, "DP-2", 2));
        relayout_all(&mut a, Instant::now());
        let key = WidgetId::Clock.key();
        for ev in [GripEv::Press, GripEv::Release] {
            let _ = update(&mut a, Message::On(one, Box::new(Message::Grip(key.clone(), ev))));
        }
        assert!(a.bars[&one].motion.pins.contains_key(&key));
        assert!(!a.bars[&two].motion.pins.contains_key(&key));
    }

    /// The monitor tap follows the bars off screen: a folded or hidden bar
    /// draws no visualizer, so it holds no capture stream — unless another
    /// bar still shows it.
    #[test]
    fn the_tap_is_open_while_any_bar_shows_now_playing() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        let two = bar_on(&mut a, "DP-2", 2);
        now_playing(&mut a);
        relayout_all(&mut a, Instant::now());
        let set = |a: &mut App, id: Id, t: FoldTarget| a.bars.get_mut(&id).unwrap().fold.target = t;
        assert!(tap_wanted(&a), "playing, on two shown bars");
        set(&mut a, one, FoldTarget::Folded);
        assert!(tap_wanted(&a), "one bar folded, the other still shows it");
        set(&mut a, two, FoldTarget::Hidden);
        assert!(
            !tap_wanted(&a),
            "folded on one, hidden under fullscreen on the other"
        );
        set(&mut a, two, FoldTarget::Shown);
        assert!(tap_wanted(&a));
        a.widget_cfg.now_playing.visualizer = false;
        assert!(!tap_wanted(&a));
        a.widget_cfg.now_playing.visualizer = true;
        a.bars.clear();
        assert!(!tap_wanted(&a), "no bar, no one to show it to");
    }

    /// Services are the process's, not a bar's: however many bars there
    /// are, a reload configures them once and a click on a custom widget
    /// runs its command once.
    #[test]
    fn a_service_starts_and_acts_once_whatever_the_bar_count() {
        use crate::widgets::{custom, Feed};
        let before = crate::services::calls();
        let mut a = app();
        let bars: Vec<Id> = ["DP-1", "DP-2", "HDMI-A-1"]
            .iter()
            .zip(1..)
            .map(|(n, i)| bar_on(&mut a, n, i))
            .collect();
        let _ = update(&mut a, Message::Reconfigured);
        let click = Message::Widget(Feed::Custom(
            "weather".into(),
            custom::Feed::Run(vec!["true".into()]),
        ));
        let _ = update(&mut a, Message::On(bars[1], Box::new(click)));
        let after = crate::services::calls();
        assert_eq!(
            after.0 - before.0,
            2,
            "configured at start and on reload, not per bar"
        );
        assert_eq!(after.1 - before.1, 1, "one click, one run");
    }

    /// A press on bare bar closes the menu — on any bar, since there is one
    /// popup; one inside the menu does not.
    #[test]
    fn a_press_on_bare_bar_closes_the_menu() {
        let mut a = app();
        let (one, two) = (bar_on(&mut a, "DP-1", 1), bar_on(&mut a, "DP-2", 2));
        let menu_id = Id::unique();
        let menu = |id| Popup {
            id,
            owner: one,
            kind: Kind::Menu {
                handle: 1,
                items: vec![Item::Close],
            },
        };
        a.popup = Some(menu(menu_id));
        let _ = step(&mut a, Message::BarPress(menu_id, None), None);
        assert!(a.popup.is_some(), "a press inside the menu keeps it");
        let _ = step(&mut a, Message::BarPress(two, None), None);
        assert!(a.popup.is_none(), "a press on another bar closes it");
        a.popup = Some(menu(menu_id));
        let _ = step(&mut a, Message::BarPress(one, None), None);
        assert!(a.popup.is_none(), "a press on its own bar closes it");
        a.popup = Some(menu(menu_id));
        let _ = step(&mut a, Message::Dismiss, None);
        assert!(a.popup.is_none(), "Escape's message closes it");
    }

    /// A press a cell took — a chip, a tile, a widget — closes the start menu
    /// too, on any bar; one on the menu's own cells does not.
    #[test]
    fn a_press_on_a_cell_closes_the_start_menu() {
        let mut a = app();
        let (one, two) = (bar_on(&mut a, "DP-1", 1), bar_on(&mut a, "DP-2", 2));
        let open = |a: &mut App| {
            let bar = a.bars.get_mut(&one).unwrap();
            bar.menu
                .open(Vec::new(), None, Default::default(), Instant::now());
            bar.menu.open
        };
        let is_open = |a: &App| a.bars[&one].menu.open;
        assert!(open(&mut a));
        a.bars.get_mut(&one).unwrap().cursor = iced::Point::new(bar::PANEL_W / 2.0, 10.0);
        let _ = step(&mut a, Message::CellPress(one, None), None);
        assert!(is_open(&a), "a press on the search cell or a row keeps it");
        a.bars.get_mut(&one).unwrap().cursor = iced::Point::new(bar::PANEL_W + 40.0, 10.0);
        let _ = step(&mut a, Message::CellPress(one, None), None);
        assert!(!is_open(&a), "a chip on its own bar closes it");
        open(&mut a);
        let _ = step(&mut a, Message::CellPress(two, None), None);
        assert!(!is_open(&a), "a cell on another bar closes it");
    }

    /// A start menu with one runnable entry, open on the bar `id`.
    pub(super) fn menu_with_entry(a: &mut App, id: Id) {
        let entry = ec_services::apps::Entry {
            id: "slowpoke.desktop".to_owned(),
            name: "Slowpoke".to_owned(),
            comment: None,
            argv: vec!["/bin/true".to_owned()],
            terminal: false,
            keywords: Vec::new(),
            prefers_discrete_gpu: false,
        };
        a.bars
            .get_mut(&id)
            .unwrap()
            .menu
            .open(vec![entry], None, Default::default(), Instant::now());
    }

    /// Enter on an entry folds the menu to the "Starting" strip instead of
    /// closing it, and the panel gives its height back.
    #[test]
    fn running_an_entry_folds_the_start_menu_into_starting() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        assert!(a.bars[&one].menu.full(true) > 0.0);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let menu = &a.bars[&one].menu;
        assert!(menu.open, "the menu stays while the app starts");
        assert_eq!(menu.starting.as_ref().map(|s| s.name.as_str()), Some("Slowpoke"));
        assert_eq!(menu.fold.target(), 1.0, "the panel folds away");
        // Under test the snapshot is never taken, so only the short wait runs.
        assert!(menu.starting.as_ref().unwrap().wait.baseline.is_none());
    }

    /// A second Enter or a click while starting must not launch it again.
    #[test]
    fn a_starting_menu_does_not_launch_twice() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let since = a.bars[&one].menu.starting.as_ref().unwrap().wait.since;
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let _ = step(&mut a, Message::MenuLaunch(0), Some(one));
        assert_eq!(a.bars[&one].menu.starting.as_ref().unwrap().wait.since, since);
    }

    /// The window appearing closes the menu.
    #[test]
    fn the_window_appearing_closes_a_starting_menu() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        // Under test no snapshot is taken, so the watch's own set stands in.
        a.bars
            .get_mut(&one)
            .unwrap()
            .menu
            .starting
            .as_mut()
            .unwrap()
            .wait
            .baseline = Some(std::collections::BTreeSet::new());
        let _ = step(&mut a, Message::StartWindow(Default::default()), None);
        assert!(!a.bars[&one].menu.open);
        assert!(a.bars[&one].menu.waiting().is_none());
    }

    /// Escape closes it at once.
    #[test]
    fn escape_closes_a_starting_menu() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let _ = step(&mut a, Message::Dismiss, None);
        assert!(!a.bars[&one].menu.open);
        assert!(a.bars[&one].menu.waiting().is_none());
    }

    /// A click away still dismisses it.
    #[test]
    fn a_click_away_dismisses_a_starting_menu() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        a.bars.get_mut(&one).unwrap().cursor = iced::Point::new(bar::PANEL_W + 40.0, 10.0);
        let _ = step(&mut a, Message::CellPress(one, None), None);
        assert!(!a.bars[&one].menu.open);
    }

    /// An app that never maps a window does not hold the strip forever.
    #[test]
    fn a_starting_menu_gives_up_at_the_timeout() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let _ = step(&mut a, Message::Frame(Instant::now()), None);
        assert!(a.bars[&one].menu.open, "not yet");
        let menu = &mut a.bars.get_mut(&one).unwrap().menu;
        menu.starting.as_mut().unwrap().wait.since = Instant::now() - ec_services::window_wait::FALLBACK;
        let _ = step(&mut a, Message::Frame(Instant::now()), None);
        assert!(!a.bars[&one].menu.open);
    }

    /// The frame clock and the window watch run exactly while a menu waits.
    #[test]
    fn the_wait_is_watched_only_while_starting() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        assert!(start_baselines(&a).is_empty());
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        assert!(!start_baselines(&a).is_empty());
    }

    /// Nothing is instant: the panel folds into the pill over the menu's
    /// motion, and with motion off it lands at once.
    #[test]
    fn the_start_menu_fold_is_animated_and_honours_reduced_motion() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        a.bars.get_mut(&one).unwrap().menu.reveal.snap(1.0);
        let full = a.bars[&one].menu.extent(true);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let menu = &mut a.bars.get_mut(&one).unwrap().menu;
        assert_eq!(menu.extent(true), full, "the first frame has not moved yet");
        assert!(menu.fold.animating());
        let later = Instant::now() + std::time::Duration::from_secs(2);
        menu.fold.tick(later);
        assert_eq!(menu.extent(true), 0, "it lands folded");

        let mut b = app();
        let two = bar_on(&mut b, "DP-1", 1);
        menu_with_entry(&mut b, two);
        let menu = &mut b.bars.get_mut(&two).unwrap().menu;
        menu.reveal.snap(1.0);
        menu.fold.set_motion(ec_ui::motion::Motion::SNAP);
        let _ = step(&mut b, Message::MenuActivate, Some(two));
        assert_eq!(b.bars[&two].menu.extent(true), 0, "reduced motion folds at once");
    }

    /// Closing a starting menu slides it back into the button; the strip's
    /// words stay until then, and the next opening starts clean.
    #[test]
    fn a_starting_menu_keeps_its_strip_while_it_slides_away() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        menu_with_entry(&mut a, one);
        let _ = step(&mut a, Message::MenuActivate, Some(one));
        let _ = step(&mut a, Message::Dismiss, None);
        let menu = &a.bars[&one].menu;
        assert!(menu.starting.is_some() && menu.waiting().is_none());
        assert_eq!(menu.fold.target(), 1.0);
        menu_with_entry(&mut a, one);
        let menu = &a.bars[&one].menu;
        assert!(menu.starting.is_none());
        assert_eq!(menu.fold.value(), 0.0);
    }

    /// A pinned app with no window, as the strip holds it.
    fn pinned(a: &mut App, id: &str) {
        a.pins = crate::pins::resolve(
            &[id.to_owned()],
            &[ec_services::apps::Entry {
                id: format!("{id}.desktop"),
                name: id.to_owned(),
                comment: None,
                argv: vec!["/bin/true".to_owned()],
                terminal: false,
                keywords: Vec::new(),
                prefers_discrete_gpu: false,
            }],
        );
    }

    /// Clicking an idle pin starts its chip's wait, and a second click on the
    /// same chip is ignored while it lasts.
    #[test]
    fn a_pinned_click_starts_a_wait_once() {
        let mut a = app();
        pinned(&mut a, "slow");
        let _ = step(&mut a, Message::LaunchPin("slow".to_owned()), None);
        assert_eq!(a.starting_pins.len(), 1);
        let since = a.starting_pins[0].wait.since;
        let _ = step(&mut a, Message::LaunchPin("Slow".to_owned()), None);
        assert_eq!(a.starting_pins.len(), 1);
        assert_eq!(a.starting_pins[0].wait.since, since, "not started twice");
        assert_eq!(a.starting_pin_ids(), vec!["slow".to_owned()]);
        assert!(a.spinning(), "the frame clock runs for the spinner");
        // Another pin is its own chip.
        let _ = step(&mut a, Message::LaunchPin("other".to_owned()), None);
        assert_eq!(a.starting_pins.len(), 2);
    }

    /// The chip is the same chip with other words, and it opens: the solver
    /// gives a starting pin room to read, which an idle pin never gets.
    #[test]
    fn a_starting_pin_opens_and_closes_its_chip() {
        let mut a = app();
        let one = bar_on(&mut a, "DP-1", 1);
        pinned(&mut a, "slow");
        a.mode = crate::model::Mode::De;
        relayout_all(&mut a, Instant::now());
        let idle = a.bars[&one].layout.chips[0].width;
        let _ = step(&mut a, Message::LaunchPin("slow".to_owned()), None);
        relayout_all(&mut a, Instant::now());
        let starting = a.bars[&one].layout.chips[0].width;
        assert!(starting > idle, "{starting} should be wider than {idle}");
        let _ = step(&mut a, Message::StartWindow(Default::default()), None);
        a.starting_pins.clear();
        relayout_all(&mut a, Instant::now());
        assert_eq!(a.bars[&one].layout.chips[0].width, idle, "it collapses back");
    }

    /// The window arriving takes the chip over: no stale "Starting" waits to
    /// come back when the window later closes.
    #[test]
    fn a_window_of_the_app_ends_its_pins_wait() {
        let mut a = app();
        pinned(&mut a, "slow");
        let _ = step(&mut a, Message::LaunchPin("slow".to_owned()), None);
        prune_starting(&mut a);
        assert_eq!(a.starting_pins.len(), 1, "no window yet");
        let mut w = crate::pins::Pinned::new("x", "t").idle;
        w.handle = 5;
        w.app_id = "slow".to_owned();
        a.snapshot.windows.push(w);
        prune_starting(&mut a);
        assert!(a.starting_pins.is_empty());
    }

    /// A watch ends the waits that took its snapshot, and no others.
    #[test]
    fn a_new_window_ends_only_the_waits_it_belongs_to() {
        let mut a = app();
        pinned(&mut a, "slow");
        let before: std::collections::BTreeSet<u64> = [1].into();
        let other: std::collections::BTreeSet<u64> = [1, 2].into();
        let wait = |b: &std::collections::BTreeSet<u64>| {
            ec_services::window_wait::Wait::new(Some(b.clone()), Instant::now())
        };
        a.starting_pins = vec![
            crate::pins::Launch {
                id: "slow".to_owned(),
                wait: wait(&before),
            },
            crate::pins::Launch {
                id: "later".to_owned(),
                wait: wait(&other),
            },
        ];
        let _ = step(&mut a, Message::StartWindow(before), None);
        assert_eq!(a.starting_pin_ids(), vec!["later".to_owned()]);
    }

    /// A pinned app that never maps a window gives its chip back.
    #[test]
    fn a_pins_wait_runs_out() {
        let mut a = app();
        pinned(&mut a, "slow");
        let _ = step(&mut a, Message::LaunchPin("slow".to_owned()), None);
        a.starting_pins[0].wait.since = Instant::now() - ec_services::window_wait::FALLBACK;
        let _ = step(&mut a, Message::Frame(Instant::now()), None);
        assert!(a.starting_pins.is_empty());
    }

    /// A message from inside a popup acts for the bar the popup hangs from,
    /// and a bar that goes takes its popup with it and leaves the rest.
    #[test]
    fn a_popup_belongs_to_the_bar_it_opened_from() {
        let mut a = app();
        let (one, two) = (bar_on(&mut a, "DP-1", 1), bar_on(&mut a, "DP-2", 2));
        let menu_id = Id::unique();
        a.popup = Some(Popup {
            id: menu_id,
            owner: two,
            kind: Kind::Menu {
                handle: 1,
                items: vec![Item::Close],
            },
        });
        assert_eq!(owner(&a, menu_id), Some(two));
        assert_eq!(owner(&a, one), Some(one));
        assert_eq!(owner(&a, Id::unique()), None);
        let _ = close_bar(&mut a, one);
        assert!(a.popup.is_some(), "another bar going leaves it");
        let _ = close_bar(&mut a, two);
        assert!(a.popup.is_none(), "its own bar going takes it");
    }

    /// A drawer's toggle is per bar: the same applet on the other bar moves
    /// the drawer there rather than just closing it.
    #[test]
    fn a_drawer_toggles_on_its_own_bar_and_moves_from_another() {
        let mut a = app();
        let (one, two) = (bar_on(&mut a, "DP-1", 1), bar_on(&mut a, "DP-2", 2));
        let _ = open_drawer(&mut a, one, Drawer::Overflow, true);
        assert_eq!(a.popup.as_ref().map(|p| p.owner), Some(one));
        let _ = open_drawer(&mut a, two, Drawer::Overflow, true);
        assert_eq!(a.popup.as_ref().map(|p| p.owner), Some(two), "moved");
        let _ = open_drawer(&mut a, two, Drawer::Overflow, true);
        assert!(a.popup.is_none(), "toggled shut");
    }

    /// The wifi cell rolls its drawer out of the bar; the same cell closes it,
    /// the other cell takes the panel over, and the start menu and the drawer
    /// are never out together.
    #[test]
    fn a_radio_drawer_toggles_and_excludes_the_start_menu() {
        use crate::drawer::DrawerKind;
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        assert!(a.bars[&id].drawer.is_open(DrawerKind::Wifi));
        assert!(a.popup.is_none(), "a reveal, not a popup");
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        assert!(!a.bars[&id].drawer.open, "the same cell toggles it shut");
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        let _ = open_drawer(&mut a, id, Drawer::Bluetooth, true);
        assert!(
            a.bars[&id].drawer.is_open(DrawerKind::Bluetooth),
            "the other cell takes over"
        );
        // Opening the start menu closes the drawer; opening a drawer closes
        // the menu.
        let _ = dismiss(&mut a);
        assert!(!a.bars[&id].drawer.open, "Escape closes it");
        a.bars.get_mut(&id).unwrap().menu.open = true;
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        assert!(!a.bars[&id].menu.open);
        assert!(a.bars[&id].drawer.open);
    }

    /// The notification list is a reveal drawer: it opens on the drawer path
    /// (no popup), a row click retargets its height in place, and Escape
    /// closes it.
    #[test]
    fn the_notification_drawer_is_a_reveal_drawer_that_resizes_in_place() {
        use crate::drawer::DrawerKind;
        use crate::history::Report;
        use ec_services::notifications::{HistoryEntry, Urgency};
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let entry = |id: u32| HistoryEntry {
            id,
            app_name: "mail".into(),
            app_icon: String::new(),
            summary: format!("s{id}"),
            body: "one\ntwo".into(),
            urgency: Urgency::Normal,
            timestamp: 1,
            actions: Vec::new(),
            live: false,
        };
        let _ = step(
            &mut a,
            Message::History(Report::Unread {
                count: 2,
                entries: vec![entry(2), entry(1)],
                read_total: 0,
            }),
            None,
        );
        let _ = open_drawer(&mut a, id, Drawer::History, true);
        assert!(a.bars[&id].drawer.is_open(DrawerKind::History));
        assert!(a.popup.is_none(), "no popup surface");
        let before = a.bars[&id].drawer.height;
        let _ = step(&mut a, Message::HistoryToggle(1), Some(id));
        assert!(a.bars[&id].drawer.open, "a reflow never closes it");
        assert!(a.bars[&id].drawer.height > before, "the revealed body grows it");
        let _ = step(&mut a, Message::Dismiss, None);
        assert!(!a.bars[&id].drawer.open, "Escape closes it");
    }

    /// Content that grows or shrinks moves the open drawer's target; it does
    /// not close it.
    /// A cell press on another drawer's cell while one is out takes the
    /// panel over at once and leaves the bar's keyboard alone: the switch sends
    /// no keyboard release, so the unfocus that release brings cannot close the
    /// drawer just opened. The same cell still closes it.
    #[test]
    fn a_drawer_switch_takes_the_panel_and_keeps_the_keyboard() {
        use crate::drawer::DrawerKind;
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let _ = open_drawer(&mut a, id, Drawer::Calendar, true);
        assert!(a.bars[&id].drawer.is_open(DrawerKind::Calendar));
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        assert!(
            a.bars[&id].drawer.is_open(DrawerKind::Wifi),
            "the other cell takes over"
        );
        assert!(
            a.bars[&id].drawer.reveal.target() > 0.0,
            "the new panel is not shut"
        );
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        assert!(!a.bars[&id].drawer.open, "the same cell still closes it");
    }

    /// The start menu over an open drawer, or a drawer over the open start
    /// menu, takes over at once: the one making way sends no keyboard release,
    /// whose unfocus would close what just opened. A plain dismiss still gives
    /// the keyboard back.
    #[test]
    fn a_switch_with_the_start_menu_keeps_the_keyboard() {
        use crate::drawer::DrawerKind;
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let _ = open_drawer(&mut a, id, Drawer::Calendar, true);
        assert_eq!(
            dismiss_with(&mut a, true, Some(id)).units(),
            0,
            "the drawer makes way quietly"
        );
        assert!(!a.bars[&id].drawer.open);

        let _ = open_drawer(&mut a, id, Drawer::Calendar, true);
        let _ = toggle_start(&mut a, id);
        assert!(a.bars[&id].menu.open, "the start menu opens over a drawer");
        assert!(!a.bars[&id].drawer.open, "and the drawer goes");

        let _ = open_drawer(&mut a, id, Drawer::Calendar, true);
        assert!(
            a.bars[&id].drawer.is_open(DrawerKind::Calendar),
            "a drawer opens over the start menu"
        );
        assert!(!a.bars[&id].menu.open, "and the start menu goes");

        assert!(
            dismiss(&mut a).units() > 0,
            "a plain dismiss gives the keyboard back"
        );
        assert!(!a.bars[&id].drawer.open);
    }

    /// A content change keeps the open drawer's extent moving.
    #[test]
    fn a_radio_drawer_follows_its_content_without_closing() {
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        let before = a.bars[&id].drawer.reveal.target();
        a.radios.networks = crate::radio::Radios::preview().networks;
        let _ = reflow(&mut a);
        assert!(a.bars[&id].drawer.open);
        assert!(a.bars[&id].drawer.reveal.target() > before);
    }

    fn live(names: &[&str]) -> Vec<(u64, String)> {
        names.iter().zip(1..).map(|(n, i)| (i, (*n).to_owned())).collect()
    }

    /// A new output gets a bar once it has settled; a gone one loses its
    /// bar; the others are left alone.
    #[test]
    fn outputs_are_added_and_removed_without_touching_the_rest() {
        let (a, b) = (Id::unique(), Id::unique());
        let mut seen = HashMap::new();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);

        let boot = reconcile(&[], &live(&["DP-1", "DP-2"]), &mut seen, t0, Duration::ZERO);
        assert_eq!(boot.open, ["DP-1", "DP-2"], "at boot nothing waits");
        assert!(boot.close.is_empty() && !boot.wait);

        let open = [(a, "DP-1"), (b, "DP-2")];
        let plugged = live(&["DP-1", "DP-2", "HDMI-A-1"]);
        let first = reconcile(&open, &plugged, &mut seen, ms(0), SETTLE);
        assert!(first.open.is_empty() && first.close.is_empty());
        assert!(first.wait, "a new output waits out the settle");
        let early = reconcile(&open, &plugged, &mut seen, ms(100), SETTLE);
        assert!(early.open.is_empty() && early.wait);
        let settled = reconcile(&open, &plugged, &mut seen, ms(300), SETTLE);
        assert_eq!(settled.open, ["HDMI-A-1"]);
        assert!(settled.close.is_empty() && !settled.wait);
        assert!(seen.is_empty());

        let unplugged = reconcile(&open, &live(&["DP-2"]), &mut seen, ms(400), SETTLE);
        assert_eq!(unplugged.close, [a], "only the gone output's bar closes");
        assert!(unplugged.open.is_empty());
    }

    /// An empty list is the socket not being up, not every monitor gone.
    #[test]
    fn an_empty_output_list_closes_nothing() {
        let (a, b) = (Id::unique(), Id::unique());
        let mut seen = HashMap::new();
        let plan = reconcile(
            &[(a, "DP-1"), (b, "DP-2")],
            &[],
            &mut seen,
            Instant::now(),
            SETTLE,
        );
        assert_eq!(plan, Plan::default());
    }

    /// A renamed output is its old bar closed and a new one opened, the new
    /// one after the settle like any other arrival.
    #[test]
    fn a_renamed_output_is_a_removal_and_an_addition() {
        let a = Id::unique();
        let mut seen = HashMap::new();
        let t0 = Instant::now();
        let renamed = live(&["DP-3"]);
        let plan = reconcile(&[(a, "DP-1")], &renamed, &mut seen, t0, SETTLE);
        assert_eq!(plan.close, [a]);
        assert!(plan.open.is_empty() && plan.wait);
        let plan = reconcile(&[], &renamed, &mut seen, t0 + SETTLE, SETTLE);
        assert_eq!(plan.open, ["DP-3"]);
    }

    /// An output that flickers out while settling starts its settle over.
    #[test]
    fn an_output_that_leaves_while_settling_starts_over() {
        let mut seen = HashMap::new();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let _ = reconcile(&[], &live(&["DP-1", "DP-2"]), &mut seen, ms(0), SETTLE);
        let _ = reconcile(&[], &live(&["DP-1"]), &mut seen, ms(100), SETTLE);
        let plan = reconcile(&[], &live(&["DP-1", "DP-2"]), &mut seen, ms(300), SETTLE);
        assert_eq!(plan.open, ["DP-1"], "DP-2 came back at 300 ms and waits again");
        assert!(plan.wait);
    }

    /// Output ids are re-resolved by name on every look; an empty list
    /// leaves a stale id alone rather than zeroing it.
    #[test]
    fn an_output_id_is_re_resolved_by_name() {
        let mut a = app();
        let id = bar_on(&mut a, "DP-99", 4);
        resolve(&mut a.bars, &[]);
        assert_eq!(a.bars[&id].output_id, 4);
        resolve(&mut a.bars, &[(11, "DP-99".to_owned())]);
        assert_eq!(a.bars[&id].output_id, 11);
    }

    /// A bar the compositor closed is forgotten; the others stay.
    #[test]
    fn a_closed_bar_is_forgotten() {
        let mut a = app();
        let (one, two) = (bar_on(&mut a, "DP-1", 1), bar_on(&mut a, "DP-2", 2));
        let _ = step(&mut a, Message::Closed(one), None);
        assert!(!a.bars.contains_key(&one));
        assert!(a.bars.contains_key(&two));
    }

    fn foot_win(handle: u64, minimized: bool) -> Window {
        Window {
            handle,
            app_id: "foot".into(),
            title: format!("foot {handle}"),
            workspace: Some(1),
            output: Some(0),
            focused: false,
            minimized,
            pid: None,
            program: None,
            trust: Trust::Normal,
        }
    }

    /// An app on `mode` with one bar and these windows on its only desktop.
    fn windows_app(mode: crate::model::Mode, windows: Vec<Window>) -> (App, Id) {
        let mut a = app();
        a.mode = mode;
        let id = bar_on(&mut a, "DP-1", 0);
        a.snapshot.workspaces = vec![Workspace {
            index: 1,
            output: 0,
            output_name: "DP-1".into(),
            active: true,
            windows: windows.len(),
        }];
        a.snapshot.windows = windows;
        let _ = with_bar(&mut a, id, |app, bar| relayout(app, bar, Instant::now()));
        (a, id)
    }

    /// An app with `n` foot windows (handles 1..=n, none focused) whose bar
    /// shows its drawer at once (reduced motion), on an output whose frame is
    /// known, with the group drawer's cards open under the chip.
    fn open_cards(n: u64) -> (App, Id) {
        let (mut a, id) = windows_app(
            crate::model::Mode::De,
            (1..=n).map(|h| foot_win(h, false)).collect(),
        );
        a.bars
            .get_mut(&id)
            .unwrap()
            .drawer
            .reveal
            .set_motion(ec_ui::motion::Motion::SNAP);
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        assert!(group_popup(&a), "the cards are out");
        // The output's frame (a headless compositor answers `get_outputs`).
        a.group.as_mut().unwrap().frame = Some((0.0, 0.0, 1012.0));
        a.conn.sent.clear();
        sync_group(&mut a);
        (a, id)
    }

    /// The last thing the compositor was asked about thumbnails.
    fn last_thumbs(a: &App) -> Option<&crate::conn::Sent> {
        a.conn
            .sent
            .iter()
            .rev()
            .find(|s| matches!(s, crate::conn::Sent::Thumbs(..) | crate::conn::Sent::HideThumbs))
    }

    fn cards(a: &App) -> (Option<u64>, Option<u64>, f32) {
        let g = a.group.as_ref().expect("a group drawer");
        (g.hot, g.highlight, g.scroll)
    }

    /// Clicking a group of several rolls its cards out of the bar; a second click
    /// closes them. They are the bar's drawer, not a popup.
    #[test]
    fn a_group_with_several_windows_opens_its_cards_and_a_second_click_closes_them() {
        let (mut a, id) = windows_app(
            crate::model::Mode::De,
            vec![foot_win(1, false), foot_win(2, false), foot_win(3, true)],
        );
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        let open = a.group.as_ref().expect("open");
        assert_eq!(open.key, "foot");
        assert_eq!(open.count, 3);
        assert!(a.popup.is_none(), "no popup surface: the glass is the bar's");
        assert!(a.bars[&id].drawer.is_open(crate::drawer::DrawerKind::Group));
        assert_eq!(
            a.bars[&id].drawer.width(),
            open.geom.width,
            "the panel is the cards' width"
        );
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        assert!(!group_popup(&a), "the chip toggles its cards");
    }

    /// A chip that is one window has no cards; it acts as it always did.
    #[test]
    fn a_group_of_one_opens_no_cards() {
        let (mut a, id) = windows_app(crate::model::Mode::De, vec![foot_win(1, false)]);
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        assert!(a.group.is_none());
        assert!(!a.bars[&id].drawer.open);
    }

    /// The cards follow their group: down to one window they close, and a change
    /// of count reopens them at the new geometry.
    #[test]
    fn the_group_cards_follow_their_group() {
        let (mut a, _id) = open_cards(3);
        assert_eq!(a.group.as_ref().unwrap().geom.cols, 3);
        a.snapshot.windows.pop();
        let _ = regroup(&mut a);
        let open = a.group.as_ref().expect("still open");
        assert_eq!((open.count, open.geom.cols), (2, 2), "reopened for two cards");
        a.snapshot.windows.pop();
        let _ = regroup(&mut a);
        assert!(!group_popup(&a), "one window left is not a group");
    }

    /// Picking a card acts on that window and closes the drawer: the same
    /// messages a chip sends, so there is one focus path.
    #[test]
    fn a_group_card_activates_its_window_and_closes_the_drawer() {
        let (mut a, id) = open_cards(2);
        let _ = step(&mut a, Message::Focus(2), Some(id));
        assert!(!group_popup(&a));
    }

    /// `wm` and `hybrid` keep their chips and their menu: a group message is
    /// ignored by hand-built state, and the right-click opens the bar's own.
    #[test]
    fn hybrid_keeps_one_chip_per_window_and_the_bars_own_menu() {
        let (mut a, id) = windows_app(
            crate::model::Mode::Hybrid,
            vec![foot_win(1, false), foot_win(2, false)],
        );
        assert_eq!(crate::view::strip_windows(&a, &a.bars[&id]).len(), 2);
        let _ = step(&mut a, Message::Menu(1), Some(id));
        assert!(
            matches!(a.popup.as_ref().map(|p| &p.kind), Some(Kind::Menu { .. })),
            "the bar's own chip menu"
        );
    }

    /// Under `de` the right-click asks the compositor; with nothing answering
    /// (no socket here) it falls back to the bar's own menu rather than doing
    /// nothing.
    #[test]
    fn de_right_click_falls_back_to_the_bars_menu_when_refused() {
        let (mut a, id) = windows_app(crate::model::Mode::De, vec![foot_win(1, false)]);
        let _ = step(&mut a, Message::Menu(1), Some(id));
        assert!(matches!(
            a.popup.as_ref().map(|p| &p.kind),
            Some(Kind::Menu { .. })
        ));
    }

    /// The preview is for a chip of one window, under `de` only, asked for once
    /// the debounce is up, and taken down on leave or on any press.
    #[test]
    fn the_hover_debounce_runs_under_de_only() {
        let (mut a, id) = windows_app(crate::model::Mode::Hybrid, vec![foot_win(1, false)]);
        let _ = step(&mut a, Message::ChipHover(Some(1)), Some(id));
        assert!(!a.hover.pending(), "hybrid never previews");
        a.mode = crate::model::Mode::De;
        let _ = step(&mut a, Message::ChipHover(Some(1)), Some(id));
        assert!(a.hover.pending());
        assert_eq!(a.hover.over(), Some(1));
        let _ = step(&mut a, Message::ChipHover(None), Some(id));
        assert!(!a.hover.pending());
        // A press clears a hover in progress: no card comes after a click.
        let _ = step(&mut a, Message::ChipHover(Some(1)), Some(id));
        let _ = step(&mut a, Message::Dismiss, None);
        assert_eq!(a.hover.over(), None);
    }

    /// Rest the pointer on window 1's chip and let the card come up.
    fn card_up(a: &mut App) {
        let past = Instant::now() - crate::hover::DELAY * 2;
        let _ = a.hover.enter(1, past);
        let _ = a.hover.due(Instant::now());
        assert_eq!(a.hover.shown(), Some(1));
    }

    /// A chip that turns into a group while the pointer waits never gets its
    /// card, and the wait is forgotten.
    #[test]
    fn a_chip_that_becomes_a_group_loses_its_pending_hover() {
        let (mut a, id) = windows_app(crate::model::Mode::De, vec![foot_win(1, false)]);
        let _ = step(&mut a, Message::ChipHover(Some(1)), Some(id));
        assert!(a.hover.pending());
        a.snapshot.windows.push(foot_win(2, false));
        let _ = step(&mut a, Message::HoverTick, None);
        assert_eq!(a.hover.over(), None);
        assert!(!a.hover.pending());
        // Even a `Show` that was already decided is refused for a group.
        let _ = a.hover.enter(1, Instant::now() - crate::hover::DELAY * 2);
        let call = a.hover.due(Instant::now());
        hover_call(&mut a, call);
        assert_eq!(a.hover.shown(), None);
    }

    /// A card that is up for a window that closes, or a chip that vanishes
    /// without an exit event, is taken down.
    #[test]
    fn a_card_is_hidden_when_its_chip_goes() {
        let (mut a, id) = windows_app(crate::model::Mode::De, vec![foot_win(1, false)]);
        card_up(&mut a);
        let _ = step(&mut a, Message::HoverTick, Some(id));
        assert_eq!(a.hover.shown(), Some(1), "a live chip keeps its card");
        a.snapshot.windows.clear();
        let _ = step(&mut a, Message::HoverTick, None);
        assert_eq!(a.hover.shown(), None);
        assert_eq!(a.hover.over(), None);
    }

    /// Leaving `de` takes the card, the group list and the history panel down.
    #[test]
    fn leaving_de_closes_what_de_opened() {
        let (mut a, id) = windows_app(crate::model::Mode::De, vec![foot_win(1, false)]);
        card_up(&mut a);
        a.mode = crate::model::Mode::Hybrid;
        let _ = apply_mode(&mut a);
        assert_eq!(a.hover.shown(), None);

        let (mut a, id2) = windows_app(
            crate::model::Mode::De,
            vec![foot_win(1, false), foot_win(2, false)],
        );
        let _ = (id, id2);
        let _ = step(&mut a, Message::GroupOpen(1), Some(id2));
        assert!(group_popup(&a));
        a.mode = crate::model::Mode::Hybrid;
        let _ = apply_mode(&mut a);
        assert!(!a.bars[&id2].drawer.open, "the cards go with the mode");
    }

    /// Middle-click and right-click on a group chip name the same window: the
    /// focused member, not the lowest handle.
    #[test]
    fn a_group_chip_acts_on_its_focused_member() {
        let mut focused = foot_win(7, false);
        focused.focused = true;
        let (mut a, id) = windows_app(
            crate::model::Mode::De,
            vec![foot_win(2, false), foot_win(5, false), focused],
        );
        a.snapshot.focused = Some(7);
        assert_eq!(group_target(&a, id, 2), 7);
    }

    /// A refused menu on a group row does not leave the click unanswered.
    #[test]
    fn a_refused_group_row_menu_falls_back_to_the_bars_menu() {
        let (mut a, id) = windows_app(
            crate::model::Mode::De,
            vec![foot_win(1, false), foot_win(2, false)],
        );
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        let _ = step(&mut a, Message::GroupMenu(2, 1), Some(id));
        assert!(matches!(
            a.popup.as_ref().map(|p| &p.kind),
            Some(Kind::Menu { .. })
        ));
    }

    /// Thumbnails go out once the panel is out, for the cards that show, with the
    /// clip the grid's viewport; the same state sends nothing twice.
    #[test]
    fn thumbs_are_sent_once_the_panel_is_out_and_not_twice() {
        use crate::conn::Sent;
        let (mut a, _) = open_cards(4);
        match a.conn.sent.as_slice() {
            [Sent::Thumbs(handles, clip)] => {
                assert_eq!(handles, &[1, 2, 3, 4]);
                let open = a.group.as_ref().unwrap();
                let origin = group_origin(&a).unwrap();
                let want = crate::gpanel::thumbs(
                    &open.geom,
                    &[(1, false), (2, false), (3, false), (4, false)],
                    0.0,
                    origin,
                );
                assert_eq!(*clip, want.clip);
            }
            other => panic!("one send expected, got {other:?}"),
        }
        sync_group(&mut a);
        assert_eq!(a.conn.sent.len(), 1, "unchanged: nothing re-sent");
        assert_eq!(a.group.as_ref().unwrap().drawn, None, "no compositor answered");
    }

    /// A window put away has its thumbnail dimmed, and a change in that is a
    /// re-send like any other change.
    #[test]
    fn a_minimized_window_is_sent_dimmed() {
        let (mut a, id) = open_cards(3);
        let dims = |a: &App| -> Vec<f32> {
            a.group
                .as_ref()
                .and_then(|g| g.sent.as_ref())
                .map(|(t, _)| t.cards.iter().map(|c| c.dim).collect())
                .unwrap_or_default()
        };
        assert_eq!(dims(&a), [0.0, 0.0, 0.0]);
        a.snapshot.windows[1].minimized = true;
        let before = a.conn.sent.len();
        let _ = step(&mut a, Message::GroupRowHover(None), Some(id));
        assert_eq!(a.conn.sent.len(), before + 1, "the change re-sends");
        assert_eq!(dims(&a), [0.0, ec_ui::tokens::group_list::THUMB_DIM_AWAY, 0.0]);
    }

    /// The heartbeat clock exists only while the drawer is out, and a beat
    /// re-sends the same set.
    #[test]
    fn the_heartbeat_runs_only_while_the_drawer_is_out_and_resends() {
        use crate::conn::Sent;
        let (mut a, id) = open_cards(3);
        assert!(group_live(&a));
        assert!(GROUP_BEAT < Duration::from_secs(30));
        a.conn.sent.clear();
        let _ = step(&mut a, Message::GroupBeat, Some(id));
        assert!(
            matches!(a.conn.sent.as_slice(), [Sent::Thumbs(..)]),
            "{:?}",
            a.conn.sent
        );
        let _ = step(&mut a, Message::Dismiss, Some(id));
        assert!(!group_live(&a), "no clock once dismissed");
        let (mut b, _) = open_cards(3);
        let _ = step(&mut b, Message::Focus(2), None);
        assert!(!group_live(&b));
        let (mut c, _) = open_cards(3);
        c.snapshot.windows.truncate(1);
        let _ = regroup(&mut c);
        assert!(!group_live(&c));
    }

    /// Closing a window keeps the drawer: the focus the close moves does not
    /// shut it, the set shrinks, and the selection stays on its index.
    #[test]
    fn closing_a_window_keeps_the_drawer_and_the_selection_index() {
        let (mut a, id) = open_cards(4);
        let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
        let _ = step(&mut a, Message::CalKey(CalKey::Right), Some(id));
        assert_eq!(a.group.as_ref().unwrap().highlight_index, Some(1));
        let _ = group_close(&mut a, 2);
        assert!(a.group.as_ref().unwrap().keep_until.is_some());
        assert!(a.conn.sent.contains(&crate::conn::Sent::Close(2)));
        // The unit has no compositor: restore the snapshot a refetch emptied.
        a.snapshot.windows = (1..=4).map(|h| foot_win(h, false)).collect();
        let _ = step(&mut a, Message::Unfocused(id), None);
        assert!(group_live(&a), "the lost focus does not close it");
        a.snapshot.windows.retain(|w| w.handle != 2);
        let _ = regroup(&mut a);
        let open = a.group.as_ref().expect("still open");
        assert_eq!(open.count, 3);
        assert_eq!(open.highlight_index, Some(1));
        assert_eq!(open.highlight, Some(3), "the next window now sits at index 1");
        // Down to one window: the popup goes.
        a.snapshot.windows.truncate(1);
        let _ = regroup(&mut a);
        assert!(!group_live(&a));
    }

    /// Without a recent close, losing focus still closes it.
    #[test]
    fn losing_focus_closes_the_drawer_unless_a_close_just_happened() {
        let (mut a, id) = open_cards(3);
        let _ = step(&mut a, Message::Unfocused(id), None);
        assert!(!group_live(&a));
    }

    /// While the panel is still sliding out nothing is drawn: the pictures would
    /// be ahead of their cards.
    #[test]
    fn nothing_is_sent_while_the_panel_slides() {
        let (mut a, id) = windows_app(
            crate::model::Mode::De,
            vec![foot_win(1, false), foot_win(2, false)],
        );
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        a.group.as_mut().unwrap().frame = Some((0.0, 0.0, 1012.0));
        // Pull the panel back to mid-slide.
        a.bars.get_mut(&id).unwrap().drawer.reveal.snap(0.0);
        a.conn.sent.clear();
        sync_group(&mut a);
        assert!(a.conn.sent.is_empty());
    }

    /// Moving onto a card and off it, and scrolling, re-send; nothing else does.
    #[test]
    fn hover_and_scroll_resend_the_thumbnails() {
        use crate::conn::Sent;
        let (mut a, id) = open_cards(12);
        a.conn.sent.clear();
        let _ = step(&mut a, Message::GroupRowHover(Some(2)), Some(id));
        assert_eq!(cards(&a).0, Some(2), "the card is hot");
        assert_eq!(a.conn.sent.len(), 1, "a hover change is a re-send");
        let _ = step(&mut a, Message::GroupRowHover(Some(2)), Some(id));
        assert_eq!(a.conn.sent.len(), 1, "the same hover is not");
        let _ = step(&mut a, Message::GroupRowHover(None), Some(id));
        assert_eq!(cards(&a).0, None);
        assert_eq!(a.conn.sent.len(), 2);
        let before = a.conn.sent.last().cloned();
        let _ = step(&mut a, Message::GroupScroll(60.0), Some(id));
        assert_eq!(a.conn.sent.len(), 3, "a scroll is a re-send");
        let (Some(Sent::Thumbs(h0, c0)), Some(Sent::Thumbs(h1, c1))) = (before, a.conn.sent.last().cloned())
        else {
            panic!("thumbs")
        };
        assert_eq!(c0, c1, "the clip is the viewport and does not scroll");
        assert_eq!(h0.len(), h1.len());
    }

    /// Every way out takes the thumbnails down: Escape, a click on a window, a
    /// click outside, another drawer, the group falling to one window, the
    /// compositor closing the bar's surface, leaving `de`.
    #[test]
    fn every_dismiss_path_hides_the_thumbnails() {
        use crate::conn::Sent;
        let hidden = |a: &App| last_thumbs(a) == Some(&Sent::HideThumbs);
        // Escape.
        let (mut a, id) = open_cards(3);
        assert!(!hidden(&a));
        let _ = step(&mut a, Message::Dismiss, Some(id));
        assert!(hidden(&a), "Escape");
        assert!(a.group.is_some() || !group_popup(&a));
        // A window picked.
        let (mut a, id) = open_cards(3);
        let _ = step(&mut a, Message::Focus(2), Some(id));
        assert!(hidden(&a), "a card picked");
        // The chip's second click.
        let (mut a, id) = open_cards(3);
        let _ = step(&mut a, Message::GroupOpen(1), Some(id));
        assert!(hidden(&a), "the chip toggled");
        // Another drawer taking over.
        let (mut a, id) = open_cards(3);
        let _ = toggle_drawer(&mut a, id, Drawer::Power, crate::drawer::DrawerKind::Power);
        sync_group(&mut a);
        assert!(hidden(&a), "another drawer");
        // The group down to one window.
        let (mut a, _) = open_cards(3);
        a.snapshot.windows.truncate(1);
        let _ = regroup(&mut a);
        sync_group(&mut a);
        assert!(hidden(&a), "no longer a group");
        // The compositor closing the surface.
        let (mut a, id) = open_cards(3);
        let _ = step(&mut a, Message::Closed(id), None);
        assert!(hidden(&a), "compositor-closed");
        assert!(a.group.is_none(), "the state goes with the bar");
        // Leaving `de`.
        let (mut a, _) = open_cards(3);
        a.mode = crate::model::Mode::Hybrid;
        let _ = apply_mode(&mut a);
        sync_group(&mut a);
        assert!(hidden(&a), "mode left");
    }

    /// The group change: a different count reopens at new slots, so the next
    /// send carries them (the old ones are replaced, not left).
    #[test]
    fn a_changed_group_sends_its_new_slots() {
        use crate::conn::Sent;
        let (mut a, _) = open_cards(3);
        a.snapshot.windows.pop();
        let _ = regroup(&mut a);
        a.group.as_mut().unwrap().frame = Some((0.0, 0.0, 1012.0));
        sync_group(&mut a);
        match last_thumbs(&a) {
            Some(Sent::Thumbs(h, _)) => assert_eq!(h, &[1, 2]),
            other => panic!("{other:?}"),
        }
    }

    /// Window calls recorded under test have no drawn reply, so no card is
    /// known drawn and every one shows its placeholder.
    #[test]
    fn without_a_reply_every_card_is_undrawn() {
        let (a, _) = open_cards(2);
        assert!(a.group.as_ref().unwrap().drawn.is_none());
    }

    /// GroupRowHover marks the card hot and the leave clears it; there is no
    /// hover card for group rows any more (the thumbnails replace it).
    #[test]
    fn a_group_cards_hover_makes_no_preview_card() {
        use crate::conn::Sent;
        let (mut a, id) = open_cards(3);
        a.conn.sent.clear();
        let _ = step(&mut a, Message::GroupRowHover(Some(2)), Some(id));
        let _ = step(&mut a, Message::HoverTick, None);
        assert!(!a
            .conn
            .sent
            .iter()
            .any(|s| matches!(s, Sent::ShowCard(_) | Sent::HideCard)));
    }

    /// MenuMove (Up, Down) and Left and Right step the selection in the grid;
    /// the ends hold.
    #[test]
    fn the_arrows_step_the_selection_through_the_grid() {
        // Five windows: three columns, two rows.
        let (mut a, id) = open_cards(5);
        assert_eq!(a.group.as_ref().unwrap().geom.cols, 3);
        assert_eq!(cards(&a).1, None);
        let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
        assert_eq!(cards(&a).1, Some(1), "Down from nothing is the first card");
        let _ = step(&mut a, Message::CalKey(CalKey::Right), Some(id));
        assert_eq!(cards(&a).1, Some(2));
        let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
        assert_eq!(cards(&a).1, Some(5), "Down holds the column");
        let _ = step(&mut a, Message::MenuMove(id, -1), Some(id));
        assert_eq!(cards(&a).1, Some(2));
        let _ = step(&mut a, Message::CalKey(CalKey::Left), Some(id));
        let _ = step(&mut a, Message::CalKey(CalKey::Left), Some(id));
        let _ = step(&mut a, Message::CalKey(CalKey::Left), Some(id));
        assert_eq!(cards(&a).1, Some(1), "Left holds at the first");
    }

    /// Enter on the keyboard's card does what a click on it does.
    #[test]
    fn enter_activates_the_selected_card() {
        let (mut a, id) = open_cards(3);
        let _ = step(&mut a, Message::CalKey(CalKey::Enter), Some(id));
        assert!(group_popup(&a), "Enter with no card selected does nothing");
        let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
        let _ = step(&mut a, Message::CalKey(CalKey::Right), Some(id));
        assert_eq!(cards(&a).1, Some(2));
        let row = group_row(&a, 2).expect("row");
        assert!(matches!(crate::view::press(&row), Message::Focus(2)));
        let _ = step(&mut a, Message::CalKey(CalKey::Enter), Some(id));
        assert!(!group_popup(&a), "activating a window closes the drawer");
    }

    /// Delete closes the keyboard's card only; the cross and the middle press
    /// close their own.
    #[test]
    fn group_delete_and_group_close_close_the_right_window() {
        use crate::conn::Sent;
        let (mut a, id) = open_cards(3);
        a.conn.sent.clear();
        let _ = step(&mut a, Message::GroupDelete, Some(id));
        assert!(
            !a.conn.sent.iter().any(|s| matches!(s, Sent::Close(_))),
            "no card selected"
        );
        let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
        let _ = step(&mut a, Message::CalKey(CalKey::Right), Some(id));
        let _ = step(&mut a, Message::GroupDelete, Some(id));
        assert!(a.conn.sent.contains(&Sent::Close(2)), "the keyboard's card");
        let _ = step(&mut a, Message::GroupClose(3), Some(id));
        assert!(a.conn.sent.contains(&Sent::Close(3)), "the cross of card 3");
    }

    /// The wiring of a card's targets: middle and the cross close that window,
    /// right asks for its menu at its card, enter says which card.
    #[test]
    fn a_cards_targets_send_what_they_promise() {
        let row = crate::group::Row {
            handle: 9,
            title: "t".into(),
            focused: false,
            minimized: false,
        };
        let m = crate::view::row_messages(&row, 4);
        assert!(matches!(m.middle, Message::GroupClose(9)), "middle-click closes");
        assert!(matches!(m.close, Message::GroupClose(9)));
        assert!(matches!(m.right, Message::GroupMenu(9, 4)));
        assert!(matches!(m.enter, Message::GroupRowHover(Some(9))));
        assert!(matches!(m.press, Message::Focus(9)));
        let away = crate::group::Row {
            minimized: true,
            ..row
        };
        assert!(matches!(
            crate::view::row_messages(&away, 0).press,
            Message::ToggleMinimize(9)
        ));
    }

    /// The keys reach the drawer: Escape, Up, Down, Enter, Delete map to the
    /// messages it answers, when no widget took them first.
    #[test]
    fn the_group_keys_map_to_the_messages_the_drawer_answers() {
        use iced::event::Status;
        use iced::keyboard::{key::Named, Event, Key, Location, Modifiers};
        let id = iced::window::Id::unique();
        let key = |named: Named, status: Status| {
            pointer_event(
                iced::Event::Keyboard(Event::KeyPressed {
                    key: Key::Named(named),
                    modified_key: Key::Named(named),
                    physical_key: iced::keyboard::key::Physical::Unidentified(
                        iced::keyboard::key::NativeCode::Unidentified,
                    ),
                    location: Location::Standard,
                    modifiers: Modifiers::empty(),
                    text: None,
                    repeat: false,
                }),
                status,
                id,
            )
        };
        assert!(matches!(
            key(Named::Escape, Status::Ignored),
            Some(Message::Dismiss)
        ));
        assert!(matches!(
            key(Named::ArrowDown, Status::Ignored),
            Some(Message::MenuMove(_, 1))
        ));
        assert!(matches!(
            key(Named::ArrowUp, Status::Ignored),
            Some(Message::MenuMove(_, -1))
        ));
        assert!(matches!(
            key(Named::ArrowLeft, Status::Ignored),
            Some(Message::CalKey(CalKey::Left))
        ));
        assert!(matches!(
            key(Named::ArrowRight, Status::Ignored),
            Some(Message::CalKey(CalKey::Right))
        ));
        assert!(matches!(
            key(Named::Enter, Status::Ignored),
            Some(Message::CalKey(CalKey::Enter))
        ));
        assert!(matches!(
            key(Named::Delete, Status::Ignored),
            Some(Message::GroupDelete)
        ));
        assert!(
            matches!(
                key(Named::Backspace, Status::Ignored),
                Some(Message::HistoryDelete)
            ),
            "Backspace is the drawer's and never closes a window"
        );
        assert!(
            key(Named::Delete, Status::Captured).is_none(),
            "a key a widget took is not ours"
        );
    }

    /// A long grid scrolls to keep the keyboard's card in view, down and back up.
    #[test]
    fn the_grid_scrolls_to_keep_the_selection_visible() {
        let (mut a, id) = open_cards(12);
        let g = a.group.as_ref().unwrap().geom;
        assert!(g.scrolls);
        let step_to = |a: &mut App, key: crate::gpanel::Nav| {
            let _ = group_move(a, key);
        };
        let _ = id;
        step_to(&mut a, crate::gpanel::Nav::Down); // card 0
        step_to(&mut a, crate::gpanel::Nav::Down); // row 1
        assert_eq!(cards(&a).2, 0.0, "two rows are in view: no scroll");
        step_to(&mut a, crate::gpanel::Nav::Down); // row 2, cut by the peek
        let at2 = cards(&a).2;
        assert!(at2 > 0.0, "row 3 was below the fold and the grid moved");
        assert!(
            (g.card_top(6) + g.card_h - g.view_h - at2).abs() < 0.01,
            "its row sits flush at the bottom of the viewport"
        );
        for _ in 0..4 {
            step_to(&mut a, crate::gpanel::Nav::Up);
        }
        assert_eq!(cards(&a).2, 0.0, "the first row is back in view");
    }

    /// The bell is `de`'s: added before the clock under it, gone elsewhere,
    /// and a reload's order never keeps or loses it.
    #[test]
    fn the_bell_is_a_de_widget() {
        use crate::widgets::WidgetId;
        let mut a = app();
        a.mode = crate::model::Mode::De;
        let _ = apply_mode(&mut a);
        let order = &a.widget_cfg.order;
        let bell = order
            .iter()
            .position(|w| *w == WidgetId::History)
            .expect("the bell");
        assert_eq!(order[bell + 1], WidgetId::Clock);
        let _ = apply_mode(&mut a);
        assert_eq!(
            a.widget_cfg
                .order
                .iter()
                .filter(|w| **w == WidgetId::History)
                .count(),
            1,
            "applying twice adds it once"
        );
        a.mode = crate::model::Mode::Hybrid;
        let _ = apply_mode(&mut a);
        assert!(!a.widget_cfg.order.contains(&WidgetId::History));
        assert!(a.grid.is_none());
    }

    /// The service is told once when the drawer comes up and once when it
    /// goes, however it goes, and never in a preview.
    #[test]
    fn the_service_hears_the_drawer_open_and_close() {
        use crate::services::HistoryCmd;
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        assert!(viewing_change(&mut a).is_none(), "closed: nothing to say");
        let _ = open_drawer(&mut a, id, Drawer::History, true);
        assert!(matches!(viewing_change(&mut a), Some(HistoryCmd::Viewing(true))));
        assert!(viewing_change(&mut a).is_none(), "once, not per message");
        // Switching to another drawer is closing this one.
        let _ = open_drawer(&mut a, id, Drawer::Network, true);
        assert!(matches!(viewing_change(&mut a), Some(HistoryCmd::Viewing(false))));
        let _ = open_drawer(&mut a, id, Drawer::History, true);
        assert!(matches!(viewing_change(&mut a), Some(HistoryCmd::Viewing(true))));
        let _ = step(&mut a, Message::Dismiss, None);
        assert!(matches!(viewing_change(&mut a), Some(HistoryCmd::Viewing(false))));
        // A preview has no service to tell.
        a.preview = Some(Preview::Drawer(Drawer::History));
        let _ = open_drawer(&mut a, id, Drawer::History, true);
        assert!(viewing_change(&mut a).is_none());
    }

    /// A long list and an unfolded history never make the sheet taller than
    /// the reserve a bottom surface is made to hold.
    #[test]
    fn the_notification_drawer_never_outgrows_the_reserve() {
        use crate::history::Report;
        use ec_services::notifications::{HistoryEntry, Urgency};
        let mut a = app();
        let entry = |id: u32| HistoryEntry {
            id,
            app_name: "mail".into(),
            app_icon: String::new(),
            summary: format!("s{id}"),
            body: "one\ntwo\nthree".into(),
            urgency: Urgency::Normal,
            timestamp: 1,
            actions: Vec::new(),
            live: false,
        };
        let _ = step(
            &mut a,
            Message::History(Report::Unread {
                count: 16,
                entries: (13..=16).rev().map(entry).collect(),
                read_total: 40,
            }),
            None,
        );
        a.history.begin_open();
        a.history.set_expanded(true);
        a.history.apply(Report::Read {
            entries: (1..=12).rev().map(entry).collect(),
            total: 40,
            offset: 4,
        });
        a.history.toggle(15);
        let h = crate::view::drawer_height(&a, Drawer::History) as f32;
        assert!(h <= ec_ui::tokens::drawer::RESERVE_H, "{h}");
    }

    /// A drawer with a read history unfolded, taller than the region.
    fn long_history_drawer() -> (App, Id) {
        use crate::drawer::DrawerKind;
        use crate::history::Report;
        use ec_services::notifications::{HistoryEntry, Urgency};
        let entry = |id: u32| HistoryEntry {
            id,
            app_name: "mail".into(),
            app_icon: String::new(),
            summary: format!("s{id}"),
            body: String::new(),
            urgency: Urgency::Normal,
            timestamp: u64::from(id),
            actions: Vec::new(),
            live: false,
        };
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let _ = step(
            &mut a,
            Message::History(Report::Unread {
                count: 4,
                entries: (13..=16).rev().map(entry).collect(),
                read_total: 40,
            }),
            None,
        );
        let _ = open_drawer(&mut a, id, Drawer::History, true);
        assert!(a.bars[&id].drawer.is_open(DrawerKind::History));
        a.history.set_expanded(true);
        a.history.apply(Report::Read {
            entries: (1..=12).rev().map(entry).collect(),
            total: 40,
            offset: 4,
        });
        (a, id)
    }

    /// Down past the visible region keeps the lit row on screen, and Delete
    /// takes only a row that is lit and visible.
    #[test]
    fn down_keeps_the_selection_in_view_and_delete_takes_only_a_visible_row() {
        let (mut a, id) = long_history_drawer();
        for _ in 0..10 {
            let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
            assert!(
                crate::widgets::history::lit_in_view(&a),
                "{:?} at {}",
                a.history.stop(),
                a.history.scroll()
            );
        }
        assert!(a.history.scroll() > 0.0, "the region followed");
        let sel = a.history.selected().expect("a row is lit");
        let _ = step(&mut a, Message::HistoryDelete, Some(id));
        assert!(!a.history.stops().contains(&crate::history::Stop::Row(sel)));
        assert_ne!(a.history.selected(), Some(sel));
        // A selection scrolled out of view is brought back, not deleted.
        a.history.set_scroll(0.0);
        let sel = a.history.selected();
        let before = a.history.stops().len();
        let _ = step(&mut a, Message::HistoryDelete, Some(id));
        assert_eq!(a.history.stops().len(), before);
        assert_eq!(a.history.selected(), sel);
        assert!(a.history.scroll() > 0.0);
    }

    /// Down reaches the controls under the rows, and Enter works them.
    #[test]
    fn down_reaches_the_controls_and_the_way_out() {
        use crate::history::Stop;
        let (mut a, id) = long_history_drawer();
        for _ in 0..200 {
            let _ = step(&mut a, Message::MenuMove(id, 1), Some(id));
        }
        assert_eq!(a.history.stop(), Some(Stop::Foot));
        assert!(crate::widgets::history::lit_in_view(&a));
        let _ = step(&mut a, Message::MenuMove(id, -1), Some(id));
        assert_eq!(a.history.stop(), Some(Stop::More));
    }

    /// Dismiss removes the entry and leaves the drawer out; an action closes it.
    #[test]
    fn dismiss_keeps_the_drawer_out_and_the_quick_view_refills() {
        use crate::history::Report;
        use ec_services::notifications::{HistoryEntry, Urgency};
        let entry = |id: u32| HistoryEntry {
            id,
            app_name: "mail".into(),
            app_icon: String::new(),
            summary: format!("s{id}"),
            body: String::new(),
            urgency: Urgency::Normal,
            timestamp: u64::from(id),
            actions: Vec::new(),
            live: false,
        };
        let mut a = app();
        let id = bar_on(&mut a, "DP-1", 1);
        let max = ec_ui::tokens::history::MAX_ROWS as u32;
        let _ = step(
            &mut a,
            Message::History(Report::Unread {
                count: max + 2,
                entries: (3..max + 3).rev().map(entry).collect(),
                read_total: 0,
            }),
            None,
        );
        let _ = open_drawer(&mut a, id, Drawer::History, true);
        // Opening marked everything read.
        let _ = step(
            &mut a,
            Message::History(Report::Unread {
                count: 0,
                entries: Vec::new(),
                read_total: max + 2,
            }),
            None,
        );
        assert_eq!(a.history.quick_hidden(), 2);
        let _ = step(&mut a, Message::HistoryRemove(max + 2), Some(id));
        assert!(a.bars[&id].drawer.open, "Dismiss does not close the drawer");
        assert!(a.history.needs_backfill());
        let offset = a.history.first_offset();
        let _ = step(
            &mut a,
            Message::History(Report::Read {
                entries: (1..max + 2).rev().map(entry).collect(),
                total: max + 1,
                offset,
            }),
            None,
        );
        assert_eq!(a.history.quick().len(), max as usize);
        assert_eq!(a.history.quick_hidden(), 1);
        let _ = step(&mut a, Message::HistoryAction(1, "x".into()), Some(id));
        assert!(!a.bars[&id].drawer.open, "an action closes it");
    }

    #[test]
    fn history_reports_reach_the_panel_and_clear_empties_it() {
        use crate::history::Report;
        use ec_services::notifications::{HistoryEntry, Mode, Urgency};
        let entry = |id: u32| HistoryEntry {
            id,
            app_name: "mail".into(),
            app_icon: String::new(),
            summary: "s".into(),
            body: String::new(),
            urgency: Urgency::Normal,
            timestamp: u64::from(id),
            actions: Vec::new(),
            live: false,
        };
        let mut a = app();
        let _ = step(
            &mut a,
            Message::History(Report::Unread {
                count: 2,
                entries: vec![entry(2), entry(1)],
                read_total: 0,
            }),
            None,
        );
        assert_eq!(a.history.unread(), 2);
        let _ = step(&mut a, Message::History(Report::Mode(Mode::Quiet)), None);
        assert_eq!(a.history.mode(), Mode::Quiet);
        a.history.begin_open();
        let _ = step(&mut a, Message::HistoryRemove(2), None);
        assert_eq!(a.history.quick().len(), 1);
        let _ = step(&mut a, Message::HistoryClear, None);
        assert!(a.history.quick().is_empty());
        assert_eq!(a.history.unread(), 0);
    }

    /// A point on a bar's surface, in the compositor's global pixels: a top
    /// bar hangs `air.y` below the output's top, a bottom one ends `air.y`
    /// above its bottom, and a second output adds its own origin.
    #[test]
    fn surface_points_become_global_ones() {
        let air = Air {
            x: 10,
            y: 6,
            inner: 4,
        };
        let top = global_point(BarPosition::Top, air, 40.0, (0.0, 0.0, 1080.0), (100.0, 20.0));
        assert_eq!(top, (110.0, 25.0));
        let bottom = global_point(BarPosition::Bottom, air, 40.0, (0.0, 0.0, 1080.0), (100.0, 20.0));
        assert_eq!(bottom, (110.0, 1080.0 - 5.0 - 40.0 + 20.0));
        let second = global_point(BarPosition::Top, air, 40.0, (1920.0, 0.0, 1080.0), (0.0, 0.0));
        assert_eq!(second, (1930.0, 5.0));
    }

    /// The chip's box is what `report_chips` sends, with the output's origin.
    #[test]
    fn a_chip_box_sits_in_the_pill_on_either_edge() {
        let air = Air {
            x: 10,
            y: 6,
            inner: 4,
        };
        let inset = 5.0 + (bar::PILL_H - bar::TASK_H) / 2.0;
        let (x, y, w, h) = chip_box(BarPosition::Top, air, (0.0, 0.0, 1080.0), (50.0, 150.0));
        assert_eq!(
            (x, y, w, h),
            (60.0, f64::from(inset), 100.0, f64::from(bar::TASK_H))
        );
        let (_, y, _, _) = chip_box(BarPosition::Bottom, air, (0.0, 0.0, 1080.0), (50.0, 150.0));
        assert_eq!(y, f64::from(1080.0 - inset - bar::TASK_H));
    }
}

#[cfg(test)]
mod fold_tests {
    use super::tests::{app, bar_on};
    use super::*;
    use crate::conn::{BarConfig, FoldCurve};

    fn cfg(inactive: bool, idle: bool) -> BarConfig {
        BarConfig {
            fold_when_inactive: inactive,
            fold_when_idle: idle,
            fold_style: FoldStyle::Strip,
            fold_curve: FoldCurve::EaseOut,
            fold_duration_ms: 150,
            ..BarConfig::default()
        }
    }

    /// The whole decision table. `Hidden` wins over everything; the two fold
    /// sources are independent and may hold at once.
    #[test]
    fn the_decision_table_is_exhaustive_and_hidden_always_wins() {
        for &here in &[true, false] {
            for &idle in &[true, false] {
                for &fullscreen in &[true, false] {
                    for &w_inactive in &[true, false] {
                        for &w_idle in &[true, false] {
                            let focused = if here { 7 } else { 9 };
                            let got = decide(&cfg(w_inactive, w_idle), 7, focused, fullscreen, idle);
                            let want = if fullscreen && here {
                                FoldTarget::Hidden
                            } else if (w_inactive && !here) || (w_idle && idle) {
                                FoldTarget::Folded
                            } else {
                                FoldTarget::Shown
                            };
                            assert_eq!(
                                got, want,
                                "here={here} idle={idle} fs={fullscreen} \
                                 w_inactive={w_inactive} w_idle={w_idle}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// An unresolved output id never folds, even under a configuration that
    /// would otherwise fold everything.
    #[test]
    fn an_unresolved_output_never_folds() {
        assert_eq!(decide(&cfg(true, true), 0, 9, true, true), FoldTarget::Shown);
    }

    /// A fullscreen window on the *other* output is none of this bar's business.
    #[test]
    fn fullscreen_elsewhere_does_not_hide_this_bar() {
        assert_eq!(decide(&cfg(false, false), 7, 9, true, false), FoldTarget::Shown);
    }

    fn slide_app() -> (App, Bar) {
        let (mut a, mut b) = folding_app();
        a.bar.fold_style = FoldStyle::Slide;
        a.bar.fold_curve = FoldCurve::Spring;
        a.bar.fold_duration_ms = 300;
        a.bar.fold_bounce = 50;
        b.fold.style = FoldStyle::Slide;
        (a, b)
    }

    /// A folded sliding bar is wholly off its edge and reserves nothing, with
    /// the sheet still its full size.
    #[test]
    fn a_slid_bar_leaves_the_screen_and_gives_up_its_zone() {
        let (mut a, mut b) = slide_app();
        a.bar.fold_duration_ms = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, std::time::Instant::now());
        for edge in [BarPosition::Top, BarPosition::Bottom] {
            let g = b.fold.geometry(edge);
            assert_eq!(g.height, ec_ui::tokens::bar::PILL_H as u32);
            assert_eq!(g.zone, -1);
            let margin = if edge == BarPosition::Top {
                g.margin.0
            } else {
                g.margin.2
            };
            assert_eq!(margin, -(g.height as i32));
        }
    }

    /// The unfold bounces past its rest and settles on it; the windows' zone
    /// never passes the shown one.
    #[test]
    fn a_bouncing_unfold_overshoots_the_bar_but_not_the_zone() {
        let (a, mut b) = slide_app();
        let t0 = std::time::Instant::now();
        let shown = b.fold.geometry(BarPosition::Top);
        b.fold.target = FoldTarget::Folded;
        b.fold.height = 0;
        b.fold.to_h = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Shown, t0);
        let mut deepest = 0;
        for n in 1..=20 {
            advance(&a.bar, &mut b.fold, t0 + std::time::Duration::from_millis(n * 16));
            let g = b.fold.geometry(BarPosition::Top);
            deepest = deepest.max(g.margin.0);
            assert!(g.zone + g.margin.0 <= shown.zone + shown.margin.0, "{g:?}");
        }
        assert!(deepest > shown.margin.0, "it never overshot: {deepest}");
        assert!(b.fold.pill());
        assert_eq!(b.fold.geometry(BarPosition::Top), shown);
    }

    #[test]
    fn no_bounce_no_overshoot() {
        let (mut a, mut b) = slide_app();
        a.bar.fold_bounce = 0;
        let t0 = std::time::Instant::now();
        b.fold.target = FoldTarget::Folded;
        b.fold.height = 0;
        b.fold.to_h = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Shown, t0);
        for n in 1..=20 {
            advance(&a.bar, &mut b.fold, t0 + std::time::Duration::from_millis(n * 16));
            assert!(b.fold.height <= b.fold.air.shown_height());
        }
    }

    /// Both styles read the same decision; a style change lands a folded bar
    /// on the other style's rest at once.
    #[test]
    fn a_restyle_lands_on_the_new_rest() {
        let (mut a, mut b) = slide_app();
        a.bar.fold_duration_ms = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, std::time::Instant::now());
        a.bar.fold_style = FoldStyle::Strip;
        b.fold.restyle(&a.bar);
        assert_eq!(b.fold.sheet_height(), a.bar.fold_height);
        a.bar.fold_style = FoldStyle::Slide;
        b.fold.restyle(&a.bar);
        assert_eq!(b.fold.height, 0);
    }

    fn folding_app() -> (App, Bar) {
        let mut a = App::new();
        a.bar = cfg(true, false);
        a.focused_output = 7;
        let b = Bar::new(Id::unique(), "DP-1".into(), 7, ec_ui::motion::Motion::DEFAULT);
        (a, b)
    }

    /// Hysteresis: a fold that reverses inside the grace window commits nothing.
    #[test]
    fn a_fold_that_reverses_inside_the_grace_window_never_happens() {
        let (mut a, mut b) = folding_app();
        a.focused_output = 9;
        let _ = fold(&a, &mut b);
        assert_eq!(b.fold.target, FoldTarget::Shown, "fold is only pending");
        assert!(b.fold.pending.is_some());

        a.focused_output = 7;
        let _ = fold(&a, &mut b);
        assert_eq!(b.fold.target, FoldTarget::Shown);
        assert!(b.fold.pending.is_none(), "the pending fold is dropped");
        assert_eq!(b.fold.height, crate::HEIGHT, "the height never moved");
    }

    /// The other direction has no grace at all: the human is already reaching
    /// for the bar.
    #[test]
    fn unfolding_is_immediate() {
        let (mut a, mut b) = folding_app();
        a.bar.fold_duration_ms = 0;
        a.focused_output = 9;
        let then = std::time::Instant::now() - FOLD_GRACE * 2;
        b.fold.pending = Some((FoldTarget::Folded, then));
        let _ = fold(&a, &mut b);
        assert_eq!(b.fold.target, FoldTarget::Folded);

        a.focused_output = 7;
        let _ = fold(&a, &mut b);
        assert_eq!(b.fold.target, FoldTarget::Shown);
        assert_eq!(b.fold.height, crate::HEIGHT);
    }

    /// Each bar folds for its own output: the focused one stays, the other
    /// folds, from one shared output event.
    #[test]
    fn each_bar_folds_for_its_own_output() {
        let (mut a, _) = folding_app();
        a.bar.fold_duration_ms = 0;
        let here = crate::app::tests::bar_on(&mut a, "DP-1", 7);
        let there = crate::app::tests::bar_on(&mut a, "DP-2", 9);
        let then = std::time::Instant::now() - FOLD_GRACE * 2;
        a.bars.get_mut(&there).unwrap().fold.pending = Some((FoldTarget::Folded, then));
        let _ = each_bar(&mut a, fold);
        assert_eq!(a.bars[&here].fold.target, FoldTarget::Shown);
        assert_eq!(a.bars[&there].fold.target, FoldTarget::Folded);
    }

    /// The slide is monotonic and lands exactly on `to_h` — never one pixel
    /// short, which would leave a permanent sliver of exclusive zone.
    #[test]
    fn the_slide_is_monotonic_and_lands_exactly() {
        for curve in [
            FoldCurve::Linear,
            FoldCurve::EaseIn,
            FoldCurve::EaseOut,
            FoldCurve::EaseInOut,
        ] {
            let (mut a, mut b) = folding_app();
            a.bar.fold_curve = curve;
            let started = std::time::Instant::now();
            commit(&a.bar, &mut b.fold, FoldTarget::Folded, started);
            assert!(b.fold.animating(), "{curve:?} animates");

            let mut last = b.fold.height;
            for step in 1..=10u32 {
                advance(
                    &a.bar,
                    &mut b.fold,
                    started + std::time::Duration::from_millis(step as u64 * 15),
                );
                assert!(b.fold.height <= last, "{curve:?} step {step} went back up");
                last = b.fold.height;
            }
            assert_eq!(b.fold.height, b.fold.to_h, "{curve:?} lands on to_h");
            assert!(!b.fold.animating(), "{curve:?} settles");
        }
    }

    /// A reversal mid-slide is continuous: no height jump at the turn, no
    /// velocity kink, no frame that leaps, and it lands exactly on the shown
    /// height with the clock stopped.
    #[test]
    fn a_reversed_fold_turns_without_a_jump() {
        let (mut a, mut b) = folding_app();
        a.bar.fold_duration_ms = 200;
        let t0 = std::time::Instant::now();
        let ms = |n: u64| t0 + std::time::Duration::from_millis(n);
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, t0);
        for n in (8..=80).step_by(8) {
            advance(&a.bar, &mut b.fold, ms(n));
        }
        let mid = b.fold.height;
        assert!(
            mid < crate::HEIGHT && mid > a.bar.fold_height,
            "mid-slide at {mid}"
        );
        let (at, speed) = slide_at(&a.bar, &b.fold, ms(80));
        assert!(speed < 0.0, "folding moves down");

        commit(&a.bar, &mut b.fold, FoldTarget::Shown, ms(80));
        let (at2, speed2) = slide_at(&a.bar, &b.fold, ms(80));
        assert!((at2 - at).abs() < 0.01, "no jump at the turn: {at} -> {at2}");
        assert!(
            (speed2 - speed).abs() < 1.0,
            "no velocity kink: {speed} -> {speed2}"
        );

        let mut prev = b.fold.height;
        let mut steps = Vec::new();
        for n in (88..=1000).step_by(8) {
            advance(&a.bar, &mut b.fold, ms(n));
            steps.push(b.fold.height as i32 - prev as i32);
            prev = b.fold.height;
        }
        let max_step = steps.iter().map(|d| d.abs()).max().unwrap_or(0);
        assert!(max_step <= 4, "no frame leaps: {steps:?}");
        assert_eq!(b.fold.height, crate::HEIGHT, "lands exactly");
        assert!(!b.fold.animating(), "and the clock stops");
    }

    /// Zero duration means snap: no animation frames, no tick subscription.
    #[test]
    fn a_zero_duration_snaps() {
        let (mut a, mut b) = folding_app();
        a.bar.fold_duration_ms = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, std::time::Instant::now());
        advance(&a.bar, &mut b.fold, std::time::Instant::now());
        assert_eq!(b.fold.sheet_height(), a.bar.fold_height);
        assert!(!b.fold.animating());
    }

    /// The pill fills its surface and the float gap is margin; the zone is
    /// the pill alone, so the strip a tiled window avoids is the pill plus
    /// the edge air (the compositor adds the anchored edge's margin, then
    /// its own `gaps-in`). A folded strip floats in the same air.
    #[test]
    fn the_gap_is_margin_and_the_zone_is_the_pill() {
        let shown = FoldState::default();
        let g = shown.geometry(BarPosition::Top);
        assert_eq!(g.height, bar::PILL_H as u32);
        assert_eq!(
            g.margin,
            (
                (bar::MARGIN_Y - bar::RAISE) as i32,
                bar::MARGIN_X as i32,
                0,
                bar::MARGIN_X as i32
            )
        );
        assert_eq!(g.zone, bar::PILL_H as i32);
        assert_eq!(g.zone + g.margin.0, crate::HEIGHT as i32);
        let g = shown.geometry(BarPosition::Bottom);
        assert_eq!(g.margin.0, 0);
        assert_eq!(g.zone + g.margin.2, crate::HEIGHT as i32);

        // The air follows the compositor's outer gap, and the unfold lands
        // on exactly the strip the settled pill reserves.
        let air = Air {
            x: 7,
            y: 12,
            inner: 12,
        };
        let g = FoldState::with_air(air).geometry(BarPosition::Top);
        assert_eq!(g.margin, (11, 7, 0, 7));
        assert_eq!(g.zone, bar::PILL_H as i32);
        // Pill → window takes `gaps-in-vertical` in place of the tiling
        // area's `gaps-out-vertical` inset.
        let tight = Air { x: 7, y: 9, inner: 6 };
        let t = FoldState::with_air(tight).geometry(BarPosition::Top);
        assert_eq!(
            t.margin.0 + t.zone + tight.y,
            9 + bar::PILL_H as i32 + 6 - bar::RAISE as i32
        );
        assert_eq!(
            target_height(&BarConfig::default(), FoldTarget::Shown, air),
            air.shown_height()
        );
        let mut moved = FoldState::default();
        moved.set_air(air);
        assert!(
            moved.pill(),
            "a shown bar at rest stays a pill across a gap change"
        );
        assert_eq!(moved.geometry(BarPosition::Top), g);

        let (mut a, mut b) = folding_app();
        a.bar.fold_duration_ms = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, std::time::Instant::now());
        advance(&a.bar, &mut b.fold, std::time::Instant::now());
        let g = b.fold.geometry(BarPosition::Top);
        assert_eq!(g.height, a.bar.fold_height);
        assert_eq!(g.zone, a.bar.fold_height as i32);
        assert_eq!((g.margin.0, g.margin.2), ((bar::MARGIN_Y - bar::RAISE) as i32, 0));
    }

    /// The fold is one capsule shrinking in place: every frame of the slide
    /// keeps the pill's air, so the sheet never jumps to the screen edge
    /// where the pill gives way to the strip, and the strip plus its air is
    /// exactly the height the slide is at.
    #[test]
    fn the_fold_slides_in_place_without_a_jump() {
        let (mut a, mut b) = folding_app();
        a.bar.fold_duration_ms = 200;
        let t0 = std::time::Instant::now();
        let first = b.fold.geometry(BarPosition::Top);
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, t0);
        assert_eq!(
            b.fold.geometry(BarPosition::Top),
            first,
            "committing a fold moves nothing"
        );
        for n in (8..=400).step_by(8) {
            advance(&a.bar, &mut b.fold, t0 + std::time::Duration::from_millis(n));
            let g = b.fold.geometry(BarPosition::Top);
            assert_eq!(g.margin, first.margin, "the air holds at {n} ms");
            assert_eq!(g.height + g.margin.0 as u32, b.fold.height);
        }
        assert_eq!(b.fold.sheet_height(), a.bar.fold_height);
    }

    /// A gap change reaches a folded strip too: it floats in the new air at
    /// the same height.
    #[test]
    fn a_folded_strip_follows_the_air() {
        let (mut a, mut b) = folding_app();
        a.bar.fold_duration_ms = 0;
        commit(&a.bar, &mut b.fold, FoldTarget::Folded, std::time::Instant::now());
        b.fold.set_air(Air {
            x: 3,
            y: 12,
            inner: 12,
        });
        let g = b.fold.geometry(BarPosition::Bottom);
        assert_eq!(g.height, a.bar.fold_height);
        assert_eq!(g.margin, (0, 3, 11, 3));
    }

    /// `Hidden` gives the zone up entirely; `Folded` keeps its sliver.
    #[test]
    fn hidden_surrenders_the_exclusive_zone() {
        let bar = BarConfig {
            fold_style: FoldStyle::Strip,
            ..BarConfig::default()
        };
        assert_eq!(
            target_height(&bar, FoldTarget::Hidden, Air::default()),
            HIDDEN_HEIGHT
        );
        assert_eq!(
            target_height(&bar, FoldTarget::Folded, Air::default()),
            bar.fold_height + (bar::MARGIN_Y - bar::RAISE) as u32
        );
        assert_eq!(
            target_height(&bar, FoldTarget::Shown, Air::default()),
            crate::HEIGHT
        );
    }

    /// Every bar keeps its own cache: a second bar sends its own first
    /// region, whatever the first bar already sent.
    #[test]
    fn a_second_bar_sends_its_own_first_region() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let first = bar_on(&mut a, "DP-1", 0);
        let second = bar_on(&mut a, "HDMI-A-1", 1);
        for id in [first, second] {
            a.bars.get_mut(&id).unwrap().menu.open = true;
        }
        let t1 = with_bar(&mut a, first, sync_region).unwrap();
        assert_eq!(t1.units(), 1);
        assert!(a.bars[&second].menu.region.is_none());
        let t2 = with_bar(&mut a, second, sync_region).unwrap();
        assert_eq!(t2.units(), 1);
        assert!(a.bars[&second].menu.region.as_ref().unwrap().len() >= 2);
    }

    /// A top bar's surface never changes size, so its region follows the
    /// visible panel: one send per step, the panel's box ending at the sheet
    /// plus the extent.
    #[test]
    fn a_top_bar_region_follows_the_extent_through_the_slide() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let id = bar_on(&mut a, "DP-1", 0);
        a.bars.get_mut(&id).unwrap().menu.open = true;
        let t = with_bar(&mut a, id, sync_region).unwrap();
        assert_eq!(t.units(), 1);
        let sheet = bar::PILL_H as u32;
        for v in [0.2, 0.5, 0.9, 1.0] {
            a.bars.get_mut(&id).unwrap().menu.reveal.snap(v);
            let t = with_bar(&mut a, id, sync_region).unwrap();
            assert_eq!(t.units(), 1, "reveal={v}");
            let extent = a.bars[&id].menu.extent(a.show_key_hints);
            let panel = a.bars[&id].menu.region.as_ref().unwrap()[0];
            assert_eq!(panel.3, (sheet + extent) as i32, "reveal={v}");
        }
    }

    /// A bottom bar never re-asks its size, whatever the menu, a drawer or
    /// the fold do: the compositor draws a stale buffer from the top of a
    /// resized bottom-anchored surface, so any resize wobbles the pill. The
    /// sheet follows by region instead, one send per step, opening and
    /// closing.
    #[test]
    fn a_bottom_bar_holds_its_size_and_moves_its_region_through_the_menu_slide() {
        let mut a = app();
        a.edge = BarPosition::Bottom;
        a.bar.launcher = LauncherStyle::Menu;
        let id = bar_on(&mut a, "DP-1", 0);
        let steady = surface_h(&a, &a.bars[&id]);
        assert!(steady > bar::PILL_H as u32, "room for the panel");
        // The closed bar already has its region: the surface is taller than
        // its pill.
        let t = with_bar(&mut a, id, sync_region).unwrap();
        assert_eq!(t.units(), 1);
        for v in [0.1, 0.4, 0.8, 1.0, 0.6, 0.2, 0.0] {
            a.bars.get_mut(&id).unwrap().menu.reveal.snap(v);
            assert_eq!(surface_h(&a, &a.bars[&id]), steady, "reveal={v}");
            let extent = a.bars[&id].menu.extent(a.show_key_hints);
            let t = with_bar(&mut a, id, sync_region).unwrap();
            assert_eq!(t.units(), 1, "reveal={v}");
            let want = crate::menu::region_bottom(a.bar_radius, steady, bar::PILL_H as u32, extent);
            assert_eq!(a.bars[&id].menu.region.as_ref(), Some(&want));
        }
        // And a fold step moves the region, not the size.
        let b = a.bars.get_mut(&id).unwrap();
        b.fold.style = FoldStyle::Strip;
        b.fold.target = FoldTarget::Folded;
        b.fold.height = 12;
        assert_eq!(surface_h(&a, &a.bars[&id]), steady);
    }

    /// A drawer sliding on a bottom bar moves the region from the far edge
    /// and leaves the surface alone.
    #[test]
    fn a_bottom_bar_holds_its_size_through_a_drawer_slide() {
        let mut a = app();
        a.edge = BarPosition::Bottom;
        let id = bar_on(&mut a, "DP-1", 0);
        let steady = surface_h(&a, &a.bars[&id]);
        let now = Instant::now();
        let full = drawer_full(&a, crate::drawer::DrawerKind::Wifi) as f32;
        a.bars
            .get_mut(&id)
            .unwrap()
            .drawer
            .open(crate::drawer::DrawerKind::Wifi, 300.0, full, now);
        for frac in [0.2, 0.5, 1.0, 0.5, 0.2] {
            a.bars.get_mut(&id).unwrap().drawer.reveal.snap(full * frac);
            assert_eq!(surface_h(&a, &a.bars[&id]), steady, "frac={frac}");
            let t = with_bar(&mut a, id, sync_region).unwrap();
            assert_eq!(t.units(), 1, "frac={frac}");
            let b = &a.bars[&id];
            let pill = b
                .drawer
                .region
                .as_ref()
                .unwrap()
                .iter()
                .find(|r| r.2 == crate::menu::BIG)
                .unwrap();
            assert_eq!(pill.1 + pill.3, steady as i32, "the pill stays on the far edge");
        }
    }

    /// A top bar holds its size like a bottom bar, whatever the menu does:
    /// the surface is asked for once, and the region follows the slide from
    /// the top edge.
    #[test]
    fn a_top_bar_holds_its_size_and_moves_its_region_through_the_menu_slide() {
        let mut a = app();
        a.edge = BarPosition::Top;
        a.bar.launcher = LauncherStyle::Menu;
        let id = bar_on(&mut a, "DP-1", 0);
        let steady = surface_h(&a, &a.bars[&id]);
        assert!(steady > bar::PILL_H as u32, "room for the panel");
        // The closed bar already has its region: the surface is taller than
        // its pill.
        let t = with_bar(&mut a, id, sync_region).unwrap();
        assert_eq!(t.units(), 1);
        let now = Instant::now();
        let rows = a.launcher_menu;
        a.bars
            .get_mut(&id)
            .unwrap()
            .menu
            .open(Vec::new(), None, rows, now);
        assert_eq!(surface_h(&a, &a.bars[&id]), steady, "opening does not resize");
        for v in [0.1, 0.4, 0.8, 1.0, 0.6, 0.2, 0.0] {
            a.bars.get_mut(&id).unwrap().menu.reveal.snap(v);
            assert_eq!(surface_h(&a, &a.bars[&id]), steady, "reveal={v}");
            let extent = a.bars[&id].menu.extent(a.show_key_hints);
            let t = with_bar(&mut a, id, sync_region).unwrap();
            assert_eq!(t.units(), 1, "reveal={v}");
            let want = crate::menu::region_top(a.bar_radius, steady, bar::PILL_H as u32, extent);
            assert_eq!(a.bars[&id].menu.region.as_ref(), Some(&want));
        }
        // And a fold step moves the region, not the size.
        let b = a.bars.get_mut(&id).unwrap();
        b.fold.style = FoldStyle::Strip;
        b.fold.target = FoldTarget::Folded;
        b.fold.height = 12;
        assert_eq!(surface_h(&a, &a.bars[&id]), steady);
    }

    /// A drawer on a top bar: no size ask while it opens, slides or closes
    /// (the surface was asked for once, at its reserve), the input region
    /// following the extent from the top edge.
    #[test]
    fn a_top_drawer_never_resizes_the_surface_and_the_region_follows_the_extent() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let id = bar_on(&mut a, "DP-1", 0);
        a.bars.get_mut(&id).unwrap().mapped = true;
        let rest = surface_h(&a, &a.bars[&id]);
        assert_eq!(a.bars[&id].asked_h, rest, "asked once, at open_bar");
        let now = Instant::now();
        let full = drawer_full(&a, crate::drawer::DrawerKind::Wifi);
        a.bars
            .get_mut(&id)
            .unwrap()
            .drawer
            .open(crate::drawer::DrawerKind::Wifi, 300.0, full as f32, now);
        for frac in [0.2, 0.6, 1.0, 0.6, 0.2] {
            a.bars
                .get_mut(&id)
                .unwrap()
                .drawer
                .reveal
                .snap(full as f32 * frac);
            let t = with_bar(&mut a, id, size_and_region).unwrap();
            assert_eq!(t.units(), 1, "frac={frac}: the region only, no resize");
            assert_eq!(a.bars[&id].asked_h, rest, "frac={frac}");
            let extent = drawer_extent(&a, &a.bars[&id]);
            let b = &a.bars[&id];
            let boxes = b.drawer.region.as_ref().unwrap();
            let panel = boxes[0];
            assert_eq!(panel.1, 0, "the panel hangs from the top edge");
            assert_eq!(panel.3, (bar::PILL_H as u32 + extent) as i32, "frac={frac}");
            let pill = boxes.iter().find(|r| r.2 == crate::menu::BIG).unwrap();
            assert_eq!(
                (pill.1, pill.3),
                (0, bar::PILL_H as i32),
                "the pill stays on the top edge"
            );
        }
        let b = a.bars.get_mut(&id).unwrap();
        b.drawer.close(now);
        b.drawer.reveal.snap(0.0);
        let t = with_bar(&mut a, id, size_and_region).unwrap();
        assert_eq!(t.units(), 1, "settled shut: the region only");
        assert_eq!(a.bars[&id].asked_h, rest);
        let t = with_bar(&mut a, id, size_and_region).unwrap();
        assert_eq!(t.units(), 0, "nothing left to say");
    }

    /// All of a bar's panel motions snapping, as with
    /// `animations.bar-layout.duration-ms 0`.
    fn snapping(a: &mut App, id: Id) {
        let b = a.bars.get_mut(&id).unwrap();
        b.mapped = true;
        let m = ec_ui::motion::Motion::SNAP;
        b.menu.reveal.set_motion(m);
        b.menu.fold.set_motion(m);
        b.drawer.reveal.set_motion(m);
    }

    /// With a snapping motion a close lands inside its own message and no
    /// frame follows, so the settle step after the message must put the
    /// surface back to its rest height and the region on the bare pill:
    /// otherwise a full-height ghost panel keeps the last region and eats
    /// clicks.
    #[test]
    fn a_drawer_closed_under_snap_returns_the_surface_and_region_to_rest() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let id = bar_on(&mut a, "DP-1", 0);
        snapping(&mut a, id);
        let rest = surface_h(&a, &a.bars[&id]);
        let full = drawer_full(&a, crate::drawer::DrawerKind::Wifi);
        let now = Instant::now();
        a.bars
            .get_mut(&id)
            .unwrap()
            .drawer
            .open(crate::drawer::DrawerKind::Wifi, 300.0, full as f32, now);
        let _ = settle_panels(&mut a);
        assert_eq!(a.bars[&id].asked_h, rest, "out: the surface did not move");
        let _ = step(&mut a, Message::Dismiss, None);
        assert!(!a.bars[&id].drawer.reveal.animating(), "nothing left to clock");
        let _ = settle_panels(&mut a);
        let b = &a.bars[&id];
        assert_eq!(b.asked_h, rest, "the surface is back at rest");
        let sheet = b.fold.geometry(a.edge).height;
        // The drawer still owns the region's dedupe until the menu takes it.
        assert_eq!(
            b.drawer.region.as_deref(),
            Some(&crate::menu::region_top(a.bar_radius, rest, sheet, 0)[..]),
            "the region is the bare pill"
        );
    }

    #[test]
    fn the_start_menu_closed_under_snap_returns_the_surface_and_region_to_rest() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let id = bar_on(&mut a, "DP-1", 0);
        snapping(&mut a, id);
        let rest = surface_h(&a, &a.bars[&id]);
        let rows = a.launcher_menu;
        a.bars
            .get_mut(&id)
            .unwrap()
            .menu
            .open(Vec::new(), None, rows, Instant::now());
        let _ = settle_panels(&mut a);
        assert_eq!(a.bars[&id].asked_h, rest, "out: the surface did not move");
        let _ = step(&mut a, Message::Dismiss, None);
        let _ = settle_panels(&mut a);
        let b = &a.bars[&id];
        assert_eq!(b.asked_h, rest);
        let sheet = b.fold.geometry(a.edge).height;
        assert_eq!(
            b.menu.region.as_deref(),
            Some(&crate::menu::region_top(a.bar_radius, rest, sheet, 0)[..])
        );
    }

    /// The "Starting..." strip folds the panel into the pill; closing it has
    /// nothing to animate under snap.
    #[test]
    fn a_starting_strip_closed_under_snap_returns_the_surface_to_rest() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let id = bar_on(&mut a, "DP-1", 1);
        snapping(&mut a, id);
        let rest = surface_h(&a, &a.bars[&id]);
        crate::app::tests::menu_with_entry(&mut a, id);
        let _ = step(&mut a, Message::MenuActivate, Some(id));
        let _ = settle_panels(&mut a);
        assert!(a.bars[&id].menu.starting.is_some());
        let _ = step(&mut a, Message::Dismiss, None);
        let _ = settle_panels(&mut a);
        let b = &a.bars[&id];
        assert!(!b.menu.showing());
        assert_eq!(b.asked_h, rest, "the surface is back at rest");
        let sheet = b.fold.geometry(a.edge).height;
        assert_eq!(
            b.menu.region.as_deref(),
            Some(&crate::menu::region_top(a.bar_radius, rest, sheet, 0)[..])
        );
    }

    /// A top bar's surface is taller than its pill, so even one whose panels
    /// have never been out sends its region once: the sheet and the dot.
    #[test]
    fn a_top_bar_that_never_opened_a_panel_sends_its_closed_region_once() {
        let mut a = app();
        a.edge = BarPosition::Top;
        let id = bar_on(&mut a, "DP-1", 0);
        let t = with_bar(&mut a, id, sync_region).unwrap();
        assert_eq!(t.units(), 1);
        let t = with_bar(&mut a, id, sync_region).unwrap();
        assert_eq!(t.units(), 0);
    }
}
