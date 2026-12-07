// SPDX-License-Identifier: AGPL-3.0-only
//! The application: state, messages, subscriptions and the window's wiring.
//!
//! Every input the screen takes is a message. A keystroke reaches the secret
//! only while the backend is prompting (or refused and asking again); otherwise
//! it is dropped on the floor. Nothing here logs the text of a key.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ec_greeter::{Settings, Theme as GreeterTheme};
use ec_layout::Layout;
use ec_theme::{Palette, Rgba, Scheme, Seeds, DARK_SEEDS, LIGHT_SEEDS};
use iced::futures::channel::mpsc::Sender;
use iced::futures::Stream;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::{event, window, Color, Event, Size, Subscription, Task};

use crate::auth::{Auth, AuthState, FakeAuth, Power, SessionEntry};
use crate::backdrop::Backdrop;
use crate::clock::{self, Face, Format};
use crate::glance::{self, Snapshot};
use crate::glass;
use crate::motion::Stage;
use crate::secret::{Secret, Typed};
use crate::tokens::{self, font, to_iced};

/// Where the image shipped with the package lands on the greeter's disk.
pub const SHIPPED_WALLPAPER: &str = "/usr/share/backgrounds/eclipseos/greeter.png";
const DEFAULT_GREETING: &str = "Sign in to continue";
/// The clock face's cadence: once a second is enough for a minute display.
const TICK: Duration = Duration::from_secs(1);

/// Everything the screen can be told.
#[derive(Clone)]
pub enum Msg {
    /// The window's id is known: bind its glass surface.
    Attach(window::Id),
    /// The glass surface is bound (or was refused). Handling any message makes
    /// iced redraw, which is what sends the panes the first frame had no
    /// surface to send them to: a screen that is not animating would otherwise
    /// stay without glass until the next input.
    Attached,
    /// One animation frame.
    Frame(Instant),
    /// The clock's second.
    Tick,
    /// The output changed size.
    Resize(Size),
    /// A Glance poll answered (`None`: the read timed out, keep the last).
    Glance(Option<Snapshot>),
    /// An account row was pressed.
    Pick(String),
    /// Text typed while the field takes keys.
    Typed(Typed),
    Backspace,
    Submit,
    Cancel,
    Power(Power),
    /// A menu opens (`Some`) or closes (`None`) inside its own tile.
    Menu(Option<Menu>),
    /// A session was picked in the session list, by id.
    PickSession(String),
}

/// The menus a tile can open in its own box. One at a time: a menu takes the
/// tile's room rather than an overlay that could leave the screen's panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    /// The Users tile in its Dropdown look: the account list.
    Users,
    /// The Power tile in its Menu look: the three actions.
    Power,
    /// The Session tile: the sessions to start.
    Session,
}

/// Names only: a message can carry typed text or a user name, and neither is logged.
impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Msg::Attach(_) => "Attach",
            Msg::Attached => "Attached",
            Msg::Frame(_) => "Frame",
            Msg::Tick => "Tick",
            Msg::Resize(_) => "Resize",
            Msg::Glance(_) => "Glance",
            Msg::Pick(_) => "Pick",
            Msg::Typed(_) => "Typed",
            Msg::Backspace => "Backspace",
            Msg::Submit => "Submit",
            Msg::Cancel => "Cancel",
            Msg::Power(_) => "Power",
            Msg::Menu(_) => "Menu",
            Msg::PickSession(_) => "PickSession",
        })
    }
}

pub struct App {
    pub(crate) pal: Palette,
    pub(crate) stage: Stage,
    pub(crate) auth: Box<dyn Auth>,
    pub(crate) users: Vec<String>,
    pub(crate) selected: Option<String>,
    pub(crate) secret: Secret,
    pub(crate) clock: Face,
    pub(crate) format: Format,
    pub(crate) greeting: String,
    pub(crate) glance: Snapshot,
    /// The wallpaper, if one could be read.
    pub(crate) backdrop: Option<Backdrop>,
    /// Glance data was handed in; do not poll the machine.
    glance_fixed: bool,
    /// The lone account was chosen for the person already (once per run).
    auto_picked: bool,
    /// The menu open in a tile, if any.
    pub(crate) menu: Option<Menu>,
    /// The sessions the picker offers, read once at start. Empty: no picker.
    pub(crate) sessions: Vec<SessionEntry>,
    /// The id the person picked this run, if any. Memory only, never saved.
    pub(crate) session: Option<String>,
}

