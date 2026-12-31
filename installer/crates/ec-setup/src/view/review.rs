// SPDX-License-Identifier: AGPL-3.0-only
//! Step 13: review.
//!
//! Hero: the danger band. The whole step is one fact, that a disk is about to be
//! erased, and the band says it before anything else. Under it four lines of
//! what you chose, the Wi-Fi carry choice when there is Wi-Fi to carry, and last
//! the field that arms the button.
//! The accented value: the armed Apply button in the footer. The band is the
//! status red, the "matches" reading is the OK green. Apply stays disabled
//! until the disk's own name has been typed again (D-07 §4.2), and, with
//! encryption on, until the recovery key has been ticked as saved. The key is
//! shown here once, large and in its groups; there is no copy button, so it
//! never goes near a clipboard.

use super::{ok_ink, Body};
use crate::choices::NONE;
use crate::data::{format_size, CARDS, LANGUAGES};
use crate::model::{ids, Key, Message, Model};
use crate::parts::{self, El, Tone};
use ec_ui::theme;
use ec_ui::tokens::{color, font, size, space};
use ec_ui::widget::inset;
use ec_ui::widget::{micro_label, prompt_band};
use iced::widget::{column, container, row, text, text_input, Row};
use iced::Alignment;
use iced::Length;

/// The chosen profile's name as its card says it.
fn profile_name(m: &Model) -> &'static str {
    CARDS
        .iter()
        .find(|c| c.profile == m.profile)
        .map_or("Custom", |c| c.name)
}

pub fn body(m: &Model) -> Body<'_> {
    let title = "Ready to install".to_owned();
    let Some(disk) = m.selected_disk() else {
        return Body {
            title,
            lead: "No disk is chosen. Go back and choose one.".to_owned(),
            blocks: vec![],
            scroll: false,
        };
    };

    let size = format_size(disk.size_bytes);
    let model = disk.model.trim();
    let named = !model.is_empty() && !model.eq_ignore_ascii_case("unknown");
    let (headline, detail) = if named {
        (
            format!("Everything on {model} will be erased"),
            format!("The whole {size} disk is wiped and cannot be recovered. Nothing else is touched."),
        )
    } else {
        (
            format!("Everything on this disk ({size}) will be erased"),
            "The whole disk is wiped and cannot be recovered. Nothing else is touched.".to_owned(),
        )
    };
    let banner = parts::banner(Tone::Danger, "erase", &headline, &detail, vec![]);

    let lang = &LANGUAGES[m.language.min(LANGUAGES.len() - 1)];
    let keyboard = match &m.variant {
        Some(v) => format!("{} ({v})", m.layout),
        None => m.layout.clone(),
    };
    // The keyboard is only worth a mention when it is not the language's own.
    let language = if m.layout == lang.layout && m.variant.is_none() {
        lang.english.to_owned()
    } else {
        format!("{} ({keyboard})", lang.english)
    };
    let parts_on = m.choices.slots.iter().filter(|s| **s != NONE).count();
    let apps = match m.choices.app_count() {
        0 => "no apps".to_owned(),
        1 => "1 app".to_owned(),
        n => format!("{n} apps"),
    };
    let agents = m.profile.agents_default();
    let mut stats = vec![
        ("Language", language),
        ("User", m.username.clone()),
        (
            "Desktop",
            format!("{} / {}", profile_name(m), m.choices.mode.id()),
        ),
        ("Parts", format!("{parts_on} parts, {apps}")),
    ];
    stats.push(("Encryption", if m.encrypt { "On" } else { "Off" }.to_owned()));
    if agents {
        stats.push(("Agents", "installed".to_owned()));
    }
    // Five or six stats at four columns would wrap the language; three wrap the row, not the text.
    let grid = parts::stat_grid(stats, 3);

    // --- the arming field
    let matches = m.confirmed();
    let field = text_input(&disk.by_id, &m.confirm)
        .id(ids::CONFIRM)
        .on_input(Message::Confirm)
        .on_submit(Message::Key(Key::Enter))
        .font(font::DATA)
        .size(size::BODY)
        .padding(0)
        .style(theme::prompt_input);
    let reading = if matches {
        parts::mono("matches", ok_ink())
    } else {
        parts::mono("type the name", color::text_tertiary())
    };
    let confirm = column![
        row![
            micro_label("Type the disk name"),
            iced::widget::Space::new().width(Length::Fill),
            parts::mono(disk.by_id.clone(), color::text_secondary()),
        ],
        prompt_band("type", field, Some(reading)),
    ]
    .spacing(space::CHIP_GAP);

    let mut blocks: Vec<El<'_, Message>> = vec![banner, grid];
    if m.wifi_to_carry() {
        let mark = if m.carry_network { "[x]" } else { "[ ]" };
        let content = row![
            parts::mono(mark, color::text_secondary()),
            parts::strong("Carry Wi-Fi connections to the installed system"),
        ]
        .spacing(space::CHIP_GAP)
        .align_y(iced::Alignment::Center);
        blocks.push(parts::pick(
            content,
            false,
            false,
            Some(Message::CarryNetwork(!m.carry_network)),
        ));
    }
    if m.encrypt {
        blocks.push(recovery(m));
    }
    blocks.push(confirm.into());
    Body {
        title,
        lead: String::new(),
        blocks,
        scroll: true,
    }
}

/// The recovery key, shown once: its groups on the inset ground in the data
/// face at reading size, wrapping by group so it fits any width, then the
/// plain line about it and the tick that arms the install.
fn recovery(m: &Model) -> El<'_, Message> {
    // The dashes are part of the key: it is typed back exactly as shown.
    let parts_n = m.recovery_key.as_str().split('-').count();
    let groups = Row::with_children(m.recovery_key.as_str().split('-').enumerate().map(|(i, g)| {
        El::from(
            text(if i + 1 < parts_n {
                format!("{g}-")
            } else {
                g.to_owned()
            })
            .font(font::DATA_MEDIUM)
            .size(size::PROMPT)
            .color(color::text()),
        )
    }))
    .spacing(space::CARD)
    .width(Length::Fill)
    .wrap()
    .vertical_spacing(space::CHIP_GAP);
    let key = inset(
        column![micro_label("Recovery key"), groups]
            .spacing(space::CARD)
            .width(Length::Fill),
    )
    .padding(space::CARD);

    let saved = m.recovery_saved;
    let tick = row![
        parts::mono(
            if saved { "[x]" } else { "[ ]" },
            if saved {
                color::text()
            } else {
                color::text_tertiary()
            },
        ),
        parts::strong("I have saved this key"),
    ]
    .spacing(space::CHIP_GAP)
    .align_y(Alignment::Center);
    column![
        key,
        container(parts::body(
            "It unlocks the disk if you forget the passphrase. Type it with the dashes. It is not shown again."
        ))
        .padding([0.0, space::CARD]),
        parts::pick(tick, saved, false, Some(Message::RecoverySaved(!saved))),
    ]
    .spacing(space::CHIP_GAP)
    .into()
}
