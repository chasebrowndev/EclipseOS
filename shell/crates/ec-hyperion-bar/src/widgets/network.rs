// SPDX-License-Identifier: AGPL-3.0-only
//! Network: the signal cone as the core, the wi-fi drawer behind it.
//!
//! A status widget: it reads the app's status fields (shared with the
//! drawers), so it has no `State` or `update` of its own.

use iced::{Element, Theme};

use ec_services::status::Network;
use ec_ui::tokens::{bar, color, drawer};
use ec_ui::widget::{self as parts, ShellFrame};

use super::{Parts, Spans};
use crate::app::{App, Drawer, Message};
use crate::view::{elide, Sheet, DRAWER_ERR_CHARS};

pub fn spans(_app: &App) -> Spans {
    Spans {
        core: bar::MARK,
        revealed: 0.0,
        lead: 0.0,
        present: true,
    }
}

pub fn view(app: &App, frame: ShellFrame) -> Parts<'_> {
    Parts {
        core: super::press(
            |lit| network_mark(&app.network, bar::MARK, frame.core_alpha(), lit),
            bar::MARK,
            Message::Open(Drawer::Network),
        ),
        revealed: None,
    }
}

/// The icon-theme name for a link's state: the signal cone at its rung, or
/// the plain *connected* glyph where there is no magnitude.
///
/// Name only, no tint — the bar and the drawers colour the same glyph by
/// different ledgers.
pub(crate) fn glyph(network: &Network) -> &'static str {
    match network {
        Network::Offline => "network-wireless-offline",
        Network::Wired { .. } | Network::Other { .. } => "network-wireless-connected",
        Network::Wifi { strength, .. } => signal_glyph(*strength),
    }
}

/// The cone's rung for a 0..=100 strength.
fn signal_glyph(strength: u8) -> &'static str {
    match strength {
        0..=10 => "network-wireless-signal-none",
        11..=35 => "network-wireless-signal-weak",
        36..=60 => "network-wireless-signal-ok",
        61..=80 => "network-wireless-signal-good",
        _ => "network-wireless-signal-excellent",
    }
}

/// The network mark: the platform's own signal cone, tinted.
///
/// Real theme art rather than drawn bars — a stack of rising rectangles reads
/// as a cellular meter, and this is the arc every desktop uses for wifi. The
/// rungs are the icon theme's five `network-wireless-signal-*` levels; a
/// wired or unknown link gets the plain *connected* glyph because there is no
/// magnitude to report for it.
///
/// White ink only (the accent ledger in `view.rs`): a link is up or down, and
/// the rung of the cone already says how strong it is. `alpha` fades it with
/// its cell.
pub(crate) fn network_mark(
    network: &Network,
    side: f32,
    alpha: f32,
    lit: bool,
) -> Element<'static, Message, Theme> {
    let tint = match network {
        Network::Offline => color::text_tertiary(),
        _ => color::text_secondary(),
    };
    parts::mark(
        crate::icons::symbolic(glyph(network)),
        side,
        parts::hover_ink(tint, lit).scale_alpha(alpha),
    )
}

/// The wi-fi drawer. See `view::drawer_view` for its anatomy and ledger.
pub(crate) fn sheet(app: &App) -> Sheet {
    let on = app.radios.wifi_enabled;
    let phase = app.spin_phase();
    let scanning = on && app.radios.wifi_scanning;
    let mut s = Sheet::new(
        parts::drawer_switch_head(
            "wi-fi",
            scanning.then_some(phase),
            parts::Toggle::new(on, Message::WifiEnable).lensed(),
        ),
        drawer::HEAD_SWITCH_H,
    );
    if !on {
        s.row(parts::drawer_note("off"));
    } else {
        // The service's list says which network is active; before it has
        // answered, the status feed's link id is the same fact.
        let current = app
            .radios
            .active_network()
            .map(|n| n.ssid.clone())
            .or(match &app.network {
                Network::Wifi { id, .. } => Some(id.clone()),
                _ => None,
            });
        if let Some(ssid) = &current {
            let fit = parts::Fit::current(ssid, Some("Disconnect"));
            s.block(
                parts::drawer_current(
                    parts::mark(
                        crate::icons::symbolic(glyph(&app.network)),
                        drawer::CURRENT_MARK,
                        color::connected(),
                    ),
                    &fit,
                    "connected",
                    color::connected(),
                    Some(("Disconnect", Message::WifiDisconnect)),
                ),
                fit.current_h(),
            );
        }
        let others: Vec<_> = app
            .radios
            .networks
            .iter()
            .filter(|n| Some(&n.ssid) != current.as_ref())
            .take(drawer::MAX_ROWS)
            .collect();
        if current.is_some() && !others.is_empty() {
            s.rule();
        }
        for n in others {
            // A lock and nothing else: whether joining will ask for a secret
            // is the only thing about a stranger's network the drawer owes
            // the human before they click it.
            let lock = n.secured.then(|| {
                parts::mark(
                    crate::icons::symbolic("network-wireless-encrypted"),
                    drawer::MARK,
                    color::text_tertiary(),
                )
            });
            let connecting = app.radios.connecting.as_deref() == Some(n.ssid.as_str());
            let name = parts::Fit::choice(
                &n.ssid,
                match (connecting, n.secured) {
                    (true, _) => parts::Trail::Pending("Connecting\u{2026}".chars().count()),
                    (false, true) => parts::Trail::Mark,
                    (false, false) => parts::Trail::None,
                },
            );
            // The leading mark is the access point's signal, on the ink ramp:
            // strength is a reading, not a state, so it never takes a colour.
            let signal = || {
                parts::mark(
                    crate::icons::symbolic(signal_glyph(n.strength)),
                    drawer::MARK,
                    color::text_secondary(),
                )
            };
            // The list stays clickable while it scans; only the row being
            // joined is spoken for.
            if connecting {
                s.block(
                    parts::drawer_pending(signal(), &name, "Connecting\u{2026}", phase),
                    name.row_h(),
                );
            } else {
                s.block(
                    parts::drawer_choice(signal(), &name, lock, Some(Message::WifiConnect(n.ssid.clone()))),
                    name.row_h(),
                );
            }
            // Why the join failed hangs under the row it was about.
            if let Some((_, why)) = app.radios.join_error.as_ref().filter(|(ssid, _)| ssid == &n.ssid) {
                s.row(parts::drawer_error(&elide(why, DRAWER_ERR_CHARS)));
            }
        }
        if current.is_none() && app.radios.networks.is_empty() {
            s.row(parts::drawer_note(if scanning {
                "scanning\u{2026}"
            } else {
                "no networks in range"
            }));
        }
    }
    s.rule();
    s.row(parts::drawer_link(
        "Network settings",
        Message::OpenSettings("network"),
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cell is a reading, not a guess: offline has its own glyph rather
    /// than the weakest rung, because a dead link and a faint one look the
    /// same on a bar and only one of them is worth telling the human about.
    #[test]
    fn an_offline_link_still_says_something() {
        assert_eq!(glyph(&Network::Offline), "network-wireless-offline");
    }

    #[test]
    fn wifi_reports_its_rung() {
        let wifi = Network::Wifi {
            id: "House".into(),
            strength: 49,
        };
        assert_eq!(glyph(&wifi), "network-wireless-signal-ok");
    }
}
