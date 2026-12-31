// SPDX-License-Identifier: AGPL-3.0-only
//! State, messages and view.
//!
//! Every target is one glass sheet, centred: a glyph disc, a title, at most
//! one short line (the network, the device, or the command a terminal will
//! run), then the starred field (or the code itself) and the pills. A Terminal
//! request that cannot be trusted as usual adds one warning chip. A quiet
//! "Details" link under the pills, folded at first, opens the request's two
//! blocks (ADR 0053): what Apotheosis verified, and what the program claims.
//! When the parent check failed there is one block, labelled unverified. The
//! window is fitted to the sheet's measured height (min == max). Nothing moves on the
//! client's side: the compositor animates the window in, and a glass pane that
//! moved under it would land apart from its content.
//!
//! Accent ledger: the one yellow is the committing pill ("Connect" / "Pair" /
//! "Save" / "Allow"). A `Show` window commits nothing, so there it moves to
//! the code the human has to type; a flagged Terminal request spends it on its
//! warning chip and leaves the pill plain. A refusal is `DANGER`, which is not
//! the accent.

use std::fmt;

use std::time::Duration;

use iced::widget::{column, container, row, scrollable, sensor, text, text_input, Column, Space};
use iced::{Alignment, Element, Length, Subscription, Task, Theme};

use ec_ui::icons::Icon;
use ec_ui::theme;
use ec_ui::theme::CellTone;
use ec_ui::tokens::{font, prompt, radius, secret, size, space};
use ec_ui::widget::{
    disclosure, glass_card, glyph_disc, mono_words, provenance_chip, secret_field_pane, sheet_pill,
    starred_input, FieldState,
};

use crate::terminal::{TerminalAsk, UNVERIFIED_NOTE};
use crate::{clean, clean_tail, service, Buffer, Target};

const FIELD: &str = "secret";
/// The band's mono marker. A caret, not a word: at prompt scale a word
/// reads as placeholder text.
const MARKER: &str = "›";
/// The note when the field is at its longest and refused a keystroke.
const FULL: &str = "Maximum length reached.";
/// The field's placeholder once its value is with the service.
const SENT: &str = "sent";
/// The field's placeholder once the service has kept the value.
const STORED: &str = "stored";
/// How long a stored API key's window says so before it closes: long
/// enough to read one word, short enough not to be a second dialog.
const SAVED_FOR: std::time::Duration = std::time::Duration::from_millis(900);
/// New size limits are double-buffered: long enough for the frame that
/// commits them.
const PIN_SETTLE: Duration = Duration::from_millis(60);

#[derive(Clone)]
pub enum Message {
    /// The compositor's theme moved and the palette was re-applied (ADR 0084);
    /// nothing to do but let the views rebuild.
    ThemeChanged,
    /// The glass capability flipped (`decoration.blur.mode`). Nothing to do:
    /// the message itself redraws the window so it picks up the new ground
    /// (GLASS-04).
    GlassCapability,
    /// The field's whole new value. Never `Debug`-printed: see the impl.
    Typed(String),
    Submit,
    /// The service's verdict on the one attempt in flight.
    Done(Result<(), String>),
    Cancel,
    /// Open or fold a Terminal sheet's details.
    Details,
    /// The success note has been read; the window goes.
    Close,
    /// The sheet's natural size: the window is fitted to it.
    Measured(iced::Size),
    /// The new size limits have been committed.
    Pinned,
    /// Bind compositor glass to the window, and its answer.
    GlassWindow(iced::window::Id),
    GlassReady(bool),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Message::Typed(_) => f.write_str("Typed(<redacted>)"),
            Message::Submit => f.write_str("Submit"),
            Message::Done(r) => write!(f, "Done({r:?})"),
            Message::Cancel => f.write_str("Cancel"),
            Message::Close => f.write_str("Close"),
            Message::Details => f.write_str("Details"),
            Message::ThemeChanged => f.write_str("ThemeChanged"),
            Message::GlassCapability => f.write_str("GlassCapability"),
            Message::Measured(s) => write!(f, "Measured({s:?})"),
            Message::Pinned => f.write_str("Pinned"),
            Message::GlassWindow(id) => write!(f, "GlassWindow({id:?})"),
            Message::GlassReady(on) => write!(f, "GlassReady({on})"),
        }
    }
}

