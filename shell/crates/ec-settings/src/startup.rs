// SPDX-License-Identifier: AGPL-3.0-only
//! Settings > System > Startup: what the machine shows between power-on and
//! the login screen (`ec-boot`).
//!
//! Three switches and a reset. The choice lives in `/etc/eclipse/boot.conf`
//! (world-readable); only `ec-boot-apply` writes it, through
//! `pkexec`, so every change is a polkit prompt and there is no Apply. A switch
//! shows what it was asked to become while the prompt is open, with every
//! control held; a dismissed prompt puts it back without a word, and any other
//! failure puts it back and says why on the page.
//!
//! Hero shape: a status grid (menu, messages, colours) over the console's own
//! sixteen colours. The one live yellow is the switches that are on; the
//! swatch strip is the console's palette, the single place a colour is not
//! chrome.

use std::path::Path;
use std::sync::Arc;

use ec_boot::BootConfig;
use iced::widget::{column, container, row, text, Row, Space};
use iced::{Alignment, Color, Element, Length, Task, Theme};

use ec_ui::theme;
use ec_ui::tokens::{color, font, size, space};
use ec_ui::widget::{
    glass_panel as panel, hairline, list_row_at, micro_label, pick_pill, status_cell, status_grid, swatch,
    Toggle,
};

use crate::app::{App, Message};
use crate::login_screen::{pkexec, Outcome, Runner};

/// The line under the controls.
pub const NOTE: &str = "Takes effect at next startup.";

/// Which switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Menu,
    Messages,
    Palette,
}

/// What was asked of the helper, and so what the page becomes if it succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Set(BootConfig),
    Reset,
}

/// One run of the helper: argv after `pkexec`, then stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub argv: [&'static str; 2],
    pub stdin: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Set(Field, bool),
    Reset,
    Done(Request, Outcome),
    /// The worker vanished; free the page.
    Lost,
}

/// The page's state.
#[derive(Debug, Clone)]
pub struct Startup {
    /// What `boot.conf` holds.
    pub conf: BootConfig,
    /// Whether the helper is on this machine at all.
    pub installed: bool,
    /// The change waiting on the prompt or the helper.
    pub pending: Option<Request>,
    /// The last failure, in a sentence.
    pub error: Option<String>,
    /// The desktop accent, `0xrrggbb`, sent with every change.
    pub accent: u32,
}

impl Default for Startup {
    fn default() -> Self {
        Startup {
            conf: BootConfig::default(),
            installed: false,
            pending: None,
            error: None,
            accent: BootConfig::default().accent,
        }
    }
}

/// The accent the panes are painted in.
fn live_accent() -> u32 {
    let c = color::accent();
    let q = |v: f32| (v * 255.0).round() as u32;
    q(c.r) << 16 | q(c.g) << 8 | q(c.b)
}

impl Startup {
    /// Read the saved choice and look for the helper.
    pub fn read(root: &Path) -> Startup {
        Startup {
            conf: BootConfig::read(root),
            installed: installed(root),
            pending: None,
            error: None,
            accent: live_accent(),
        }
    }

