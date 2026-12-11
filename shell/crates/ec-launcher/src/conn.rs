// SPDX-License-Identifier: AGPL-3.0-only
//! One fail-soft read of `misc.terminal-command` at startup (TERM-01), plus
//! one of `decoration.rounding` (BLUR-06), the `launcher.*` keys and
//! `ui.show-key-hints` (COMP-13) alongside it.
//!
//! An unset key, a socket nothing is listening on, and a denied query all
//! collapse to the same answer: no terminal command, so `Terminal=true`
//! entries stay hidden. That is the same "empty when nothing is there"
//! behavior every other pane in this repo gives its control-socket read.
//!
//! The launcher is spawned fresh by every keybind press and never stays open
//! long enough to have a live-reconfigure channel, so `fetch_glass` (the
//! radius and the blur mode) is read once here too, at the same startup
//! moment as the terminal command; a `decoration` change reaches it on the
//! next launch, not the current one.

use serde_json::json;

/// `None` on any failure — the launcher does not distinguish "unset" from
/// "couldn't ask", since both mean the same thing to `apps::scan`/`launch`.
pub fn fetch_terminal_command() -> Option<String> {
    let mut client = ec_ipc::Client::connect().ok()?;
    let reply = client
        .call("get_config", json!({ "path": "misc.terminal-command" }))
        .ok()?;
    reply
        .get("keys")?
        .as_array()?
        .first()?
        .get("value")?
        .as_str()
        .map(str::to_owned)
}

/// `decoration.rounding` and whether blur is on; each `None` on any failure,
/// and the caller keeps its compile-time default.
pub fn fetch_glass() -> (Option<f32>, Option<bool>) {
    ec_ui::ipc::fetch_glass()
}

/// Where the centred launcher sits on the output (`launcher.centered.anchor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    Center,
    Top,
    Bottom,
}

/// The `launcher.*` keys the centred launcher reads at spawn (COMP-13). Like
/// the glass, they are read once: a change reaches the next launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LauncherConfig {
    /// `launcher.centered.width`, logical px.
    pub width: u32,
    /// `launcher.centered.max-rows`.
    pub rows: usize,
    /// `launcher.centered.anchor`.
    pub anchor: Anchor,
    /// `launcher.search.*`.
    pub search: ec_services::apps::Search,
    /// `launcher.style` is `"menu"`.
    pub menu_style: bool,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        LauncherConfig {
            width: crate::WIDTH,
            rows: crate::MAX_ROWS,
            anchor: Anchor::Center,
            search: ec_services::apps::Search::default(),
            menu_style: false,
        }
    }
}

/// Every `launcher.*` key in one `get_config`. Fail-soft: no socket, a
/// refusal, or a key an older compositor does not have keeps that field's
/// default. An older compositor's `bar.launcher-style` still answers for
/// `launcher.style`.
pub fn fetch_launcher_config() -> LauncherConfig {
    let mut cfg = LauncherConfig::default();
    let Ok(mut client) = ec_ipc::Client::connect() else {
        return cfg;
    };
    let Ok(reply) = client.call("get_config", json!({})) else {
        return cfg;
    };
    let Some(keys) = reply.get("keys").and_then(|k| k.as_array()) else {
        return cfg;
    };
    let mut style_seen = false;
    for key in keys {
        let (Some(path), Some(value)) = (key.get("path").and_then(|p| p.as_str()), key.get("value")) else {
            continue;
        };
        match path {
            "launcher.style" => {
                style_seen = true;
                cfg.menu_style = value.as_str() == Some("menu");
            }
            "bar.launcher-style" if !style_seen => cfg.menu_style = value.as_str() == Some("menu"),
            "launcher.centered.width" => {
                if let Some(v) = value.as_u64() {
                    cfg.width = v as u32;
                }
            }
            "launcher.centered.max-rows" => {
                if let Some(v) = value.as_u64() {
                    cfg.rows = v as usize;
                }
            }
            "launcher.centered.anchor" => {
                cfg.anchor = match value.as_str() {
                    Some("top") => Anchor::Top,
                    Some("bottom") => Anchor::Bottom,
                    _ => Anchor::Center,
                }
            }
            "launcher.search.path-binaries" => {
                if let Some(b) = value.as_bool() {
                    cfg.search.path_binaries = b;
                }
            }
            "launcher.search.terminal-apps" => {
                if let Some(b) = value.as_bool() {
                    cfg.search.terminal_apps = b;
                }
            }
            "launcher.search.match-descriptions" => {
                if let Some(b) = value.as_bool() {
                    cfg.search.match_descriptions = b;
                }
            }
            "launcher.search.frecency" => {
                if let Some(b) = value.as_bool() {
                    cfg.search.frecency = b;
                }
            }
            _ => {}
        }
    }
    cfg
}

