// SPDX-License-Identifier: AGPL-3.0-only

//! Quick Look's sheet (FOG §Performance model, Quick Look): the cursor's file
//! floating over the window, under the same light scrim as the other sheets.
//!
//! Composition, top to bottom: a header row (the file's mark and name, and the
//! cursor's place in the listing at the right: the one live value on the
//! sheet, in the accent); the hero, which is the file itself (its picture
//! fitted and never enlarged, its text scrolled, a folder's item count, or a
//! facts card for anything else); and one footer line of what the file is and
//! how to move. The ground is ec-ui's menu material: compositor glass would
//! show the listing through the sheet's text.
//!
//! The sheet has a maximum size and gives way below it, so it fits any tile.
//! Loading is an empty ground: nothing is drawn for a file until its own
//! preview answers, so a move never shows the last file's picture.

use ec_fog_proto::{Entry, PreviewFailure};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, image, opaque, row, scrollable, stack, text, Column, Space};
use iced::{alignment, Background, Border, ContentFit, Element, Length, Padding};

use crate::app::{App, Message};
use crate::filekind;
use crate::parts;
use crate::quicklook::{text_id, Failure, Quick, Show};
use crate::theme::{color, font, look, motion, size};
use ec_ui::widget::Fade;

use super::{bytes, caption, date_text, fade, kind_text, label, scrim, PENDING};

/// The hint at the foot of the sheet.
const HINT: &str = "Space or Esc closes · arrows move";

/// The sheet over the window `base`, with the scrim under it.
pub fn overlay<'a>(app: &'a App, base: Element<'a, Message>, q: &'a Quick) -> Element<'a, Message> {
    let l = look();
    let k = app.motion.sheet.value;
    let content = column![header(q, k), hero(app, q, k), footer(q, k)]
        .spacing(size::QUICK_GAP)
        .height(Length::Fill);
    let pane = container(content)
        .padding(ec_ui::tokens::space::CARD)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(ec_ui::theme::menu_surface(l.radius));
    let panel: Element<'a, Message> =
        Fade::new(opaque(pane), k, motion::SHEET_RISE, color::base()).into();
    let sized = container(panel)
        .max_width(size::QUICK_W)
        .max_height(size::QUICK_H)
        .width(Length::Fill)
        .height(Length::Fill);
    let placed = container(sized)
        .padding(Padding::new(size::INSET))
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill);
    stack![base, scrim(Some(Message::Dismiss), k.min(1.0)), placed].into()
}

/// The mark, the name, and the place in the listing.
fn header<'a>(q: &'a Quick, k: f32) -> Element<'a, Message> {
    let pick = filekind::entry(q.facts.kind, &q.facts.name, q.facts.mode);
    let ink = filekind::ink(pick, color::glyph_folder(), color::text_secondary());
    let name = String::from_utf8_lossy(&q.facts.name).into_owned();
    let (at, of) = q.facts.at;
    row![
        parts::mark(pick, size::QUICK_MARK, fade(ink, k)),
        container(
            text(name)
                .size(size::QUICK_TITLE)
                .font(font::UI_SEMIBOLD)
                .color(fade(color::text(), k))
                .wrapping(Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
        label(
            format!("{at} / {of}"),
            size::TEXT,
            fade(color::accent_text(), k)
        ),
    ]
    .spacing(size::QUICK_GAP)
    .align_y(alignment::Vertical::Center)
    .into()
}

/// The file itself, in the largest block of the sheet.
fn hero<'a>(app: &'a App, q: &'a Quick, k: f32) -> Element<'a, Message> {
    let body: Element<'a, Message> = match &q.show {
        // Nothing until the file's own answer: the ground stands alone.
        Show::Loading | Show::Reading { .. } => Space::new().into(),
        Show::Image { handle, .. } => container(
            image(handle.clone())
                .content_fit(ContentFit::ScaleDown)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .padding(size::QUICK_PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill)
        .into(),
        Show::Text { text: t, .. } => scrollable(
            container(
                text(t.as_str())
                    .font(font::MONO)
                    .size(size::MONO)
                    .color(fade(color::text_secondary(), k))
                    .wrapping(Wrapping::WordOrGlyph)
                    .width(Length::Fill),
            )
            .padding(size::QUICK_PAD),
        )
        .id(text_id())
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        Show::Directory { items, truncated } => {
            let count = if *truncated {
                format!("{items}+")
            } else {
                items.to_string()
            };
            let noun = if *truncated {
                "items or more"
            } else if *items == 1 {
                "item"
            } else {
                "items"
            };
            container(
                column![
                    label(count, size::QUICK_BIG, fade(color::text(), k)),
                    caption(noun, size::TEXT, fade(color::text_secondary(), k)),
                ]
                .align_x(alignment::Horizontal::Center)
                .spacing(size::QUICK_GAP),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .center(Length::Fill)
            .into()
        }
        Show::Other => facts(app, q, None, k),
        Show::Failed(why) => facts(app, q, Some(words(*why)), k),
    };
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_| container::Style {
            background: Some(Background::Color(color::field())),
            border: Border {
                color: color::border(),
                width: size::HAIRLINE,
                radius: size::QUICK_RADIUS.into(),
            },
            ..Default::default()
        })
        .into()
}

/// The facts card: what the listing and the file say, one hairline row each.
/// `why` adds a row saying why there is no preview.
fn facts<'a>(app: &'a App, q: &'a Quick, why: Option<String>, k: f32) -> Element<'a, Message> {
    let entry = Entry {
        name: q.facts.name.clone(),
        kind: q.facts.kind,
        size: q.size.or(q.facts.size),
        mtime_ns: q.mtime_ns.or(q.facts.mtime_ns),
        mode: q.facts.mode,
    };
    let size_text = entry.size.map_or_else(|| PENDING.to_owned(), bytes);
    let when = date_text(entry.mtime_ns, &app.tz);
    let mut card = Column::new();
    let rows = [
        ("Kind", kind_text(&entry)),
        ("Size", size_text),
        ("Modified", when),
    ]
    .into_iter()
    .map(|(what, value)| fact(what, value, k))
    .chain(why.map(|w| fact("Preview", w, k)));
    for (i, r) in rows.enumerate() {
        if i > 0 {
            card = card.push(rule(k));
        }
        card = card.push(r);
    }
    container(card)
        .width(Length::Fill)
        .center_y(Length::Fill)
        .padding([0.0, size::PAD_X])
        .into()
}

/// One row of the facts card: its label in a fixed column, its value after.
fn fact<'a>(what: &'static str, value: String, k: f32) -> Element<'a, Message> {
    row![
        container(caption(
            what,
            size::TEXT_SMALL,
            fade(color::text_tertiary(), k)
        ))
        .width(Length::Fixed(size::QUICK_LABEL_W)),
        container(label(value, size::TEXT, fade(color::text(), k)))
            .width(Length::Fill)
            .clip(true),
    ]
    .align_y(alignment::Vertical::Center)
    .padding([size::QUICK_ROW_Y, 0.0])
    .into()
}

