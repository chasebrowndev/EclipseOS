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
use iced::{Subscription, Task};
use iced_layershell::to_layer_message;

use ec_services::apps::{self, Entry};
use ec_services::frecency::{self, Store};
use ec_services::window_wait::Wait;

/// The filter field. Named so the boot task can put the cursor in it before
/// the human has typed anything.
pub const INPUT_ID: &str = "launcher-query";

#[to_layer_message]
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
    /// Dismiss without running anything.
    Close,
    /// Keyboard focus left the pane. Closes the launcher, unless an app is
    /// starting: its window taking focus is the expected end of that.
    Unfocused,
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
        Task::done(Message::SizeChange((self.width, height)))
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

pub fn update(app: &mut App, message: Message) -> Task<Message> {
    if let Some(starting) = &app.starting {
        // Folded: the only things left to do are leave, or notice the window.
        return match message {
            Message::Close | Message::WindowAppeared => quit(),
            Message::Frame if starting.wait.expired() => quit(),
            Message::Frame => {
                app.fold.tick(Instant::now());
                app.resize()
            }
            _ => Task::none(),
        };
    }
    match message {
        Message::Unfocused => return quit(),
        Message::WindowAppeared | Message::Frame => return Task::none(),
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
        Message::Close => return quit(),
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
    iced::event::listen_with(|event, _status, _window| match event {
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
        iced::Event::Window(iced::window::Event::Closed) => Some(Message::Close),
        // A click anywhere else took the keyboard: dismissed, like the
        // taskbar's start menu.
        iced::Event::Window(iced::window::Event::Unfocused) => Some(Message::Unfocused),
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
        assert_eq!(update(&mut folded, Message::Unfocused).units(), 0);
        let mut idle = app(vec![entry("Files", false)]);
        assert!(update(&mut idle, Message::Unfocused).units() > 0);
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

    /// An injected layer variant must be a no-op, not a panic.
    #[test]
    fn an_injected_layer_variant_is_a_no_op() {
        let mut app = app(Vec::new());
        let _ = update(&mut app, Message::SizeChange((crate::WIDTH, 100)));
        assert!(app.problem.is_none());
    }
}