pub struct App {
    target: Target,
    typed: Buffer,
    /// The last refusal, in words. Never contains the secret.
    problem: Option<String>,
    /// An attempt is with the service. A second Submit waits for its answer
    /// rather than racing it.
    pending: bool,
    /// The last keystroke was refused because the field is at its longest; the
    /// note says so instead of the field going silently deaf.
    full: bool,
    /// The service took it. Only an API key window lingers on this (the
    /// key has no other visible effect); the rest close at once.
    saved: bool,
    /// A Terminal sheet's details are open. Folded at first.
    details: bool,
    /// The compositor draws its blur behind the window: the ground is the live
    /// window tint, else opaque.
    blur: bool,
    /// The compositor's live corner radius, so the sheet's own pane is
    /// concentric with the window's.
    rounding: f32,
    /// The sheet's glyph, looked up once.
    icon: Icon,
    /// The window height last asked for.
    height: f32,
    /// How long a cell's hover and press take; zero under reduce-motion.
    hover: Duration,
}

impl App {
    pub fn new(target: Target) -> (Self, Task<Message>) {
        let (rounding, blur) = ec_ui::ipc::fetch_glass();
        let blur = blur.unwrap_or(false);
        if blur {
            ec_ui::ipc::sync_surface_now();
        }
        let icon = target.glyph();
        let height = window_size(&target).height;
        let reduce = ec_ui::ipc::fetch_reduce_motion().unwrap_or(false);
        #[allow(unused_mut)]
        let mut app = Self {
            hover: if reduce {
                Duration::ZERO
            } else {
                Duration::from_millis(secret::HOVER_MS)
            },
            blur,
            rounding: rounding.unwrap_or(radius::WINDOW),
            icon,
            height,
            target,
            typed: Buffer::default(),
            problem: None,
            full: false,
            pending: false,
            saved: false,
            details: false,
        };
        // Debug-build fixture: open already waiting on the service, so the
        // pending state can be looked at without sending anything anywhere.
        #[cfg(debug_assertions)]
        match std::env::var("SECRET_PROMPT_PREVIEW").as_deref() {
            Ok("pending") => app.pending = true,
            Ok("saved") => app.saved = true,
            // A dummy value, so the masking can be looked at. Never a real secret.
            Ok("typed") => app.typed.replace("x".repeat(9)),
            Ok("typed-long" | "typed-select") => app.typed.replace("x".repeat(70)),
            Ok("full") => {
                app.typed.replace("x".repeat(crate::terminal::MAX_SECRET));
                app.full = true;
            }
            Ok("refused") => app.problem = Some("The secret store is locked. Unlock it first.".to_owned()),
            _ => {}
        }
        // The window exists for one keystroke sequence; it opens ready for it.
        #[allow(unused_mut)]
        let mut task = iced::widget::operation::focus(FIELD);
        #[cfg(debug_assertions)]
        if std::env::var("SECRET_PROMPT_PREVIEW").as_deref() == Ok("typed-select") {
            task = task.chain(iced::widget::operation::select_range(FIELD, 40, 58));
        }
        #[cfg(debug_assertions)]
        if let Ok(path) = std::env::var("SECRET_PROMPT_SHOT") {
            task = Task::batch([task, preview_shot(path)]);
        }
        (app, task)
    }

    pub fn title(&self) -> &'static str {
        self.target.title()
    }
}

/// Debug builds only: read the window's frame back after a moment, write it
/// to `path` as `WxH\n` and raw RGBA, and exit — the screenshot loop on a
/// host with no screencopy client. The field is empty in every fixture, so
/// nothing secret can land in the file.
#[cfg(debug_assertions)]
fn preview_shot(path: String) -> Task<Message> {
    let (tx, rx) = iced::futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(3250));
        let _ = tx.send(());
    });
    Task::perform(
        async move {
            let _ = rx.await;
        },
        |()| (),
    )
    .then(|()| iced::window::latest())
    .and_then(iced::window::screenshot)
    .then(move |shot| {
        let head = format!("{}x{}\n", shot.size.width, shot.size.height);
        let _ = std::fs::write(&path, [head.as_bytes(), &shot.rgba[..]].concat());
        iced::exit()
    })
}

