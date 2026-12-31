// SPDX-License-Identifier: AGPL-3.0-only
//! Step 5, only when the disk is to be encrypted: the passphrase.
//!
//! Hero: the form itself, two secure fields, typed twice, as on the identity
//! step. No accented value: nothing here is a live reading. The passphrase is
//! password-role: masked, never shown, never echoed in a problem sentence, and
//! there is no strength meter and no show toggle.

use super::Body;
use crate::model::{ids, Key, Message, Model, Secret};
use crate::parts::{self, El};
use ec_ui::tokens::space;
use iced::widget::Column;

pub fn body(m: &Model) -> Body<'_> {
    let first = m.disk_pass.as_str();
    let second = m.disk_pass2.as_str();

    // Quiet until something is typed; and the two not matching is only worth
    // saying once the second field has been started.
    let problem = match m.passphrase_problem() {
        _ if first.is_empty() && second.is_empty() => None,
        Some(p) if second.is_empty() && p.contains("not the same") => None,
        p => p,
    };
    let mismatch = !second.is_empty() && first != second;
    let weak = problem.is_some() && !first.is_empty() && !mismatch;

    let pass = parts::labeled(
        "Passphrase",
        parts::input(
            ids::DISK_PASS,
            "at least 10 characters",
            first,
            true,
            weak,
            |s| Message::DiskPass(Secret::new(s)),
            Message::Key(Key::Tab),
        ),
    );
    let again = parts::labeled(
        "Again",
        parts::input(
            ids::DISK_PASS2,
            "",
            second,
            true,
            mismatch,
            |s| Message::DiskPass2(Secret::new(s)),
            Message::Key(Key::Enter),
        ),
    );
    let form = Column::new().spacing(space::CARD).push(pass).push(again);

    let mut blocks: Vec<El<'_, Message>> = vec![form.into()];
    if let Some(p) = problem {
        blocks.push(parts::problem(p));
    }
    Body {
        title: "Passphrase".to_owned(),
        lead: "You type this to unlock the disk every time the computer starts.".to_owned(),
        blocks,
        scroll: true,
    }
}
