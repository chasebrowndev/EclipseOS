// SPDX-License-Identifier: AGPL-3.0-only
//! The widgets' services (ADR 0065): media, audio, usage and the custom
//! widget runner, plus the calendar drawer's provider client (ADR 0079), one of each per process.
//!
//! Same shape as `radio`: the handles live in a process-wide cell, because
//! iced's `update` and the compositor thread that polls them are different
//! threads and the handles are `Send` but not `Sync`. The compositor loop
//! [`drain`]s everything waiting into messages; `update` asks for things
//! with [`act`], [`set_tap`] and [`configure`]. Nothing here blocks: every
//! handle call is a channel send.
//!
//! Nothing starts under `cfg(test)`, and nothing starts in a preview, whose
//! fixture stands in for all of it.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use ec_services::custom::Kind;
use ec_services::notifications::{HistoryClient, Mode};
use ec_ui::tokens::history as tok;

use crate::history::Report as HistoryReport;
use ec_services::power_profiles::{self, PowerActions, PowerEvents, Profile};
use ec_services::progress::{self, Update as ProgressUpdate};
use ec_services::session::{Action as SessionAction, Availability, Session};
use ec_services::updates::{self, After};
use ec_services::{audio, calendar, custom, media, usage};

use crate::app::Message;
use crate::widgets::{self, now_playing, system_usage, volume, Action, Feed, WidgetId};

/// What logind answered, or refused, for the power drawer.
#[derive(Debug, Clone)]
pub enum SessionFeed {
    /// Every session action's answer, from one probe.
    Answer(Vec<(SessionAction, Availability)>),
    /// logind or polkit refused an action the human asked for.
    Refused(String),
}

#[derive(Default)]
struct Handles {
    media: Option<media::Handle>,
    audio: Option<audio::Handle>,
    usage: Option<usage::Handle>,
    calendar: Option<calendar::Handle>,
    custom: Option<custom::Handle>,
    /// The power-profiles daemon's actions and reading (ADR 0065 amendment).
    power: Option<(PowerActions, PowerEvents)>,
    /// The progress feed and its `/proc` scan (ADR 0065 amendment). Started
    /// once, scanning for the life of the bar.
    progress: Option<progress::Handle>,
    /// The pending Eclipse update and the apply it runs (ADR 0085). Started on
    /// the first configure, never in a preview.
    updates: Option<updates::Handle>,
    /// logind's answers and refusals for the power drawer, on one channel.
    session: Option<(Sender<SessionFeed>, Receiver<SessionFeed>)>,
    /// The notification history thread's commands and reports (`mode "de"`).
    history: Option<(Sender<HistoryCmd>, Receiver<HistoryReport>)>,
    /// What the polled services last said, so an unchanged reading is not sent.
    seen: Seen,
    /// What the monitor tap was last asked to be.
    tap: bool,
}

/// What the bar last drew from the services that report on a clock, whether
/// or not anything moved. Every message the bar receives ends in a present,
/// and a present wakes the compositor for a frame, so a reading that would
/// draw the same picture is dropped here, on the event thread, instead of
/// being sent: the usage sampler alone was one wakeup a second, and a `load`
/// widget another, on a bar with nothing moving.
#[derive(Default)]
struct Seen {
    usage: Option<usage::Sample>,
    /// Per custom widget, its last output; `None` after a failure.
    custom: std::collections::HashMap<String, Option<custom::Output>>,
}

impl Seen {
    /// Whether `s` draws differently from the last sample sent. A meter is
    /// about 52 points wide, so 100 to 160 pixels at the scales in use; a
    /// fraction kept to 8 bits moves a bar edge by under a pixel, which is
    /// the same picture.
    fn usage_changed(&mut self, s: &usage::Sample) -> bool {
        let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u8;
        let key = |s: &usage::Sample| (q(s.cpu), s.mem.map(q), s.gpu.map(q), s.disk.map(q));
        let changed = self.usage.as_ref().is_none_or(|last| key(last) != key(s));
        if changed {
            self.usage = Some(*s);
        }
        changed
    }

    /// Whether `out` differs from what widget `name` last showed.
    fn custom_changed(&mut self, name: &str, out: &custom::Output) -> bool {
        if self
            .custom
            .get(name)
            .is_some_and(|last| last.as_ref() == Some(out))
        {
            return false;
        }
        self.custom.insert(name.to_owned(), Some(out.clone()));
        true
    }

