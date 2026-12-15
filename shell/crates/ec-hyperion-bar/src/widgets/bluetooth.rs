// SPDX-License-Identifier: AGPL-3.0-only
//! Bluetooth: the rune as the core, the device drawer behind it.
//!
//! A status widget: it reads the app's status fields (shared with the
//! drawers), so it has no `State` or `update` of its own.

use iced::{Color, Element, Theme};

use ec_services::status::Bluetooth;
use ec_ui::tokens::{bar, color, drawer};
use ec_ui::widget::{self as parts, ShellFrame};

use super::{Parts, Spans};
use crate::app::{App, Drawer, Message};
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
    Parts {
        core: super::press(
            bluetooth_mark(app.bluetooth, bar::MARK, frame.core_alpha()),
            bar::MARK,
            Message::Open(Drawer::Bluetooth),
        ),
        revealed: None,
    }
}

pub(crate) fn glyph(bt: Bluetooth) -> &'static str {
    match (bt.powered, bt.connected) {
        (false, _) => "bluetooth-disabled",
        (true, 0) => "bluetooth-disconnected",
        (true, _) => "bluetooth-active",
    }
}

/// The bluetooth mark: the theme's own rune on the white ink ramp —
/// secondary while a device is on the other end, tertiary when the adapter
/// is idle or off. The glyph carries which of those it is, so no hue has to:
/// the widgets' one yellow is the visualizer's (see the accent ledger in
/// `view.rs`), and blue is the drawer's word for "linked", not the bar's.
/// `alpha` fades it with its cell.
pub(crate) fn bluetooth_mark(bt: Bluetooth, side: f32, alpha: f32) -> Element<'static, Message, Theme> {
    let tint = match (bt.powered, bt.connected) {
        (true, n) if n > 0 => color::text_secondary(),
        _ => color::text_tertiary(),
    };
    parts::mark(crate::icons::symbolic(glyph(bt)), side, tint.scale_alpha(alpha))
}

/// A bluetooth device's mark, by what the device is.
fn device_mark(kind: crate::radio::BtKind, side: f32, tint: Color) -> Element<'static, Message, Theme> {
    use crate::radio::BtKind;
    let name = match kind {
        BtKind::Audio => "audio-headphones",
        BtKind::Input => "input-mouse",
        BtKind::Phone => "phone",
        BtKind::Other => "bluetooth-active",
    };
    parts::mark(crate::icons::symbolic(name), side, tint)
}

/// The bluetooth drawer. See `view::drawer_view` for its anatomy and ledger.
pub(crate) fn sheet(app: &App) -> Sheet {
    let on = app.bluetooth.powered;
    let phase = app.spin_phase();
    let mut s = Sheet::new(
        parts::drawer_switch_head(
            "bluetooth",
            (on && app.radios.scanning).then_some(phase),
            parts::Toggle::new(on, Message::BtPower).lensed(),
        ),
        drawer::HEAD_SWITCH_H,
    );
    if !on {
        s.row(parts::drawer_note("off"));
    } else {
        let devices = &app.radios.devices;
        let connected: Vec<_> = devices.iter().filter(|d| d.connected).collect();
        let paired: Vec<_> = devices
            .iter()
            .filter(|d| d.paired && !d.connected)
            .take(drawer::MAX_ROWS)
            .collect();
        for d in &connected {
            // The mark is quiet; the link's colour lives on the state line.
            let state = match d.battery {
                Some(level) => format!("connected \u{b7} {level}%"),
                None => "connected".to_owned(),
            };
            let fit = parts::Fit::current(&d.name, Some("Disconnect"));
            s.block(
                parts::drawer_current(
                    device_mark(d.kind, drawer::CURRENT_MARK, color::text_secondary()),
                    &fit,
                    &state,
                    color::connected(),
                    Some(("Disconnect", Message::BtDisconnect(d.addr.clone()))),
                ),
                fit.current_h(),
            );
        }
        if !connected.is_empty() && !paired.is_empty() {
            s.rule();
        }
        for d in &paired {
            let figure = d.battery.map(|level| format!("{level}%"));
            let fit = parts::Fit::choice(
                &d.name,
                figure
                    .as_ref()
                    .map_or(parts::Trail::None, |f| parts::Trail::Figure(f.chars().count())),
            );
            s.block(
                parts::drawer_choice(
                    device_mark(d.kind, drawer::MARK, color::text_tertiary()),
                    &fit,
                    figure.as_deref().map(parts::drawer_figure),
                    Some(Message::BtConnect(d.addr.clone())),
                ),
                fit.row_h(),
            );
        }
        if connected.is_empty() && paired.is_empty() {
            s.row(parts::drawer_note("no paired devices"));
        }
        s.rule();
        // Discovery is a verb on the list rather than a second switch: it
        // runs for as long as the human is looking, and a toggle would claim
        // it is a setting that stays on.
        let scanning = app.radios.scanning;
        s.row(parts::drawer_choice(
            parts::mark(
                crate::icons::symbolic("view-refresh"),
                drawer::MARK,
                color::text_secondary(),
            ),
            if scanning {
                "Stop scanning"
            } else {
                "Scan for devices"
            },
            None,
            Some(Message::BtScan),
        ));
        if scanning {
            let nearby: Vec<_> = devices
                .iter()
                .filter(|d| !d.paired)
                .take(drawer::MAX_ROWS)
                .collect();
            for d in &nearby {
                let fit = parts::Fit::choice(&d.name, parts::Trail::None);
                s.block(
                    parts::drawer_choice(
                        device_mark(d.kind, drawer::MARK, color::text_tertiary()),
                        &fit,
                        None,
                        Some(Message::BtConnect(d.addr.clone())),
                    ),
                    fit.row_h(),
                );
            }
            if nearby.is_empty() {
                s.row(parts::drawer_note("searching\u{2026}"));
            }
        }
    }
    s.rule();
    s.row(parts::drawer_link(
        "Bluetooth settings",
        Message::OpenSettings("network"),
    ));
    s
}