/// Show the greeter with `settings` and the backend `auth`. Blocks until the
/// window closes.
pub fn run(settings: Settings, auth: Box<dyn Auth>) -> iced::Result {
    run_with(settings, auth, Options::default())
}

/// What a preview changes about [`run`].
#[derive(Debug, Clone)]
pub struct Options {
    /// Where the shipped wallpaper is read from.
    pub shipped_wallpaper: PathBuf,
    /// Fixed Glance data: the sysfs readers are not polled. For screenshots.
    pub glance: Option<Snapshot>,
    /// A menu open at start. For screenshots: the screen never opens one itself.
    pub menu: Option<Menu>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            shipped_wallpaper: PathBuf::from(SHIPPED_WALLPAPER),
            glance: None,
            menu: None,
        }
    }
}

/// [`run`] with `options`. The stored wallpaper is chosen by
/// `settings.wallpaper`, the shipped one by `options`.
pub fn run_with(settings: Settings, auth: Box<dyn Auth>, options: Options) -> iced::Result {
    let backdrop = load_backdrop(settings.wallpaper, &options.shipped_wallpaper);
    let theme = settings.theme;
    let mut app0 = App::new(settings, auth);
    // The compositor knows the colour scheme; a greeter with no theme of its
    // own follows it, so light glass gets dark ink.
    if let Some(scheme) = compositor_scheme() {
        app0.pal = tokens::palette(&seeds(theme.as_ref(), scheme), scheme);
    }
    app0.backdrop = backdrop;
    app0.menu = options.menu;
    if let Some(fixed) = options.glance {
        app0.stage.set_devices(fixed.batteries.len(), Instant::now());
        app0.glance = fixed;
        app0.glance_fixed = true;
    }
    let slot = Mutex::new(Some(app0));
    let boot = move || {
        slot.lock()
            .ok()
            .and_then(|mut g| g.take())
            .unwrap_or_else(App::fallback)
    };
    let mut app = iced::application(boot, App::update, crate::view::view)
        .title("EclipseOS greeter")
        .subscription(App::subscription)
        .style(App::style)
        .transparent(true)
        .window_size(tokens::DEFAULT_WINDOW);
    for face in font::BYTES {
        app = app.font(*face);
    }
    app.run()
}

/// The stored wallpaper when the operator chose one, else the shipped image.
/// A stored image that does not load falls back to the shipped one.
fn load_backdrop(stored: bool, shipped: &Path) -> Option<Backdrop> {
    if stored {
        let path = Path::new(ec_greeter::STATE_DIR).join(ec_greeter::WALLPAPER_FILE);
        if let Some(b) = Backdrop::load(&path) {
            return Some(b);
        }
    }
    Backdrop::load(shipped)
}

/// The layout the screen draws: the operator's when it is usable, else the
/// shipped default. Usable means it validates for `accounts` accounts (the
/// greeter's own list, never the file's word) and holds no session-only tile.
/// One account may have no account picker; two or more must have one.
fn usable(l: &Layout, accounts: usize) -> bool {
    ec_layout::validate_for(l, accounts).is_ok() && l.tiles.iter().all(|t| !t.kind.needs_session())
}

/// The scheme in force, asked of the compositor's control socket (`get_theme`,
/// read-only). `None` when nothing answers: the shipped dark look stays.
fn compositor_scheme() -> Option<Scheme> {
    let mut client = ec_ipc::Client::connect().ok()?;
    let reply = client.call("get_theme", serde_json::json!({})).ok()?;
    match reply.get("scheme")?.as_str()? {
        "light" => Some(Scheme::Light),
        "dark" => Some(Scheme::Dark),
        _ => None,
    }
}

/// The seeds from the operator's theme over the scheme's built-in ones.
fn seeds(theme: Option<&GreeterTheme>, scheme: Scheme) -> Seeds {
    let built_in = match scheme {
        Scheme::Dark => DARK_SEEDS,
        Scheme::Light => LIGHT_SEEDS,
    };
    match theme {
        None => built_in,
        Some(t) => Seeds {
            base: Rgba::rgb(t.base),
            ink: Rgba::rgb(t.ink),
            accent: Rgba::rgb(t.accent),
            accent_text: Some(Rgba::rgb(t.accent_text)),
            ..built_in
        },
    }
}

