// SPDX-License-Identifier: AGPL-3.0-only
//! Keeps the generated `Eclipse` xcursor theme (COMP-02 §2) on the live accent.
//!
//! One worker thread, started once by [`start`] from `theme::refresh`. The
//! calloop thread only sends the effective accent into a plain `mpsc` channel
//! ([`CursorSync::request`], a deduplicating non-blocking send); the worker
//! waits for a [`QUIET`] period with no newer accent (latest wins), renders and
//! swaps the theme with `xcursor_gen::sync_theme`, and reports back over a
//! calloop channel so the loop can log. The worker takes no lock on
//! `AbyssState` and never touches Wayland or GL state; a failure is logged and
//! changes nothing else. The accent is the only datum that crosses the channel
//! and the only thing logged.
//!
//! The first accent is written without waiting, so the theme is current as
//! early as possible after login; `sync_theme` skips the write when the theme
//! on disk already carries that accent (the `.accent` marker inside the
//! generation).

use std::{path::PathBuf, sync::mpsc, time::Duration};

use smithay::reexports::calloop::channel::{self, Event};

use crate::state::AbyssState;

/// How long the accent must hold still before the theme is regenerated.
const QUIET: Duration = Duration::from_millis(400);

/// Result of one regeneration, for the loop to log.
struct Done {
    accent: u32,
    /// `Ok(true)` wrote a new generation, `Ok(false)` was already current.
    result: Result<bool, String>,
}

/// The calloop-side handle: the job channel and the last accent sent.
pub struct CursorSync {
    tx: mpsc::Sender<u32>,
    last: Option<u32>,
}

impl CursorSync {
    /// Ask for the theme in `accent` (`0xRRGGBB`). Free when unchanged.
    pub fn request(&mut self, accent: u32) {
        if self.last == Some(accent) {
            return;
        }
        self.last = Some(accent);
        // A dead worker is a dropped request, not an error for the session.
        let _ = self.tx.send(accent);
    }
}

/// `$XDG_DATA_HOME/icons/Eclipse`, else `~/.local/share/icons/Eclipse`.
/// Resolved once, at [`start`].
fn theme_dir(xdg_data_home: Option<String>, home: Option<String>) -> Option<PathBuf> {
    let base = match xdg_data_home.filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(home.filter(|v| !v.is_empty())?).join(".local/share"),
    };
    Some(base.join("icons").join(ec_abyss_render::xcursor_gen::THEME_NAME))
}

/// Start the worker. `None` when the data directory cannot be resolved or the
/// thread cannot be spawned (logged); the session runs the same without it.
pub fn start(state: &mut AbyssState) -> Option<CursorSync> {
    let dir = theme_dir(std::env::var("XDG_DATA_HOME").ok(), std::env::var("HOME").ok());
    let Some(dir) = dir else {
        tracing::warn!("cursor theme: no XDG_DATA_HOME or HOME, not generating the Eclipse theme");
        return None;
    };
    let (done_tx, done_rx) = channel::channel::<Done>();
    let inserted = state.loop_handle.insert_source(done_rx, |event, _, _| {
        if let Event::Msg(Done { accent, result }) = event {
            match result {
                Ok(true) => tracing::info!(accent = format_args!("{accent:06x}"), "cursor theme regenerated"),
                Ok(false) => tracing::debug!(accent = format_args!("{accent:06x}"), "cursor theme already current"),
                Err(e) => tracing::warn!(accent = format_args!("{accent:06x}"), error = %e, "cursor theme not generated"),
            }
        }
    });
    if let Err(e) = inserted {
        tracing::warn!(error = %e, "cursor theme: could not queue the worker result");
        return None;
    }
    let (tx, rx) = mpsc::channel::<u32>();
    let spawned = std::thread::Builder::new()
        .name("ec-cursor-theme".into())
        .spawn(move || {
            run(&rx, QUIET, |accent| {
                let result =
                    ec_abyss_render::xcursor_gen::sync_theme(&dir, accent).map_err(|e| e.to_string());
                // The loop may be gone at shutdown.
                let _ = done_tx.send(Done { accent, result });
            });
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "cursor theme: could not start the worker");
        return None;
    }
    Some(CursorSync { tx, last: None })
}

/// The worker loop: the first accent is handled at once, every later one only
/// after `quiet` with nothing newer (latest wins). Returns when the sender is
/// dropped, after handling what was pending.
fn run(rx: &mpsc::Receiver<u32>, quiet: Duration, mut handle: impl FnMut(u32)) {
    let mut first = true;
    while let Ok(mut accent) = rx.recv() {
        if !first {
            while let Ok(newer) = rx.recv_timeout(quiet) {
                accent = newer;
            }
        }
        first = false;
        handle(accent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_dir_prefers_xdg_data_home_then_home() {
        assert_eq!(
            theme_dir(Some("/x/data".into()), Some("/home/u".into())),
            Some(PathBuf::from("/x/data/icons/Eclipse"))
        );
        assert_eq!(
            theme_dir(None, Some("/home/u".into())),
            Some(PathBuf::from("/home/u/.local/share/icons/Eclipse"))
        );
        assert_eq!(
            theme_dir(Some(String::new()), Some("/home/u".into())),
            Some(PathBuf::from("/home/u/.local/share/icons/Eclipse"))
        );
        assert_eq!(theme_dir(None, None), None);
        assert_eq!(theme_dir(None, Some(String::new())), None);
    }

    #[test]
    fn request_deduplicates_and_survives_a_dead_worker() {
        let (tx, rx) = mpsc::channel();
        let mut sync = CursorSync { tx, last: None };
        sync.request(1);
        sync.request(1);
        sync.request(2);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![1, 2]);
        drop(rx);
        sync.request(3); // must not panic
    }

    #[test]
    fn the_first_accent_is_immediate_and_a_burst_collapses_to_the_latest() {
        let (tx, rx) = mpsc::channel::<u32>();
        let (out_tx, out_rx) = mpsc::channel::<(u32, std::time::Instant)>();
        let quiet = Duration::from_millis(120);
        let worker = std::thread::spawn(move || {
            run(&rx, quiet, |a| {
                out_tx.send((a, std::time::Instant::now())).unwrap()
            })
        });
        let t0 = std::time::Instant::now();
        tx.send(10).unwrap();
        let (a, at) = out_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(a, 10);
        assert!(at - t0 < quiet, "the first accent does not wait");
        // A burst inside the quiet window: only the last survives.
        for v in [11, 12, 13] {
            tx.send(v).unwrap();
            std::thread::sleep(Duration::from_millis(30));
        }
        let sent = std::time::Instant::now();
        let (a, at) = out_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(a, 13);
        assert!(
            at - sent >= quiet - Duration::from_millis(40),
            "waited out the quiet period"
        );
        drop(tx);
        worker.join().unwrap();
        assert!(out_rx.try_recv().is_err(), "nothing else was written");
    }
}
