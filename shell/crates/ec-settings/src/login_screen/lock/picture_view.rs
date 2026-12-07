// SPDX-License-Identifier: AGPL-3.0-only
//! The Lock screen page's picture card (`picture.rs` says what it changes).
//!
//! A status row, not a canvas. The card is a thumbnail of the picture the lock
//! shows, at the lock's own 16:9, beside what it is ("Same as desktop", or the
//! file) and the two choices. It sits above the builder, whose canvas is the
//! page's hero, so the card reads as the setting and not as a second hero. It
//! folds under its thumbnail when the card is narrow.
//!
//! Accent ledger: none. The lock's one live yellow is the password field's
//! caret, on the builder below; nothing in this card is accented.

use iced::widget::{column, container, image, row, text, Space};
use iced::{Alignment, Element, Length, Theme};

use ec_ui::theme;
use ec_ui::tokens::{font, lock_picture, radius, size, space};
use ec_ui::widget::{fold, glass_panel as panel, inset, micro_label, pick_pill, pill_group, value};

use super::picture::{label, Held, Picture, UNREACHABLE, UNSUPPORTED};
use super::{msg, Msg};
use crate::app::Message;
use crate::login_screen::{mono_tertiary, small};

/// The card. `radius` and `hairline` are the page's own, as every card takes.
pub fn card<'a>(radius: f32, hairline: bool, pic: &'a Picture) -> Element<'a, Message, Theme> {
    let head = row![
        micro_label("lock screen picture"),
        Space::new().width(Length::Fill),
        mono_tertiary(state_word(pic)),
    ]
    .spacing(space::CONTROL_GAP)
    .align_y(Alignment::Center);

    // The lead: the thumbnail, then what it is.
    let lead = row![frame(pic), details(pic)]
        .spacing(space::CARD)
        .align_y(Alignment::Center);

    // The choices. Both are dead while the compositor cannot be written to,
    // and Choose waits while a chosen file is being checked.
    let writable = pic.writable() && pic.pending.is_none();
    let choose = pick_pill("Choose\u{2026}", false, writable.then(|| msg(Msg::PictureBrowse)));
    let reset = pick_pill(
        "Reset",
        false,
        (writable && pic.is_set()).then(|| msg(Msg::PictureReset)),
    );
    let controls = pill_group(vec![choose, reset]);

    let mut col = column![head, fold(lead, controls)].spacing(space::ROW_Y);
    if let Some(e) = &pic.error {
        col = col.push(small(e.clone()).style(theme::text_danger));
    }
    panel(radius, hairline, col)
}

/// The header's right-hand word: what the lock shows, in a phrase.
fn state_word(pic: &Picture) -> &'static str {
    match &pic.read {
        Held::Unread => "",
        Held::Unsupported | Held::Unreachable => "unavailable",
        Held::Value(None) => "same as desktop",
        Held::Value(Some(_)) => "own picture",
    }
}

/// The thumbnail's frame: the decoded picture, or a quiet inset that says
/// which of the two empty cases it is. Always the lock's 16:9.
fn frame(pic: &Picture) -> Element<'_, Message, Theme> {
    let shown: Element<'_, Message, Theme> = match (&pic.thumb, pic.path()) {
        (Some((_, handle)), _) => image(handle.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .border_radius(radius::INSET)
            .into(),
        (None, Some(_)) => placeholder("No preview"),
        (None, None) => placeholder("Same as desktop"),
    };
    container(shown)
        .width(Length::Fixed(lock_picture::THUMB_W))
        .height(Length::Fixed(lock_picture::THUMB_H))
        .into()
}

/// A thumbnail's empty face: an inset of the page's own fill with one caption.
fn placeholder(words: &str) -> Element<'_, Message, Theme> {
    inset(
        container(
            text(words.to_owned())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .style(theme::text_tertiary),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(lock_picture::THUMB_W))
    .height(Length::Fixed(lock_picture::THUMB_H))
    .into()
}

/// The name of what the lock shows, and where that comes from.
fn details(pic: &Picture) -> Element<'_, Message, Theme> {
    let source = source_line(pic);
    let mut col = column![
        text("Picture")
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_secondary),
        small(source).style(theme::text_tertiary),
    ]
    .spacing(space::LINE_GAP);
    if let Some(p) = pic.path() {
        let home = std::env::var("HOME").ok();
        col = col.push(value(&label(p, home.as_deref())));
    }
    col.into()
}

/// One sentence: what the lock shows now, or why it cannot be read or set.
fn source_line(pic: &Picture) -> &'static str {
    if pic.pending.is_some() {
        return "Checking the picture\u{2026}";
    }
    match &pic.read {
        Held::Unread => "Reading the lock picture\u{2026}",
        Held::Unsupported => UNSUPPORTED,
        Held::Unreachable => UNREACHABLE,
        Held::Value(None) => "The lock shows the desktop picture.",
        Held::Value(Some(_)) => "The lock shows this picture. The desktop keeps its own.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_names_what_the_lock_shows() {
        let mut pic = Picture::default();
        assert_eq!(state_word(&pic), "");
        pic.read = Held::Unsupported;
        assert_eq!(state_word(&pic), "unavailable");
        pic.read = Held::Value(None);
        assert_eq!(state_word(&pic), "same as desktop");
        pic.read = Held::Value(Some("/a.png".into()));
        assert_eq!(state_word(&pic), "own picture");
    }

    #[test]
    fn an_older_compositor_is_said_in_one_sentence() {
        let mut pic = Picture {
            read: Held::Unsupported,
            ..Picture::default()
        };
        assert_eq!(source_line(&pic), UNSUPPORTED);
        pic.read = Held::Unreachable;
        assert_eq!(source_line(&pic), UNREACHABLE);
        pic.read = Held::Value(None);
        pic.pending = Some("/a.png".into());
        assert_eq!(source_line(&pic), "Checking the picture\u{2026}");
    }
}
