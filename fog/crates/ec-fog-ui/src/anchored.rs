// SPDX-License-Identifier: AGPL-3.0-only

//! A floating menu anchored at a point of the window (FOG §UI and navigation):
//! rows with a label and an optional shortcut column, disabled rows, submenu
//! rows and rules, on the opaque menu ground (`ec_ui::theme::menu_surface`).
//! The history list is the first user; the right-click context menu
//! ([`crate::context`]) is the next.
//!
//! The menu knows nothing of what a row does. The caller owns the entries and
//! maps the value a row carries to a message. It closes on a click outside
//! (the scrim sends `dismiss`); Esc and the keyboard are the caller's key
//! handler, since it is the window's keyboard that owns them.

use iced::widget::{button, container, row, scrollable, text, Column, Space};
use iced::{alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{color, font, look, size};
use crate::view::scrim;
use ec_fog_widgets::elide;

/// One line of a menu: a row a value can be chosen from, or a hairline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry<T> {
    Row {
        label: String,
        /// Right-aligned, in the data face. Empty leaves the column out.
        shortcut: String,
        /// A disabled row is drawn tertiary and takes no press.
        enabled: bool,
        /// A submenu row: its value names it, and a chevron says so.
        submenu: bool,
        value: T,
    },
    /// A hairline between groups.
    Rule,
}

impl<T> Entry<T> {
    pub fn row(label: impl Into<String>, shortcut: impl Into<String>, value: T) -> Self {
        Entry::Row {
            label: label.into(),
            shortcut: shortcut.into(),
            enabled: true,
            submenu: false,
            value,
        }
    }
}

/// The menu's height at its rows as [`panel`] draws them: a row, a rule, and
/// the padding, capped where the panel scrolls.
pub fn height<T>(entries: &[Entry<T>]) -> f32 {
    let rows: f32 = entries
        .iter()
        .map(|e| match e {
            Entry::Row { .. } => size::ROW_H,
            Entry::Rule => size::HAIRLINE,
        })
        .sum();
    (rows + 2.0 * size::MENU_PAD).min(size::MENU_MAX_H)
}

/// The menu's panel: its rows (a press sends `on(value)`) on the menu ground,
/// scrolling past [`size::MENU_MAX_H`]. `cursor` is the keyboard's row: it
/// wears the accent, the palette's pick.
pub fn panel<'a, T: Clone + 'a>(
    entries: &[Entry<T>],
    cursor: Option<usize>,
    on: impl Fn(T) -> Message,
) -> Element<'a, Message> {
    let mut col = Column::new();
    for (i, e) in entries.iter().enumerate() {
        col = col.push(match e {
            Entry::Rule => container(Space::new())
                .width(Length::Fill)
                .height(size::HAIRLINE)
                .style(|_| container::Style {
                    background: Some(Background::Color(color::rule())),
                    ..Default::default()
                })
                .into(),
            Entry::Row {
                label,
                shortcut,
                enabled,
                submenu,
                value,
            } => row_el(
                label,
                shortcut,
                *enabled,
                *submenu,
                cursor == Some(i),
                enabled.then(|| on(value.clone())),
            ),
        });
    }
    let l = look();
    container(scrollable(col))
        .padding(size::MENU_PAD)
        .width(size::MENU_W)
        .max_height(size::MENU_MAX_H)
        .style(ec_ui::theme::menu_surface(l.inset_radius))
        .into()
}

/// One row: the label, the shortcut at the right (a submenu's chevron when it
/// has none), and the hover wash (a press a step more). The keyboard's row is
/// the accent pill; disabled, it is tertiary and has no wash.
fn row_el<'a>(
    label: &str,
    shortcut: &str,
    enabled: bool,
    submenu: bool,
    cursor: bool,
    on: Option<Message>,
) -> Element<'a, Message> {
    let r = look().chip_radius;
    let fg = match (enabled, cursor) {
        (false, _) => color::text_tertiary(),
        (true, true) => color::accent_text(),
        (true, false) => color::text(),
    };
    let mut line = row![elide(label.to_owned())
        .size(size::TEXT)
        .font(font::UI)
        .color(fg)]
    .align_y(alignment::Vertical::Center);
    let hint = match (shortcut.is_empty(), submenu) {
        (false, _) => shortcut.to_owned(),
        (true, true) => "›".to_owned(),
        (true, false) => String::new(),
    };
    if !hint.is_empty() {
        // The label takes the room the shortcut leaves; a fixed gap keeps them apart.
        line = line.push(Space::new().width(size::PILL_X)).push(
            text(hint)
                .size(size::MONO)
                .font(font::DATA)
                .color(if enabled {
                    color::text_secondary()
                } else {
                    color::text_tertiary()
                }),
        );
    }
    let cell = container(line)
        .padding([0.0, size::PAD_X - size::PILL_X])
        .width(Length::Fill)
        .height(size::ROW_H)
        .align_y(alignment::Vertical::Center);
    let mut b = button(cell)
        .padding(Padding::ZERO)
        .width(Length::Fill)
        .style(move |_, status| {
            let fill = match (enabled, cursor, status) {
                (false, _, _) => Color::TRANSPARENT,
                (_, true, _) => color::focus_fill(),
                (_, _, button::Status::Hovered) => color::hover(),
                (_, _, button::Status::Pressed) => color::mark(),
                _ => Color::TRANSPARENT,
            };
            let rim = if enabled && cursor {
                color::focus_rim()
            } else {
                Color::TRANSPARENT
            };
            button::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    color: rim,
                    width: size::HAIRLINE,
                    radius: r.into(),
                },
                text_color: fg,
                ..Default::default()
            }
        });
    if let Some(m) = on {
        b = b.on_press(m);
    }
    b.into()
}

/// The menu placed at `at` (top and left, from the window's corner) over
/// `base`, with a click outside it sending `dismiss`.
pub fn place<'a>(
    base: Element<'a, Message>,
    panel: Element<'a, Message>,
    dismiss: Message,
    at: Padding,
) -> Element<'a, Message> {
    let placed = container(panel)
        .padding(at)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Left)
        .align_y(alignment::Vertical::Top);
    iced::widget::stack![base, scrim(Some(dismiss), 0.0), placed].into()
}
