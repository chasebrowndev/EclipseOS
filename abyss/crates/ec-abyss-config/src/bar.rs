// SPDX-License-Identifier: AGPL-3.0-only
//! `bar`, `launcher`, `ui` and `settings` blocks: the taskbar, its widgets and
//! the launcher (COMP-13 §1.1).

use super::*;

/// `bar { ... }` (COMP-13 §1.1). The compositor does not draw the taskbar; it
/// owns the setting so one config file describes the whole desktop and the
/// bar reads it back over the control socket.
#[derive(Debug, Clone)]
pub struct Bar {
    /// Fold the taskbar on outputs the pointer is not on.
    pub fold_when_inactive: bool,
    /// `"slide"` moves a folded taskbar fully off the screen; `"strip"`
    /// shrinks it to a thin line.
    pub fold_style: String,
    /// Height in logical px of the `strip` style's line.
    pub fold_height: u32,
    /// Corner radius in logical px for the taskbar's own blur backdrop. The
    /// bar draws a pill at a different radius than every other pane's glass
    /// content, so it gets its own key instead of sharing `decoration.rounding`.
    pub rounding: u32,
    /// Also fold once the session has been idle for [`Self::idle_seconds`].
    /// Independent of [`Self::fold_when_inactive`]: both may hold at once, and
    /// either one folds.
    pub fold_when_idle: bool,
    /// Seconds without any human input that count as idle, for the bar alone.
    /// The `idle` block's own timeouts are unrelated and far longer.
    pub idle_seconds: u32,
    /// How long the fold slide takes. Height and exclusive zone animate together
    /// so tiled windows reflow with the bar; zero snaps.
    pub fold_duration_ms: u32,
    /// Easing for that slide, one of `BAR_FOLD_CURVES`.
    pub fold_curve: String,
    /// How far the `spring` curve overshoots, 0 (none) to 100.
    pub fold_bounce: u32,
    /// Which edge of every output the bar is anchored to. The layer surface's
    /// anchor is chosen once, at surface creation (COMP-13 §1.1's `restart`
    /// reload class), so a running bar keeps its old edge until relaunched.
    pub position: BarPosition,
    /// `tray { ... }`: which applets and StatusNotifierItems the bar shows.
    pub tray: BarTray,
    /// `pinned-apps`: desktop-entry ids (the `.desktop` basename, no suffix)
    /// pinned to the taskbar, in bar order (ADR 0074). Empty pins nothing.
    pub pinned_apps: Vec<String>,
    /// `clock { ... }`: how the bar's clock cell formats time and date.
    pub clock: BarClock,
    /// Where the bar's popups open: under the cell that was clicked, or at
    /// the pointer.
    pub popup_anchor: BarPopupAnchor,
    /// `eye`: whether the taskbar draws its status eye on the eclipse mark.
    /// Stored only; the taskbar sources the eye's state itself (ADR 0055).
    pub eye: bool,
    /// `widgets { ... }`: which widgets the bar draws, in what order (ADR 0065).
    pub widgets: BarWidgets,
    /// `motion { ... }`: how the bar's chips and widgets animate.
    pub motion: BarMotion,
    /// `widget "<name>" { ... }` blocks, in file order; a later block with
    /// the same name replaces the earlier one in place.
    pub custom_widgets: Vec<CustomWidget>,
    /// `action "<id>" { … }` blocks, in file order; a later block with the
    /// same id replaces the earlier one in place. Read them through
    /// [`QuickAction::runnable`], never by `target` alone: an `exec` is not
    /// runnable without the owner's approval (ADR 0067).
    pub quick_actions: Vec<QuickAction>,
}

