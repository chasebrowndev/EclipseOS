// SPDX-License-Identifier: AGPL-3.0-only
//! Bluetooth: the rune as the core, the device drawer behind it.
//!
//! The picture is the Bluetooth daemon's (`ec_services::bluetooth`, ADR 0136),
//! held in `app.radios.bluetooth` and folded in by `radio`. This widget only
//! draws it and sends commands through `radio::bt`; it never talks to BlueZ.
//!
//! The drawer is quiet by design. A device that connects is one row with its
//! battery. A device the daemon is healing is a quiet "reconnecting" line, not
//! an alarm. A device that needs the human is said once, in words, and the
//! settings page owns the fix. Discovery runs while the drawer is open and has
//! no button: nearby devices simply appear.

use iced::{Color, Element, Theme};

use ec_services::bluetooth::{DeviceIcon, DeviceState, Health, State};
use ec_ui::tokens::{bar, color, drawer};
use ec_ui::widget::{self as parts, ShellFrame};

use super::{Parts, Spans};
use crate::app::{App, Drawer, Message};
use crate::radio::{bt_mood, BtMood};
use crate::view::Sheet;

pub fn spans(_app: &App) -> Spans {
    Spans {
        core: bar::MARK,
        revealed: 0.0,
        lead: 0.0,
        present: true,
    }
}

pub fn view(app: &App, frame: ShellFrame) -> Parts<'_> {
    let mood = bt_mood(app.radios.bluetooth.as_ref());
    Parts {
        core: super::press(
            |lit| bluetooth_mark(mood, bar::MARK, frame.core_alpha(), lit),
            bar::MARK,
            Message::Open(Drawer::Bluetooth),
        ),
        revealed: None,
    }
}

/// The glyph and its tint for each mood. The glyph carries the state, so the
/// tint only has to say how loud it is: tertiary when idle or unavailable,
/// secondary while a device is linked, danger when the human has to act. The
/// yellow stays on the drawer's switch (see the accent ledger in `view.rs`).
fn glyph_and_tint(mood: BtMood) -> (&'static str, Color) {
    match mood {
        BtMood::Starting | BtMood::Idle => ("bluetooth-disconnected", color::text_tertiary()),
        BtMood::Absent | BtMood::Off => ("bluetooth-disabled", color::text_tertiary()),
        BtMood::Working | BtMood::Connected => ("bluetooth-active", color::text_secondary()),
        BtMood::NeedsYou => ("bluetooth-active", color::danger()),
    }
}

/// The bluetooth mark, drawn for `mood`. `alpha` fades it with its cell.
pub(crate) fn bluetooth_mark(
    mood: BtMood,
    side: f32,
    alpha: f32,
    lit: bool,
) -> Element<'static, Message, Theme> {
    let (name, tint) = glyph_and_tint(mood);
    parts::mark(
        crate::icons::symbolic(name),
        side,
        parts::hover_ink(tint, lit).scale_alpha(alpha),
    )
}

/// A bluetooth device's mark, by what the device is.
fn device_mark(d: &DeviceState, side: f32, tint: Color) -> Element<'static, Message, Theme> {
    let name = match d.icon() {
        DeviceIcon::Headphones => "audio-headphones",
        DeviceIcon::Gamepad => "input-gaming",
        DeviceIcon::Keyboard => "input-keyboard",
        DeviceIcon::Mouse => "input-mouse",
        DeviceIcon::Phone => "phone",
        DeviceIcon::Other => "bluetooth-active",
    };
    parts::mark(crate::icons::symbolic(name), side, tint)
}

/// The words for the one line a device row shows about its state.
fn device_line(d: &DeviceState, connected: bool) -> String {
    if d.health == Health::Healing {
        return "reconnecting\u{2026}".to_owned();
    }
    match (connected, d.battery) {
        (true, Some(level)) => format!("connected \u{b7} {level}%"),
        (true, None) => "connected".to_owned(),
        (false, _) => "paired".to_owned(),
    }
}

/// The status word for the whole radio, shown when the device list would
/// otherwise say nothing. Calm, and never a raw error.
fn radio_note(mood: BtMood) -> Option<&'static str> {
    match mood {
        BtMood::Starting => Some("Bluetooth is starting\u{2026}"),
        BtMood::Absent => Some("no Bluetooth adapter"),
        BtMood::Off => Some("off"),
        _ => None,
    }
}

