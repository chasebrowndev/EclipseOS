// SPDX-License-Identifier: AGPL-3.0-only
//! Input modes of the window (T-13 §5, T-05 §3, T-11 §1): the input broadcast group
//! (`broadcast.set`, `broadcast.toggle`), the shortcut inhibit (`keyboard.toggle-inhibit`),
//! the read-only pane (`pane.toggle-readonly`) and the signal to a pane's foreground job
//! (`pane.signal-child`).
//!
//! Broadcast rules (T-13 §5, a safety rule, not a preference):
//! - While the **source** pane is in the credential state (ECHO off, ICANON on; T-17 §5) the
//!   broadcast is suspended: the keys go to the source alone, and it resumes on the next key
//!   that finds the source outside that state.
//! - A **receiver** is excluded while it is in the credential state, while its toplevel
//!   sensitivity is `secret`, while it is read-only, and while it has ended, in every mode.
//! - Broadcast out of a remote (session-daemon) pane needs the per-session confirmation of
//!   T-17 §5, whose sheet is not built: such a source broadcasts nowhere.
//!
//! Nothing here logs a key or a pane's text.

use apoth_action::Action;
use apoth_action::enums::{BroadcastMode, Signal};

use super::App;
use super::extra::Broadcast;
use crate::binds::Resolved;
use crate::pane::PaneKey;

/// Map `broadcast.set`'s mode to the group it names. `All` is this window's panes too: one
/// instance is one window here, so the two groups coincide until the mux drives several.
pub(super) fn group_of(mode: BroadcastMode) -> Broadcast {
    match mode {
        BroadcastMode::Off => Broadcast::Off,
        BroadcastMode::Tab => Broadcast::Tab,
        BroadcastMode::Window | BroadcastMode::All => Broadcast::Window,
    }
}

/// Whether pane `r` may receive broadcast input (the receiver rules above, pure).
pub(super) fn may_receive(alive: bool, in_credential: bool, secret: bool, readonly: bool) -> bool {
    alive && !in_credential && !secret && !readonly
}

/// The bind lookup while the shortcut inhibit is on: only the toggle itself may fire; any
/// other match is the program's key (`Resolved::None`) and is dropped from the sequence state
/// by the caller. Pure.
pub(super) fn inhibited(r: Resolved) -> Resolved {
    let toggle = matches!(
        &r,
        Resolved::Fire { actions, .. }
            if actions.iter().any(|a| matches!(a, Action::KeyboardToggleInhibit {}))
    );
    if toggle { r } else { Resolved::None }
}

/// `apoth_action`'s signal names as the kernel's (rustix).
pub(super) fn kernel_signal(s: Signal) -> rustix::process::Signal {
    use rustix::process::Signal as K;
    match s {
        Signal::Hup => K::HUP,
        Signal::Int => K::INT,
        Signal::Quit => K::QUIT,
        Signal::Term => K::TERM,
        Signal::Kill => K::KILL,
        Signal::Usr1 => K::USR1,
        Signal::Usr2 => K::USR2,
        Signal::Winch => K::WINCH,
        Signal::Cont => K::CONT,
        Signal::Stop => K::STOP,
    }
}

impl App {
    /// `broadcast.set {mode}`.
    pub(super) fn set_broadcast(&mut self, mode: BroadcastMode) {
        self.extra.broadcast = group_of(mode);
        tracing::info!(group = ?self.extra.broadcast, "input broadcast set");
        self.send_layout();
    }

    /// `broadcast.toggle`: on for the tab, or off.
    pub(super) fn toggle_broadcast(&mut self) {
        let next = if self.extra.broadcast == Broadcast::Off {
            Broadcast::Tab
        } else {
            Broadcast::Off
        };
        self.extra.broadcast = next;
        tracing::info!(group = ?next, "input broadcast toggled");
        self.send_layout();
    }

    /// The panes of pane `src`'s broadcast group, `src` excluded.
    pub(super) fn broadcast_group(&self, src: PaneKey) -> Vec<PaneKey> {
        let all: Vec<PaneKey> = match self.extra.broadcast {
            Broadcast::Off => return Vec::new(),
            Broadcast::Tab => self
                .session
                .tab_of(src)
                .and_then(|t| self.session.tab(t))
                .map(|t| t.panes())
                .unwrap_or_default(),
            Broadcast::Window => self
                .session
                .window(self.mux_win)
                .map(|w| {
                    w.tabs
                        .iter()
                        .filter_map(|t| self.session.tab(*t))
                        .flat_map(|t| t.panes())
                        .collect()
                })
                .unwrap_or_default(),
        };
        all.into_iter().filter(|&p| p != src).collect()
    }

    /// Typed bytes for pane `src`: to the source, then to the receivers of its group.
    pub(super) fn send_input(&mut self, src: PaneKey, bytes: &[u8]) {
        self.send_bytes(src, bytes);
        if self.extra.broadcast == Broadcast::Off {
            return;
        }
        if self.passwords.in_credential(src) || self.is_remote(src) {
            // Suspended (credential state) or not yet confirmed (remote source).
            return;
        }
        let receivers: Vec<PaneKey> = self
            .broadcast_group(src)
            .into_iter()
            .filter(|&r| self.may_receive_input(r))
            .collect();
        for r in receivers {
            self.send_bytes(r, bytes);
        }
    }

