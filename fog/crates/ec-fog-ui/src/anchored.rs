// SPDX-License-Identifier: AGPL-3.0-only

//! A floating menu anchored at a point of the window (FOG §UI and navigation):
//! rows with a label and an optional shortcut column, disabled rows and rules,
//! on the opaque menu ground (`ec_ui::theme::menu_surface`). The history list
//! is the first user; the right-click context menu is the next.
//!
//! The menu knows nothing of what a row does. The caller owns the entries and
//! maps the value a row carries to a message. It closes on a click outside
//! (the scrim sends `dismiss`); Esc is the caller's key handler, since it is
//! the window's keyboard that owns it.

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
        value: T,
    },
    /// A hairline between groups. The right-click menu is its first user;
    /// the history list has no groups.
    #[allow(dead_code)]
    Rule,
}

impl<T> Entry<T> {
    pub fn row(label: impl Into<String>, shortcut: impl Into<String>, value: T) -> Self {
        Entry::Row {
            label: label.into(),
            shortcut: shortcut.into(),
            enabled: true,
            value,
        }
    }
}

/// The menu's panel: its rows (a press sends `on(value)`) on the menu ground,
/// scrolling past [`size::MENU_MAX_H`].
pub fn panel<'a, T: Clone + 'a>(
    entries: &[Entry<T>],
    on: impl Fn(T) -> Message,
) -> Element<'a, Message> {
    let mut col = Column::new();
    for e in entries {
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
                value,
            } => row_el(
                label,
                shortcut,
                *enabled,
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

/// One row: the label, the shortcut at the right, and the hover wash (a
/// press a step more). Disabled, it is tertiary and has no wash.
fn row_el<'a>(
    label: &str,
    shortcut: &str,
    enabled: bool,
    on: Option<Message>,
) -> Element<'a, Message> {
    let r = look().chip_radius;
    let fg = if enabled {
        color::text()
    } else {
        color::text_tertiary()
    };
    let mut line = row![elide(label.to_owned())
        .size(size::TEXT)
        .font(font::UI)
        .color(fg)]
    .align_y(alignment::Vertical::Center);
    if !shortcut.is_empty() {
        line = line.push(Space::new().width(Length::Fill)).push(
            text(shortcut.to_owned())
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
            let fill = match (enabled, status) {
                (false, _) => Color::TRANSPARENT,
                (_, button::Status::Hovered) => color::hover(),
                (_, button::Status::Pressed) => color::mark(),
                _ => Color::TRANSPARENT,
            };
            button::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    radius: r.into(),
                    ..Default::default()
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