pub fn update(app: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::ThemeChanged | Message::GlassCapability => return Task::none(),
        Message::GlassWindow(id) => return ec_ui::glass::attach_window(id).map(Message::GlassReady),
        // Any update redraws, and that frame carries the panes.
        Message::GlassReady(_) => {}
        Message::Details => {
            app.details = !app.details;
            // The press took focus from the field; the field keeps the keys.
            return iced::widget::operation::focus(FIELD);
        }
        Message::Measured(natural) => {
            let h = (natural.height + 2.0 * space::PANE_Y)
                .ceil()
                .min(secret::SHEET_MAX_H);
            if (h - app.height).abs() < 1.0 {
                return Task::none();
            }
            app.height = h;
            return fit(iced::Size::new(secret::SHEET_W, h));
        }
        // `unset_maximized` changes nothing about an unmaximized window, but
        // it is answered with a configure, held to the limits just pinned.
        Message::Pinned => {
            return iced::window::latest().and_then(|id| iced::window::maximize(id, false));
        }
        Message::Typed(new) => {
            if app.target.admits(&new) {
                app.typed.replace(new);
                app.problem = None;
                app.full = false;
            } else {
                // Only a length cap is worth a word; a passkey field refusing a
                // letter is self-evident.
                app.full = matches!(app.target, Target::Terminal(_));
                crate::wipe(new);
            }
        }
        Message::Submit => {
            if app.pending || !app.target.ready(app.typed.as_str()) {
                return Task::none();
            }
            // A display-only window has nothing to send: "Done" just closes.
            if !app.target.answers() {
                return iced::exit();
            }
            // A refused secret is not kept for a second try: the human
            // retypes it, and we hold it for no longer than the one attempt.
            // The join can take tens of seconds, so it runs off this thread.
            app.pending = true;
            let secret = app.typed.take();
            let target = app.target.clone();
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let _ = tx.send(service::submit(&target, secret));
            });
            return Task::perform(
                async move {
                    rx.await
                        .unwrap_or_else(|_| Err("The attempt was lost.".to_owned()))
                },
                Message::Done,
            );
        }
        Message::Done(Ok(())) if matches!(app.target, Target::ApiKey { .. }) => {
            app.pending = false;
            app.saved = true;
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                std::thread::sleep(SAVED_FOR);
                let _ = tx.send(());
            });
            return Task::perform(async move { rx.await.ok() }, |_| Message::Close);
        }
        Message::Done(Ok(())) => return iced::exit(),
        Message::Close => return iced::exit(),
        Message::Done(Err(problem)) => {
            app.pending = false;
            app.problem = Some(problem);
            return iced::widget::operation::focus(FIELD);
        }
        // Saved, and on its way out: nothing left to refuse.
        Message::Cancel if app.saved => return iced::exit(),
        Message::Cancel => {
            app.typed.clear();
            // No-op for a `Show` window: there is no request to refuse.
            service::reject(&app.target);
            return iced::exit();
        }
    }
    Task::none()
}

/// The size the window opens at: matched to the sheet's measured height, so
/// the first fit changes nothing and no pane is ever laid out in a window the
/// wrong size for it.
pub fn window_size(target: &Target) -> iced::Size {
    let mut h = prompt::FIELD_H;
    match target {
        // A name is set in the UI face, a little taller than a command.
        Target::Wifi { .. } | Target::ApiKey { .. } => h = prompt::NAMED_H,
        Target::Terminal(t) => {
            h += prompt::DETAILS_LINK_H;
            if warning(t).is_some() {
                h += prompt::CHIP_ROW_H;
            }
            match purpose(t) {
                Some((_, cmd)) => {
                    let lines = cmd.chars().count().div_ceil(prompt::LINE_CHARS).max(1);
                    h += (lines - 1) as f32 * prompt::CMD_LINE_H;
                }
                None => h -= prompt::SECOND_LINE_H,
            }
        }
        Target::Bluetooth { .. } if !target.takes_input() => {
            h = match target.shown() {
                Some(_) => prompt::CODE_H,
                None => prompt::YES_NO_H,
            };
        }
        _ => {}
    }
    iced::Size::new(secret::SHEET_W, h)
}

/// Pin the window to `size` (min == max), so it is never user-resizable and
/// abyss keeps floating it, then ask for the configure that carries the new
/// size. Never `window::resize`: on Wayland it applies without a `Resized`
/// event, so iced keeps drawing at the old size and the buffer is stretched.
fn fit(size: iced::Size) -> Task<Message> {
    use iced::window;
    let pin = window::latest().and_then(move |id| {
        window::set_min_size(id, None)
            .chain(window::set_max_size(id, None))
            .chain(window::set_min_size(id, Some(size)))
            .chain(window::set_max_size(id, Some(size)))
    });
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(PIN_SETTLE);
        let _ = tx.send(());
    });
    Task::batch([
        pin,
        Task::perform(async move { rx.await.ok() }, |_| Message::Pinned),
    ])
}

