// SPDX-License-Identifier: AGPL-3.0-only

//! The undo bar (FOG §File operations/Undo journal, §UI): one line over the
//! foot of the listing, just above the job tray. It floats over the list
//! rather than taking a row of its own, so the list does not jump under the
//! pointer, and it never covers the tray or the status line. Its ground is
//! ec-ui's menu material: it sits over Fog's own content, which glass cannot
//! blur. Undo is a neutral lozenge; the one gold stays with the cursor. On a
//! narrow tile the key hint goes first and the text elides.

use ec_fog_config::{Action, Target};
use ec_fog_widgets::elide;
use iced::widget::{button, container, mouse_area, row};
use iced::{alignment, Background, Border, Element, Length, Size};

use super::{caption, chord_of};
use crate::app::{App, Message};
use crate::theme::{color, font, look, size};
use crate::undo::Line;

/// The bar over the list, if there is a line to show. `room` is the list
/// area's size, which decides whether the key hint fits.
pub fn bar<'a>(app: &'a App, room: Size) -> Option<Element<'a, Message>> {
    let line = app.undo_bar.line()?;
    let (text, fg, offer) = match line {
        Line::Did { text, undo } => (text, color::text(), *undo),
        Line::Undid { text, ok: true } => (text, color::text_secondary(), false),
        Line::Undid { text, ok: false } => (text, color::danger(), false),
    };
    let mut r = row![]
        .spacing(size::GLYPH_GAP)
        .align_y(alignment::Vertical::Center);
    r = r.push(
        container(
            elide(text.clone())
                .size(size::TEXT)
                .font(font::UI)
                .color(fg),
        )
        .width(Length::Fill)
        .clip(true),
    );
    if offer {
        if room.width >= size::UNDO_HINT_MIN_W {
            let hint = chord_of(app, Target::Action(Action::Undo));
            if !hint.is_empty() {
                r = r.push(caption(hint, size::TEXT_SMALL, color::text_tertiary()));
            }
        }
        r = r.push(undo_button());
    }
    let body = container(r)
        .padding([size::INSET, size::PAD_X])
        .width(Length::Fill)
        .style(ec_ui::theme::menu_surface(look().radius));
    // Hovering pauses its countdown: a line the pointer is on stays up.
    let on_line = mouse_area(body)
        .on_enter(Message::UndoHover(true))
        .on_exit(Message::UndoHover(false));
    Some(
        container(on_line)
            .padding(size::INSET)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(alignment::Vertical::Bottom)
            .into(),
    )
}

/// The Undo lozenge: rest, hover and press are neutral fills with a hairline
/// edge, so it reads as a control without taking the cursor's gold.
fn undo_button<'a>() -> Element<'a, Message> {
    let r = look().chip_radius;
    button(caption("Undo", size::TEXT, color::text()))
        .padding([size::TOOL_GAP, size::PAD_X])
        .on_press(Message::UndoNow)
        .style(move |_, status| {
            let fill = match status {
                button::Status::Hovered => color::lift_hover(),
                button::Status::Pressed => color::mark(),
                _ => color::lift_strong(),
            };
            button::Style {
                background: Some(Background::Color(fill)),
                text_color: color::text(),
                border: Border {
                    color: color::border(),
                    width: size::HAIRLINE,
                    radius: r.into(),
                },
                ..Default::default()
            }
        })
        .into()
}
