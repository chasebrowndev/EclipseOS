// SPDX-License-Identifier: AGPL-3.0-only
//! Panes kept after their process ends: `panes.remain-on-exit` `never|on-failure|always` and
//! `--hold` (T-13 §4; the CLI of T-12 §5 and the `launch --hold` request).
//!
//! A kept pane keeps its term, so its output stays on the grid. Once its output is drained
//! the banner (`TermOp::Exited`) names the exit status and says that Enter runs the command
//! again. Enter re-runs it in a fresh PTY with the argv, cwd and environment it was started
//! with (the old grid is replaced: a re-run is a new process). Every other key on a dead pane
//! is discarded, never sent to a PTY that has no child. Closing a kept pane is the ordinary
//! close. `--hold` is `always` for the panes its launch starts (`Extra::launch_hold`).
//!
//! Session-daemon panes are not kept here: their process and its banner live in the server
//! (reported gap for the attached window; see `server`).

use apoth_pty::{CloseTimings, ExitStatus};

use super::App;
use crate::pane::{PaneKey, TermOp, WAKE_STOP};

/// The `panes.remain-on-exit` decision for a process that ended with `st` (pure). `forced`
/// is the launch's `--hold`, which is `always` for its panes.
pub(super) fn keeps(mode: &str, forced: bool, st: ExitStatus) -> bool {
    forced
        || match mode {
            "always" => true,
            "on-failure" => st != ExitStatus::Code(0),
            _ => false,
        }
}

/// Bytes of Enter as the key encoder sends them.
pub(super) fn is_enter(bytes: &[u8]) -> bool {
    bytes == b"\r"
}

impl App {
    /// Pane `id` has ended and stays open (its exit is recorded and the policy keeps it).
    pub(super) fn stays_open(&self, id: PaneKey) -> bool {
        let Some(p) = self.panes.get(&id) else {
            return false;
        };
        let Some(st) = p.exit else {
            return false;
        };
        if p.remote.is_some() {
            return false;
        }
        let mode = self
            .reloader
            .config()
            .str("panes.remain-on-exit")
            .unwrap_or("never");
        keeps(mode, self.extra.held(id), st)
    }

    /// A kept pane whose output is drained: its banner goes on the grid, once per end.
    pub(super) fn keep_dead(&mut self, id: PaneKey) {
        let Some(p) = self.panes.get(&id) else {
            return;
        };
        let Some(st) = p.exit else {
            return;
        };
        let e = self.extra.panes.entry(id).or_default();
        if std::mem::replace(&mut e.banner, true) {
            return;
        }
        // `maybe_finish` runs once the io thread has read the child's EOF and ended, so no
        // io thread is left to apply a queued op (the old wake went nowhere). Feed it here.
        let poke = p.shared.apply_now(TermOp::Exited(st));
        if poke {
            self.poke();
        }
        tracing::info!(pane = id, "pane kept after its process ended");
    }

    /// A key typed into pane `id` while its process has ended: Enter re-runs it, every other
    /// key is discarded. True when the key was taken here (it must not reach the PTY).
    pub(super) fn dead_pane_key(&mut self, id: PaneKey, pressed: bool, bytes: &[u8]) -> bool {
        let dead = self.panes.get(&id).is_some_and(|p| p.exit.is_some());
        if !dead {
            return false;
        }
        if pressed && is_enter(bytes) {
            self.rerun(id);
        }
        true
    }

    /// Start pane `id`'s command again on a fresh PTY (the same id, place and size). The ended
    /// process's PTY and io thread close on a thread of their own, as `retire` does.
    pub(super) fn rerun(&mut self, id: PaneKey) {
        let Some(mut old) = self.panes.remove(&id) else {
            return;
        };
        if old.exit.is_none() {
            self.panes.insert(id, old);
            return;
        }
        for t in [old.pollout.take(), old.grace.take()].into_iter().flatten() {
            self.lh.remove(t);
        }
        let io = old.io.take();
        let pty = old.pty.take();
        if let Some(io) = &io {
            let _ = rustix::io::write(&io.wake, &[WAKE_STOP]);
        }
        let spawned = std::thread::Builder::new()
            .name("apoth-rerun".into())
            .spawn(move || {
                if let Some(mut pty) = pty {
                    let _ = pty.close(&CloseTimings::default());
                }
                if let Some(io) = io {
                    let _ = io.join.join();
                }
            });
        if spawned.is_err() {
            tracing::warn!(pane = id, "cannot start the closing thread for a re-run");
        }
        let (argv, cwd, env) = self
            .extra
            .of(id)
            .map(|e| (e.argv.clone(), e.cwd.clone(), e.env.clone()))
            .unwrap_or_default();
        let dims = self.dims_of(id).unwrap_or((1, 1));
        match self.spawn_pane(id, dims, argv, cwd, env) {
            Ok(p) => {
                self.panes.insert(id, p);
                self.send_view_settings(id);
                tracing::info!(pane = id, "command run again");
            }
            Err(why) => {
                tracing::warn!(pane = id, %why, "cannot run the command again");
                self.retire(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_table() {
        let ok = ExitStatus::Code(0);
        let bad = ExitStatus::Code(2);
        let sig = ExitStatus::Signal(9);
        assert!(!keeps("never", false, bad));
        assert!(!keeps("never", false, ok));
        assert!(keeps("always", false, ok));
        assert!(keeps("always", false, sig));
        assert!(!keeps("on-failure", false, ok));
        assert!(keeps("on-failure", false, bad));
        assert!(keeps("on-failure", false, sig));
        // `--hold` keeps the launch's panes whatever the config says.
        assert!(keeps("never", true, ok));
        assert!(keeps("on-failure", true, ok));
        // An unknown mode keeps nothing (fail to the default).
        assert!(!keeps("sometimes", false, bad));
    }

    #[test]
    fn enter_is_the_only_re_run_key() {
        assert!(is_enter(b"\r"));
        assert!(!is_enter(b"\n"));
        assert!(!is_enter(b"\x1b[13u"));
        assert!(!is_enter(b""));
    }
}