    /// The defaults, in the desktop accent.
    fn defaults(&self) -> BootConfig {
        BootConfig {
            accent: self.accent,
            ..BootConfig::default()
        }
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// What the switches show: the asked-for state while the helper runs.
    pub fn shown(&self) -> BootConfig {
        match self.pending {
            Some(Request::Set(c)) => c,
            Some(Request::Reset) => self.defaults(),
            None => self.conf,
        }
    }

    /// Whether any console text can appear, so the colours can be seen.
    pub fn text_shown(&self) -> bool {
        let c = self.shown();
        c.menu || c.messages
    }

    /// Start a request. `None` when the page is busy, the helper is missing, or
    /// a switch is set to what it already holds.
    pub fn begin(&mut self, req: Request) -> Option<Job> {
        if self.busy() || !self.installed {
            return None;
        }
        if req == Request::Set(self.conf) {
            return None;
        }
        let job = match req {
            Request::Set(c) => Job {
                argv: [ec_boot::HELPER, "apply"],
                stdin: c.render().into_bytes(),
            },
            // `reset` would restore the shipped accent too, so keep ours.
            Request::Reset if self.accent != BootConfig::default().accent => Job {
                argv: [ec_boot::HELPER, "apply"],
                stdin: self.defaults().render().into_bytes(),
            },
            Request::Reset => Job {
                argv: [ec_boot::HELPER, "reset"],
                stdin: Vec::new(),
            },
        };
        self.error = None;
        self.pending = Some(req);
        Some(job)
    }

    /// The helper finished. A dismissed prompt leaves no trace.
    pub fn finish(&mut self, req: Request, outcome: &Outcome) {
        if self.pending != Some(req) {
            return;
        }
        self.pending = None;
        match outcome {
            Outcome::Done => {
                self.conf = match req {
                    Request::Set(c) => c,
                    Request::Reset => self.defaults(),
                };
            }
            Outcome::Dismissed => {}
            other => self.error = Some(message(other)),
        }
    }

    /// The request for flipping one switch.
    pub fn flipped(&self, field: Field, on: bool) -> Request {
        let mut c = BootConfig {
            accent: self.accent,
            ..self.conf
        };
        match field {
            Field::Menu => c.menu = on,
            Field::Messages => c.messages = on,
            Field::Palette => c.palette = on,
        }
        Request::Set(c)
    }
}

/// The sentence for a failed run. Dismissal has none.
pub fn message(o: &Outcome) -> String {
    match o {
        Outcome::Done | Outcome::Dismissed => String::new(),
        Outcome::NotAuthorised => "Not authorised. Nothing was changed.".into(),
        Outcome::Invalid => "The startup settings were refused as invalid. Nothing was changed.".into(),
        Outcome::Failed(why) => format!("Could not change the startup settings: {why}."),
    }
}

/// Run one job through `run`.
pub fn run_job(run: &Runner, job: &Job) -> Outcome {
    match run(&job.argv, &job.stdin) {
        Ok(code) => Outcome::from_exit(code),
        Err(e) => Outcome::Failed(format!("could not start pkexec: {e}")),
    }
}

/// Whether the helper is installed under `root`. A debug build with the stub
/// runner (`SETTINGS_STUB_RUNNER`) counts as installed so a screenshot session
/// can drive the page.
fn installed(root: &Path) -> bool {
    #[cfg(debug_assertions)]
    if std::env::var_os("SETTINGS_STUB_RUNNER").is_some() {
        return true;
    }
    root.join(ec_boot::HELPER.trim_start_matches('/')).exists()
}

pub fn runner() -> Arc<Runner> {
    #[cfg(debug_assertions)]
    if std::env::var_os("SETTINGS_STUB_RUNNER").is_some() {
        return Arc::new(|_, _| Ok(Some(0)));
    }
    Arc::new(pkexec)
}

fn msg(m: Msg) -> Message {
    Message::Startup(m)
}

/// Read the machine's choice; on entering the page.
pub fn load(app: &mut App) {
    // A run in flight owns the page; its result will say what is true.
    if app.startup.busy() {
        return;
    }
    app.startup = Startup::read(Path::new("/"));
}

pub fn update(app: &mut App, m: Msg) -> Task<Message> {
    // The accent may have changed since the page was entered.
    if matches!(m, Msg::Set(..) | Msg::Reset) {
        app.startup.accent = live_accent();
    }
    let req = match m {
        Msg::Set(field, on) => app.startup.flipped(field, on),
        Msg::Reset => Request::Reset,
        Msg::Done(req, outcome) => {
            app.startup.finish(req, &outcome);
            return Task::none();
        }
        Msg::Lost => {
            app.startup.pending = None;
            return Task::none();
        }
    };
    let Some(job) = app.startup.begin(req) else {
        return Task::none();
    };
    let run = runner();
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run_job(&*run, &job));
    });
    Task::perform(async move { rx.await.ok() }, move |r| match r {
        Some(o) => msg(Msg::Done(req, o)),
        None => msg(Msg::Lost),
    })
}

pub fn status(app: &App) -> (String, String) {
    let s = &app.startup;
    if !s.installed {
        return ("not installed".into(), "cannot change here".into());
    }
    let c = s.shown();
    (
        format!("menu {}", if c.menu { "shown" } else { "hidden" }),
        format!(
            "messages {} \u{b7} {} colours",
            if c.messages { "shown" } else { "quiet" },
            if c.palette { "warm" } else { "stock" }
        ),
    )
}

// -------------------------------------------------------------------- view

fn small<'a>(t: impl Into<String>) -> iced::widget::Text<'a, Theme> {
    text(t.into()).font(font::UI).size(size::BODY_SMALL)
}

fn caption<'a>(t: &str) -> Element<'a, Message, Theme> {
    container(small(t).style(theme::text_tertiary))
        .padding(iced::Padding::from([0.0, space::CARD]).bottom(space::ROW_Y))
        .into()
}

/// The console's sixteen colours, in ANSI order.
fn strip<'a>() -> Element<'a, Message, Theme> {
    let mut r = Row::new().spacing(space::LINE_GAP);
    let shown = BootConfig {
        accent: live_accent(),
        ..BootConfig::default()
    };
    for c in shown.vt_palette() {
        r = r.push(swatch(Color::from_rgb8(c[0], c[1], c[2])));
    }
    r.wrap().into()
}