/// `launcher.style` is `"menu"`: the taskbar's start menu is the launcher
/// on this desktop, so the keybind that spawns this binary should open that
/// menu rather than a second, centred one. `false` on any failure.
pub fn menu_style() -> bool {
    fetch_launcher_config().menu_style
}

/// `ui.show-key-hints`: draw the hint line at the foot. `true` on any
/// failure — the hints are the default.
pub fn show_key_hints() -> bool {
    ec_ui::ipc::fetch_show_key_hints().unwrap_or(true)
}

/// Ask the compositor to open the bar's menu on the focused output. `true`
/// only when a bar was listening to take it (`delivered`); anything else —
/// no socket, a refusal, no bar running — is `false`, and the caller falls
/// back to drawing the centred launcher itself.
pub fn open_bar_menu() -> bool {
    let Ok(mut client) = ec_ipc::Client::connect() else {
        return false;
    };
    client
        .call("open_launcher", json!({}))
        .ok()
        .and_then(|reply| reply.get("delivered")?.as_bool())
        .unwrap_or(false)
}

/// The discrete GPU's name, but only where the launcher should offer it: the
/// machine has one and `misc.gpu-mode` is `hybrid` (the default; with
/// `integrated` the card is off, with `dedicated` everything already runs on
/// it). `None` on any failure. Debug builds take `ECLIPSE_FAKE_DISCRETE_GPU`
/// as a stand-in name so the controls can be drawn on a single-GPU box; a
/// release build has no such path.
pub fn fetch_discrete_gpu() -> Option<String> {
    let name = discrete_name()?;
    let mut client = ec_ipc::Client::connect().ok()?;
    let reply = client
        .call("get_config", json!({ "path": "misc.gpu-mode" }))
        .ok()?;
    let mode = reply
        .get("keys")
        .and_then(|k| k.as_array())
        .and_then(|k| k.first())
        .and_then(|k| k.get("value"))
        .and_then(|v| v.as_str());
    // An older compositor without the key behaves as the default.
    matches!(mode, None | Some("hybrid")).then_some(name)
}

fn discrete_name() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(name) = std::env::var("ECLIPSE_FAKE_DISCRETE_GPU") {
        return Some(name);
    }
    ec_services::apps::discrete_gpu().map(|g| g.name)
}

/// `misc.discrete-gpu-apps`: the app ids that always run on the discrete GPU.
/// Empty on any failure.
pub fn fetch_discrete_apps() -> Vec<String> {
    let Ok(mut client) = ec_ipc::Client::connect() else {
        return Vec::new();
    };
    let Ok(reply) = client.call("get_config", json!({ "path": "misc.discrete-gpu-apps" })) else {
        return Vec::new();
    };
    reply
        .get("keys")
        .and_then(|k| k.as_array())
        .and_then(|k| k.first())
        .and_then(|k| k.get("value"))
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

/// Write the whole `misc.discrete-gpu-apps` list (live).
pub fn set_discrete_apps(list: &[String]) -> Result<(), String> {
    let mut client = ec_ipc::Client::connect().map_err(|e| e.to_string())?;
    client
        .call(
            "set_config_value",
            json!({ "path": "misc.discrete-gpu-apps", "value": list }),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The motion the sheet folds on: the compositor's `layer-close` event, which
/// already has the preset, the speed and `animations.reduce-motion` applied (a
/// `none` style or a zero duration is [`Motion::SNAP`]). With no compositor to
/// ask there is no window to wait for either, so it snaps; a compositor that
/// predates `animations` gets the shipped default.
///
/// Always [`Motion::DEFAULT`] under `cfg(test)`.
pub fn fetch_motion() -> ec_ui::motion::Motion {
    use ec_ui::motion::Motion;
    #[cfg(test)]
    return Motion::DEFAULT;
    #[cfg(not(test))]
    {
        let Ok(mut client) = ec_ipc::Client::connect() else {
            return Motion::SNAP;
        };
        ec_ui::ipc::fetch_animation(&mut client, "layer-close").map_or(Motion::DEFAULT, |e| e.motion)
    }
}

/// The compositor's window handles now, for `app::run`'s "Starting" wait.
/// Always `None` under `cfg(test)`: a unit test must not read a live session.
pub fn window_handles() -> Option<std::collections::BTreeSet<u64>> {
    #[cfg(test)]
    return None;
    #[cfg(not(test))]
    ec_services::window_wait::window_handles()
}

/// Blocks until a window outside `before` exists; see
/// [`ec_services::window_wait::wait_for_new_window`]. Never called in tests.
pub fn wait_for_new_window(before: &std::collections::BTreeSet<u64>) -> bool {
    #[cfg(test)]
    return {
        let _ = before;
        false
    };
    #[cfg(not(test))]
    ec_services::window_wait::wait_for_new_window(before)
}
