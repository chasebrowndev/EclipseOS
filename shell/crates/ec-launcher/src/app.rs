// SPDX-License-Identifier: AGPL-3.0-only
//! Launcher state.
//!
//! The launcher is a menu like the control center: it is spawned by a keybind,
//! it answers one question — which application — and it goes away. It holds no
//! capability of its own (ADR 0038); `apps::launch` spawns a child of this
//! process, and when it refuses, the refusal is shown verbatim.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use ec_ui::motion::Animated;
use iced::window::Id;
use iced::{Subscription, Task};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use iced_layershell::to_layer_message;

use ec_ui::tokens::space;

use crate::resident::{self, Request};

use ec_services::apps::{self, Entry};
use ec_services::frecency::{self, Store};
use ec_services::window_wait::Wait;

/// The filter field. Named so the boot task can put the cursor in it before
/// the human has typed anything.
pub const INPUT_ID: &str = "launcher-query";

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
pub enum Message {
    /// The compositor's theme moved and the palette was re-applied (ADR 0084);
    /// nothing to do but let the views rebuild.
    ThemeChanged,
    /// The glass capability flipped (`decoration.blur.mode`). Nothing to do:
    /// the message itself redraws the surface so it picks up the new ground
    /// (GLASS-04).
    GlassCapability,
    /// The filter field changed.
    Query(String),
    /// The selection moved by a row: -1 up, 1 down.
    Move(i32),
    /// Run whatever is selected.
    Activate,
    /// A row was clicked: run that row. Not `Activate`, because the arrow
    /// keys may have moved the selection off the row the pointer rests on,
    /// and a click runs what it lands on.
    Launch(usize),
    /// Run the row at this match index on the discrete GPU, once.
    RunDiscrete(usize),
    /// Tab: `RunDiscrete` for whatever is selected.
    RunDiscreteSelected,
    /// Add or remove the row at this match index in `misc.discrete-gpu-apps`.
    ToggleAlways(usize),
    /// Dismiss without running anything: Escape, on the surface that has the
    /// keyboard.
    Close,
    /// A client asked the resident launcher to show or hide itself.
    Request(Request),
    /// A surface was mapped: the launcher's own takes the cursor; the
    /// resident's hidden host opens the request socket.
    Opened(Id),
    /// The compositor closed a surface, or ours finished closing.
    Closed(Id),
    /// Keyboard focus left this surface. Closes the launcher, unless an app
    /// is starting: its window taking focus is the expected end of that.
    Unfocused(Id),
    /// A window the compositor did not hold at launch now exists.
    WindowAppeared,
    /// Animation and timeout clock, alive only while starting.
    Frame,
}

/// An app has been launched and the launcher is waiting for its window.
#[derive(Debug, Clone)]
pub struct Starting {
    /// The launched entry's display name.
    pub name: String,
    pub wait: Wait,
}

pub struct App {
    /// Every installed application, read once. A launcher that re-scanned
    /// `/usr/share/applications` on each keystroke would put a directory walk
    /// in the draw path for a set that changes when a package is installed.
    pub entries: Vec<Entry>,
    pub query: String,
    /// Indices into `entries`, best match first.
    pub matched: Vec<usize>,
    /// Index into `matched`, not into `entries`.
    pub selected: usize,
    /// `launch`'s own refusal — a terminal-only entry, or a failed spawn —
    /// shown as it came. Restating it in our words would be a worse answer.
    pub problem: Option<String>,
    /// `misc.terminal-command`, read once at startup (TERM-01). `None` means
    /// no terminal is configured — same as the socket being unreachable —
    /// and `Terminal=true` entries are dropped from `entries` rather than
    /// shown and then refused.
    term: Option<String>,
    /// The band's glass radius, read once from `decoration.rounding` at
    /// startup (BLUR-06). `crate::conn::fetch_glass` is fail-soft, so
    /// this falls back to the compile-time token when nothing answers.
    pub glass_radius: f32,
    /// Whether the compositor's blur is behind the sheet, read at startup
    /// alongside the radius; `false` when nothing answers, so the sheet
    /// falls back to its opaque ground.
    pub blur: bool,
    /// `ui.show-key-hints`: draw the hint line at the foot. Read once at
    /// startup, like the glass; the surface height depends on it.
    pub show_key_hints: bool,
    /// `launcher.centered.width`, logical px; `crate::WIDTH` when nothing
    /// answers.
    pub width: u32,
    /// `launcher.centered.max-rows`; `crate::MAX_ROWS` when nothing answers.
    pub rows: usize,
    /// `launcher.centered.anchor`.
    pub anchor: crate::conn::Anchor,
    /// `launcher.search.*`: what `entries` holds and what a query matches.
    pub search: apps::Search,
    /// What the human has launched, read once at startup; empty with
    /// `launcher.search.frecency` off.
    pub usage: Store,
    /// The discrete GPU's name, when there is one and `misc.gpu-mode` is
    /// `hybrid`: the only case the per-app GPU actions are offered. Read once.
    pub gpu: Option<String>,
    /// `misc.discrete-gpu-apps`, as ids without `.desktop`. Kept in step with
    /// what a toggle wrote.
    pub gpu_apps: Vec<String>,
    /// `--resident`: the process outlives each show. Dismissing closes the
    /// launcher's surface and keeps the process (and its GPU device) warm;
    /// without it, dismissing is leaving.
    pub resident: bool,
    /// The resident's host surface: one transparent pixel that keeps the
    /// renderer alive while no launcher is on screen. `iced_layershell` drops
    /// the wgpu device with its last window, and the device is the cost.
    host: Option<Id>,
    /// The host is mapped and the request socket is open.
    ready: bool,
    /// When the launcher last hid because the keyboard went elsewhere. A
    /// `toggle` right behind it is the click that took the focus (the bar's
    /// button), which meant "close", not "open again": see [`closing_click`].
    unfocused_at: Option<std::time::Instant>,
    /// How many times this process has shown the launcher. A resident retires
    /// after [`RECYCLE_AFTER`] of them: see [`lifecycle`].
    shows: u32,
    /// The surface a retiring resident is closing: when the compositor
    /// confirms it gone ([`Message::Closed`]), the process hands over.
    retiring: Option<Id>,
    /// The launcher's surface while it is shown.
    pub window: Option<Id>,
    /// `Some` once an app has been launched: the pane folds to a strip and
    /// waits for the window.
    pub starting: Option<Starting>,
    /// How far the sheet has folded into the strip, `0..=1`, on the
    /// compositor's own `layer-close` motion (reduced motion lands it at once).
    pub fold: Animated,
    /// The surface height last asked for, so a frame asks again only when the
    /// fold moved it.
    pub sized: u32,
}