fn hero(app: &App) -> Element<'_, Message, Theme> {
    let s = &app.startup;
    let c = s.shown();
    let cells = vec![
        status_cell(
            "boot menu",
            if c.menu { "shown" } else { "hidden" },
            if c.menu {
                "a few seconds at power-on"
            } else {
                "any key reveals it"
            },
            false,
        ),
        status_cell(
            "messages",
            if c.messages { "shown" } else { "quiet" },
            if c.messages {
                "kernel and system text"
            } else {
                "failures still appear"
            },
            false,
        ),
        status_cell(
            "console colours",
            if c.palette { "warm" } else { "stock" },
            if s.text_shown() {
                "on the text above"
            } else {
                "no text to colour"
            },
            false,
        ),
    ];
    let console: Element<'_, Message, Theme> = if c.palette {
        strip()
    } else {
        small("The console uses its stock colours.")
            .style(theme::text_tertiary)
            .into()
    };
    panel(
        app.glass_radius,
        app.hairline_cards,
        column![
            micro_label("from power-on to login"),
            status_grid(cells, 3),
            console
        ]
        .spacing(space::ROW_Y),
    )
}

fn switch<'a>(on: bool, enabled: bool, field: Field) -> Element<'a, Message, Theme> {
    if enabled {
        Toggle::new(on, move |v| msg(Msg::Set(field, v))).into()
    } else {
        Toggle::locked(on).into()
    }
}

fn controls(app: &App) -> Element<'_, Message, Theme> {
    let s = &app.startup;
    let c = s.shown();
    let live = s.installed && !s.busy();
    let colours_dim = !s.text_shown();
    let mut col = column![
        list_row_at("Show boot menu", switch(c.menu, live, Field::Menu), !s.installed),
        caption("Hidden by default. Press any key at power-on to reveal it either way."),
        hairline(),
        list_row_at(
            "Show startup messages",
            switch(c.messages, live, Field::Messages),
            !s.installed
        ),
        caption("The text lines before the login screen. Failures always appear."),
        hairline(),
        list_row_at(
            "Warm console colours",
            switch(c.palette, live, Field::Palette),
            colours_dim || !s.installed
        ),
        caption("Your accent, orange and red instead of the stock palette. Only visible when the menu or startup messages show text."),
        hairline(),
    ];
    let reset = pick_pill(
        "Reset to default",
        false,
        (live && s.conf != s.defaults()).then(|| msg(Msg::Reset)),
    );
    let foot: Element<'_, Message, Theme> = if !s.installed {
        small("Not installed on this system: the startup helper is missing, so nothing here can be changed.")
            .style(theme::text_tertiary)
            .into()
    } else if s.busy() {
        small("Waiting for authorisation\u{2026}")
            .style(theme::text_secondary)
            .into()
    } else {
        small(NOTE).style(theme::text_tertiary).into()
    };
    col = col.push(
        container(
            row![container(foot).width(Length::Fill), reset]
                .spacing(space::CONTROL_GAP)
                .align_y(Alignment::Center),
        )
        .padding([space::ROW_Y, space::CARD]),
    );
    if let Some(e) = &s.error {
        col = col.push(container(small(e.clone()).style(theme::text_danger)).padding([0.0, space::CARD]));
    }
    panel(app.glass_radius, app.hairline_cards, col.spacing(space::LINE_GAP))
}

