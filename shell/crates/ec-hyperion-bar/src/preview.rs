// SPDX-License-Identifier: AGPL-3.0-only
//! Debug-build fixtures for screenshotting the widget bar (ADR 0065) on a
//! machine with nothing behind it and nothing that can click.
//!
//! - `HYPERION_PREVIEW=widgets` — a strip of fixture windows and every
//!   widget, media playing; `widgets-idle` is the same with no player.
//! - `HYPERION_PREVIEW_CHIPS=3|8|20` — how many windows (default 8).
//! - `HYPERION_PREVIEW_SCRIPT=grow|shrink|drag|drag-half|drag-hold|np-out|np-back|interrupt`
//!   — a timed sequence, for frame captures: windows arriving or leaving one
//!   by one, a grip dragged open (all the way, or let go half-way), a grip
//!   pushed shut and held inside the collapse allowance and then past it, the
//!   player stopping (and coming back with a new cover), and a compress sent
//!   back open while it is still moving.
//! - `HYPERION_PREVIEW=groups` — `mode "de"`: windows grouped by app (foot
//!   three, firefox two), the desktop grid pager, the bell with its dot, and the
//!   first multi-window group's list open. `HYPERION_PREVIEW=history` is the
//!   same strip with the notification history panel open, and
//!   `history-empty` the panel with nothing in it.
//! - `HYPERION_PREVIEW_SLOW=<n>` — every movement `n` times slower, so a
//!   screenshot loop catches the frames in between.
//!
//! A fixture bar neither refetches nor starts services; see `App::fixture`.

use std::time::{Duration, Instant};

use iced::widget::image;
use iced::{Color, Subscription};

use ec_services::custom::{Kind, Output, WidgetSpec};
use ec_services::media::{NowPlaying, Playback};
use ec_services::status::{Battery, Charge};
use ec_services::usage::Sample;
use ec_ui::tokens::{bar, color};

use crate::app::{App, Message};
use crate::model::{Snapshot, Trust, Window, Workspace};
use crate::widgets::{self, now_playing, system_usage, volume, GripEv, WidgetId};

/// `HYPERION_PREVIEW_BATTERY=charging|full|low` picks the fixture's battery
/// state, so a screenshot loop can show each one. Default: 76%, discharging.
pub(crate) fn preview_battery() -> Battery {
    let (percent, state, remaining) = match std::env::var("HYPERION_PREVIEW_BATTERY").as_deref() {
        Ok("charging") => (58, Charge::Charging, Some(Duration::from_secs(70 * 60))),
        Ok("full") => (100, Charge::Full, None),
        Ok("low") => (9, Charge::Discharging, Some(Duration::from_secs(18 * 60))),
        _ => (
            76,
            Charge::Discharging,
            Some(Duration::from_secs(2 * 3600 + 5 * 60)),
        ),
    };
    Battery {
        percent,
        state,
        remaining,
    }
}