/// How soon after a focus-loss hide a `toggle` is still that same click. The
/// click's focus change and its request travel a few milliseconds apart; a
/// human cannot press a key and reopen faster than this on purpose.
const CLOSING_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// Is a `toggle` arriving at `now` the click that just unfocused (and so
/// hid) the launcher? Then the launcher stays hidden: the button is a toggle.
fn closing_click(unfocused_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    unfocused_at.is_some_and(|t| now.saturating_duration_since(t) < CLOSING_CLICK)
}

/// An entry's id as `misc.discrete-gpu-apps` spells it.
pub fn app_id(entry: &Entry) -> &str {
    entry.id.strip_suffix(".desktop").unwrap_or(&entry.id)
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self::with(crate::conn::fetch_launcher_config())
    }

    /// `new`, with the `launcher.*` keys already read (`main` reads them
    /// once, for the anchor, before the surface exists).
    pub fn with(cfg: crate::conn::LauncherConfig) -> Self {
        let term = crate::conn::fetch_terminal_command();
        let (radius, blur) = crate::conn::fetch_glass();
        let glass_radius = radius.unwrap_or(ec_ui::tokens::radius::WINDOW);
        let blur = blur.unwrap_or(false);
        let mut app = App {
            entries: apps::scan_with(term.as_deref(), &cfg.search),
            query: String::new(),
            matched: Vec::new(),
            selected: 0,
            problem: None,
            term,
            glass_radius,
            blur,
            show_key_hints: crate::conn::show_key_hints(),
            width: cfg.width,
            rows: cfg.rows,
            anchor: cfg.anchor,
            search: cfg.search,
            usage: if cfg.search.frecency {
                Store::load()
            } else {
                Store::default()
            },
            gpu: crate::conn::fetch_discrete_gpu(),
            gpu_apps: Vec::new(),
            resident: false,
            host: None,
            ready: false,
            unfocused_at: None,
            shows: 0,
            retiring: None,
            window: None,
            starting: None,
            fold: Animated::new(0.0, crate::conn::fetch_motion()),
            sized: 0,
        };
        app.sized = app.full_height();
        if app.gpu.is_some() {
            app.gpu_apps = crate::conn::fetch_discrete_apps();
        }
        app.refilter();
        app
    }

    /// Read everything again, as a fresh launcher would: the installed
    /// applications, the `launcher.*` keys (so a config reload takes effect),
    /// frecency, the query and the selection. What makes this process a
    /// resident survives.
    fn reload(&mut self) {
        let mut fresh = App::with(crate::conn::fetch_launcher_config());
        fresh.resident = self.resident;
        fresh.host = self.host;
        fresh.ready = self.ready;
        fresh.shows = self.shows;
        *self = fresh;
    }

    /// Rebuild `matched` for the current query and keep the selection inside
    /// it. Rank descending, then name ascending: a stable order, so the row
    /// under the pointer does not change identity between two keystrokes that
    /// rank the same.
    fn refilter(&mut self) {
        self.matched = apps::search_with(
            &self.entries,
            &self.query,
            &self.search,
            &self.usage,
            frecency::now(),
        );
        self.selected = self.selected.min(self.matched.len().saturating_sub(1));
    }

    /// The surface's height with nothing folded: the one the layer was
    /// created at.
    pub fn full_height(&self) -> u32 {
        crate::view::surface_height(self.show_key_hints, self.rows)
    }

    /// The surface height the fold has reached.
    pub fn folded_height(&self) -> u32 {
        crate::view::folded_height(self.full_height(), self.fold.value())
    }

    /// Ask for the height the fold has reached, if it is not the one asked
    /// for already.
    fn resize(&mut self) -> Task<Message> {
        let height = self.folded_height();
        if height == self.sized {
            return Task::none();
        }
        self.sized = height;
        match self.window {
            Some(id) => Task::done(Message::SizeChange {
                id,
                size: (self.width, height),
            }),
            None => Task::none(),
        }
    }

    /// The entry the human would run right now, if there is one.
    pub fn current(&self) -> Option<&Entry> {
        self.matched.get(self.selected).map(|&i| &self.entries[i])
    }

    /// Whether `entry` is in `misc.discrete-gpu-apps`.
    pub fn always_discrete(&self, entry: &Entry) -> bool {
        let id = app_id(entry);
        self.gpu_apps.iter().any(|a| a.eq_ignore_ascii_case(id))
    }
}