/// `bar { action "<id>" { label "…"; icon "…"; exec "…" | app "…"; } }`: a
/// one-tap button on the taskbar. The compositor does not run these; the bar
/// does, as the human, through the same approval rule as command widgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickAction {
    /// `[A-Za-z0-9_-]`, at most [`schema::QUICK_ACTION_ID_MAX`] characters.
    /// Also the approval name's suffix: `action:<id>`.
    pub id: String,
    pub label: String,
    /// A freedesktop icon name, never a path. `None` draws the default glyph.
    pub icon: Option<String>,
    pub target: QuickActionTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickActionTarget {
    /// Argv, run with no shell. Needs the owner's approval (ADR 0067).
    Exec(Vec<String>),
    /// A desktop-entry id, launched the way the launcher launches one. Not a
    /// command in the config, so it needs no approval.
    App(String),
}

impl QuickAction {
    /// The approval name an `exec` quick action is recorded under.
    pub fn approval_name(&self) -> String {
        format!("action:{}", self.id)
    }

    /// Whether the bar may run this now. An `app` always may. An `exec` only
    /// when the owner's recorded approval under [`Self::approval_name`] is the
    /// hash of exactly this argv. Fail-closed: no entry, or a different
    /// command, is `false`.
    pub fn runnable(&self, approvals: &approvals::Approvals) -> bool {
        match &self.target {
            QuickActionTarget::App(_) => true,
            QuickActionTarget::Exec(argv) => {
                approvals.get(&self.approval_name()) == Some(widget_hash::quick_action_hash(argv))
            }
        }
    }
}

/// `bar { clock { week-start "auto" | "monday" | "sunday" } }`: the first
/// column of the calendar drawer's month grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BarWeekStart {
    /// The locale's own first weekday.
    #[default]
    Auto,
    Monday,
    Sunday,
}

/// `bar { clock { hour-12 …; date-mdy …; week-start …; week-numbers … } }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarClock {
    /// 12-hour clock with AM/PM; false is 24-hour.
    pub hour_12: bool,
    /// Month/day/year date order; false is day/month/year.
    pub date_mdy: bool,
    /// First weekday of the calendar drawer's grid.
    pub week_start: BarWeekStart,
    /// ISO week numbers down the calendar drawer's left edge.
    pub week_numbers: bool,
}

impl Default for BarClock {
    fn default() -> Self {
        Self {
            hour_12: true,
            date_mdy: true,
            week_start: BarWeekStart::Auto,
            week_numbers: false,
        }
    }
}

/// `bar { popup-anchor "cell" | "pointer" }`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BarPopupAnchor {
    #[default]
    Cell,
    Pointer,
}

/// `launcher { style "centered" | "menu" }`. The deprecated
/// `bar { launcher-style … }` still sets it (see `apply_bar`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LauncherStyle {
    #[default]
    Centered,
    Menu,
}

impl LauncherStyle {
    /// The KDL spelling.
    pub fn name(self) -> &'static str {
        match self {
            LauncherStyle::Centered => "centered",
            LauncherStyle::Menu => "menu",
        }
    }
}

/// `launcher { centered { anchor … } }`: where the centred launcher sits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LauncherAnchor {
    #[default]
    Center,
    Top,
    Bottom,
}

impl LauncherAnchor {
    /// The KDL spelling, one of [`schema::LAUNCHER_ANCHORS`].
    pub fn name(self) -> &'static str {
        match self {
            LauncherAnchor::Center => "center",
            LauncherAnchor::Top => "top",
            LauncherAnchor::Bottom => "bottom",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "center" => Some(LauncherAnchor::Center),
            "top" => Some(LauncherAnchor::Top),
            "bottom" => Some(LauncherAnchor::Bottom),
            _ => None,
        }
    }
}