    pub(super) fn is_remote(&self, id: PaneKey) -> bool {
        self.panes.get(&id).is_some_and(|p| p.remote.is_some())
    }

    /// Receiver check for the broadcast group (see [`may_receive`]).
    pub(super) fn may_receive_input(&self, r: PaneKey) -> bool {
        let alive = self.panes.get(&r).is_some_and(|p| p.exit.is_none());
        may_receive(
            alive,
            self.passwords.in_credential(r),
            self.toplevel_secret(r),
            self.extra.readonly(r),
        )
    }

    /// The toplevel of pane `id` has the `secret` sensitivity (T-17). Abyss does not send its
    /// sensitivity to this terminal yet, so no window is `secret` here: the reported gap of
    /// the broadcast rules. The receiver check takes the value, so the day it arrives this is
    /// the only place to change.
    pub(super) fn toplevel_secret(&self, _id: PaneKey) -> bool {
        false
    }

    /// `keyboard.toggle-inhibit`.
    pub(super) fn toggle_inhibit(&mut self) {
        self.extra.inhibit = !self.extra.inhibit;
        if self.extra.inhibit {
            self.keys.clear();
        }
        tracing::info!(inhibit = self.extra.inhibit, "shortcut inhibit toggled");
    }

    /// `pane.toggle-readonly` for pane `id`.
    pub(super) fn toggle_readonly(&mut self, id: Option<PaneKey>) {
        let Some(id) = id else { return };
        if !self.panes.contains_key(&id) {
            return;
        }
        let e = self.extra.panes.entry(id).or_default();
        e.readonly = !e.readonly;
        tracing::info!(pane = id, readonly = e.readonly, "read-only toggled");
    }

    /// `pane.signal-child {signal}`: the foreground process group of pane `id`.
    pub(super) fn signal_child(&mut self, id: Option<PaneKey>, sig: Signal) {
        let Some(p) = id.and_then(|id| self.panes.get(&id)) else {
            return;
        };
        if p.remote.is_some() {
            tracing::info!("signal not sent: the pane is a session-daemon pane");
            return;
        }
        let Some(pty) = p.pty.as_ref() else { return };
        let Ok(raw) = pty.foreground_pgid() else {
            return;
        };
        let Some(pgid) = rustix::process::Pid::from_raw(raw) else {
            return;
        };
        if let Err(e) = rustix::process::kill_process_group(pgid, kernel_signal(sig)) {
            tracing::warn!(errno = e.raw_os_error(), "signal not delivered");
        } else {
            tracing::info!(signal = sig.as_str(), "signal sent to the foreground job");
        }
    }

    /// Typed input is discarded for pane `id` (read-only).
    pub(super) fn discards_input(&self, id: PaneKey) -> bool {
        self.extra.readonly(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broadcast_modes_map_to_groups() {
        assert_eq!(group_of(BroadcastMode::Off), Broadcast::Off);
        assert_eq!(group_of(BroadcastMode::Tab), Broadcast::Tab);
        assert_eq!(group_of(BroadcastMode::Window), Broadcast::Window);
        assert_eq!(group_of(BroadcastMode::All), Broadcast::Window);
    }

    #[test]
    fn receivers_excluded_for_credential_secret_readonly_and_ended() {
        assert!(may_receive(true, false, false, false));
        assert!(!may_receive(false, false, false, false), "ended");
        assert!(!may_receive(true, true, false, false), "credential state");
        assert!(!may_receive(true, false, true, false), "secret sensitivity");
        assert!(!may_receive(true, false, false, true), "read-only");
    }

    #[test]
    fn the_inhibit_lets_only_the_toggle_fire() {
        let toggle = Resolved::Fire {
            actions: vec![Action::KeyboardToggleInhibit {}],
            repeat: false,
            release: false,
            performable: true,
            unconsumed: false,
        };
        assert!(matches!(inhibited(toggle), Resolved::Fire { .. }));
        let other = Resolved::Fire {
            actions: vec![Action::PaneSplit {
                direction: apoth_action::enums::SplitDir::Right,
                argv: None,
                cwd: None,
                profile: None,
            }],
            repeat: false,
            release: false,
            performable: true,
            unconsumed: false,
        };
        assert!(matches!(inhibited(other), Resolved::None));
        assert!(matches!(inhibited(Resolved::Prefix), Resolved::None));
        assert!(matches!(inhibited(Resolved::None), Resolved::None));
    }

    #[test]
    fn every_signal_name_maps_to_its_kernel_number() {
        use rustix::process::Signal as K;
        assert_eq!(kernel_signal(Signal::Int), K::INT);
        assert_eq!(kernel_signal(Signal::Kill), K::KILL);
        assert_eq!(kernel_signal(Signal::Usr2), K::USR2);
        assert_eq!(kernel_signal(Signal::Stop), K::STOP);
    }
}