/// Leave. `iced::exit()` alone does not end an `iced_layershell` process —
/// the exit action is queued onto a loop that then sleeps waiting for a
/// Wayland event that never comes, so the dead launcher stays mapped and,
/// once the application it started takes focus, stops receiving the keys
/// that would wake it. A launcher holds no unsaved state and owns no
/// resource the compositor will not reclaim when the socket closes, so the
/// honest move is to go. Under `cfg(test)` this would take the test harness
/// with it, so there it is the plain action.
fn quit() -> Task<Message> {
    #[cfg(not(test))]
    std::process::exit(0);
    #[cfg(test)]
    iced::exit()
}

/// Put the launcher away. A one-shot launcher leaves; a resident one closes
/// its surface and waits, drawing nothing and polling nothing.
fn dismiss(app: &mut App) -> Task<Message> {
    if !app.resident {
        return quit();
    }
    // Hidden means idle: nothing left starting, so the frame clock stops.
    app.starting = None;
    match app.window.take() {
        Some(id) => {
            if retires_when_closed(app) {
                app.retiring = Some(id);
            }
            Task::done(Message::RemoveWindow(id))
        }
        None => Task::none(),
    }
}

/// Ask the compositor for the launcher's surface, sized and placed by the
/// `launcher.centered.*` keys. The caret goes to the field when it opens
/// (`Message::Opened`): the first keystroke after the keybind is the query.
pub fn show(app: &mut App) -> Task<Message> {
    let id = Id::unique();
    app.window = Some(id);
    // `launcher.centered.anchor`: nothing anchored is centred by the
    // compositor; top and bottom sit a pane's padding off that edge.
    let edge = space::PANE_Y as i32;
    let (anchor, margin) = match app.anchor {
        crate::conn::Anchor::Center => (Anchor::empty(), (0, 0, 0, 0)),
        crate::conn::Anchor::Top => (Anchor::Top, (edge, 0, 0, 0)),
        crate::conn::Anchor::Bottom => (Anchor::Bottom, (0, 0, edge, 0)),
    };
    Task::done(Message::NewLayerShell {
        settings: NewLayerShellSettings {
            // Fixed for the surface's whole life: see `view::surface_height`.
            size: Some((
                app.width,
                crate::view::surface_height(app.show_key_hints, app.rows),
            )),
            layer: Layer::Overlay,
            anchor,
            exclusive_zone: Some(0),
            margin: Some(margin),
            // A launcher is nothing but keyboard, and abyss hands an
            // on-demand layer the keyboard when it maps. On-demand rather
            // than exclusive so a click anywhere else takes it back, and the
            // focus loss closes us (`subscription`).
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            // The focused output, as a launcher spawned by a keybind got.
            output_option: OutputOption::Active,
            events_transparent: false,
            namespace: None,
        },
        id,
    })
}

/// The launcher a process starts with. One-shot: its surface straight away.
/// Resident: only the host, and the launcher waits for a request.
pub fn boot(cfg: crate::conn::LauncherConfig, resident: bool) -> (App, Task<Message>) {
    let mut app = App::with(cfg);
    app.resident = resident;
    if !resident {
        let task = show(&mut app);
        return (app, task);
    }
    let id = Id::unique();
    app.host = Some(id);
    let task = Task::done(Message::NewLayerShell {
        settings: NewLayerShellSettings {
            size: Some((1, 1)),
            layer: Layer::Background,
            anchor: Anchor::Top | Anchor::Left,
            exclusive_zone: Some(-1),
            margin: None,
            keyboard_interactivity: KeyboardInteractivity::None,
            output_option: OutputOption::Active,
            // No pointer, no glass, no namespace the compositor gives a
            // material to: nothing of it can be seen or hit.
            events_transparent: true,
            namespace: Some(HOST_NAMESPACE.to_owned()),
        },
        id,
    });
    (app, task)
}