/// `launcher { … }` (COMP-13). The compositor stores these; the
/// launcher (`ec-launcher`) and the taskbar's start menu read them over
/// `get_config`. The two `bind` chords are the exception: abyss turns them
/// into key bindings itself (`defaults_with_launcher`).
#[derive(Debug, Clone, Default)]
pub struct Launcher {
    /// What Super+R and the eclipse button open.
    pub style: LauncherStyle,
    /// `centered { … }`: the standalone sheet.
    pub centered: LauncherCentered,
    /// `menu { … }`: the taskbar's start menu.
    pub menu: LauncherMenu,
    /// `search { … }`: what both launchers index and match.
    pub search: LauncherSearch,
    /// `bind { open …; run … }`: the chords that start the launcher.
    pub bind: LauncherBinds,
}

/// `launcher { centered { width …; max-rows …; anchor … } }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LauncherCentered {
    /// Logical px.
    pub width: u32,
    pub max_rows: u32,
    pub anchor: LauncherAnchor,
}

impl Default for LauncherCentered {
    fn default() -> Self {
        Self {
            width: 540,
            max_rows: 6,
            anchor: LauncherAnchor::Center,
        }
    }
}

/// `launcher { menu { max-rows … } }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LauncherMenu {
    pub max_rows: u32,
}

impl Default for LauncherMenu {
    fn default() -> Self {
        Self { max_rows: 8 }
    }
}

/// `launcher { search { … } }`, shared by both launcher styles: both search
/// through `ec_services::apps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LauncherSearch {
    /// Offer executables on `$PATH` as well as desktop entries.
    pub path_binaries: bool,
    /// List `Terminal=true` entries. Only takes effect with
    /// `misc.terminal-command` set; without a terminal they are always left out.
    pub terminal_apps: bool,
    /// Match the query against an entry's `Comment` too.
    pub match_descriptions: bool,
    /// Rank applications the human launches often first, and remember
    /// launches (a count and a time per desktop id, never the query).
    pub frecency: bool,
}

impl Default for LauncherSearch {
    fn default() -> Self {
        Self {
            path_binaries: false,
            terminal_apps: true,
            match_descriptions: false,
            frecency: true,
        }
    }
}

/// One `launcher { bind { … } }` chord: the text as written, which is what
/// `get_config` reads back, and the binding it parsed to. `None` is `"none"`:
/// no chord.
#[derive(Debug, Clone, PartialEq)]
pub struct LauncherChord {
    pub text: String,
    pub chord: Option<(Mods, Keysym)>,
}

impl LauncherChord {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            chord: parse_chord(text).expect("built-in chord parses"),
        }
    }
}

/// `launcher { bind { open "Super+E"; run "Super+R" } }`.
#[derive(Debug, Clone, PartialEq)]
pub struct LauncherBinds {
    pub open: LauncherChord,
    pub run: LauncherChord,
}

impl Default for LauncherBinds {
    fn default() -> Self {
        Self {
            open: LauncherChord::new("Super+E"),
            run: LauncherChord::new("Super+R"),
        }
    }
}

/// `ui { … }`: preferences every DE pane shares. Stored only; each pane
/// reads them over `get_config`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ui {
    /// Show the keyboard hint line in the launcher and the start menu.
    pub show_key_hints: bool,
    /// What toasts do while a screen is shared (ADR 0106); the compositor
    /// reads it for capture redaction, ec-toasts for hold and history.
    pub capture_toasts: crate::CaptureToasts,
    /// Show toasts over a fullscreen surface (ADR 0127). Off (default):
    /// arrivals are stored unread and system questions wait for the
    /// fullscreen surface to end. Read by ec-toasts / ec-services.
    pub toasts_over_fullscreen: bool,
    /// Show the session-restore offer once even in Quiet or DND (ADR 0131).
    pub restore_offer_in_quiet: bool,
    /// The pupil of the capture indicator eye (COMP-10 §3.6). Alpha is
    /// always 1.0: a translucent indicator could be hidden behind a window's
    /// own glass, so [`Config::apply_ui`] forces it opaque.
    pub capture_indicator_color: [f32; 4],
    /// The remote-shell light in the eclipse eye (ADR 0134): the pupil while a shell could be
    /// opened (still) or is attached (moving), the iris ring while a capture owns the pupil.
    /// Opaque always, for the same reason.
    pub remote_shell_indicator_color: [f32; 4],
}