pub fn view(app: &App) -> Element<'_, Message, Theme> {
    // The sheet is measured at its natural height inside a scroller, so the
    // measure never depends on the window it sizes. In a window taller than
    // that (tiled) it sits in the middle; in a shorter one it scrolls, and
    // its panes follow the scroll and are cut to it.
    // The side padding is inside the scroller, so its bar runs beside the
    // content and never over a card.
    let padded = container(sheet(app))
        .padding([0.0, space::PANE_X])
        .center_x(Length::Fill);
    let measured = sensor(padded)
        .on_show(Message::Measured)
        .on_resize(Message::Measured);
    let body = ec_ui::glass::scroll_region(
        scrollable(measured)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(space::SCROLLBAR_W)
                    .scroller_width(space::SCROLLBAR_W),
            ))
            .style(theme::eclipse_scrollable),
    );
    // The ground: a compositor glass pane when abyss draws one; else, with
    // blur on, the live window tint over the compositor's blur (its corner
    // mask rounds it), with blur off the opaque base.
    let (blur, rounding) = (app.blur, app.rounding);
    let sheet = glass_card(
        container(body)
            .padding([space::PANE_Y, 0.0])
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(move |th: &Theme| theme::bare_container_if_glass(ground(blur, rounding)(th))),
        CellTone::Plain,
        rounding,
    );
    ec_ui::glass::root_sole(sheet).into()
}

/// The window's ground style.
fn ground(blur: bool, rounding: f32) -> impl Fn(&Theme) -> iced::widget::container::Style {
    move |th: &Theme| {
        if blur {
            theme::window_pane(true)(th)
        } else {
            theme::window(rounding)(th)
        }
    }
}

/// The field's placeholder: where the value went, once it has gone.
fn hint(app: &App) -> &'static str {
    match (app.saved, app.pending) {
        (true, _) => STORED,
        (false, true) => SENT,
        (false, false) => app.target.hint(),
    }
}

/// The note above the pills (only when something needs saying), then the
/// pills, centred.
fn actions(app: &App) -> Element<'_, Message, Theme> {
    let t = &app.target;
    let verb = if app.pending { t.working() } else { t.verb() };
    // A flagged Terminal request spends the yellow on its chip, not here.
    let lit = !matches!(t, Target::Terminal(a) if warning(a).is_some());
    // Nothing to send yet (or already sent): the default action's label dims.
    let ready = !app.pending && t.ready(app.typed.as_str());
    let pills = if app.saved {
        // Done is the only thing left to say; the window is already going.
        row![sheet_pill("Done", false, Some(Message::Close), app.hover)]
    } else if t.answers() {
        row![
            sheet_pill("Cancel", false, Some(Message::Cancel), app.hover),
            sheet_pill(verb, lit, ready.then_some(Message::Submit), app.hover),
        ]
    } else {
        row![sheet_pill(verb, false, Some(Message::Submit), app.hover)]
    }
    .spacing(space::CONTROL_GAP);

    let note: Option<(String, Ink)> = match &app.problem {
        Some(p) => Some((p.clone(), theme::text_danger)),
        None if app.full => Some((FULL.to_owned(), theme::text_secondary)),
        None => None,
    };
    match note {
        Some((note, ink)) => column![text(note).size(size::BODY_SMALL).style(ink).center(), pills]
            .spacing(secret::DISC_GAP)
            .align_x(Alignment::Center)
            .into(),
        None => pills.into(),
    }
}

/// A text style from the theme.
type Ink = fn(&Theme) -> text::Style;

/// The longest command (or host) the line shows.
const COMMAND_MAX: usize = 150;
/// A user name in "as …".
const USER_MAX: usize = 24;
/// A pane title, a detail's value, the full command line, and the pids shown
/// of the ancestry.
const PANE_MAX: usize = 18;
const VALUE_MAX: usize = 32;
const ARGV_MAX: usize = 150;
const CHAIN_MAX: usize = 6;

/// `sudo` options that take a value, so the command after them can be found.
const SUDO_VALUED: &[&str] = &[
    "-u",
    "-g",
    "-C",
    "-D",
    "-h",
    "-p",
    "-r",
    "-t",
    "-T",
    "-U",
    "--user",
    "--group",
    "--close-from",
    "--chdir",
    "--host",
    "--prompt",
    "--role",
    "--type",
    "--command-timeout",
    "--other-user",
];

/// The program's arguments as a person reads them: for `sudo`, the command it
/// will run (its own options skipped); otherwise everything after argv[0].
fn command_after_program(argv: &[String]) -> &[String] {
    let Some((first, rest)) = argv.split_first() else {
        return &[];
    };
    if first.rsplit('/').next() != Some("sudo") {
        return rest;
    }
    let mut i = 0;
    while let Some(a) = rest.get(i) {
        if a == "--" {
            i += 1;
            break;
        }
        if !a.starts_with('-') || a.len() < 2 {
            break;
        }
        i += if SUDO_VALUED.contains(&a.as_str()) { 2 } else { 1 };
    }
    rest.get(i..).unwrap_or(&[])
}

/// argv as one line, an argument with a space in it (or none at all) quoted so
/// the words stay where the program put them.
fn command_line(argv: &[String], max: usize) -> String {
    let words: Vec<String> = argv
        .iter()
        .map(|a| {
            if a.is_empty() || a.chars().any(char::is_whitespace) {
                format!("'{a}'")
            } else {
                a.clone()
            }
        })
        .collect();
    clean(&words.join(" "), max)
}