/// The resident's host surface. Not `ec-launcher`: that namespace is the one
/// the compositor draws glass for.
const HOST_NAMESPACE: &str = "ec-launcher-host";

/// Put the caret back in the filter field.
///
/// Any pointer press inside the pane takes focus off the `text_input`, and
/// nothing gives it back on its own; every handler a press can reach returns
/// this.
fn refocus() -> Task<Message> {
    iced::widget::operation::focus(INPUT_ID)
}

/// Run the selected entry and, when it started, fold into the "Starting"
/// strip. On a refusal the problem line is set and the launcher stays as it
/// was.
fn run(app: &mut App, discrete: bool) -> Task<Message> {
    let Some(entry) = app.current() else {
        return Task::none();
    };
    let name = entry.name.clone();
    // Before the launch, so the new window cannot be in the snapshot.
    let baseline = crate::conn::window_handles();
    let result = if discrete {
        apps::launch_with(entry, app.term.as_deref(), apps::GpuChoice::Discrete)
    } else {
        apps::launch(entry, app.term.as_deref())
    };
    match result {
        // The application is running; the launcher waits for its window. The
        // launch is noted first.
        Ok(()) => {
            if app.search.frecency {
                apps::record_launch(entry, &app.entries);
            }
            app.problem = None;
            app.starting = Some(Starting {
                name,
                wait: Wait::new(baseline, Instant::now()),
            });
            // The sheet folds into the strip over the motion; each frame asks
            // for the height it has reached.
            app.fold.set_target(1.0, Instant::now());
            return app.resize();
        }
        Err(error) => app.problem = Some(error.to_string()),
    }
    // We are still here, so the human is still searching. A press on a row
    // unfocuses the field, and a launcher whose prompt has stopped accepting
    // keystrokes while still looking live is worse than one that closed.
    refocus()
}

/// How many shows a resident serves before it retires.
///
/// Every show asks the GPU stack for a new surface, and Mesa's Wayland layer
/// answers by opening about ten `wl_registry` objects on the connection. The
/// protocol gives a registry no destructor, so the compositor keeps each one
/// (about 30 kB a show) until the connection closes. Keeping one
/// surface and hiding it with a null buffer would avoid that, but needs an
/// unmap call in the vendored layer-shell client and a compositor that gives
/// an unmapped on-demand layer's keyboard focus back; neither exists, so
/// the cost is bounded instead: after this many shows a resident hands
/// over to a new process once its surface is gone, and the compositor frees
/// everything the old connection held (see [`retire`]).
pub const RECYCLE_AFTER: u32 = 24;

/// Whether a resident goes when its surface does: once it has served
/// [`RECYCLE_AFTER`] shows.
fn retires_when_closed(app: &App) -> bool {
    app.resident && app.shows >= RECYCLE_AFTER
}

/// A resident's end of life, and its successor's start. The request socket
/// is unlinked first so the new process binds its own rather than finding a
/// live one and leaving, then it is started with the arguments this one had
/// and this one exits, closing the connection the compositor holds the
/// registries of. Started by us rather than left to the bar's check, which
/// runs only when the bar has a message and would leave the next open on the
/// cold one-shot path for however long that took. A start that fails (the
/// binary was replaced under us) leaves exactly that: the bar's check
/// notices the exit and starts one.
fn retire() -> Task<Message> {
    #[cfg(not(test))]
    {
        if let Some(path) = resident::socket_path() {
            let _ = std::fs::remove_file(path);
        }
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
        std::process::exit(0);
    }
    #[cfg(test)]
    iced::exit()
}

/// Surface lifecycle and requests. These hold in every state, folded or not:
/// a resident must still hear a toggle, and a closed surface must still be
/// forgotten, while an app is starting.
fn lifecycle(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Request(req) => {
            let shown = app.window.is_some();
            match (req, shown) {
                (Request::Toggle, true) => dismiss(app),
                // Already up: it is the user's answer.
                (_, true) => Task::none(),
                (Request::Toggle, false)
                    if closing_click(app.unfocused_at.take(), std::time::Instant::now()) =>
                {
                    Task::none()
                }
                (_, false) => {
                    // A new question, asked of today's installed applications
                    // and today's config.
                    app.reload();
                    app.shows += 1;
                    show(app)
                }
            }
        }
        Message::Opened(id) => {
            if Some(id) == app.window {
                return refocus();
            }
            if Some(id) == app.host && !app.ready {
                match resident::bind() {
                    Ok(Some(listener)) => {
                        resident::install(listener);
                        app.ready = true;
                    }
                    // Another resident got there first: one is enough.
                    Ok(None) => std::process::exit(0),
                    // No socket, no way to be asked: nothing to keep warm.
                    Err(e) => {
                        eprintln!("ec-launcher: cannot open the request socket: {e}");
                        std::process::exit(1);
                    }
                }
            }
            Task::none()
        }
        Message::Closed(id) => {
            // One window id per show: let the glass module drop its entry for
            // this one, or it keeps one per show for the process's life.
            ec_ui::glass::surface_closed(id);
            if Some(id) == app.host {
                // The compositor took the host (its output went away). The
                // bar starts a new resident the next time it needs one.
                std::process::exit(0);
            }
            if app.retiring.take() == Some(id) {
                return retire();
            }
            if Some(id) == app.window {
                app.window = None;
                app.starting = None;
                if !app.resident {
                    return quit();
                }
            }
            Task::none()
        }
        _ => Task::none(),
    }
}

