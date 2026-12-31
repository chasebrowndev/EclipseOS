// SPDX-License-Identifier: AGPL-3.0-only
//! Backends (COMP-01 §3): `winit` for nested development, `drm` for
//! production (M2), `headless` for CI (M9).

#[cfg(feature = "drm")]
pub mod drm;
pub mod gfx;
#[cfg(feature = "drm")]
pub mod gpu;
#[cfg(feature = "headless")]
pub mod headless;
#[cfg(feature = "winit")]
pub mod winit;

use crate::state::AbyssState;

/// Pixel format vocabulary. Re-exported so nothing outside `backend/` has to
/// name a `smithay::backend::` path (root invariant: backends live behind this
/// module).
pub use smithay::backend::allocator::Fourcc;

/// `GL_RENDERER` of a live renderer, empty if the driver reports none. The
/// only GL call the graphics-profile probe needs, kept here so no GL type
/// leaves `backend/`.
pub fn gl_renderer_string(r: &mut smithay::backend::renderer::gles::GlesRenderer) -> String {
    use smithay::backend::renderer::gles::ffi;
    r.with_context(|gl| {
        // SAFETY: `GetString` returns a NUL-terminated static string or null,
        // and the context was made current by `with_context`.
        unsafe {
            let p = gl.GetString(ffi::RENDERER);
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p as *const std::ffi::c_char)
                    .to_string_lossy()
                    .into_owned()
            }
        }
    })
    .unwrap_or_default()
}

/// What every backend can do to itself.
///
/// Operations that need the whole compositor (damage, output power) stay as
/// free functions below: the backend is owned *by* [`AbyssState`], so it
/// cannot take a second mutable borrow of it. What is left is the per-backend
/// work — importing a client buffer into whichever renderer is live, and
/// handing the session back to another VT — and that is what this trait is.
pub trait Backend {
    /// Import a client dmabuf into this backend's renderer. `false` means the
    /// buffer is unusable and the client must be told so (COMP-02 §2).
    fn import_dmabuf(&mut self, buf: &smithay::backend::allocator::dmabuf::Dmabuf) -> bool;

    /// Switch to another virtual terminal. Only the DRM backend owns a
    /// session, so the default is to log and ignore.
    fn change_vt(&mut self, vt: i32) {
        tracing::debug!(vt, "VT switch ignored (backend owns no session)");
    }
}

/// Mark every output as needing a fresh composite. Used whenever compositor
/// state changes outside the normal damage path (lock, unlock, DPMS).
pub fn damage_all(state: &mut AbyssState) {
    #[cfg(feature = "drm")]
    if state.drm.is_some() {
        drm::schedule_render(state);
        return;
    }
    // The nested backend redraws only when the host hands it a frame callback,
    // and a host that has the abyss window occluded hands it none. Anything
    // queued behind this call — a screencopy `copy` in particular — would wait
    // forever on a frame that is not coming, so service it from an idle.
    #[cfg(feature = "winit")]
    if state.winit.is_some() {
        let _ = state.loop_handle.insert_idle(winit::service_captures);
    }
    let _ = state;
}

/// Keep frames coming while the indicator's pupil moves (COMP-10 §3.6, ADR 0134). A calloop
/// timer wakes at [`next_frame`], damages every output, and re-arms itself; once nothing keeps
/// the eye lit it fires one last time so the indicator is cleared, then stops. A remote lease
/// with nobody attached rests the pupil, so it needs frames only while the pupil opens. The
/// nested backends render every frame anyway; this is what drives DRM. Idempotent: at most one
/// timer.
///
/// [`next_frame`]: ec_abyss_render::capture_eye::next_frame
pub fn eye_kick(state: &mut AbyssState) {
    use ec_abyss_render::capture_eye as ce;
    use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
    if state.capture_eye.ticking {
        return;
    }
    let capture_left = state.capture_seen.map_or(std::time::Duration::ZERO, |seen| {
        crate::render::capture::INDICATOR_LINGER.saturating_sub(seen.elapsed())
    });
    let remote = state.remote_shell.mode(std::time::Instant::now());
    let since = state
        .capture_eye
        .started
        .map_or_else(Default::default, |t| t.elapsed());
    let wake = if !capture_left.is_zero() {
        // A capture keeps the pupil moving; the last frame lands just after it lapses.
        ce::next_frame(since).min(capture_left + std::time::Duration::from_millis(1))
    } else {
        match remote {
            Some(ce::Mode::Attached) => ce::next_frame(since),
            Some(ce::Mode::Unlocked) => match ce::next_frame_resting(since) {
                Some(d) => d,
                None => return,
            },
            None => return,
        }
    };
    state.capture_eye.ticking = true;
    let armed = state
        .loop_handle
        .insert_source(Timer::from_duration(wake), |_, _, state| {
            state.capture_eye.ticking = false;
            damage_all(state);
            eye_kick(state);
            TimeoutAction::Drop
        });
    if armed.is_err() {
        state.capture_eye.ticking = false;
    }
}