/// The user `sudo` was told to become, when it is not root (`-u name`,
/// `--user=name`; program text, cleaned and capped).
fn target_user(argv: &[String]) -> Option<String> {
    if argv.first()?.rsplit('/').next() != Some("sudo") {
        return None;
    }
    let mut it = argv.iter().skip(1);
    while let Some(a) = it.next() {
        if a == "--" || !a.starts_with('-') {
            break;
        }
        let named = match a.as_str() {
            "-u" | "--user" => it.next().cloned(),
            _ => a
                .strip_prefix("--user=")
                .or_else(|| a.strip_prefix("-u"))
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        };
        if let Some(u) = named {
            return Some(clean(&u, USER_MAX)).filter(|u| u != "root" && !u.is_empty());
        }
    }
    None
}

/// The one line under a Terminal heading: the host, else the command the
/// password is for. `sudo`'s own options are skipped (its target user, when
/// not root, leads the line); any other program's command is its whole argv.
/// `None` when the program said neither.
fn purpose(ask: &TerminalAsk) -> Option<(Option<String>, String)> {
    let c = &ask.claims;
    if let Some(host) = c
        .host
        .as_deref()
        .map(|h| clean(h, COMMAND_MAX))
        .filter(|h| !h.is_empty())
    {
        return Some((None, host));
    }
    let sudo = c.argv.first().and_then(|a| a.rsplit('/').next()) == Some("sudo");
    let argv = if sudo {
        command_after_program(&c.argv)
    } else {
        &c.argv[..]
    };
    let cmd = command_line(argv, COMMAND_MAX);
    (!cmd.is_empty()).then(|| (target_user(&c.argv).map(|u| format!("as {u}")), cmd))
}

/// What a Terminal request must be flagged for, if anything: facts that did
/// not come from Apotheosis, or a requester that is not in the foreground.
fn warning(ask: &TerminalAsk) -> Option<&'static str> {
    if !ask.verified {
        Some("Unverified request")
    } else if !ask.facts.in_foreground {
        Some("Background process")
    } else {
        None
    }
}

/// A path under `$HOME` as `~/…`.
fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && (path == home || path.starts_with(&format!("{home}/"))) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

/// The account a uid is, as `whoami` names it: its passwd entry, or the
/// number when there is none.
fn user_name(uid: u32) -> String {
    std::fs::read_to_string("/etc/passwd")
        .ok()
        .and_then(|p| {
            p.lines().find_map(|l| {
                let mut f = l.split(':');
                let name = f.next()?;
                let id = f.nth(1)?.parse::<u32>().ok()?;
                (id == uid).then(|| name.to_owned())
            })
        })
        .unwrap_or_else(|| uid.to_string())
}

/// How a detail's value is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Plain,
    /// A caution.
    Warn,
    /// The command line, in mono.
    Command,
}