/// A hairline between facts.
fn rule<'a>(k: f32) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(size::HAIRLINE))
        .style(move |_| container::Style {
            background: Some(Background::Color(fade(color::rule(), k))),
            ..Default::default()
        })
        .into()
}

/// What the file is, and how to move: a quiet line under the hero. The facts
/// card already says the kind, size and date, so the line carries them only
/// when no card does.
fn footer<'a>(q: &'a Quick, k: f32) -> Element<'a, Message> {
    let entry = Entry {
        name: q.facts.name.clone(),
        kind: q.facts.kind,
        size: q.size.or(q.facts.size),
        mtime_ns: q.mtime_ns.or(q.facts.mtime_ns),
        mode: q.facts.mode,
    };
    let mut parts = vec![kind_text(&entry)];
    match &q.show {
        Show::Image { width, height, .. } | Show::Reading { width, height } => {
            parts.push(format!("{width} × {height}"));
            parts.extend(entry.size.map(bytes));
        }
        Show::Text { truncated, .. } => {
            parts.extend(entry.size.map(bytes));
            if *truncated {
                parts.push("first lines only".to_owned());
            }
        }
        Show::Loading | Show::Directory { .. } | Show::Other | Show::Failed(_) => {
            parts.clear();
        }
    }
    row![
        container(caption(
            parts.join(" · "),
            size::TEXT_SMALL,
            fade(color::text_tertiary(), k)
        ))
        .width(Length::Fill)
        .clip(true),
        caption(HINT, size::TEXT_SMALL, fade(color::text_tertiary(), k)),
    ]
    .align_y(alignment::Vertical::Center)
    .into()
}

/// The line that says why a file has no preview.
fn words(why: Failure) -> String {
    match why {
        Failure::Read => "The preview could not be read.".to_owned(),
        Failure::Daemon(PreviewFailure::Refused) => "No preview for this file.".to_owned(),
        Failure::Daemon(PreviewFailure::Cancelled) => "The preview was cancelled.".to_owned(),
        Failure::Daemon(PreviewFailure::TooLarge) => "Too large to preview.".to_owned(),
        Failure::Daemon(PreviewFailure::Corrupt) => "This image could not be decoded.".to_owned(),
        Failure::Daemon(PreviewFailure::Io { errno }) => {
            format!("The file could not be read (errno {errno}).")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_has_words() {
        for why in [
            Failure::Read,
            Failure::Daemon(PreviewFailure::Refused),
            Failure::Daemon(PreviewFailure::Cancelled),
            Failure::Daemon(PreviewFailure::TooLarge),
            Failure::Daemon(PreviewFailure::Corrupt),
            Failure::Daemon(PreviewFailure::Io { errno: 13 }),
        ] {
            assert!(!words(why).is_empty());
        }
        assert!(words(Failure::Daemon(PreviewFailure::Io { errno: 13 })).contains("13"));
    }
}
