// SPDX-License-Identifier: AGPL-3.0-only
//! Step 14: install.
//!
//! Hero: a live meter, the percentage set large over a bar that fills across the
//! column, and the name of what the installer is doing now. A failure swaps the
//! meter for the danger band and says whether the disk had already been changed
//! (D-07 §8).
//! The accented value: the percentage while it runs, and the Restart button once
//! it is done. Never both at once.

use super::Body;
use crate::model::{touched_disk, Message, Model, Phase};
use crate::parts::{self, El, Tone};
use ec_setup_plan::Stage;
use ec_ui::theme;
use ec_ui::tokens::{color, font, radius, size, space};
use ec_ui::widget::{big_value, panel};
use iced::widget::{column, row, text, Space};
use iced::{Alignment, Length};

pub fn stage_label(s: Stage) -> &'static str {
    match s {
        Stage::Validate => "Checking the request",
        Stage::Preflight => "Checking the machine",
        Stage::Confirm => "Checking the disk name",
        Stage::Partition => "Partitioning the disk",
        Stage::Pacstrap => "Installing the system",
        Stage::Configure => "Configuring the system",
        Stage::Bootloader => "Installing the boot loader",
        Stage::User => "Creating your account",
        Stage::Seed => "Seeding the desktop",
        Stage::Units => "Enabling services",
        Stage::Done => "Finished",
    }
}

/// `3:07`, or `1:02:03` past an hour.
pub fn clock(secs: u32) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The line that shows a long stage is alive: time since Apply, and once the
/// helper has been quiet a while, that it is still working and for how long.
pub fn liveness(elapsed: u32, quiet: u32) -> String {
    if quiet >= 20 {
        format!(
            "Still working, this can take several minutes. {} elapsed",
            clock(elapsed)
        )
    } else {
        format!("{} elapsed", clock(elapsed))
    }
}

/// The one-time Secure Boot step (ADR 0139), after Done. The first start shows
/// shim's key screen before EclipseOS does; saying so here, with the code to
/// type there, is what stops it reading as a fault. The code is big because it
/// is read off this screen and typed into another, and it is not accented: the
/// Restart button owns the accent once the install is done.
fn enroll_block<'a>(code: &str) -> El<'a, Message> {
    panel(
        radius::CARD,
        column![
            text("One-time Secure Boot step")
                .font(font::UI_SEMIBOLD)
                .size(size::PROMPT)
                .style(theme::text_primary),
            text(
                "The first start shows a blue screen, before EclipseOS. Choose Enroll MOK, \
                 then Continue, then Yes, and type this code. Secure Boot stays on and \
                 nothing asks again."
            )
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_secondary),
            big_value(code, "", false),
        ]
        .spacing(space::BLOCK),
    )
    .into()
}

pub fn body(m: &Model) -> Body<'_> {
    let ins = &m.install;
    let stage = ins.stage;
    let at = stage.map_or("starting", stage_label).to_owned();

    let title = match ins.phase {
        Phase::Failed => "The install stopped",
        Phase::Done => "Installed",
        _ => "Installing",
    }
    .to_owned();
    let lead = match ins.phase {
        Phase::Failed => String::new(),
        Phase::Done => "Remove the installation medium, then restart.".to_owned(),
        _ => "Leave the machine on and plugged in.".to_owned(),
    };

    let hero: El<'_, Message> = match ins.phase {
        Phase::Failed => {
            let failed = ins.failed_at.or(stage).unwrap_or(Stage::Validate);
            let sentence = if touched_disk(failed) {
                "The disk had already been changed, so it may not start. Try again to go back and change something, or restart and reinstall."
            } else {
                "Nothing on the disk was changed."
            };
            let note = if ins.note.is_empty() {
                at.clone()
            } else {
                ins.note.clone()
            };
            parts::banner(
                Tone::Danger,
                "stopped",
                &format!("Stopped: {}", stage_label(failed).to_lowercase()),
                sentence,
                vec![("failed".to_owned(), note)],
            )
        }
        Phase::Done => parts::banner(
            Tone::Quiet,
            "done",
            "EclipseOS is installed",
            if m.fake {
                "Dry run: the whole flow ran, and nothing was written to any disk."
            } else {
                "Take out the installation medium so the machine starts from the disk."
            },
            // The live session's graphics choice is not copied (D-03 §5.1): the
            // installed system starts on `auto` and decides for its own hardware.
            vec![(
                "graphics".to_owned(),
                "chosen for this PC on each start".to_owned(),
            )],
        ),
        _ => {
            let pct = f32::from(ins.pct);
            let caption = if stage == Some(Stage::Confirm) {
                "Nothing has been written to the disk yet.".to_owned()
            } else if ins.note.is_empty() {
                at.clone()
            } else {
                ins.note.clone()
            };
            panel(
                radius::CARD,
                column![
                    row![
                        big_value(&ins.pct.to_string(), "%", true),
                        Space::new().width(Length::Fill),
                        column![
                            text(at.clone())
                                .font(font::UI_SEMIBOLD)
                                .size(size::PROMPT)
                                .style(theme::text_primary),
                            text(caption)
                                .font(font::UI)
                                .size(size::BODY)
                                .style(theme::text_secondary),
                            text(liveness(ins.elapsed, ins.quiet))
                                .font(font::UI)
                                .size(size::BODY)
                                .style(theme::text_tertiary),
                        ]
                        .spacing(space::CHIP_GAP)
                        .align_x(Alignment::End),
                    ]
                    .align_y(Alignment::End),
                    parts::meter_fill(pct / 100.0, color::accent()),
                ]
                .spacing(space::BLOCK),
            )
            .into()
        }
    };

    let mut blocks: Vec<El<'_, Message>> = vec![hero];
    if ins.phase == Phase::Done {
        if let Some(code) = &ins.enroll_code {
            blocks.push(enroll_block(code));
        }
    }
    if ins.phase == Phase::Running && m.fake {
        blocks.push(parts::mono("dry run: nothing is written", color::text_tertiary()));
    }
    if let Some(e) = &ins.restart_error {
        blocks.push(parts::problem(e));
    }

    Body {
        title,
        lead,
        blocks,
        scroll: true,
    }
}