/// Turn one output's scanout on or off (DPMS, COMP-03 §7). Geometry, windows
/// and workspaces are untouched — only the pixels stop.
pub fn set_output_power(state: &mut AbyssState, id: u64, on: bool) {
    #[cfg(feature = "drm")]
    drm::set_power(state, id, on);
    let _ = (state, id, on);
}

/// Switch one output's scanout mode (COMP-03 §4). `false` means nothing was
/// changed and the caller must not update the `Output` either — a backend whose
/// surface stayed on the old timing while the `Output` advertises a new one
/// produces a plane rect the kernel rejects on every commit. Backends with no
/// modesetting of their own (winit, headless) accept unconditionally.
pub fn set_output_mode(state: &mut AbyssState, id: u64, mode: smithay::output::Mode) -> bool {
    #[cfg(feature = "drm")]
    return drm::set_mode(state, id, mode);
    #[cfg(not(feature = "drm"))]
    {
        let _ = (state, id, mode);
        true
    }
}

/// Ask one output for adaptive sync (VRR, COMP-13 §2.1). `false` means the
/// backend cannot do it — no DRM device, unknown output, or a connector that
/// does not advertise support — and nothing was changed.
pub fn set_output_vrr(state: &mut AbyssState, id: u64, on: bool) -> bool {
    #[cfg(feature = "drm")]
    return drm::set_vrr(state, id, on);
    #[cfg(not(feature = "drm"))]
    {
        let _ = (state, id, on);
        false
    }
}

/// Length of one gamma ramp channel for an output, or `None` where the backend
/// has no programmable ramp (winit) or the output is unknown.
pub fn gamma_size(state: &AbyssState, id: u64) -> Option<u32> {
    #[cfg(feature = "drm")]
    return drm::gamma_size(state, id);
    #[cfg(not(feature = "drm"))]
    {
        let _ = (state, id);
        None
    }
}

/// Load a gamma ramp onto one output (COMP-03 §7). Each slice must be
/// [`gamma_size`] long; `false` means nothing was changed.
pub fn set_gamma(state: &mut AbyssState, id: u64, r: &[u16], g: &[u16], b: &[u16]) -> bool {
    #[cfg(feature = "drm")]
    return drm::set_gamma(state, id, r, g, b);
    #[cfg(not(feature = "drm"))]
    {
        let _ = (state, id, r, g, b);
        false
    }
}

/// Whether adaptive sync is currently requested for this output.
pub fn output_vrr(state: &AbyssState, id: u64) -> bool {
    #[cfg(feature = "drm")]
    return drm::vrr(state, id);
    #[cfg(not(feature = "drm"))]
    {
        let _ = (state, id);
        false
    }
}

/// A scratch session (headless, or winit nested in a host) gets control,
/// trusted and agent sockets of its own, in a directory named for its Wayland
/// socket, unless the caller chose one with `ECLIPSE_SOCKET_DIR`. Otherwise
/// "already in use; not binding" leaves `ec-ctl` talking to the host.
#[cfg(any(feature = "winit", feature = "headless"))]
pub(crate) fn isolate_sockets(wayland_socket: &std::ffi::OsStr) {
    if std::env::var_os("ECLIPSE_SOCKET_DIR").is_some() {
        return;
    }
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") {
        let dir = isolated_dir(std::path::Path::new(&run), &wayland_socket.to_string_lossy());
        std::env::set_var("ECLIPSE_SOCKET_DIR", &dir);
        tracing::info!(dir = %dir.display(), "sockets isolated; point ec-ctl at it with ECLIPSE_SOCKET_DIR");
    }
}