pub fn blocks(app: &App) -> Vec<Element<'_, Message, Theme>> {
    vec![hero(app), controls(app), Space::new().height(0.0).into()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn page() -> Startup {
        Startup {
            installed: true,
            ..Startup::default()
        }
    }

    type Calls = Arc<Mutex<Vec<(Vec<String>, Vec<u8>)>>>;

    fn fake(code: Option<i32>) -> (Arc<Runner>, Calls) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let c = calls.clone();
        let r: Arc<Runner> = Arc::new(move |argv, stdin| {
            c.lock()
                .unwrap()
                .push((argv.iter().map(|s| s.to_string()).collect(), stdin.to_vec()));
            Ok(code)
        });
        (r, calls)
    }

    #[test]
    fn flip_runs_apply_with_the_rendered_config_and_commits_on_success() {
        let mut p = page();
        let req = p.flipped(Field::Menu, true);
        let job = p.begin(req).expect("job");
        assert!(p.busy());
        // The switch shows the asked-for state while it waits.
        assert!(p.shown().menu && !p.conf.menu);
        let (r, calls) = fake(Some(0));
        let o = run_job(&*r, &job);
        assert_eq!(
            calls.lock().unwrap()[0].0,
            vec![ec_boot::HELPER.to_string(), "apply".into()]
        );
        assert_eq!(calls.lock().unwrap()[0].1, b"menu=on\nmessages=off\npalette=on\n");
        p.finish(req, &o);
        assert!(!p.busy() && p.conf.menu && p.error.is_none());
    }

    #[test]
    fn dismissed_prompt_reverts_silently() {
        let mut p = page();
        let req = p.flipped(Field::Messages, true);
        let job = p.begin(req).unwrap();
        let (r, _) = fake(Some(126));
        p.finish(req, &run_job(&*r, &job));
        assert_eq!(p.conf, BootConfig::default());
        assert_eq!(p.shown(), BootConfig::default());
        assert!(p.error.is_none() && !p.busy());
    }

    #[test]
    fn failures_revert_and_say_why() {
        for (code, want) in [
            (Some(127), "Not authorised"),
            (Some(2), "invalid"),
            (Some(3), "status 3"),
            (None, "killed"),
        ] {
            let mut p = page();
            let req = p.flipped(Field::Palette, false);
            let job = p.begin(req).unwrap();
            let (r, _) = fake(code);
            p.finish(req, &run_job(&*r, &job));
            assert_eq!(p.conf, BootConfig::default(), "{code:?}");
            assert!(p.error.as_deref().unwrap().contains(want), "{code:?}");
        }
        let mut p = page();
        let req = p.flipped(Field::Menu, true);
        let job = p.begin(req).unwrap();
        let bad: Arc<Runner> = Arc::new(|_, _| Err(std::io::Error::other("no pkexec")));
        p.finish(req, &run_job(&*bad, &job));
        assert!(p.error.as_deref().unwrap().contains("no pkexec"));
    }

    #[test]
    fn busy_page_takes_no_second_request_and_a_new_one_clears_the_error() {
        let mut p = page();
        p.error = Some("old".into());
        let a = p.flipped(Field::Menu, true);
        assert!(p.begin(a).is_some());
        assert!(p.error.is_none());
        assert!(p.begin(p.flipped(Field::Messages, true)).is_none());
        assert!(p.begin(Request::Reset).is_none());
    }

    #[test]
    fn reset_runs_reset_without_stdin_and_restores_the_default() {
        let mut p = page();
        p.conf = BootConfig {
            menu: true,
            messages: true,
            palette: false,
            ..BootConfig::default()
        };
        let job = p.begin(Request::Reset).unwrap();
        assert_eq!(job.argv, [ec_boot::HELPER, "reset"]);
        assert!(job.stdin.is_empty());
        assert_eq!(p.shown(), BootConfig::default());
        p.finish(Request::Reset, &Outcome::Done);
        assert_eq!(p.conf, BootConfig::default());
    }

    #[test]
    fn the_accent_travels_with_a_change_and_survives_a_reset() {
        let mut p = page();
        p.accent = 0x4f9fe0;
        let job = p.begin(p.flipped(Field::Menu, true)).unwrap();
        assert_eq!(job.stdin, b"menu=on\nmessages=off\npalette=on\naccent=4f9fe0\n");
        p.pending = None;
        let job = p.begin(Request::Reset).unwrap();
        assert_eq!(job.argv, [ec_boot::HELPER, "apply"]);
        assert_eq!(job.stdin, b"menu=off\nmessages=off\npalette=on\naccent=4f9fe0\n");
    }

    #[test]
    fn missing_helper_offers_nothing_and_an_unchanged_switch_is_a_no_op() {
        let mut p = Startup::default();
        assert!(p.begin(Request::Reset).is_none());
        let mut p = page();
        assert!(p.begin(Request::Set(p.conf)).is_none());
        assert!(!p.busy());
    }

    #[test]
    fn stale_result_is_ignored() {
        let mut p = page();
        let req = p.flipped(Field::Menu, true);
        p.finish(req, &Outcome::Done);
        assert!(!p.conf.menu);
    }

    #[test]
    fn helper_presence_is_read_under_the_root() {
        let dir = std::env::temp_dir().join(format!("ec-startup-{}", std::process::id()));
        let helper = dir.join(ec_boot::HELPER.trim_start_matches('/'));
        assert!(
            !installed(&dir) || cfg!(debug_assertions) && std::env::var_os("SETTINGS_STUB_RUNNER").is_some()
        );
        std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
        std::fs::write(&helper, b"").unwrap();
        assert!(installed(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_shown_gates_the_colours_caption() {
        let mut p = page();
        assert!(!p.text_shown());
        p.conf.messages = true;
        assert!(p.text_shown());
    }
}