/// `HYPERION_PREVIEW_PROGRESS=none|one|zero|ninety|rate|reported|indeterminate|history|states|long|several|many`
/// picks the progress fixture: no job, one determinate (without an ETA, with a
/// measured one, with a reported one), one indeterminate (without an ETA, with
/// an approximate one), a long label, three with the oldest determinate, or
/// fifteen (past the drawer's row cap). Unset, it is `default`, which the preview
/// passes (`several` for the progress drawer, `none` otherwise). Debug only.
#[cfg(debug_assertions)]
pub(crate) fn preview_progress(default: &str) -> Vec<ec_services::progress::Job> {
    use ec_services::progress::{Job, Source};
    let which = std::env::var("HYPERION_PREVIEW_PROGRESS").unwrap_or_else(|_| default.to_owned());
    let now = Instant::now();
    use ec_services::progress::{Eta, EtaBasis};
    let eta = |secs: u64, basis: EtaBasis| {
        Some(Eta {
            remaining: Duration::from_secs(secs),
            basis,
        })
    };
    let job =
        |id: &str, label: &str, fraction: Option<f32>, secs: u64, source: Source, eta: Option<Eta>| Job {
            id: id.to_owned(),
            label: label.to_owned(),
            source,
            fraction,
            started: now.checked_sub(Duration::from_secs(secs)).unwrap_or(now),
            eta,
        };
    match which.as_str() {
        "one" => vec![job("demo", "Demo copy", Some(0.4), 72, Source::Feed, None)],
        "zero" => vec![job("demo", "Demo copy", Some(0.0), 2, Source::Feed, None)],
        "ninety" => vec![job("demo", "Demo copy", Some(0.9), 200, Source::Feed, None)],
        "rate" => vec![job(
            "demo",
            "Demo copy",
            Some(0.4),
            72,
            Source::Feed,
            eta(130, EtaBasis::Rate),
        )],
        "reported" => vec![job(
            "dl",
            "Downloading iso",
            Some(0.62),
            95,
            Source::Feed,
            eta(45, EtaBasis::Reported),
        )],
        "indeterminate" => vec![job("make", "cargo build", None, 14, Source::Scan, None)],
        "history" => vec![job(
            "make",
            "cargo build",
            None,
            87,
            Source::Scan,
            eta(130, EtaBasis::History),
        )],
        "long" => vec![job(
            "long",
            "Copying the entire holiday photo archive to the backup volume",
            Some(0.27),
            600,
            Source::Feed,
            eta(3900, EtaBasis::Rate),
        )],
        // Three states at once: real 40%, estimated ~40%, no estimate (sweep).
        "states" => vec![
            job(
                "demo",
                "Demo copy",
                Some(0.4),
                72,
                Source::Feed,
                eta(130, EtaBasis::Rate),
            ),
            job(
                "make",
                "cargo build",
                None,
                87,
                Source::Scan,
                eta(130, EtaBasis::History),
            ),
            job("curl", "curl", None, 9, Source::Scan, None),
        ],
        "several" => vec![
            job(
                "demo",
                "Demo copy",
                Some(0.4),
                300,
                Source::Feed,
                eta(130, EtaBasis::Rate),
            ),
            job(
                "cargo",
                "cargo build",
                None,
                120,
                Source::Scan,
                eta(75, EtaBasis::History),
            ),
            job(
                "sync",
                "rsync backup",
                Some(0.12),
                40,
                Source::Feed,
                eta(2400, EtaBasis::Reported),
            ),
        ],
        "many" => (0..15)
            .map(|i| {
                let f = (i % 4 != 3).then(|| 0.07 * (i + 1) as f32);
                let e = match i % 3 {
                    0 => eta(50 + 37 * i as u64, EtaBasis::Rate),
                    1 => eta(120 + 61 * i as u64, EtaBasis::History),
                    _ => None,
                };
                job(
                    &format!("j{i}"),
                    &format!("Job number {i}"),
                    f,
                    30 + 20 * i as u64,
                    Source::Feed,
                    e,
                )
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Fixture windows: common apps, titles of every length.
const WINDOWS: [(&str, &str); 20] = [
    ("firefox", "Eclipse OS — design notes"),
    ("foot", "~/src/abyss"),
    ("org.gnome.Nautilus", "Downloads"),
    ("code", "layout.rs — hyperion"),
    ("spotify", "Spotify"),
    ("thunderbird", "Inbox"),
    ("org.telegram.desktop", "Telegram"),
    ("gimp", "cover.xcf"),
    ("blender", "scene.blend"),
    ("obs", "OBS 31"),
    ("steam", "Steam"),
    ("discord", "#general"),
    ("vlc", "VLC media player"),
    ("libreoffice-writer", "Quarterly report.odt"),
    ("org.kde.dolphin", "Home"),
    ("mpv", "talk.mkv"),
    ("krita", "sketch.kra"),
    ("inkscape", "logo.svg"),
    ("chromium", "Docs"),
    ("kitty", "htop"),
];

/// The windows a fixture starts with.
fn chips() -> usize {
    std::env::var("HYPERION_PREVIEW_CHIPS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(8)
        .min(WINDOWS.len())
}

fn window(i: usize, output: u64) -> Window {
    let (app_id, title) = WINDOWS[i];
    Window {
        handle: i as u64 + 1,
        app_id: app_id.to_owned(),
        title: title.to_owned(),
        workspace: Some(1),
        output: Some(output),
        focused: i == 0,
        // A few put away, so the ledger's "up" reads as a difference.
        minimized: i % 5 == 3,
        pid: None,
        program: None,
        trust: Trust::Normal,
    }
}

fn track() -> NowPlaying {
    NowPlaying {
        player: "spotify".to_owned(),
        title: "Midnight City".to_owned(),
        artist: Some("M83".to_owned()),
        album: None,
        art: None,
        status: Playback::Playing,
        can_prev: true,
        can_next: true,
        can_pause: true,
    }
}

/// A cover drawn from the palette: the accent falling to the ground.
fn cover() -> image::Handle {
    let side = (bar::ART * 2.0) as u32;
    let mix = |a: Color, b: Color, t: f32| {
        [
            a.r + (b.r - a.r) * t,
            a.g + (b.g - a.g) * t,
            a.b + (b.b - a.b) * t,
        ]
    };
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let t = (x + y) as f32 / (2 * side) as f32;
            for c in mix(color::accent(), color::surface_0(), t) {
                rgba.push((c * 255.0).round() as u8);
            }
            rgba.push(u8::MAX);
        }
    }
    image::Handle::from_rgba(side, side, rgba)
}

/// Fill `app` with the widget fixture, its windows on `output`.
pub fn widgets(app: &mut App, idle: bool, output: u64) {
    let now = Instant::now();
    app.fixture = Some(now);
    let windows: Vec<Window> = (0..chips()).map(|i| window(i, output)).collect();
    app.snapshot = Snapshot {
        connected: true,
        workspaces: (1..=3)
            .map(|index| Workspace {
                index,
                output,
                output_name: String::new(),
                active: index == 1,
                windows: if index == 1 {
                    windows.len()
                } else {
                    usize::from(index == 2)
                },
            })
            .collect(),
        focused: windows.first().map(|w| w.handle),
        windows,
    };
    app.icons.warm(&app.snapshot.windows);
    app.battery = Some(preview_battery());

    let order = [
        "now-playing",
        "system-usage",
        "volume",
        "network",
        "bluetooth",
        "battery",
        "progress",
        "tray",
        "clock",
        "custom:weather",
    ];
    let cfg = &mut app.widget_cfg;
    cfg.order = order.iter().filter_map(|n| WidgetId::parse(n)).collect();
    cfg.custom = vec![WidgetSpec {
        name: "weather".to_owned(),
        kind: Kind::Exec {
            argv: vec!["true".to_owned()],
            interval: Duration::from_secs(600),
        },
        icon: Some("weather-few-clouds-symbolic".to_owned()),
        on_click: None,
        on_scroll_up: None,
        on_scroll_down: None,
    }];
    let slow: u32 = std::env::var("HYPERION_PREVIEW_SLOW")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    // Every bar takes its motion from here when it opens.
    cfg.motion.duration *= slow.max(1);
    cfg.chip_add.motion.duration *= slow.max(1);
    cfg.chip_remove.motion.duration *= slow.max(1);

    let state = &mut app.widgets;
    if !idle {
        widgets::update(
            state,
            widgets::Feed::NowPlaying(now_playing::Feed::Player(Some(track()))),
        );
        state.now_playing.set_art("fixture", cover());
    }
    widgets::update(
        state,
        widgets::Feed::Usage(system_usage::Feed::Sample(Sample {
            cpu: 0.23,
            mem: Some(0.58),
            gpu: Some(0.12),
            disk: Some(0.71),
        })),
    );
    widgets::update(
        state,
        widgets::Feed::Volume(volume::Feed::Sink(Some(ec_services::audio::Sink {
            volume: 0.64,
            muted: false,
            description: "Speakers".to_owned(),
        }))),
    );
    app.audio = fixture_audio();
    app.calendar = fixture_calendar();
    let state = &mut app.widgets;
    state.custom.entry("weather".to_owned()).or_default().out = Some(Output {
        text: "18°".to_owned(),
        detail: vec!["Clear".to_owned()],
        tooltip: None,
        state: None,
    });
}

/// The calendar drawer's fixture: a provider and about six events across
/// this month. One all-day, one three days long, two on today in different
/// colours (one with a location), two more scattered.
fn fixture_calendar() -> crate::calendar::Calendar {
    use crate::calendar::{days_in_month, local_midnight, today, Calendar};
    use ec_services::calendar::Event;
    let (y, m, now) = today();
    let day = |d: u32| d.min(days_in_month(y, m));
    let at = |d: u32, h: i64, min: i64| local_midnight(y, m, day(d)) + h * 3600 + min * 60;
    let event = |id: &str, title: &str, start, end, all_day, colour, location: Option<&str>| Event {
        id: id.to_owned(),
        title: title.to_owned(),
        start,
        end,
        all_day,
        calendar: "fixture".to_owned(),
        colour: Some(colour),
        location: location.map(str::to_owned),
    };
    let events = vec![
        event(
            "e1",
            "Release freeze",
            local_midnight(y, m, day(5)),
            local_midnight(y, m, day(5) + 1),
            true,
            0x4f8cff,
            None,
        ),
        event(
            "e2",
            "Offsite",
            local_midnight(y, m, day(14)),
            local_midnight(y, m, day(14) + 3),
            true,
            0x3ecf8e,
            Some("Lisbon"),
        ),
        event(
            "e3",
            "Standup",
            at(now, 9, 30),
            at(now, 10, 0),
            false,
            0xe5a13a,
            None,
        ),
        event(
            "e4",
            "Design review",
            at(now, 13, 0),
            at(now, 14, 0),
            false,
            0xc86dd7,
            Some("Room 4"),
        ),
        event(
            "e5",
            "Dentist",
            at(day(8), 8, 15),
            at(day(8), 9, 0),
            false,
            0xef5b5b,
            None,
        ),
        event(
            "e6",
            "Dinner",
            at(day(27), 19, 0),
            at(day(27), 21, 0),
            false,
            0x4fd1c5,
            Some("Café Luz"),
        ),
    ];
    Calendar {
        provider: true,
        events,
        ..Calendar::default()
    }
}

/// The audio picker's fixture: three outputs, two inputs, the mic at 60%.
fn fixture_audio() -> crate::audio::Devices {
    use ec_services::audio::{Device, DeviceKind};
    let device = |name: &str, description: &str, volume, kind| Device {
        name: name.to_owned(),
        description: description.to_owned(),
        volume,
        muted: false,
        kind,
    };
    crate::audio::Devices {
        outputs: vec![
            device(
                "fixture.speakers",
                "Built-in Speakers",
                0.64,
                DeviceKind::Speakers,
            ),
            device("bluez_output.fixture", "WH-1000XM5", 0.5, DeviceKind::Bluetooth),
            device("fixture.hdmi", "DELL U2723QE", 1.0, DeviceKind::Hdmi),
        ],
        inputs: vec![
            device("fixture.mic", "Built-in Microphone", 0.6, DeviceKind::Mic),
            device("fixture.usb-mic", "Yeti Stereo Microphone", 0.8, DeviceKind::Usb),
        ],
        default_output: Some("fixture.speakers".to_owned()),
        default_input: Some("fixture.mic".to_owned()),
    }
}

/// One frame of a fixture: the visualizer, from the clock.
pub fn frame(app: &mut App, now: Instant) {
    let Some(t0) = app.fixture else {
        return;
    };
    if !app.widgets.now_playing.playing() {
        return;
    }
    let t = now.duration_since(t0).as_secs_f32();
    let mut levels = [0.0; bar::VIZ_BANDS];
    for (i, level) in levels.iter_mut().enumerate() {
        let f = i as f32;
        let fall = 1.0 - f / bar::VIZ_BANDS as f32 * 0.6;
        *level = ((0.5 + 0.5 * (t * (2.0 + f * 0.37) + f * 1.3).sin()) * fall).clamp(0.05, 1.0);
    }
    app.widgets.now_playing.levels = levels;
}

fn script_name() -> String {
    std::env::var("HYPERION_PREVIEW_SCRIPT").unwrap_or_default()
}

/// Presses on the drag script, and the travel per step.
const DRAG_STEPS: u32 = 40;
/// Where `drag-half` lets go: part-way into the reveal.
const DRAG_HALF_STEPS: u32 = 10;
/// How many windows `interrupt` opens at once, and then closes again.
const BURST: usize = 8;
const DRAG_STEP_PX: f32 = 5.0;

/// The script's schedule: `(step, wait before it)`.
fn plan(name: &str) -> Vec<(u32, Duration)> {
    let ms = Duration::from_millis;
    match name {
        "grow" => (1..=(WINDOWS.len() - chips()) as u32)
            .map(|n| (n, ms(300)))
            .collect(),
        // Press, travel a frame-ish apart, release.
        "shrink" => (1..=chips().saturating_sub(1) as u32)
            .map(|n| (n, ms(300)))
            .collect(),
        "drag" => (1..=DRAG_STEPS + 2).map(|n| (n, ms(40))).collect(),
        "drag-half" => (1..=DRAG_HALF_STEPS + 2).map(|n| (n, ms(40))).collect(),
        // Press, push into the detent and hold, then push past it and hold.
        "drag-hold" => vec![(1, ms(0)), (2, ms(40)), (3, ms(4000))],
        "open-wifi"
        | "open-bt"
        | "open-audio"
        | "open-calendar"
        | "open-calendar-empty"
        | "open-power"
        | "open-power-nocell" => {
            vec![(1, ms(0)), (2, ms(9000))]
        }
        "np-out" => vec![(1, ms(0))],
        "np-back" => vec![(1, ms(0)), (2, ms(1600))],
        "interrupt" => vec![(1, ms(0)), (2, ms(350))],
        _ => Vec::new(),
    }
}

/// The script's clock. Waits `HYPERION_PREVIEW_DELAY_MS` (default 4s) for
/// the surface to map, then walks the plan.
pub fn script() -> Subscription<Message> {
    Subscription::run(|| {
        iced::stream::channel(8, async move |mut sender| {
            std::thread::spawn(move || {
                let plan = plan(&script_name());
                if plan.is_empty() {
                    return;
                }
                let delay = std::env::var("HYPERION_PREVIEW_DELAY_MS")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(4000);
                std::thread::sleep(Duration::from_millis(delay));
                for (n, wait) in plan {
                    std::thread::sleep(wait);
                    if !crate::app::send(&mut sender, Message::Script(n)) {
                        return;
                    }
                }
            });
        })
    })
}

/// One step of the script.
pub fn step(app: &mut App, n: u32) {
    let now = Instant::now();
    // The output the fixture put its windows on.
    let output = app.snapshot.workspaces.first().map_or(0, |w| w.output);
    match script_name().as_str() {
        "grow" => {
            let next = app.snapshot.windows.len();
            if next < WINDOWS.len() {
                app.snapshot.windows.push(window(next, output));
                if let Some(ws) = app.snapshot.workspaces.first_mut() {
                    ws.windows = app.snapshot.windows.len();
                }
                app.icons.warm(&app.snapshot.windows);
            }
        }
        "shrink" => {
            app.snapshot.windows.pop();
            recount(app);
        }
        "drag" | "drag-half" => {
            let steps = if script_name() == "drag" {
                DRAG_STEPS
            } else {
                DRAG_HALF_STEPS
            };
            let key = WidgetId::NowPlaying.key();
            let ev = match n {
                1 => GripEv::Press,
                n if n <= steps + 1 => GripEv::Drag(-((n - 1) as f32) * DRAG_STEP_PX),
                _ => GripEv::Release,
            };
            // Nothing can click a preview, so the drag is every bar's.
            let mut bars = std::mem::take(&mut app.bars);
            for bar in bars.values_mut() {
                crate::app::grip(app, bar, key.clone(), ev, now);
            }
            app.bars = bars;
        }
        "drag-hold" => {
            let np = WidgetId::NowPlaying;
            let index = app.widget_cfg.order.iter().position(|id| *id == np);
            let mut bars = std::mem::take(&mut app.bars);
            for bar in bars.values_mut() {
                // Pushed from its rest (with room, the whole reveal) through
                // the reveal to Open, into the allowance band (held there),
                // then past it.
                let above = index
                    .and_then(|i| bar.widget_inputs.get(i))
                    .map_or(0.0, |input| input.max_extent() - input.core_run());
                let ev = match n {
                    1 => GripEv::Press,
                    2 => GripEv::Drag(above + bar::COLLAPSE_ALLOWANCE * 0.5),
                    _ => GripEv::Drag(above + bar::COLLAPSE_ALLOWANCE * 1.5),
                };
                crate::app::grip(app, bar, np.key(), ev, now);
            }
            app.bars = bars;
        }
        "np-back" if n == 2 => {
            widgets::update(
                &mut app.widgets,
                widgets::Feed::NowPlaying(now_playing::Feed::Player(Some(track()))),
            );
            app.widgets.now_playing.set_art("fixture-next", cover());
        }
        "interrupt" => {
            let base = chips();
            if n == 1 {
                for i in base..(base + BURST).min(WINDOWS.len()) {
                    app.snapshot.windows.push(window(i, output));
                }
                app.icons.warm(&app.snapshot.windows);
            } else {
                app.snapshot.windows.truncate(base);
            }
            recount(app);
        }
        "np-out" | "np-back" => {
            widgets::update(
                &mut app.widgets,
                widgets::Feed::NowPlaying(now_playing::Feed::Player(None)),
            );
        }
        _ => {}
    }
}

/// Keep the fixture workspace's window count honest after a script step.
fn recount(app: &mut App) {
    if let Some(ws) = app.snapshot.workspaces.first_mut() {
        ws.windows = app.snapshot.windows.len();
    }
}

/// `HYPERION_PREVIEW_GROUP_HOT=<row>` and `HYPERION_PREVIEW_GROUP_KEY=<row>`
/// (0-based, in the list's order): the group list opens with that row under
/// the pointer (its cross shows) and with that row keyboard-selected. The
/// fields are the ones the real handlers write (`hot`, `highlight`, and the
/// scroll offset), so the capture is the real state's drawing. Headless
/// pointer events do not reach the bar, so this is how a hovered or selected
/// row is captured. The scroll is state only: the scrollable takes its offset
/// by an operation, and a headless popup repaints no frame after its first, so
/// a selection below the fold cannot be shown scrolled here.
pub fn group_states(app: &mut App) {
    let index = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<usize>().ok());
    let (hot, key) = (
        index("HYPERION_PREVIEW_GROUP_HOT"),
        index("HYPERION_PREVIEW_GROUP_KEY"),
    );
    if hot.is_none() && key.is_none() {
        return;
    }
    let Some(open) = app.group.as_ref() else {
        return;
    };
    let (group, geom, owner) = (open.key.clone(), open.geom, open.owner);
    let Some(bar) = app.bars.get(&owner) else {
        return;
    };
    let rows = crate::view::group_rows(app, bar, &group);
    let handle = |i: Option<usize>| i.and_then(|i| rows.get(i)).map(|r| r.handle);
    let (hot_h, key_h) = (handle(hot), handle(key));
    let scroll = key
        .filter(|_| geom.scrolls)
        .and_then(|i| crate::group::scroll_for(geom.card_top(i), geom.card_h, 0.0, geom.view_h))
        .unwrap_or(0.0);
    if let Some(open) = app.group.as_mut() {
        open.hot = hot_h;
        open.highlight = key_h;
        open.scroll = scroll;
    }
}

/// `HYPERION_PREVIEW_GROUP=<n>` (with `HYPERION_PREVIEW=groups`): how many
/// windows the first group has. Two or more; a group of one is a chip.
fn group_size() -> Option<usize> {
    std::env::var("HYPERION_PREVIEW_GROUP")
        .ok()?
        .parse()
        .ok()
        .filter(|n| *n >= 2)
}

/// `n` windows of one application, in the states a group's list shows: the
/// second is focused, the fourth is put away, the first is playing (its pid
/// has a stream), the third wants attention, and the titles run from short to
/// long enough to need cutting. Handles 1..=n, so the representative is 1.
fn group_fixture(n: usize, output: u64) -> Vec<Window> {
    const TITLES: [&str; 8] = [
        "~/syncedprojects/EclipseOS",
        "cargo test \u{2014} hyperion",
        "Remove +44 entry, wrap long titles to the row",
        "htop",
        "claude \u{2014} review the taskbar group popup",
        "nvim group.rs",
        "zsh",
        "logs: ec-abyss \u{2014} the compositor's preview card, beside the row",
    ];
    (1..=n)
        .map(|i| Window {
            handle: i as u64,
            app_id: "foot".to_owned(),
            title: TITLES[(i - 1) % TITLES.len()].to_owned(),
            workspace: Some(1),
            output: Some(output),
            focused: i == 2,
            minimized: i == 4,
            pid: (i == 1).then_some(4242),
            program: (i == 5).then(|| "Claude Code".to_owned()),
            trust: Trust::Normal,
        })
        .collect()
}

/// The `de` fixture (`HYPERION_PREVIEW=groups|history`): grouped windows, the
/// desktop grid and a notification history, on top of the widget fixture.
pub fn de(app: &mut App, output: u64) {
    use ec_services::notifications::{HistoryEntry, Urgency};
    app.mode = crate::model::Mode::De;
    let win = |handle: u64, app_id: &str, title: &str, minimized: bool| Window {
        handle,
        app_id: app_id.to_owned(),
        title: title.to_owned(),
        workspace: Some(1),
        output: Some(output),
        focused: handle == 3,
        minimized,
        pid: None,
        program: None,
        trust: Trust::Normal,
    };
    let windows = vec![
        win(1, "foot", "~/syncedprojects/EclipseOS", false),
        win(2, "firefox", "Eclipse OS \u{2014} design notes", false),
        win(3, "foot", "cargo test \u{2014} hyperion", false),
        win(4, "code", "group.rs \u{2014} hyperion", false),
        win(5, "foot", "htop", true),
        win(6, "firefox", "Docs \u{2014} Eclipse", false),
        win(7, "org.gnome.Nautilus", "Downloads", false),
        win(8, "spotify", "Spotify", true),
    ];
    app.snapshot.focused = Some(3);
    app.snapshot.windows = windows;
    app.icons.warm(&app.snapshot.windows);
    if let Some(n) = group_size() {
        // The first group is `n` windows, so its list is the one that opens.
        app.snapshot.windows = group_fixture(n, output);
        app.snapshot.focused = Some(2);
        app.urgent = (n >= 3).then_some(3).into_iter().collect();
        app.streams = vec![ec_services::audio::Stream {
            pid: 4242,
            muted: false,
        }];
        app.icons.warm(&app.snapshot.windows);
    }

    let desktop = |index: usize, windows: usize| ec_ipc::Desktop {
        index,
        occupied: windows > 0,
        windows,
    };
    let counts = [8, 0, 2, 0, 0, 1, 0, 0, 0, 0];
    let desktops: Vec<ec_ipc::Desktop> = counts
        .iter()
        .enumerate()
        .map(|(i, n)| desktop(i + 1, *n))
        .collect();
    app.grid = Some(ec_ipc::DesktopGrid {
        rows: 2,
        columns: 5,
        wrap: true,
        directional: true,
        outputs: vec![ec_ipc::OutputDesktops {
            output,
            name: String::new(),
            active: 1,
            desktops: desktops.clone(),
        }],
        desktops,
    });

    let now = crate::history::now();
    let entry = |id: u32, app: &str, summary: &str, body: &str, ago: u64, urgency: Urgency, live: bool| {
        HistoryEntry {
            id,
            app_name: app.to_owned(),
            app_icon: String::new(),
            summary: summary.to_owned(),
            body: body.to_owned(),
            urgency,
            timestamp: now.saturating_sub(ago),
            actions: if live {
                vec![
                    ("reply".to_owned(), "Reply".to_owned()),
                    ("archive".to_owned(), "Archive".to_owned()),
                ]
            } else {
                Vec::new()
            },
            live,
        }
    };
    let unread = vec![
        entry(9, "files", "Copy finished", "<b>project.tar</b> copied to the backup disk", 20, Urgency::Normal, false),
        entry(8, "chat", "Sam", "Sent you a <i>file</i> &amp; a note", 30, Urgency::Normal, false),
        entry(
            7,
            "mail",
            "Mara \u{2014} review at 15:00",
            "Are we still on for the <b>review at 15:00</b>? I pushed the notes to the shared folder and tagged you on the three open questions, the second one blocks the release.",
            40,
            Urgency::Normal,
            true,
        ),
        entry(
            6,
            "battery",
            "Battery low",
            "9% remaining. Plug in the charger.",
            4 * 60,
            Urgency::Critical,
            false,
        ),
        entry(5, "calendar", "Standup in 10 minutes", "Room 4 / video link", 2 * 3600, Urgency::Normal, false),
    ];
    let read = vec![
        entry(
            5,
            "calendar",
            "Standup in 10 minutes",
            "Room 4 / video link",
            2 * 3600,
            Urgency::Normal,
            false,
        ),
        entry(4, "backup", "Backup complete", "", 5 * 3600, Urgency::Low, false),
        entry(
            3,
            "updater",
            "3 updates installed",
            "linux 7.2.11, mesa 26.1, foot 1.26",
            9 * 3600,
            Urgency::Normal,
            false,
        ),
    ];
    use crate::history::Report;
    app.history
        .apply(Report::Mode(ec_services::notifications::Mode::Normal));
    app.history.apply(Report::Unread {
        count: unread.len() as u32,
        entries: unread,
        read_total: 12,
    });
    // The popover opens on what was unread; the drawer is folded until a
    // preview asks for it.
    app.history.begin_open();
    // Opening marked them read: the bell's count is gone, the rows stay.
    app.history.apply(Report::Unread {
        count: 0,
        entries: Vec::new(),
        read_total: 17,
    });
    // The store lists the five just read first; the drawer starts past the
    // four the quick view shows.
    app.history.apply(Report::Read {
        entries: read,
        total: 17,
        offset: 4,
    });
}