#[cfg(any(feature = "winit", feature = "headless", test))]
fn isolated_dir(runtime: &std::path::Path, wayland_socket: &str) -> std::path::PathBuf {
    runtime.join(format!("eclipse-headless-{wayland_socket}"))
}

#[cfg(test)]
mod isolate_tests {
    #[test]
    fn a_scratch_session_never_shares_the_hosts_socket_dir() {
        let dir = super::isolated_dir(std::path::Path::new("/run/user/1000"), "wayland-3");
        assert_eq!(
            dir,
            std::path::Path::new("/run/user/1000/eclipse-headless-wayland-3")
        );
        assert_ne!(dir, std::path::Path::new("/run/user/1000/eclipse"));
    }
}

#[cfg(test)]
mod tests {
    /// Every backend must hand the session locker's surface to the per-frame
    /// services. It lives in neither the space nor the layer map, so without
    /// `state.lock.frame_surface` a vsynced locker (ec-lock, wgpu fifo present)
    /// gets no frame callback, presentation feedback or fifo release, and its
    /// clock and password field freeze after the first frame.
    #[test]
    fn backends_service_the_lock_surface_each_frame() {
        for (src, path) in [
            (include_str!("drm.rs"), "drm.rs"),
            (include_str!("winit.rs"), "winit.rs"),
            (include_str!("headless.rs"), "headless.rs"),
        ] {
            let code: String = src
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(code.contains("frame_surface("), "{path}: no lock surface lookup");
            for call in [
                "update_primary_scanout(",
                "presentation_feedback(",
                "send_frames(",
            ] {
                let at = code.find(call).unwrap_or_else(|| panic!("{path}: no {call}"));
                let args = &code[at..code[at..].find(");").map_or(code.len(), |e| at + e)];
                assert!(
                    args.contains("lock") || args.contains("frame_surface"),
                    "{path}: {call} is not given the lock surface"
                );
            }
        }
        let timing = include_str!("../protocols/standard/frame_timing.rs");
        assert!(
            timing.contains("frame_surface("),
            "frame_timing::release must sweep the lock surface's fifo/commit-timing barriers"
        );
    }

    /// A backend may only flush clients from its event-loop callback.
    ///
    /// `wl_display_flush_clients` destroys any client whose socket write
    /// fails. Called from the event loop that is safe, but every backend also
    /// has render paths reachable from inside a client request — a destructor
    /// request reaches `render_output` via `toplevel_destroyed` ->
    /// `unmap_window` -> `arrange` -> `damage_all` -> `schedule_render`.
    /// Destroying a client there frees the `wl_resource` that libwayland is
    /// about to destroy when the request returns, and the resulting second
    /// destructor call faults on freed `ResourceUserData`. That crash took a
    /// live session down on 2026-09-18.
    #[test]
    fn backends_only_flush_clients_from_the_event_loop() {
        // drm.rs flushes twice per round: before the composite, and after it
        // for the frame callbacks it queued (ADR 0105 step B1).
        for (src, path, count) in [
            (include_str!("drm.rs"), "drm.rs", 2),
            (include_str!("winit.rs"), "winit.rs", 1),
            (include_str!("headless.rs"), "headless.rs", 1),
        ] {
            // Match the method, not one spelling of the receiver: rustfmt
            // will break `state.display_handle` onto its own line as soon as
            // the expression grows. Comments are skipped so that the one in
            // `drm.rs` explaining the absent call does not count as a site.
            let lines: Vec<&str> = src.lines().collect();
            let sites: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.contains(".flush_clients") && !l.trim_start().starts_with("//"))
                .map(|(i, _)| i)
                .collect();
            assert_eq!(
                sites.len(),
                count,
                "{path}: expected exactly {count} flush_clients call(s), found {}; \
                 flushing outside the event loop can destroy a client mid-dispatch",
                sites.len()
            );
            for &at in &sites {
                let before = lines[at.saturating_sub(12)..at].join("\n");
                assert!(
                    before.contains("event_loop"),
                    "{path}:{}: flush_clients is not inside the event-loop callback; \
                     wl_display_flush_clients may destroy a client synchronously, \
                     which is a use-after-free if a request is being dispatched",
                    at + 1
                );
            }
        }
    }
}
