// SPDX-License-Identifier: AGPL-3.0-only
//! Settings > Effects > Night Light: warm the screen in the evening.
//!
//! The pane, top to bottom (`docs/COMPOSITION.md`):
//!
//! 1. the header, with a status chip: on or off, and the temperature or hours;
//! 2. the hero, a magnitude (the temperature in K) over a before/after strip:
//!    the display's own white beside the tint it will wear. Flat, no gradient;
//! 3. one panel of rows: the switch, the temperature, the dimming, the schedule, and the
//!    two times only while the schedule is `custom`.
//!
//! Accent ledger: the pane's one live yellow is the temperature reading in the
//! hero, and only while Night Light is on. The slider's fill is control chrome.
//!
//! Nothing here writes a key of its own: every control is the schema's row,
//! drawn by `setting_row_at` and applied live. The times are validated by the
//! compositor per keystroke (`App::invalid`), so an invalid draft is never
//! written and the last good value stays. The daemon (`ec-nightlight`) follows
//! the compositor's hot-reload, so a drag is its own preview.

use iced::widget::{column, container, row, text, Column};
use iced::{Color, Element, Length, Theme};

use ec_ui::theme;
use ec_ui::tokens::{font, night, radius, size, space};
use ec_ui::widget::{big_value, dimmed_at, glass_panel as panel, hairline};

use crate::app::{caption_text, setting_row_with, App, Message};

/// What a refused time says: the compositor's own message names the key.
const TIME_HINT: &str = "Use a 24-hour time like 21:00.";

pub const ENABLED: &str = "night-light.enabled";
pub const DIM: &str = "night-light.dim";
pub const TEMPERATURE: &str = "night-light.temperature";
pub const SCHEDULE: &str = "night-light.schedule";
pub const FROM: &str = "night-light.from";
pub const TO: &str = "night-light.to";

/// The display's own white point, in Kelvin: no tint.
const NEUTRAL_K: f64 = 6500.0;
const DEFAULT_K: f64 = 3400.0;

fn on(app: &App) -> bool {
    app.key(ENABLED).and_then(|k| k.value.as_bool()).unwrap_or(false)
}

/// How far Left and Right move a night-light slider: round numbers a person
/// would pick, not a hundredth of the range.
pub fn step(path: &str) -> Option<f64> {
    match path {
        TEMPERATURE => Some(100.0),
        DIM => Some(5.0),
        _ => None,
    }
}

/// Whether a night-light control's own tint is moot: the switch is off. The
/// switch itself is never idle.
pub fn idle(app: &App, path: &str) -> bool {
    path.starts_with("night-light.") && path != ENABLED && !on(app)
}

/// The dimming in force, percent, following the slider while it is dragged.
fn dim(app: &App) -> f64 {
    app.live
        .get(DIM)
        .copied()
        .or_else(|| app.key(DIM).map(|k| k.as_f64()))
        .unwrap_or(0.0)
        .clamp(0.0, 70.0)
}

fn warm(app: &App) -> bool {
    kelvin(app) < NEUTRAL_K
}

/// What the tint and dimming amount to, in a few words: "3400 K · 30% dimmer",
/// "30% dimmer", "3400 K", or "no change".
fn effect(app: &App) -> String {
    let d = dim(app).round() as u32;
    let k = kelvin(app).round() as u32;
    match (warm(app), d > 0) {
        (true, true) => format!("{k} K \u{b7} {d}% dimmer"),
        (true, false) => format!("{k} K"),
        (false, true) => format!("{d}% dimmer"),
        (false, false) => "no change".to_owned(),
    }
}

fn custom(app: &App) -> bool {
    app.key(SCHEDULE).and_then(|k| k.value.as_str()) == Some("custom")
}

/// The temperature in force, following the slider while it is dragged.
fn kelvin(app: &App) -> f64 {
    app.live
        .get(TEMPERATURE)
        .copied()
        .or_else(|| app.key(TEMPERATURE).map(|k| k.as_f64()))
        .filter(|k| *k > 0.0)
        .unwrap_or(DEFAULT_K)
}

fn time(app: &App, path: &str, default: &'static str) -> String {
    app.key(path)
        .and_then(|k| k.value.as_str())
        .unwrap_or(default)
        .to_owned()
}

/// What the page says about when the tint is worn.
fn when(app: &App) -> String {
    if !on(app) {
        "Off".to_owned()
    } else if custom(app) {
        format!("{} to {}", time(app, FROM, "21:00"), time(app, TO, "07:00"))
    } else {
        "All day and night".to_owned()
    }
}

/// The header chip: the state, then the measurement.
pub fn status(app: &App) -> (String, String) {
    if !on(app) {
        return ("night light off".to_owned(), format!("{} when on", effect(app)));
    }
    let hours = if custom(app) {
        format!("{}\u{2013}{}", time(app, FROM, "21:00"), time(app, TO, "07:00"))
    } else {
        "all day".to_owned()
    };
    (
        "night light on".to_owned(),
        format!("{} \u{b7} {hours}", effect(app)),
    )
}

/// A blackbody's colour at `k` Kelvin, as the screen would show white
/// through it (Tanner Helland's fit, good from 1000 K to 40000 K).
pub fn tint(k: f64) -> [f32; 3] {
    let t = (k / 100.0).clamp(10.0, 400.0);
    let r = if t <= 66.0 {
        255.0
    } else {
        329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2)
    };
    let g = if t <= 66.0 {
        99.470_802_586_1 * t.ln() - 161.119_568_166_1
    } else {
        288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7
    };
    [r, g, b].map(|c| (c.clamp(0.0, 255.0) / 255.0) as f32)
}