/// The palette the greeter draws with for `theme` under `scheme`: the shared
/// derivation, then (light only) the greeter's legibility steps. Public so the
/// Settings layout builder's preview is drawn in the same colours.
pub fn palette_for(theme: Option<&GreeterTheme>, scheme: Scheme) -> ec_theme::Palette {
    tokens::palette(&seeds(theme, scheme), scheme)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl App {
    fn new(settings: Settings, auth: Box<dyn Auth>) -> Self {
        // Read once: the same list decides the layout's account picker and the screen.
        let users = auth.users();
        let sessions = auth.sessions();
        let layout = settings
            .layout
            .filter(|l| usable(l, users.len()))
            .unwrap_or_default();
        let greeting = settings
            .greeting
            .map(|g| g.trim().to_owned())
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| DEFAULT_GREETING.to_owned());
        Self::assemble(
            layout,
            settings.theme.as_ref(),
            clock::format_of(settings.clock),
            greeting,
            users,
            sessions,
            auth,
        )
    }

    /// The screen when the settings could not be had at all: shipped layout
    /// and palette, and a backend that grants nothing.
    fn fallback() -> Self {
        let auth = FakeAuth::new(&[]);
        let users = auth.users();
        Self::assemble(
            Layout::default(),
            None,
            clock::format_of(None),
            DEFAULT_GREETING.to_owned(),
            users,
            Vec::new(),
            Box::new(auth),
        )
    }

    /// The screen over `layout`, `users` and `sessions` as the backend listed them.
    pub(crate) fn assemble(
        layout: Layout,
        theme: Option<&GreeterTheme>,
        format: Format,
        greeting: String,
        users: Vec<String>,
        sessions: Vec<SessionEntry>,
        auth: Box<dyn Auth>,
    ) -> Self {
        let now = Instant::now();
        let mut app = App {
            pal: tokens::palette(&seeds(theme, Scheme::Dark), Scheme::Dark),
            stage: Stage::new(
                layout,
                Size::new(tokens::DEFAULT_WINDOW.0, tokens::DEFAULT_WINDOW.1),
                now,
            ),
            auth,
            users,
            selected: None,
            secret: Secret::new(),
            clock: Face::default(),
            format,
            greeting,
            glance: Snapshot::default(),
            backdrop: None,
            glance_fixed: false,
            auto_picked: false,
            menu: None,
            sessions,
            session: None,
        };
        app.refresh_clock();
        app
    }

    /// The name of the session a sign-in starts now: the one picked this run,
    /// else the default. `None` when neither is in the list (the view then says
    /// the built-in session).
    pub(crate) fn session_name(&self) -> Option<&str> {
        self.session
            .as_deref()
            .and_then(|id| self.sessions.iter().find(|s| s.id == id))
            .or_else(|| self.sessions.iter().find(|s| s.default))
            .map(|s| s.name.as_str())
    }

    /// With exactly one account there is nothing to choose: open its
    /// conversation so keys reach the password field at once, with no
    /// pointer needed (a laptop whose touchpad is not up yet, a screen the
    /// person cannot see). Once; Escape or a refusal leaves the choice to them.
    fn auto_pick_sole_account(&mut self) {
        if self.auto_picked || self.selected.is_some() || self.state() != AuthState::Idle {
            return;
        }
        if let [only] = self.users.as_slice() {
            self.auto_picked = true;
            let user = only.clone();
            self.selected = Some(user.clone());
            self.auth.begin(&user);
        }
    }

    fn refresh_clock(&mut self) {
        self.clock = clock::face(self.format, now_secs());
    }

    fn state(&self) -> AuthState {
        self.auth.state()
    }

    /// Called every frame. Once the backend is back at rest the screen forgets
    /// the account and the typed text, so nothing lingers on a screen nobody is at.
    fn settle(&mut self) {
        if self.state() == AuthState::Idle {
            self.selected = None;
            if !self.secret.is_empty() {
                self.secret.clear();
            }
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Attach(id) => return glass::attach_window(id).map(|_| Msg::Attached),
            Msg::Attached => {}
            Msg::Frame(now) => {
                self.stage.step(now);
                self.settle();
                if self.state() == AuthState::Granted {
                    return iced::exit();
                }
            }
            Msg::Tick => {
                self.auto_pick_sole_account();
                self.refresh_clock();
                if self.state() == AuthState::Granted {
                    return iced::exit();
                }
            }
            Msg::Resize(size) => self.stage.resize(size, Instant::now()),
            Msg::Glance(Some(snapshot)) => {
                self.stage.set_devices(snapshot.batteries.len(), Instant::now());
                self.glance = snapshot;
            }
            Msg::Glance(None) => {}
            Msg::Pick(user) => {
                self.menu = None;
                if matches!(self.state(), AuthState::Idle | AuthState::Refused(_)) {
                    self.selected = Some(user.clone());
                    self.secret.clear();
                    self.auth.begin(&user);
                }
            }
            Msg::Typed(text) => {
                if self.state().takes_keys() {
                    self.secret.push_str(text.as_str());
                }
            }
            Msg::Backspace => {
                if self.state().takes_keys() {
                    self.secret.pop();
                }
            }
            Msg::Submit => {
                if matches!(self.state(), AuthState::Prompting | AuthState::Refused(_))
                    && !self.secret.is_empty()
                {
                    let secret = self.secret.take();
                    self.auth.submit(secret);
                }
            }
            Msg::Cancel => {
                // Escape first closes an open menu; the sign-in is untouched.
                if self.menu.take().is_some() {
                    return Task::none();
                }
                self.secret.clear();
                self.selected = None;
                self.auth.cancel();
            }
            Msg::Power(action) => {
                self.menu = None;
                self.auth.power(action);
            }
            Msg::Menu(open) => self.menu = open,
            Msg::PickSession(id) => {
                self.menu = None;
                // Only before an account is chosen: the command is fixed when a
                // sign-in starts, so a choice after that would not be the one run.
                if self.state() == AuthState::Idle && self.sessions.iter().any(|s| s.id == id) {
                    self.auth.choose_session(&id);
                    self.session = Some(id);
                }
            }
        }
        Task::none()
    }

    pub(crate) fn subscription(&self) -> Subscription<Msg> {
        let busy = self.state().busy();
        let mut subs = vec![
            Subscription::run(ticks),
            window::resize_events().map(|(_, size)| Msg::Resize(size)),
            glass::xdg_window().map(Msg::Attach),
            event::listen_with(key),
        ];
        if !self.glance_fixed {
            subs.push(Subscription::run(glance::poll).map(Msg::Glance));
        }
        // Frames are asked for only while something moves or is being waited on.
        if busy || self.stage.animating(Instant::now()) {
            subs.push(window::frames().map(Msg::Frame));
        }
        Subscription::batch(subs)
    }

    pub(crate) fn style(&self, _theme: &iced::Theme) -> iced::theme::Style {
        // Glass: the compositor draws the ground, so the window stays clear.
        // Without it the ground is opaque, drawn here.
        let background = if glass::available() {
            Color::TRANSPARENT
        } else {
            to_iced(self.pal.base)
        };
        iced::theme::Style {
            background_color: background,
            text_color: to_iced(self.pal.text),
        }
    }
}