pub fn update(app: &mut App, message: Message) -> Task<Message> {
    if matches!(
        message,
        Message::Request(_) | Message::Opened(_) | Message::Closed(_)
    ) {
        return lifecycle(app, message);
    }
    if let Some(starting) = &app.starting {
        // Folded: the only things left to do are leave, or notice the window.
        // (A resident leaves by hiding.)
        let expired = starting.wait.expired();
        return match message {
            Message::Close | Message::WindowAppeared => dismiss(app),
            Message::Frame if expired => dismiss(app),
            Message::Frame => {
                app.fold.tick(Instant::now());
                app.resize()
            }
            _ => Task::none(),
        };
    }
    match message {
        Message::Unfocused(id) => {
            if Some(id) == app.window {
                app.unfocused_at = Some(std::time::Instant::now());
                return dismiss(app);
            }
            return Task::none();
        }
        Message::Request(_) | Message::Opened(_) | Message::Closed(_) => return Task::none(),
        Message::ThemeChanged | Message::GlassCapability => return Task::none(),
        Message::Query(query) => {
            app.query = query;
            // A new query is a new question; the old refusal was about a row
            // that may no longer be on screen.
            app.problem = None;
            // Typing moves the human back to the best match rather than
            // leaving the highlight on whatever row happens to be third.
            app.selected = 0;
            app.refilter();
        }
        Message::Move(delta) => {
            app.problem = None;
            if app.matched.is_empty() {
                return Task::none();
            }
            let last = app.matched.len() - 1;
            // Clamped, not wrapped: a list that jumps from the top to the
            // bottom under a held arrow key is a list you overshoot.
            app.selected = (app.selected as i64 + delta as i64).clamp(0, last as i64) as usize;
        }
        Message::Activate => return run(app, false),
        Message::Launch(index) => {
            if index < app.matched.len() {
                app.selected = index;
            }
            return update(app, Message::Activate);
        }
        Message::RunDiscrete(index) => {
            if app.gpu.is_none() {
                return Task::none();
            }
            if index < app.matched.len() {
                app.selected = index;
            }
            return run(app, true);
        }
        Message::RunDiscreteSelected => {
            let selected = app.selected;
            return update(app, Message::RunDiscrete(selected));
        }
        Message::ToggleAlways(index) => {
            if app.gpu.is_none() {
                return Task::none();
            }
            if index < app.matched.len() {
                app.selected = index;
            }
            let Some(entry) = app.current() else {
                return Task::none();
            };
            let id = app_id(entry).to_owned();
            let mut next = app.gpu_apps.clone();
            if app.always_discrete(entry) {
                next.retain(|a| !a.eq_ignore_ascii_case(&id));
            } else {
                next.push(id);
            }
            match crate::conn::set_discrete_apps(&next) {
                Ok(()) => {
                    app.gpu_apps = next;
                    app.problem = None;
                }
                Err(error) => app.problem = Some(error),
            }
            return refocus();
        }
        Message::Close => return dismiss(app),
        // `to_layer_message` injects the layer-control variants. The surface
        // is a fixed size for its whole short life and sends none of them.
        _ => {}
    }
    Task::none()
}

/// Keys the focused text field does not want.
///
/// Enter is not here: `text_input` captures it and publishes `on_submit`
/// instead. Escape is read regardless of status, because the field captures
/// that too — to unfocus itself, which is not what a human pressing Escape at
/// a launcher is asking for.
pub fn subscription(_app: &App) -> Subscription<Message> {
    // Keep the palette on the compositor's theme (ADR 0084).
    Subscription::batch([
        subscription_inner(_app),
        starting_subscription(_app),
        ec_ui::ipc::theme_subscription(|| Message::ThemeChanged),
        ec_ui::glass::capability_changes(|| Message::GlassCapability),
        iced::window::open_events().map(Message::Opened),
        // Only once the host is up and the socket is open; nothing in it
        // wakes until somebody asks.
        if _app.ready {
            Subscription::run(resident::requests).map(Message::Request)
        } else {
            Subscription::none()
        },
    ])
}