fn swatch<'a>(k: f64, dim_pct: f64) -> Element<'a, Message, Theme> {
    let level = night::WHITE_LEVEL * (1.0 - (dim_pct / 100.0) as f32);
    let [r, g, b] = tint(k).map(|c| c * level);
    container(text(""))
        .width(Length::Fill)
        .height(night::STRIP_H)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(Color::from_rgb(r, g, b))),
            border: iced::Border {
                radius: radius::INSET.into(),
                ..iced::Border::default()
            },
            ..container::Style::default()
        })
        .into()
}

fn tag<'a>(label: &str) -> Element<'a, Message, Theme> {
    text(label.to_owned())
        .font(font::UI)
        .size(size::BODY_SMALL)
        .style(theme::text_tertiary)
        .into()
}

/// The hero: the temperature as a magnitude, and the strip it paints.
pub fn hero(app: &App) -> Element<'_, Message, Theme> {
    let k = kelvin(app);
    let lit = on(app);
    let d = dim(app).round() as u32;
    // The big reading is the warmth; dimming alone reads as its own number.
    let lead = if !warm(app) && d > 0 {
        big_value(&d.to_string(), "% dimmer", lit)
    } else {
        big_value(&format!("{}", k.round() as u32), "K", lit)
    };
    let said = if lit && warm(app) && d > 0 {
        format!("{d}% dimmer \u{b7} {}", when(app))
    } else {
        when(app)
    };
    let head = row![
        lead,
        text(said)
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_secondary),
    ]
    .spacing(space::CARD)
    .align_y(iced::Alignment::End)
    .wrap()
    .vertical_spacing(space::CAPTION_GAP);
    let strip = row![
        column![swatch(NEUTRAL_K, 0.0), tag("Normal")]
            .spacing(space::CAPTION_GAP)
            .width(Length::Fill),
        column![swatch(k, dim(app)), tag("Night Light")]
            .spacing(space::CAPTION_GAP)
            .width(Length::Fill),
    ]
    .spacing(space::CONTROL_GAP);
    panel(
        app.glass_radius,
        app.hairline_cards,
        column![head, strip].spacing(space::ROW_Y).padding(space::CARD),
    )
}

/// A caption-sized line in the refusal ink.
fn refusal_line<'a>(said: &str) -> Element<'a, Message, Theme> {
    container(
        text(said.to_owned())
            .font(font::UI)
            .size(size::BODY_SMALL)
            .style(theme::text_danger),
    )
    .padding([0.0, space::CARD])
    .into()
}

/// The rows the keyboard ring visits, top to bottom: the switch, the two
/// sliders (with their fields), the schedule, and the times while they show.
pub fn focus_paths(app: &App) -> Vec<&'static str> {
    let mut out = vec![ENABLED, TEMPERATURE, DIM, SCHEDULE];
    if custom(app) {
        out.extend([FROM, TO]);
    }
    out
}

/// A row with its caption tucked directly beneath it.
fn with_caption<'a>(row: Element<'a, Message, Theme>, caption: &'a str) -> Element<'a, Message, Theme> {
    column![row, caption_text(caption)]
        .spacing(space::CAPTION_GAP)
        .into()
}

/// The rows. Temperature and schedule are dimmed, never hidden, while the
/// switch is off; the two times exist only for the `custom` schedule.
fn controls(app: &App) -> Element<'_, Message, Theme> {
    let lit = on(app);
    let row_of = |path: &str, label: &str, dimmed: bool| {
        // The two slider rows fold under their labels at one width.
        app.key(path).map(|k| {
            let lead = matches!(path, TEMPERATURE | DIM).then_some(night::LABEL_W);
            setting_row_with(app, label, k, dimmed && app.blur, false, lead)
        })
    };
    let mut col = Column::new().spacing(space::ROW_Y);
    if let Some(r) = row_of(ENABLED, "Night Light", false) {
        col = col.push(r);
    }
    let mut rest = Column::new().spacing(space::ROW_Y).push(hairline());
    if let Some(r) = row_of(TEMPERATURE, "Temperature", !lit) {
        rest = rest.push(with_caption(
            r,
            "Lower is warmer. 6500 K is the screen\u{2019}s normal white.",
        ));
    }
    if let Some(r) = row_of(DIM, "Dimming", !lit) {
        rest = rest.push(with_caption(
            r,
            "Lower the brightness. Works with or without warmth.",
        ));
    }
    if let Some(r) = row_of(SCHEDULE, "Schedule", !lit) {
        rest = rest.push(with_caption(
            r,
            if custom(app) {
                "Only between the two times."
            } else {
                "Whenever Night Light is on."
            },
        ));
    }
    if custom(app) {
        for (path, label, hint) in [
            (FROM, "From", "24-hour time, like 21:00."),
            (TO, "To", "Ends the next day when it is before From."),
        ] {
            if let Some(k) = app.key(path) {
                // The caption line is the row's refusal too: the same height
                // whether it hints or objects, so a bad draft moves nothing.
                let line = if app.invalid.contains_key(path) {
                    refusal_line(TIME_HINT)
                } else {
                    caption_text(hint)
                };
                rest = rest.push(
                    column![
                        setting_row_with(app, label, k, !lit && app.blur, true, None),
                        line
                    ]
                    .spacing(space::CAPTION_GAP),
                );
            }
        }
    }
    col = col.push(dimmed_at(rest, !lit, app.blur));
    panel(app.glass_radius, app.hairline_cards, col)
}

pub fn blocks(app: &App) -> Vec<Element<'_, Message, Theme>> {
    vec![hero(app), controls(app)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_is_white_and_warm_is_not() {
        let [r, g, b] = tint(6500.0);
        assert!(r > 0.97 && g > 0.97 && b > 0.97, "{r} {g} {b}");
        let [r, g, b] = tint(1900.0);
        assert!(r > g && g > b, "{r} {g} {b}");
    }
}