type Fact = (&'static str, String, Tone);

/// One labelled block of the details.
struct Block {
    title: &'static str,
    note: Option<&'static str>,
    rows: Vec<Fact>,
}

const VERIFIED: &str = "Verified by Apotheosis";
const CLAIMED: &str = "Unverified: the program's claims";
const UNCHECKED: &str = "Unverified";

/// What Apotheosis read from the kernel.
fn kernel_facts(ask: &TerminalAsk) -> Vec<Fact> {
    let f = &ask.facts;
    let mut rows = Vec::new();
    let titles: Vec<String> = [&f.window, &f.tab, &f.pane]
        .into_iter()
        .map(|t| clean(t, PANE_MAX))
        .filter(|t| !t.is_empty())
        .collect();
    if f.pane_id.is_none() {
        rows.push(("Pane", "None (a link)".to_owned(), Tone::Plain));
    } else if !titles.is_empty() {
        rows.push(("Pane", titles.join(" › "), Tone::Plain));
    }
    rows.push(if f.in_foreground {
        ("Foreground", "Yes".to_owned(), Tone::Plain)
    } else {
        ("Foreground", "No, in the background".to_owned(), Tone::Warn)
    });
    if let Some(exe) = &f.exe {
        rows.push(("Program", clean_tail(exe, VALUE_MAX), Tone::Plain));
    }
    // With `sudo -u name` the target is the program's word, not the euid's.
    if target_user(&ask.claims.argv).is_none() {
        rows.push(("Runs as", user_name(f.euid), Tone::Plain));
    }
    rows.push(("Process", format!("pid {}", f.pid), Tone::Plain));
    rows.push((
        "User ids",
        format!("uid {} · euid {}", f.uid, f.euid),
        Tone::Plain,
    ));
    if !f.ancestry.is_empty() {
        let mut chain: Vec<String> = f.ancestry.iter().take(CHAIN_MAX).map(u32::to_string).collect();
        if f.ancestry.len() > CHAIN_MAX {
            chain.push("…".to_owned());
        }
        rows.push(("Parents", chain.join(" ← "), Tone::Plain));
    }
    rows
}

/// What the program says about itself.
fn program_claims(ask: &TerminalAsk) -> Vec<Fact> {
    let c = &ask.claims;
    let mut rows = Vec::new();
    if !c.argv.is_empty() {
        rows.push(("Command", command_line(&c.argv, ARGV_MAX), Tone::Command));
    }
    // No readable executable (setuid `sudo`): the name is the program's own.
    if let (None, Some(a)) = (&ask.facts.exe, c.argv.first()) {
        let name = a.rsplit('/').next().unwrap_or(a);
        rows.push(("Program", clean(name, VALUE_MAX), Tone::Plain));
    }
    if let Some(u) = target_user(&c.argv) {
        rows.push(("Runs as", u, Tone::Plain));
    }
    if let Some(cwd) = c.cwd.as_deref().filter(|d| !d.is_empty()) {
        rows.push(("Folder", clean_tail(&tilde(cwd), VALUE_MAX), Tone::Plain));
    }
    let prompt = clean(&c.prompt, VALUE_MAX);
    if !prompt.is_empty() {
        rows.push(("Prompt", prompt, Tone::Plain));
    }
    if let Some(host) = c
        .host
        .as_deref()
        .map(|h| clean(h, ARGV_MAX))
        .filter(|h| !h.is_empty())
    {
        rows.push(("Host", host, Tone::Plain));
    }
    rows
}

/// The details' blocks (ADR 0053). Nothing is called verified unless the
/// parent check passed; a failed check puts everything in one block.
fn blocks(ask: &TerminalAsk) -> Vec<Block> {
    let block = |title, note, rows| Block { title, note, rows };
    if ask.verified {
        vec![
            block(VERIFIED, None, kernel_facts(ask)),
            block(CLAIMED, None, program_claims(ask)),
        ]
    } else {
        let mut rows = program_claims(ask);
        rows.extend(kernel_facts(ask));
        vec![block(UNCHECKED, Some(UNVERIFIED_NOTE), rows)]
    }
}

/// One block as a quiet inset: its label, its note, then label / value lines.
/// Every value wraps; the sheet scrolls when the whole outgrows the window.
fn block_card<'a>(block: Block) -> Element<'a, Message, Theme> {
    let mut list = Column::new().spacing(secret::DETAILS_ROW_GAP).push(
        text(block.title)
            .font(font::UI_SEMIBOLD)
            .size(size::BODY_SMALL)
            .style(theme::text_primary),
    );
    if let Some(note) = block.note {
        list = list.push(text(note).size(size::BODY_SMALL).style(theme::text_secondary));
    }
    for (label, value, tone) in block.rows {
        let ink: Ink = if tone == Tone::Warn {
            theme::text_danger
        } else {
            theme::text_secondary
        };
        let value: Element<'a, Message, Theme> = if tone == Tone::Command {
            mono_words(&value, ink, Alignment::Start)
        } else {
            text(value)
                .size(size::BODY_SMALL)
                .style(ink)
                .wrapping(text::Wrapping::WordOrGlyph)
                .width(Length::Fill)
                .into()
        };
        list = list.push(row![
            text(label)
                .size(size::BODY_SMALL)
                .style(theme::text_tertiary)
                .width(Length::Fixed(secret::FACT_LABEL_W)),
            container(value).width(Length::Fill),
        ]);
    }
    glass_card(
        container(list)
            .padding(secret::DETAILS_PAD)
            .width(Length::Fill)
            .style(|t| theme::bare_container_if_glass(theme::inset(t))),
        CellTone::Plain,
        radius::INSET,
    )
}

/// The second line: quiet, one line when it fits, wrapped between words when a
/// command is longer than that.
fn second_line<'a>(app: &'a App) -> Option<Element<'a, Message, Theme>> {
    let t = &app.target;
    let (lead, what, mono) = match t {
        Target::Terminal(ask) => {
            let (lead, what) = purpose(ask)?;
            (lead, what, true)
        }
        Target::Bluetooth { .. } => (None, t.subject()?, true),
        _ => (None, t.subject()?, false),
    };
    let full = match lead {
        Some(l) => format!("{l}: {what}"),
        None => what,
    };
    if mono && full.chars().count() > prompt::LINE_CHARS {
        return Some(mono_words(&full, theme::text_secondary, Alignment::Center));
    }
    let line = text(full)
        .style(theme::text_secondary)
        .wrapping(text::Wrapping::None);
    Some(if mono {
        line.font(font::DATA).size(size::MONO).into()
    } else {
        line.size(size::BODY).into()
    })
}