/// `#ff2626`: the red the capture indicator has always been.
pub const CAPTURE_INDICATOR_COLOR: [f32; 4] = [1.0, 0.15, 0.15, 1.0];

/// `#ffb02e`: amber, so it never reads as the capture eye's red.
pub const REMOTE_SHELL_INDICATOR_COLOR: [f32; 4] = [1.0, 0.69, 0.18, 1.0];

impl Default for Ui {
    fn default() -> Self {
        Self {
            show_key_hints: true,
            capture_toasts: crate::CaptureToasts::Redact,
            toasts_over_fullscreen: false,
            restore_offer_in_quiet: true,
            capture_indicator_color: CAPTURE_INDICATOR_COLOR,
            remote_shell_indicator_color: REMOTE_SHELL_INDICATOR_COLOR,
        }
    }
}

/// `settings { search { frecency } }`: the settings app's own preferences.
/// Stored only; the app reads them over `get_config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsApp {
    /// Nudge search results the human has opened before up among near ties,
    /// and remember which results were opened (a path each, never the query).
    pub search_frecency: bool,
}

impl Default for SettingsApp {
    fn default() -> Self {
        Self {
            search_frecency: true,
        }
    }
}

/// A power profile the taskbar may ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerChoice {
    PowerSaver,
    Balanced,
    Performance,
}

impl PowerChoice {
    pub const NAMES: &'static [&'static str] = &["power-saver", "balanced", "performance"];

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "power-saver" => Self::PowerSaver,
            "balanced" => Self::Balanced,
            "performance" => Self::Performance,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }
}

/// `power { smart; gaming-profile; idle-profile; low-battery-percent;
/// low-battery-profile }`: the taskbar's smart power management. Stored
/// only; the taskbar reads it over `get_config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Power {
    /// Switch profile automatically, by game and on low battery.
    pub smart: bool,
    /// Profile while a game window is open.
    pub gaming_profile: PowerChoice,
    /// Profile when neither a game nor a low battery asks for another.
    pub idle_profile: PowerChoice,
    /// Unplugged battery percentage at or below which the low profile applies.
    pub low_battery_percent: u8,
    /// Profile on low battery. Outranks the gaming profile.
    pub low_battery_profile: PowerChoice,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            smart: true,
            gaming_profile: PowerChoice::Performance,
            idle_profile: PowerChoice::Balanced,
            low_battery_percent: 25,
            low_battery_profile: PowerChoice::PowerSaver,
        }
    }
}

/// `bar { tray { pinned …; hidden … } }`. Ids only — the compositor neither
/// knows nor checks which applets or tray items exist; the bar resolves them.
/// Built-in applet ids are `network`, `bluetooth`, `battery`, `volume`; a
/// StatusNotifierItem is named by its own `Id` property.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BarTray {
    /// Ids on the bar itself, in display order. `None` (no `pinned` node)
    /// leaves the order to the bar; `Some(vec![])` pins nothing.
    pub pinned: Option<Vec<String>>,
    /// Ids shown nowhere. Wins over `pinned`. Anything in neither list goes
    /// to the overflow drawer.
    pub hidden: Vec<String>,
}

/// The edge `hyperion`'s layer surface anchors to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarPosition {
    Top,
    Bottom,
}

/// `bar { widgets { … } }` (ADR 0065). Ids are checked here, against the
/// built-in list and the `widget` blocks; what each widget draws is the bar's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarWidgets {
    /// Widgets after the task strip, left to right. Built-in ids and
    /// `custom:<name>`; each at most once.
    pub order: Vec<String>,
    /// Widgets that never compress.
    pub important: Vec<String>,
    /// Corner radius in logical px for each widget's glass cell. Separate
    /// from [`Bar::rounding`], which rounds the bar's own sheet.
    pub rounding: u32,
    pub now_playing: NowPlayingWidget,
    pub system_usage: SystemUsageWidget,
    pub volume: VolumeWidget,
}