/// While starting: the frame clock (spinner and timeout) and, when the
/// compositor can be asked, the watch for the new window.
fn starting_subscription(app: &App) -> Subscription<Message> {
    let Some(starting) = &app.starting else {
        return Subscription::none();
    };
    let mut subs = vec![Subscription::run(frames)];
    if let Some(baseline) = &starting.wait.baseline {
        subs.push(Subscription::run_with(baseline.clone(), watch));
    }
    Subscription::batch(subs)
}

fn frames() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(4, async move |sender| {
        std::thread::spawn(move || {
            use iced::futures::{executor::block_on, SinkExt};
            let mut sender = sender;
            loop {
                std::thread::sleep(Duration::from_millis(ec_ui::tokens::motion::FRAME_MS));
                if block_on(sender.send(Message::Frame)).is_err() {
                    return;
                }
            }
        });
    })
}

fn watch(baseline: &BTreeSet<u64>) -> impl iced::futures::Stream<Item = Message> {
    let baseline = baseline.clone();
    iced::stream::channel(1, async move |sender| {
        std::thread::spawn(move || {
            use iced::futures::{executor::block_on, SinkExt};
            let mut sender = sender;
            if crate::conn::wait_for_new_window(&baseline) {
                let _ = block_on(sender.send(Message::WindowAppeared));
            }
        });
    })
}