/// The sheet: the glyph disc, the title, its one line, a Terminal warning, the
/// field or the code, the pills, then (Terminal only) the Details link and its
/// blocks, so opening them moves nothing above. Natural height: the window is
/// fitted to it.
///
/// Silhouettes: a disc, centred text, the glass field or a magnitude, the pill
/// row. A Terminal heading and command are program text, cleaned and capped.
fn sheet(app: &App) -> Element<'_, Message, Theme> {
    let t = &app.target;
    let mut col = Column::new()
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .max_width(secret::SHEET_W - 2.0 * space::PANE_X);
    col = col
        .push(glyph_disc(app.icon, secret::DISC, secret::DISC_GLYPH))
        .push(Space::new().height(secret::DISC_GAP))
        .push(
            text(t.heading())
                .font(font::UI_SEMIBOLD)
                .size(size::PROMPT)
                .style(theme::text_primary)
                .center(),
        );

    if let Some(line) = second_line(app) {
        col = col.push(Space::new().height(secret::TITLE_GAP)).push(line);
    }

    if let Target::Terminal(ask) = t {
        if let Some(w) = warning(ask) {
            col = col
                .push(Space::new().height(secret::GROUP_GAP))
                .push(provenance_chip("", w, true, app.hover));
        }
    }

    if let Some(code) = t.shown() {
        // The number to compare, or the code to type: read, not edited, at
        // magnitude scale where the field would be. The code to type is the
        // live yellow (that window commits nothing).
        col = col.push(Space::new().height(secret::FIELD_GAP)).push(
            text(code)
                .font(font::DATA_MEDIUM)
                .size(size::BIG_NUMBER)
                .style(if t.answers() {
                    theme::text_primary
                } else {
                    theme::text_accent
                }),
        );
    } else if t.takes_input() {
        let live = !app.pending && !app.saved;
        let mut input = text_input(hint(app), app.typed.as_str()).id(FIELD);
        if live {
            input = input.on_input(Message::Typed).on_submit(Message::Submit);
        }
        // Each typed character shows as one `*` (ADR 0053 amendment).
        let stars = starred_input(input, app.typed.as_str().chars().count(), live);
        let state = match (&app.problem, live) {
            (Some(_), true) => FieldState::Refused,
            (None, true) => FieldState::Taking,
            (_, false) => FieldState::Resting,
        };
        col = col
            .push(Space::new().height(secret::FIELD_GAP))
            .push(secret_field_pane(state, MARKER, stars, None));
    }

    col = col
        .push(Space::new().height(secret::FIELD_GAP))
        .push(actions(app));

    if let Target::Terminal(ask) = t {
        let turn = if app.details { 1.0 } else { 0.0 };
        col = col.push(Space::new().height(secret::DISC_GAP)).push(disclosure(
            "Details",
            turn,
            Message::Details,
            app.hover,
        ));
        if app.details {
            for block in blocks(ask) {
                col = col
                    .push(Space::new().height(secret::DISC_GAP))
                    .push(block_card(block));
            }
        }
    }
    col.into()
}

/// Escape cancels. The field captures Escape to unfocus itself, so it is read
/// regardless of capture status; nothing else about a key is looked at, and
/// nothing about one is logged.
pub fn subscription(app: &App) -> Subscription<Message> {
    Subscription::batch([
        subscription_inner(app),
        // Keep the palette on the compositor's theme (ADR 0084).
        ec_ui::ipc::theme_subscription(|| Message::ThemeChanged),
        ec_ui::glass::capability_changes(|| Message::GlassCapability),
        ec_ui::glass::xdg_window().map(Message::GlassWindow),
    ])
}