/// The bluetooth drawer. See `view::drawer_view` for its anatomy and ledger.
pub(crate) fn sheet(app: &App) -> Sheet {
    let phase = app.spin_phase();
    let picture = app.radios.bluetooth.as_ref();
    let mood = bt_mood(picture);
    let on = picture.is_some_and(|s| s.adapter.powered);
    let busy = matches!(mood, BtMood::Working).then_some(phase);
    // With no adapter there is nothing to switch: the switch is drawn locked.
    let toggle = if picture.is_some_and(|s| s.adapter.present) {
        parts::Toggle::new(on, Message::BtPower).lensed()
    } else {
        parts::Toggle::locked(false)
    };
    let mut s = Sheet::new(
        parts::drawer_switch_head("bluetooth", busy, toggle),
        drawer::HEAD_SWITCH_H,
    );
    match (radio_note(mood), picture) {
        (Some(note), _) => s.row(parts::drawer_note(note)),
        (None, Some(state)) => device_rows(&mut s, state, phase),
        (None, None) => s.row(parts::drawer_note("Bluetooth is starting\u{2026}")),
    }
    s.rule();
    s.row(parts::drawer_link(
        "Bluetooth settings",
        Message::OpenSettings("bluetooth"),
    ));
    s
}

/// The device rows of a radio that is on: the connected, then the paired ones
/// to connect, then the nearby ones the discovery lease has found. One row a
/// device, one pill a row.
fn device_rows(s: &mut Sheet, state: &State, phase: f32) {
    let devices = &state.devices;
    let connected: Vec<&DeviceState> = devices.iter().filter(|d| d.connected).collect();
    let paired: Vec<&DeviceState> = devices
        .iter()
        .filter(|d| d.paired && !d.connected)
        .take(drawer::MAX_ROWS)
        .collect();
    for d in &connected {
        let fit = parts::Fit::current(&d.name, Some("Disconnect"));
        s.block(
            parts::drawer_current(
                device_mark(d, drawer::CURRENT_MARK, color::text_secondary()),
                &fit,
                &device_line(d, true),
                color::text_secondary(),
                Some(("Disconnect", Message::BtDisconnect(d.addr.clone()))),
            ),
            fit.current_h(),
        );
    }
    if !connected.is_empty() && !paired.is_empty() {
        s.rule();
    }
    for d in &paired {
        let mark = device_mark(d, drawer::MARK, color::text_tertiary());
        match d.health {
            Health::Healing | Health::Connecting => {
                let fit = parts::Fit::choice(
                    &d.name,
                    parts::Trail::Pending("reconnecting\u{2026}".chars().count()),
                );
                s.block(
                    parts::drawer_pending(mark, &fit, "reconnecting\u{2026}", phase),
                    fit.row_h(),
                );
            }
            Health::NeedsYou => {
                s.row(parts::drawer_error(&d.reason));
            }
            Health::Ok => {
                let figure = d.battery.map(|level| format!("{level}%"));
                let fit = parts::Fit::choice(
                    &d.name,
                    figure
                        .as_ref()
                        .map_or(parts::Trail::None, |f| parts::Trail::Figure(f.chars().count())),
                );
                s.block(
                    parts::drawer_choice(
                        mark,
                        &fit,
                        figure.as_deref().map(parts::drawer_figure),
                        Some(Message::BtConnect(d.addr.clone())),
                    ),
                    fit.row_h(),
                );
            }
        }
    }
    // Nearby appears only once discovery has found something: no "searching"
    // line while it looks, and no empty section.
    let nearby: Vec<&DeviceState> = devices
        .iter()
        .filter(|d| !d.paired)
        .take(drawer::MAX_ROWS)
        .collect();
    if !nearby.is_empty() {
        s.rule();
    }
    for d in &nearby {
        let fit = parts::Fit::choice(&d.name, parts::Trail::Figure("Pair".chars().count()));
        s.block(
            parts::drawer_choice(
                device_mark(d, drawer::MARK, color::text_tertiary()),
                &fit,
                Some(parts::drawer_verb("Pair")),
                Some(Message::BtConnect(d.addr.clone())),
            ),
            fit.row_h(),
        );
    }
    if connected.is_empty() && paired.is_empty() && nearby.is_empty() {
        s.row(parts::drawer_note("no devices yet"));
    }
}