    /// Whether widget `name` was not already showing a failure.
    fn custom_failed(&mut self, name: &str) -> bool {
        self.custom
            .insert(name.to_owned(), None)
            .is_none_or(|last| last.is_some())
    }
}

fn handles() -> MutexGuard<'static, Handles> {
    static HANDLES: OnceLock<Mutex<Handles>> = OnceLock::new();
    HANDLES
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// A call test builds count, since they start nothing.
#[derive(Clone, Copy)]
enum Call {
    Configure,
    Act,
}

#[cfg(test)]
thread_local! {
    /// `configure` and `act` calls on this thread, for the tests that prove
    /// one process with many bars still does each once.
    static CALLS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// `configure` and `act` calls on this test thread so far.
#[cfg(test)]
pub(crate) fn calls() -> (u32, u32) {
    CALLS.with(std::cell::Cell::get)
}

fn counted(call: Call) {
    #[cfg(test)]
    CALLS.with(|c| {
        let (configure, act) = c.get();
        c.set(match call {
            Call::Configure => (configure + 1, act),
            Call::Act => (configure, act + 1),
        });
    });
    #[cfg(not(test))]
    let _ = call;
}

fn usage_cfg(cfg: &widgets::Config) -> usage::UsageConfig {
    usage::UsageConfig {
        interval: Duration::from_millis(cfg.usage.interval_ms),
        disk_path: cfg.usage.disk_path.clone(),
    }
}

/// Whether anything on the bar reads the usage sampler: the widget itself,
/// or a custom block whose source is one of its readings.
fn wants_usage(cfg: &widgets::Config) -> bool {
    cfg.order.contains(&WidgetId::SystemUsage)
        || cfg
            .custom
            .iter()
            .any(|s| matches!(&s.kind, Kind::Source { source, .. } if source.starts_with("usage.")))
}

/// The `updates.notify` interval; `None` is off.
pub fn remind(every: Option<std::time::Duration>) {
    if let Some(u) = handles().updates.as_ref() {
        u.set_reminders(every);
    }
}

/// Start what `cfg` needs and bring the rest up to date. Called at start and
/// after every reload. Media and audio always run: the volume widget and
/// the per-window mute read audio, and both are cheap when idle.
pub fn configure(cfg: &widgets::Config) {
    if cfg!(test) {
        counted(Call::Configure);
        return;
    }
    let mut h = handles();
    let media = h
        .media
        .get_or_insert_with(|| media::spawn(cfg.now_playing.remote_art));
    // Every configure, not only the first: a reload that turns remote art
    // off must drop the covers already fetched, and the service makes a
    // repeat of the current setting a no-op.
    media.set_remote_art(cfg.now_playing.remote_art);
    if h.audio.is_none() {
        h.audio = Some(audio::spawn());
    }
    if h.calendar.is_none() {
        h.calendar = Some(calendar::spawn());
    }
    // The progress feed is served from here, so `ec-ctl progress` reaches
    // this bar and the cell shows what the scan finds. It scans for as long as
    // the bar runs; the scanner itself slow-polls while nothing is running.
    if h.progress.is_none() {
        h.progress = Some(progress::spawn());
    }
    // No system bus means no power reading, and the battery drawer's selector
    // stays hidden; a later configure tries again.
    if h.power.is_none() {
        h.power = power_profiles::spawn().ok();
    }
    // The update watcher syncs a private package database on start and every 30
    // minutes. A preview never starts it.
    if h.updates.is_none() && !previewing() {
        h.updates = Some(updates::spawn());
    }
    if wants_usage(cfg) {
        match h.usage.as_ref() {
            Some(u) => u.reconfigure(usage_cfg(cfg)),
            None => h.usage = Some(usage::spawn(usage_cfg(cfg))),
        }
    } else {
        h.usage = None;
    }
    let commands: Vec<_> = cfg
        .custom
        .iter()
        .filter(|s| !matches!(s.kind, Kind::Source { .. }))
        .cloned()
        .collect();
    if commands.is_empty() {
        // Dropping the handle kills every widget command.
        h.custom = None;
    } else {
        match h.custom.as_ref() {
            Some(c) => c.reconfigure(commands),
            None => h.custom = Some(custom::spawn(commands)),
        }
    }
}

/// Everything waiting, as messages. Never blocks.
pub fn drain() -> Vec<Message> {
    let mut guard = handles();
    // Through the guard every field borrows at once; this splits them.
    let h = &mut *guard;
    let mut out = Vec::new();
    if let Some(m) = h.media.as_ref() {
        while let Some(media::Update::Player(p)) = m.try_recv() {
            out.push(Message::Widget(Feed::NowPlaying(now_playing::Feed::Player(p))));
        }
    }
    if let Some(a) = h.audio.as_ref() {
        while let Some(u) = a.try_recv() {
            out.push(match u {
                audio::Update::Sink(s) => Message::Widget(Feed::Volume(volume::Feed::Sink(s))),
                audio::Update::Streams(s) => Message::Streams(s),
                audio::Update::Levels(b) => Message::Widget(Feed::NowPlaying(now_playing::Feed::Levels(b.0))),
                audio::Update::Outputs { devices, default } => Message::Outputs(devices, default),
                audio::Update::Inputs { devices, default } => Message::Inputs(devices, default),
            });
        }
    }
    if let Some(c) = h.calendar.as_ref() {
        while let Some(u) = c.try_recv() {
            out.push(Message::CalendarFeed(match u {
                calendar::Update::Provider(on) => crate::calendar::Feed::Provider(on),
                calendar::Update::Events { start, end, events } => {
                    crate::calendar::Feed::Events { start, end, events }
                }
            }));
        }
    }
    if let Some((_, events)) = h.power.as_ref() {
        while let Some(event) = events.try_recv() {
            out.push(Message::Power(event));
        }
    }
    if let Some(p) = h.progress.as_ref() {
        while let Some(ProgressUpdate::Progress(jobs)) = p.try_recv() {
            out.push(Message::Progress(jobs));
        }
    }
    if let Some(u) = h.updates.as_ref() {
        while let Some(update) = u.try_recv() {
            out.push(Message::Updates(update));
        }
    }
    if let Some((_, rx)) = h.history.as_ref() {
        while let Ok(report) = rx.try_recv() {
            out.push(Message::History(report));
        }
    }
    if let Some((_, rx)) = h.session.as_ref() {
        while let Ok(feed) = rx.try_recv() {
            out.push(match feed {
                SessionFeed::Answer(answers) => Message::PowerAnswer(answers),
                SessionFeed::Refused(reason) => Message::PowerRefused(reason),
            });
        }
    }
    if let Some(u) = h.usage.as_ref() {
        while let Some(usage::Update::Sample(s)) = u.try_recv() {
            if h.seen.usage_changed(&s) {
                out.push(Message::Widget(Feed::Usage(system_usage::Feed::Sample(s))));
            }
        }
    }
    if let Some(c) = h.custom.as_ref() {
        while let Some(u) = c.try_recv() {
            match u {
                custom::Update::Output { name, out: output } => {
                    if h.seen.custom_changed(&name, &output) {
                        out.push(Message::Widget(Feed::Custom(
                            name,
                            widgets::custom::Feed::Output(output),
                        )));
                    }
                }
                // The reason is ours, but still not worth a line per poll.
                custom::Update::Failed { name, .. } => {
                    if h.seen.custom_failed(&name) {
                        out.push(Message::Widget(Feed::Custom(name, widgets::custom::Feed::Failed)));
                    }
                }
            }
        }
    }
    out
}

/// Whether the monitor tap is on, so the poll loop knows to spin fast.
pub fn tapping() -> bool {
    handles().tap
}

/// Ask a service to do something on a widget's behalf.
pub fn act(action: Action) {
    counted(Call::Act);
    let h = handles();
    match action {
        Action::Previous | Action::PlayPause | Action::Next => {
            if let Some(m) = h.media.as_ref() {
                let a = m.actions();
                match action {
                    Action::Previous => a.previous(),
                    Action::Next => a.next(),
                    _ => a.play_pause(),
                }
            }
        }
        Action::SetVolume(v) => {
            if let Some(a) = h.audio.as_ref() {
                a.actions().set_volume(v);
            }
        }
        Action::SetMuted(m) => {
            if let Some(a) = h.audio.as_ref() {
                a.actions().set_muted(m);
            }
        }
        Action::Run(argv) => {
            if let Some(c) = h.custom.as_ref() {
                c.run(argv);
            }
        }
    }
}

/// The audio service's actions, if it is running.
pub fn audio_actions() -> Option<audio::Actions> {
    counted(Call::Act);
    handles().audio.as_ref().map(audio::Handle::actions)
}

/// The calendar service's actions, if it is running.
pub fn calendar_actions() -> Option<calendar::Actions> {
    handles().calendar.as_ref().map(calendar::Handle::actions)
}

/// A debug preview's fixture stands in for the services. Nothing that reaches
/// logind, pkexec or pacman starts or acts while one is on screen.
pub(crate) fn previewing() -> bool {
    cfg!(debug_assertions) && std::env::var_os("HYPERION_PREVIEW").is_some()
}

/// The power drawer's session channel's sender, created on first use.
fn session_sender() -> Sender<SessionFeed> {
    handles().session.get_or_insert_with(mpsc::channel).0.clone()
}

/// Ask logind what the power drawer may offer, on a thread: a `Can*` query can
/// wait on polkit. The answers come back through [`drain`]. With no system bus
/// every action is refused, which is the fail-closed reading.
///
/// Called once at start, so the drawer's rows are already answered when the
/// human first opens it, and again on every open, quietly, to refresh them. A
/// refresh replaces the answers when they arrive and never clears them.
pub fn probe_session() {
    if cfg!(test) || previewing() {
        return;
    }
    let tx = session_sender();
    let spawned = thread::Builder::new()
        .name("eclipse-session-probe".into())
        .spawn(move || {
            let actions = [
                SessionAction::Lock,
                SessionAction::LogOut,
                SessionAction::Suspend,
                SessionAction::Reboot,
                SessionAction::PowerOff,
            ];
            let answers = match Session::connect() {
                Ok(session) => actions.map(|a| (a, session.availability(a))).to_vec(),
                Err(_) => actions.map(|a| (a, Availability::No)).to_vec(),
            };
            let _ = tx.send(SessionFeed::Answer(answers));
        });
    if let Err(e) = spawned {
        eprintln!("eclipse-session-probe: not started: {e}");
    }
}

/// Ask logind to do a session action the human confirmed. Runs on a thread, since
/// a polkit prompt can hold the call open; a refusal comes back through
/// [`drain`] so the drawer can say so.
pub fn session_perform(action: SessionAction) {
    if previewing() {
        return;
    }
    let tx = session_sender();
    let spawned = thread::Builder::new()
        .name("eclipse-session".into())
        .spawn(move || {
            let outcome = Session::connect()
                .map_err(|e| e.to_string())
                .and_then(|session| session.perform(action, true).map_err(|e| e.to_string()));
            if let Err(reason) = outcome {
                let _ = tx.send(SessionFeed::Refused(reason));
            }
        });
    if let Err(e) = spawned {
        eprintln!("eclipse-session: not started: {e}");
    }
}

/// Start the full Eclipse update the Confirm step asked for. The answer, whether
/// a refusal or the upgrade's own outcome, comes back through [`drain`]. Only the
/// backend runs pacman, and it powers the machine off only on success (ADR 0085).
pub fn apply_update(then: After) {
    if previewing() {
        return;
    }
    if let Some(u) = handles().updates.as_ref() {
        u.apply(then);
    }
}

/// Ask the power-profiles daemon for a profile. Returns at once; the answer
/// (or the refusal) comes back through [`drain`].
pub fn set_profile(profile: Profile) {
    if let Some((actions, _)) = handles().power.as_ref() {
        actions.set_profile(profile);
    }
}

/// Mute or unmute every stream `pid` owns.
pub fn set_app_muted(pid: u32, muted: bool) {
    if let Some(a) = handles().audio.as_ref() {
        a.actions().set_app_muted(pid, muted);
    }
}

/// Open or close the monitor tap; a no-op when it already is.
pub fn set_tap(on: bool) {
    let mut h = handles();
    if h.tap == on {
        return;
    }
    h.tap = on;
    if let Some(a) = h.audio.as_ref() {
        a.set_tap(on);
    }
}

/// What the bar asks of the notification service.
#[derive(Debug)]
pub enum HistoryCmd {
    /// The popover opened (or more arrived under it): everything is read.
    MarkAllRead,
    /// The history section is open: list this many read entries from this
    /// offset, `(offset, limit)`; `None` folds it.
    Read(Option<(u32, u32)>),
    SetMode(Mode),
    Remove(u32),
    /// Delete the whole history.
    Clear,
    /// Press a live entry's action button: `(id, key)`.
    Invoke(u32, String),
    /// The drawer is in front of the human (or is not any more). The service
    /// holds popups and sound while it is; it lapses the flag by itself, so
    /// the thread re-sends `true` while it stays open.
    Viewing(bool),
}

/// How often an open drawer re-asserts that it is viewed (the service lets
/// the flag lapse after 15 minutes).
const VIEWING_RESEND: Duration = Duration::from_secs(5 * 60);

/// How often the service is read again with no signal, so a toasts process
/// that starts after the bar is picked up and a missed signal heals.
const HISTORY_POLL: Duration = Duration::from_secs(5);

/// Start the history thread, once. Under `mode "de"` only: `wm` and `hybrid`
/// never touch the history bus name. Nothing starts under test or in a preview.
pub fn history_start() {
    if cfg!(test) || previewing() {
        return;
    }
    let mut h = handles();
    if h.history.is_some() {
        return;
    }
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (out_tx, out_rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("eclipse-history".into())
        .spawn(move || history_loop(&cmd_rx, &out_tx));
    match spawned {
        Ok(_) => h.history = Some((cmd_tx, out_rx)),
        Err(e) => eprintln!("eclipse-history: not started: {e}"),
    }
}

/// Ask the history thread for something. A no-op before it has started.
pub fn history_act(cmd: HistoryCmd) {
    if let Some((tx, _)) = handles().history.as_ref() {
        let _ = tx.send(cmd);
    }
}

/// Own the client: act on commands, and report the mode, the unread count with
/// the newest unread entries, and (while the drawer is open) a page of read
/// ones. Signals mark the state dirty; a slow poll covers a service that
/// starts late. A report goes out only when it differs from the last.
fn history_loop(cmds: &Receiver<HistoryCmd>, out: &Sender<HistoryReport>) {
    use crate::history::Report;
    use ec_services::notifications::PageFilter;
    let mut client = HistoryClient::new();
    let (mut changes, mut unread_sig, mut mode_sig) =
        (client.changes(), client.unread_changes(), client.mode_changes());
    let mut retried = std::time::Instant::now();
    let mut polled = std::time::Instant::now();
    let mut read_at: Option<(u32, u32)> = None;
    let mut viewing: Option<std::time::Instant> = None;
    let mut dirty = true;
    let mut last_unread: Option<Report> = None;
    let mut last_gone: Vec<u32> = Vec::new();
    let mut last_read: Option<Report> = None;
    let mut last_mode: Option<Mode> = None;
    loop {
        match cmds.recv_timeout(Duration::from_millis(250)) {
            Ok(cmd) => {
                match cmd {
                    HistoryCmd::MarkAllRead => client.mark_all_read(),
                    HistoryCmd::Read(at) => {
                        read_at = at;
                        last_read = None;
                    }
                    HistoryCmd::SetMode(m) => {
                        client.set_mode(m);
                    }
                    HistoryCmd::Remove(id) => client.remove(id),
                    HistoryCmd::Clear => client.clear(),
                    HistoryCmd::Invoke(id, key) => {
                        client.invoke_action(id, &key);
                    }
                    HistoryCmd::Viewing(on) => {
                        client.set_viewing(on);
                        viewing = on.then(std::time::Instant::now);
                    }
                }
                dirty = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if viewing.is_some() {
                    client.set_viewing(false);
                }
                return;
            }
        }
        if viewing.is_some_and(|t| t.elapsed() >= VIEWING_RESEND) {
            client.set_viewing(true);
            viewing = Some(std::time::Instant::now());
        }
        let mut lost = false;
        loop {
            match changes.try_recv() {
                Ok(()) => dirty = true,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    lost = true;
                    break;
                }
            }
        }
        while let Ok(_n) = unread_sig.try_recv() {
            dirty = true;
        }
        while let Ok(_m) = mode_sig.try_recv() {
            dirty = true;
        }
        if lost && retried.elapsed() >= HISTORY_POLL {
            // No bus, or it went away: look for it again, slowly.
            retried = std::time::Instant::now();
            (changes, unread_sig, mode_sig) =
                (client.changes(), client.unread_changes(), client.mode_changes());
            dirty = true;
        }
        if !(dirty || polled.elapsed() >= HISTORY_POLL) {
            continue;
        }
        dirty = false;
        polled = std::time::Instant::now();
        let mode = client.mode();
        if last_mode != Some(mode) {
            last_mode = Some(mode);
            if out.send(Report::Mode(mode)).is_err() {
                return;
            }
        }
        let unread = client.page(PageFilter::Unread, 0, tok::MAX_ROWS as u32);
        let read_total = client.page(PageFilter::Read, 0, 1).total;
        let report = Report::Unread {
            count: unread.unread,
            entries: unread.entries.into_iter().map(|e| e.entry).collect(),
            read_total,
        };
        if last_unread.as_ref() != Some(&report) {
            last_unread = Some(report.clone());
            if out.send(report).is_err() {
                return;
            }
        }
        let gone: Vec<u32> = client
            .page(PageFilter::All, 0, 64)
            .entries
            .into_iter()
            .filter(|e| !e.entry.live)
            .map(|e| e.entry.id)
            .collect();
        if last_gone != gone {
            last_gone = gone.clone();
            if out.send(Report::Gone(gone)).is_err() {
                return;
            }
        }
        if let Some((offset, limit)) = read_at {
            let p = client.page(PageFilter::Read, offset, limit);
            let report = Report::Read {
                entries: p.entries.into_iter().map(|e| e.entry).collect(),
                total: p.total,
                offset,
            };
            if last_read.as_ref() != Some(&report) {
                last_read = Some(report.clone());
                if out.send(report).is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod seen_tests {
    use super::*;

    fn sample(cpu: f32) -> usage::Sample {
        usage::Sample {
            cpu,
            mem: Some(0.28),
            gpu: Some(0.1),
            disk: Some(0.94),
        }
    }

    fn out(text: &str) -> custom::Output {
        custom::Output {
            text: text.into(),
            detail: Vec::new(),
            tooltip: None,
            state: None,
        }
    }

    #[test]
    fn a_usage_sample_that_draws_the_same_is_not_sent_again() {
        let mut seen = Seen::default();
        assert!(
            seen.usage_changed(&sample(0.016)),
            "the first sample is always sent"
        );
        // The jitter of an idle machine: a thousandth of the meter.
        assert!(!seen.usage_changed(&sample(0.0165)));
        assert!(!seen.usage_changed(&sample(0.0171)));
        // Enough to move the bar's edge.
        assert!(seen.usage_changed(&sample(0.03)));
    }

    #[test]
    fn a_source_appearing_or_going_is_a_change() {
        let mut seen = Seen::default();
        assert!(seen.usage_changed(&sample(0.5)));
        let mut s = sample(0.5);
        s.gpu = None;
        assert!(seen.usage_changed(&s));
        assert!(!seen.usage_changed(&s));
    }

    #[test]
    fn slow_drift_is_not_swallowed() {
        let mut seen = Seen::default();
        let mut sent = 0;
        for i in 0..100 {
            // 0.0 to 0.5 in 100 steps, each well under one level.
            sent += seen.usage_changed(&sample(0.005 * i as f32)) as u32;
        }
        assert!(
            sent >= 60,
            "compared against the last one sent, so the bar keeps up: {sent}"
        );
    }

    #[test]
    fn a_custom_output_is_sent_when_it_differs_and_per_widget() {
        let mut seen = Seen::default();
        assert!(seen.custom_changed("load", &out("1.0")));
        assert!(!seen.custom_changed("load", &out("1.0")));
        assert!(seen.custom_changed("load", &out("2.0")));
        assert!(
            seen.custom_changed("other", &out("2.0")),
            "another widget has its own last output"
        );
    }

    #[test]
    fn a_failure_is_reported_once_and_a_recovery_is_sent_even_if_equal() {
        let mut seen = Seen::default();
        assert!(seen.custom_changed("load", &out("1.0")));
        assert!(seen.custom_failed("load"));
        assert!(
            !seen.custom_failed("load"),
            "a failing widget is not re-announced every poll"
        );
        assert!(
            seen.custom_changed("load", &out("1.0")),
            "back after a failure redraws"
        );
    }
}