/// One tick a second, for the clock face.
fn ticks() -> impl Stream<Item = Msg> {
    iced::stream::channel(1, |mut out: Sender<Msg>| async move {
        std::thread::spawn(move || loop {
            if let Err(e) = out.try_send(Msg::Tick) {
                if e.is_disconnected() {
                    break;
                }
            }
            std::thread::sleep(TICK);
        });
        std::future::pending::<()>().await
    })
}

/// Keys to messages. Named keys drive the form; printable text is offered to
/// the field, which takes it only while it is open.
fn key(event: Event, _status: event::Status, _id: window::Id) -> Option<Msg> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key, modifiers, text, ..
    }) = event
    else {
        return None;
    };
    // Once, for the journal: a key reached the client. Never which key.
    static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !FIRST.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!("ec-greeter-ui: first key event received (content not logged)");
    }
    match key {
        Key::Named(Named::Enter) => Some(Msg::Submit),
        Key::Named(Named::Backspace) => Some(Msg::Backspace),
        Key::Named(Named::Escape) => Some(Msg::Cancel),
        _ if modifiers.control() || modifiers.alt() || modifiers.logo() => None,
        _ => text.as_deref().and_then(Typed::new).map(Msg::Typed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(users: &[&str]) -> App {
        let auth = FakeAuth::new(users);
        let list = auth.users();
        App::assemble(
            Layout::default(),
            None,
            clock::format_of(None),
            DEFAULT_GREETING.to_owned(),
            list,
            Vec::new(),
            Box::new(auth),
        )
    }

    /// Two accounts and two sessions; the first session is the default.
    fn picker() -> App {
        let auth = FakeAuth::with_answer(&["robin", "sam"], Duration::ZERO)
            .with_sessions(&[("abyss.desktop", "Abyss"), ("other.desktop", "Other")]);
        let users = auth.users();
        let sessions = auth.sessions();
        App::assemble(
            Layout::default(),
            None,
            clock::format_of(None),
            DEFAULT_GREETING.to_owned(),
            users,
            sessions,
            Box::new(auth),
        )
    }

    /// The default layout without its account picker.
    fn no_picker() -> Layout {
        let mut l = Layout::default();
        assert!(l.remove_for(ec_layout::Kind::Users, 1));
        l
    }

    #[test]
    fn the_account_picker_may_go_only_with_one_account() {
        assert!(usable(&no_picker(), 1), "one account: the picker is optional");
        assert!(
            !usable(&no_picker(), 2),
            "two accounts: the way in must stay visible"
        );
        assert!(!usable(&no_picker(), 0));
        assert!(usable(&Layout::default(), 2));
        assert!(usable(&Layout::default(), 1), "a picker is always allowed");
    }

    #[test]
    fn a_sole_account_opens_without_a_picker_tile() {
        let mut a = App::assemble(
            no_picker(),
            None,
            clock::format_of(None),
            DEFAULT_GREETING.to_owned(),
            vec!["robin".to_owned()],
            Vec::new(),
            Box::new(FakeAuth::new(&["robin"])),
        );
        let _ = a.update(Msg::Tick);
        assert_eq!(a.selected.as_deref(), Some("robin"));
    }

    #[test]
    fn a_layout_the_account_count_refuses_falls_back_whole() {
        // Two accounts and no picker: the operator's layout is refused, not trimmed.
        let settings = Settings {
            layout: Some(no_picker()),
            ..Settings::default()
        };
        let a = App::new(settings, Box::new(FakeAuth::new(&["robin", "sam"])));
        assert_eq!(a.stage.layout(), &Layout::default());
        // One account: the same layout is what the screen draws.
        let settings = Settings {
            layout: Some(no_picker()),
            ..Settings::default()
        };
        let a = App::new(settings, Box::new(FakeAuth::new(&["robin"])));
        assert_eq!(a.stage.layout(), &no_picker());
    }

    #[test]
    fn the_only_account_is_opened_without_a_click() {
        let mut a = app(&["robin"]);
        let _ = a.update(Msg::Tick);
        assert_eq!(a.selected.as_deref(), Some("robin"));
        assert!(a.state() != AuthState::Idle);
    }

    #[test]
    fn several_accounts_wait_for_a_choice() {
        let mut a = app(&["robin", "sam"]);
        let _ = a.update(Msg::Tick);
        assert!(a.selected.is_none());
        assert_eq!(a.state(), AuthState::Idle);
    }

    #[test]
    fn cancel_is_not_undone_by_the_next_tick() {
        let mut a = app(&["robin"]);
        let _ = a.update(Msg::Tick);
        let _ = a.update(Msg::Cancel);
        let _ = a.update(Msg::Tick);
        assert!(a.selected.is_none());
    }

    #[test]
    fn the_default_session_is_named_until_one_is_picked() {
        let mut a = picker();
        assert_eq!(a.session_name(), Some("Abyss"));
        let _ = a.update(Msg::PickSession("other.desktop".into()));
        assert_eq!(a.session_name(), Some("Other"));
        assert_eq!(a.session.as_deref(), Some("other.desktop"));
    }

    #[test]
    fn an_unknown_session_id_is_ignored() {
        let mut a = picker();
        let _ = a.update(Msg::PickSession("../../evil".into()));
        assert_eq!(a.session, None);
        assert_eq!(a.session_name(), Some("Abyss"));
    }

    #[test]
    fn the_session_is_fixed_once_a_sign_in_starts() {
        let mut a = picker();
        let _ = a.update(Msg::Pick("robin".into()));
        assert!(a.state() != AuthState::Idle);
        let _ = a.update(Msg::PickSession("other.desktop".into()));
        assert_eq!(a.session, None, "no pick while a sign-in runs");
    }

    #[test]
    fn escape_closes_the_session_list_before_it_cancels_a_sign_in() {
        let mut a = picker();
        let _ = a.update(Msg::Pick("robin".into()));
        a.menu = Some(Menu::Session);
        let _ = a.update(Msg::Cancel);
        assert_eq!(a.menu, None);
        assert!(a.state() != AuthState::Idle, "the sign-in is untouched");
        assert_eq!(a.selected.as_deref(), Some("robin"));
    }

    #[test]
    fn the_session_choice_survives_a_cancel_in_the_same_run() {
        let mut a = picker();
        let _ = a.update(Msg::PickSession("other.desktop".into()));
        let _ = a.update(Msg::Cancel);
        assert_eq!(a.session_name(), Some("Other"));
    }
}