fn subscription_inner(_app: &App) -> Subscription<Message> {
    iced::event::listen_with(|event, _status, window| match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, .. }) => {
            use iced::keyboard::key::{Key, Named};
            match key {
                Key::Named(Named::Escape) => Some(Message::Close),
                Key::Named(Named::ArrowUp) => Some(Message::Move(-1)),
                Key::Named(Named::ArrowDown) => Some(Message::Move(1)),
                // Ignored unless a discrete GPU is on offer (`RunDiscrete`).
                Key::Named(Named::Tab) => Some(Message::RunDiscreteSelected),
                _ => None,
            }
        }
        // The compositor asked us to go — Super+C, or anything else that
        // closes a window. wlr-layer-shell's `closed` is not a request we may
        // decline, and `iced_layershell` only tears down its own bookkeeping
        // for it; leaving is our job.
        iced::Event::Window(iced::window::Event::Closed) => Some(Message::Closed(window)),
        // A click anywhere else took the keyboard: dismissed, like the
        // taskbar's start menu.
        iced::Event::Window(iced::window::Event::Unfocused) => Some(Message::Unfocused(window)),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, terminal: bool) -> Entry {
        Entry {
            id: name.to_lowercase(),
            name: name.to_owned(),
            comment: None,
            argv: vec!["/bin/true".to_owned()],
            terminal,
            keywords: Vec::new(),
            prefers_discrete_gpu: false,
        }
    }

    fn app(entries: Vec<Entry>) -> App {
        let mut app = App {
            entries,
            query: String::new(),
            matched: Vec::new(),
            selected: 0,
            problem: None,
            term: None,
            glass_radius: ec_ui::tokens::radius::WINDOW,
            blur: false,
            show_key_hints: true,
            width: crate::WIDTH,
            rows: crate::MAX_ROWS,
            anchor: crate::conn::Anchor::Center,
            search: apps::Search::default(),
            usage: Store::default(),
            gpu: None,
            gpu_apps: Vec::new(),
            resident: false,
            host: None,
            ready: false,
            unfocused_at: None,
            shows: 0,
            retiring: None,
            window: None,
            starting: None,
            fold: Animated::new(0.0, ec_ui::motion::Motion::DEFAULT),
            sized: 0,
        };
        app.sized = app.full_height();
        app.refilter();
        app
    }

    /// A launcher that launched something, `ago` ago.
    fn starting(ago: Duration, baseline: Option<BTreeSet<u64>>) -> App {
        let mut app = app(vec![entry("Files", false)]);
        app.starting = Some(Starting {
            name: "Files".to_owned(),
            wait: Wait::new(baseline, Instant::now() - ago),
        });
        app
    }

    /// A successful launch folds the pane instead of closing it.
    #[test]
    fn a_launch_folds_into_starting() {
        let mut app = app(vec![entry("Files", false)]);
        let _ = update(&mut app, Message::Activate);
        let s = app.starting.as_ref().expect("starting");
        assert_eq!(s.name, "Files");
        assert!(app.problem.is_none());
    }

    /// Nothing is instant: the sheet's height eases down to the strip over
    /// the frames, and with reduced motion it lands there at once.
    #[test]
    fn the_fold_is_animated_and_honours_reduced_motion() {
        let mut app = app(vec![entry("Files", false)]);
        let full = app.full_height();
        let strip = crate::view::starting_height();
        assert!(full > strip);
        let _ = update(&mut app, Message::Activate);
        assert_eq!(app.sized, full, "the first frame has not moved yet");
        assert!(app.fold.animating());
        // Mid-way: strictly between the two.
        app.fold.tick(Instant::now() + Duration::from_millis(60));
        let mid = app.folded_height();
        assert!(mid < full && mid > strip, "{strip} < {mid} < {full}");
        let _ = update(&mut app, Message::Frame);
        app.fold.tick(Instant::now() + Duration::from_secs(2));
        assert_eq!(app.folded_height(), strip);

        let mut snap = App {
            fold: Animated::new(0.0, ec_ui::motion::Motion::SNAP),
            ..self::app(vec![entry("Files", false)])
        };
        let _ = update(&mut snap, Message::Activate);
        assert_eq!(snap.sized, strip, "reduced motion lands it at once");
    }

    #[test]
    fn a_click_also_folds() {
        let mut app = app(vec![entry("Files", false)]);
        let _ = update(&mut app, Message::Launch(0));
        assert!(app.starting.is_some());
    }

    /// The window arriving is the end of the wait.
    #[test]
    fn the_window_appearing_closes() {
        let mut app = starting(Duration::ZERO, Some(BTreeSet::new()));
        assert!(update(&mut app, Message::WindowAppeared).units() > 0);
    }

    /// With nothing starting, stray window and clock messages do nothing.
    #[test]
    fn a_window_message_outside_starting_is_ignored() {
        let mut app = app(vec![entry("Files", false)]);
        assert_eq!(update(&mut app, Message::WindowAppeared).units(), 0);
        assert_eq!(update(&mut app, Message::Frame).units(), 0);
    }

    #[test]
    fn escape_closes_while_starting() {
        let mut app = starting(Duration::ZERO, Some(BTreeSet::new()));
        assert!(update(&mut app, Message::Close).units() > 0);
    }

    /// The new window taking focus is expected; it must not close us early.
    #[test]
    fn losing_focus_is_ignored_while_starting_and_closes_otherwise() {
        let mut folded = starting(Duration::ZERO, Some(BTreeSet::new()));
        folded.window = Some(Id::unique());
        let id = folded.window.unwrap();
        assert_eq!(update(&mut folded, Message::Unfocused(id)).units(), 0);
        let mut idle = app(vec![entry("Files", false)]);
        idle.window = Some(Id::unique());
        let id = idle.window.unwrap();
        assert!(update(&mut idle, Message::Unfocused(id)).units() > 0);
    }

    #[test]
    fn the_safety_timeout_closes() {
        let mut fresh = starting(Duration::ZERO, Some(BTreeSet::new()));
        assert_eq!(update(&mut fresh, Message::Frame).units(), 0);
        let mut late = starting(ec_services::window_wait::TIMEOUT, Some(BTreeSet::new()));
        assert!(update(&mut late, Message::Frame).units() > 0);
    }

    /// No socket to watch: close after the short fixed wait, not the long one.
    #[test]
    fn without_a_socket_the_wait_is_short() {
        let mut app = starting(ec_services::window_wait::FALLBACK, None);
        assert!(update(&mut app, Message::Frame).units() > 0);
        assert!(ec_services::window_wait::FALLBACK < ec_services::window_wait::TIMEOUT);
    }

    /// Typing does nothing to a folded pane.
    #[test]
    fn input_is_inert_while_starting() {
        let mut app = starting(Duration::ZERO, Some(BTreeSet::new()));
        let _ = update(&mut app, Message::Query("x".to_owned()));
        assert!(app.query.is_empty());
    }

    /// An empty field is not an empty launcher: it lists everything, so the
    /// human can arrow through what is installed without knowing a name.
    #[test]
    fn an_empty_query_lists_everything() {
        let app = app(vec![entry("Files", false), entry("Editor", false)]);
        assert_eq!(app.matched.len(), 2);
    }

    /// We have no terminal to run it in, so `launch` refuses. The refusal is
    /// the answer; the launcher stays up to show it.
    #[test]
    fn a_terminal_entry_leaves_a_refusal_on_screen() {
        let mut app = app(vec![entry("Htop", true)]);
        let _ = update(&mut app, Message::Activate);
        assert!(app.problem.is_some());
    }

    /// Arrowing through nothing must not panic.
    #[test]
    fn moving_through_an_empty_list_is_a_no_op() {
        let mut app = app(Vec::new());
        let _ = update(&mut app, Message::Move(1));
        let _ = update(&mut app, Message::Move(-1));
        assert_eq!(app.selected, 0);
        assert!(app.current().is_none());
    }

    /// A query that matches fewer rows than the selection index must not
    /// leave the highlight off the end of the list.
    #[test]
    fn a_narrowing_query_pulls_the_selection_back() {
        let mut app = app(vec![entry("Files", false), entry("Firefox", false)]);
        let _ = update(&mut app, Message::Move(1));
        let _ = update(&mut app, Message::Query("firef".to_owned()));
        assert!(app.selected < app.matched.len());
    }

    /// A refusal is about one row. Moving off that row takes the refusal
    /// with it, or it reads as a verdict on the row now selected.
    #[test]
    fn moving_off_a_refused_row_clears_the_refusal() {
        let mut app = app(vec![entry("Btop", true), entry("Files", false)]);
        let _ = update(&mut app, Message::Activate);
        assert!(app.problem.is_some());
        let _ = update(&mut app, Message::Move(1));
        assert!(app.problem.is_none());
    }

    /// A click runs the row it lands on, even when the arrow keys have moved
    /// the selection elsewhere since the pointer arrived there.
    #[test]
    fn a_click_runs_the_row_it_lands_on() {
        let mut app = app(vec![entry("Btop", true), entry("Files", false)]);
        let _ = update(&mut app, Message::Move(1));
        let _ = update(&mut app, Message::Move(-1));
        let files = app
            .matched
            .iter()
            .position(|&i| app.entries[i].name == "Files")
            .unwrap();
        let _ = update(&mut app, Message::Launch(files));
        assert_eq!(app.selected, files);
    }

    /// No discrete GPU on offer: the GPU actions do nothing, and Tab is inert.
    #[test]
    fn the_gpu_actions_need_a_discrete_gpu() {
        let mut app = app(vec![entry("Files", false)]);
        let _ = update(&mut app, Message::RunDiscrete(0));
        let _ = update(&mut app, Message::ToggleAlways(0));
        assert!(app.problem.is_none());
        assert!(app.gpu_apps.is_empty());
    }

    #[test]
    fn membership_follows_the_id_without_its_suffix() {
        let mut app = app(vec![entry("Files", false)]);
        app.entries[0].id = "org.x.Files.desktop".to_owned();
        app.gpu_apps = vec!["org.x.files".to_owned()];
        assert!(app.always_discrete(&app.entries[0]));
        app.gpu_apps.clear();
        assert!(!app.always_discrete(&app.entries[0]));
    }

    /// The bar's button takes the keyboard off an open launcher, then asks it
    /// to toggle: that is one click meaning "close", so the toggle must not
    /// bring it straight back. A toggle long after, or with no focus loss
    /// before it (the keybind), is a real toggle.
    #[test]
    fn a_toggle_right_behind_a_focus_loss_is_the_closing_click() {
        use std::time::{Duration, Instant};
        let t = Instant::now();
        assert!(closing_click(Some(t), t + Duration::from_millis(30)));
        assert!(!closing_click(
            Some(t),
            t + CLOSING_CLICK + Duration::from_millis(1)
        ));
        assert!(!closing_click(None, t));
    }

    #[test]
    fn the_closing_click_is_swallowed_once() {
        let mut app = app(Vec::new());
        app.resident = true;
        app.window = Some(Id::unique());
        let id = app.window.unwrap();
        let _ = update(&mut app, Message::Unfocused(id));
        assert!(app.window.is_none());
        // The click's toggle: stays hidden.
        let _ = update(&mut app, Message::Request(Request::Toggle));
        assert!(app.window.is_none());
        assert!(app.unfocused_at.is_none());
    }

    #[test]
    fn a_resident_retires_after_its_quota_of_shows_and_not_before() {
        let mut app = app(Vec::new());
        app.resident = true;
        for _ in 0..RECYCLE_AFTER - 1 {
            let _ = update(&mut app, Message::Request(Request::Show));
            assert!(!retires_when_closed(&app));
            app.window = None;
        }
        let _ = update(&mut app, Message::Request(Request::Show));
        assert_eq!(app.shows, RECYCLE_AFTER);
        assert!(
            retires_when_closed(&app),
            "the show that reaches the quota is the last"
        );
        // Hiding that last show is what retires it, once the compositor
        // confirms the surface gone; an earlier hide does not.
        let id = app.window.expect("the last show opened a surface");
        let _ = update(&mut app, Message::Request(Request::Toggle));
        assert_eq!(app.retiring, Some(id));
        let _ = update(&mut app, Message::Closed(id));
        assert_eq!(app.retiring, None);
        let mut young = self::app(Vec::new());
        young.resident = true;
        let _ = update(&mut young, Message::Request(Request::Show));
        let _ = update(&mut young, Message::Request(Request::Toggle));
        assert_eq!(young.retiring, None);
        // A show that was swallowed (the closing click, or one already up)
        // is not a surface and does not count.
        let mut app = self::app(Vec::new());
        app.resident = true;
        app.window = Some(Id::unique());
        let _ = update(&mut app, Message::Request(Request::Show));
        assert_eq!(app.shows, 0);
    }

    #[test]
    fn a_keybind_toggle_with_the_launcher_open_hides_it() {
        let mut app = app(Vec::new());
        app.resident = true;
        app.window = Some(Id::unique());
        let _ = update(&mut app, Message::Request(Request::Toggle));
        assert!(app.window.is_none());
    }

    /// An injected layer variant must be a no-op, not a panic.
    #[test]
    fn an_injected_layer_variant_is_a_no_op() {
        let mut app = app(Vec::new());
        let _ = update(
            &mut app,
            Message::SizeChange {
                id: Id::unique(),
                size: (crate::WIDTH, 100),
            },
        );
        assert!(app.problem.is_none());
    }
}