fn subscription_inner(_app: &App) -> Subscription<Message> {
    iced::event::listen_with(|event, _status, _window| match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            ..
        }) => Some(Message::Cancel),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn program_text_loses_escapes_controls_and_bidi_and_is_capped() {
        assert_eq!(crate::clean("[sudo] pw:\u{1b}[31m ", 80), "[sudo] pw:");
        assert_eq!(
            crate::clean("a\u{1b}]0;title\u{7}b\u{1b}]2;x\u{1b}\\c", 80),
            "abc"
        );
        assert_eq!(crate::clean("rm \u{202E}fdp.exe\n\tnow", 80), "rm fdp.exe now");
        assert_eq!(crate::clean("abcdef", 4), "abc…");
        assert_eq!(command_line(&v(&["ssh", "a b", ""]), 80), "ssh 'a b' ''");
    }

    #[test]
    fn the_purpose_is_the_command_sudo_runs() {
        assert_eq!(
            command_after_program(&v(&["sudo", "-A", "pacman", "-Syu"])),
            v(&["pacman", "-Syu"])
        );
        assert_eq!(
            command_after_program(&v(&["/usr/bin/sudo", "-u", "bob", "-A", "id"])),
            v(&["id"])
        );
        assert_eq!(
            command_after_program(&v(&["sudo", "-A", "--", "-weird"])),
            v(&["-weird"])
        );
        assert_eq!(command_after_program(&v(&["git", "push"])), v(&["push"]));
        assert!(command_after_program(&[]).is_empty());
    }

    fn ask(argv: &[&str], verified: bool, foreground: bool) -> TerminalAsk {
        let json = format!(
            r#"{{"v":1,"via":"askpass","verified":{{"window":"","tab":"","pane":"","pane_id":1,"in_foreground":{foreground},"ancestry":[],"pid":1,"exe":null,"uid":1000,"euid":0}},"unverified":{{"argv":[],"cwd":null,"prompt":"","host":null}}}}"#
        );
        let mut a = TerminalAsk::parse(json.as_bytes(), verified).unwrap();
        a.claims.argv = v(argv);
        a
    }

    #[test]
    fn the_line_names_a_non_root_target_and_a_whole_other_command() {
        let p = |a: &[&str]| purpose(&ask(a, true, true));
        assert_eq!(p(&["sudo", "-A", "id"]), Some((None, "id".to_owned())));
        assert_eq!(p(&["sudo", "-u", "root", "id"]), Some((None, "id".to_owned())));
        assert_eq!(
            p(&["sudo", "--user=bob", "id"]),
            Some((Some("as bob".to_owned()), "id".to_owned()))
        );
        assert_eq!(p(&["git", "push"]), Some((None, "git push".to_owned())));
    }

    #[test]
    fn unchecked_and_background_requests_are_flagged() {
        assert_eq!(warning(&ask(&["sudo"], true, true)), None);
        assert_eq!(warning(&ask(&["sudo"], false, true)), Some("Unverified request"));
        assert_eq!(warning(&ask(&["sudo"], true, false)), Some("Background process"));
    }

    fn labels(b: &Block) -> Vec<&'static str> {
        b.rows.iter().map(|(l, _, _)| *l).collect()
    }

    #[test]
    fn a_checked_request_keeps_facts_and_claims_apart() {
        let mut a = ask(&["sudo", "-A", "id"], true, true);
        a.claims.cwd = Some("/srv".to_owned());
        a.claims.prompt = "[sudo] password:".to_owned();
        a.claims.host = Some("build-01".to_owned());
        a.facts.exe = Some("/usr/bin/sudo".to_owned());
        a.facts.ancestry = vec![3, 2];
        a.facts.pane = "zsh".to_owned();
        let b = blocks(&a);
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].title, b[1].title), (VERIFIED, CLAIMED));
        assert_eq!(
            labels(&b[0]),
            [
                "Pane",
                "Foreground",
                "Program",
                "Runs as",
                "Process",
                "User ids",
                "Parents"
            ]
        );
        assert_eq!(labels(&b[1]), ["Command", "Folder", "Prompt", "Host"]);
    }

    #[test]
    fn a_failed_check_never_shows_a_verified_label() {
        for foreground in [true, false] {
            let mut a = ask(&["sudo", "-u", "bob", "id"], false, foreground);
            a.facts.exe = Some("/usr/bin/sudo".to_owned());
            let b = blocks(&a);
            assert_eq!(b.len(), 1);
            assert_eq!(b[0].title, UNCHECKED);
            assert_eq!(b[0].note, Some(UNVERIFIED_NOTE));
            assert!(b
                .iter()
                .all(|b| b.title != VERIFIED && !b.title.starts_with("Verified")));
            let l = labels(&b[0]);
            assert!(l.contains(&"Command") && l.contains(&"User ids"));
            assert_eq!(l.iter().filter(|l| **l == "Runs as").count(), 1);
        }
    }

    #[test]
    fn detail_values_stay_cleaned_and_capped() {
        let long = "x".repeat(4000);
        let mut a = ask(&["sh", &long, "\u{1b}[31mred"], true, true);
        a.claims.cwd = Some(format!("/{long}/end"));
        a.claims.prompt = format!("\u{202E}{long}");
        for (_, v, _) in blocks(&a).into_iter().flat_map(|b| b.rows) {
            assert!(v.chars().count() <= ARGV_MAX, "{}", v.len());
            assert!(!v.contains(['\u{1b}', '\u{202E}']));
        }
    }
}
