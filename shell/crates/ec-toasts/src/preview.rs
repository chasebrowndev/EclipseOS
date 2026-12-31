// SPDX-License-Identifier: AGPL-3.0-only
//! Debug builds only: `EC_TOASTS_PREVIEW=restore` puts the session-restore
//! offer on screen without an unclean end, so the system-question card can be
//! screenshotted under a headless session. It builds the same notification the
//! service's system path does, and is compiled out of release builds.
//! `EC_TOASTS_PREVIEW=icons` shows the drawn avatars.

use ec_services::notifications::{Action, Class, Notification, Urgency};

use crate::app::{App, Toast};

/// `EC_TOASTS_PREVIEW=icons`: one card per standard icon name the shell draws
/// itself, and one from an app with no icon (its initial).
fn icons(app: &mut App) {
    for (i, (icon, summary)) in [
        ("dialog-warning", "Disk almost full"),
        ("dialog-information", "Update ready"),
        ("dialog-error", "Backup failed"),
        ("network-wireless", "Wi-Fi connected"),
        ("ec-no-such-app-icon", "Message"),
    ]
    .into_iter()
    .enumerate()
    {
        app.toasts.push(Toast::new(Notification {
            id: u32::MAX - 20 - i as u32,
            app_name: "Chat".into(),
            summary: summary.into(),
            body: icon.into(),
            icon: icon.into(),
            expires_in: None,
            ..Notification::default()
        }));
    }
}

pub fn apply(app: &mut App) {
    match std::env::var("EC_TOASTS_PREVIEW").as_deref() {
        Ok("icons") => return icons(app),
        Ok("restore") => {}
        _ => return,
    }
    let n = Notification {
        id: u32::MAX - 7,
        app_name: "Eclipse".into(),
        summary: "Eclipse ended unexpectedly".into(),
        body: "Reopen 4 apps where they were?".into(),
        urgency: Urgency::Normal,
        actions: vec![
            Action {
                key: "yes".into(),
                label: "Reopen".into(),
            },
            Action {
                key: "no".into(),
                label: "Start fresh".into(),
            },
        ],
        expires_in: None,
        class: Class::System,
        question: true,
        group: "eclipse-system".into(),
        ..Notification::default()
    };
    app.toasts.push(Toast::new(n));
}