impl Default for BarWidgets {
    fn default() -> Self {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        Self {
            order: own(schema::BAR_WIDGET_DEFAULT_ORDER),
            important: own(schema::BAR_WIDGET_DEFAULT_IMPORTANT),
            rounding: 17,
            now_playing: NowPlayingWidget::default(),
            system_usage: SystemUsageWidget::default(),
            volume: VolumeWidget::default(),
        }
    }
}

/// `bar { widgets { now-playing { … } } }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NowPlayingWidget {
    pub art: bool,
    /// Whether the monitor tap may open at all (ADR 0065).
    pub visualizer: bool,
    /// Whether `https` cover art is fetched via `curl` (ADR 0065).
    pub remote_art: bool,
}

impl Default for NowPlayingWidget {
    fn default() -> Self {
        Self {
            art: true,
            visualizer: true,
            remote_art: true,
        }
    }
}

/// `bar { widgets { system-usage { … } } }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemUsageWidget {
    pub interval_ms: u32,
    pub gpu: bool,
    pub disk: bool,
    /// Absolute path; checked at parse time.
    pub disk_path: String,
}

impl Default for SystemUsageWidget {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            gpu: true,
            disk: true,
            disk_path: "/".to_owned(),
        }
    }
}

/// `bar { widgets { volume { … } } }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeWidget {
    pub step: u32,
    pub scroll: bool,
    pub max_percent: u32,
}

impl Default for VolumeWidget {
    fn default() -> Self {
        Self {
            step: 5,
            scroll: true,
            max_percent: 100,
        }
    }
}

/// `bar { motion { … } }` (ADR 0065): how chips and widgets move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarMotion {
    pub enabled: bool,
    pub duration_ms: u32,
    /// One of `schema::BAR_MOTION_CURVES`.
    pub curve: String,
}

impl Default for BarMotion {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_ms: 220,
            curve: "spring".to_owned(),
        }
    }
}

/// `bar { widget "<name>" { … } }` (ADR 0065). Stored and handed out through
/// `get_config`; the compositor never runs these. The taskbar's
/// `ec-services::custom` runner does, as the human.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomWidget {
    pub name: String,
    pub kind: CustomWidgetKind,
    pub icon: Option<String>,
    pub on_click: Option<Vec<String>>,
    pub on_scroll_up: Option<Vec<String>>,
    pub on_scroll_down: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomWidgetKind {
    /// `exec …` run every `interval_ms`.
    Exec { argv: Vec<String>, interval_ms: u32 },
    /// `exec …` with `stream #true`: run once, one update per line.
    Stream { argv: Vec<String> },
    /// `source …` rendered through `format`.
    Source { source: String, format: String },
}

/// A `custom:<name>` id seen in `bar.widgets.*`, checked against the `widget`
/// blocks once the whole file is read, so a block may follow its use.
#[derive(Debug, Clone)]
pub(crate) struct PendingCustom {
    pub(crate) name: String,
    pub(crate) offset: usize,
    pub(crate) len: usize,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            fold_when_inactive: false,
            fold_style: "slide".to_owned(),
            fold_height: 4,
            rounding: 20,
            fold_when_idle: false,
            idle_seconds: 30,
            fold_duration_ms: 350,
            fold_curve: "spring".to_owned(),
            fold_bounce: 30,
            position: BarPosition::Top,
            tray: BarTray::default(),
            pinned_apps: Vec::new(),
            clock: BarClock::default(),
            popup_anchor: BarPopupAnchor::Cell,
            eye: true,
            widgets: BarWidgets::default(),
            motion: BarMotion::default(),
            custom_widgets: Vec::new(),
            quick_actions: Vec::new(),
        }
    }
}
