// SPDX-License-Identifier: AGPL-3.0-only
//! `ec-launcher` — type, pick, run.
//!
//! A centred overlay layer surface, spawned by a keybind, that filters the
//! installed applications and starts one. Like the bar, the toast stack and
//! the control center it is an ordinary Wayland client with no capability of
//! its own (ADR 0038): it reads `.desktop` files the session can already read
//! and spawns a child of itself, and when that is refused the refusal is shown
//! rather than worked around.
//!
//! Three ways in:
//! - `ec-launcher --resident`: start hidden and stay, with the GPU warm. The
//!   bar starts one at login.
//! - `ec-launcher [--centered]`: the keybind. Asks the resident to toggle and
//!   leaves; with none running, draws a one-shot launcher itself.
//! - the bar's button writes to the resident's socket directly and only
//!   spawns this when nobody answers.

use ec_launcher::{app, conn, resident, view};
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

fn namespace() -> String {
    "ec-launcher".to_owned()
}

fn main() -> iced_layershell::Result {
    // Start on the compositor's theme (ADR 0084); the subscription keeps it there.
    ec_ui::ipc::sync_theme_now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let resident = args.iter().any(|a| a == "--resident");
    // `launcher.style "menu"`: the bar's start menu is the launcher, and
    // this keybind only asks for it. A bar that took the request is the whole
    // answer; with no bar listening, draw the centred launcher as always.
    // `--centered` is the bar starting us because it cannot show its menu
    // (folded, hidden): asking it again would bounce straight back.
    let centered = args.iter().any(|a| a == "--centered");
    let cfg = conn::fetch_launcher_config();
    if !resident {
        if !centered && cfg.menu_style && conn::open_bar_menu() {
            return Ok(());
        }
        // A warm launcher on this display is the whole answer.
        if resident::request(resident::Request::Toggle) {
            return Ok(());
        }
    }
    // Deliberately no `disable_clipboard()`, unlike the bar's menus: the
    // filter field is a place a human will paste into.
    // eclipse_glass_v1: fail-soft, nothing changes under a non-abyss host.
    let connection = ec_ui::glass::setup(iced_layershell::set_surface_hook);
    // The surfaces are asked for by `app::boot` / `app::show`, so the set can
    // change under a live process; there is none at start.
    let mut builder = iced_layershell::build_pattern::daemon(
        move || app::boot(cfg, resident),
        namespace,
        app::update,
        view::view,
    )
    .settings(Settings {
        with_connection: connection.map(Into::into),
        ..Default::default()
    })
    .layer_settings(LayerShellSettings {
        start_mode: StartMode::Background,
        ..Default::default()
    })
    .style(view::style)
    .theme(|_: &app::App, _: iced::window::Id| ec_ui::theme::theme())
    .subscription(app::subscription)
    .antialiasing(true);
    for face in ec_ui::FONTS {
        builder = builder.font(*face);
    }
    builder.run()
}
