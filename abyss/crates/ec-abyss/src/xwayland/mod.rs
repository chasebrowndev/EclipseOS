// SPDX-License-Identifier: AGPL-3.0-only
//! XWayland: rootless X11 support (COMP-07).
//!
//! Lifecycle only; the window manager itself lives in [`xwm`] and the trust
//! boundary in [`security`]. One `X11Wm` at a time, owned by `AbyssState`
//! like every other child — no shared handles, no locks.

pub mod security;
pub mod sync;
pub mod xwm;

use smithay::{
    reexports::wayland_server::Client,
    utils::{Logical, Rectangle},
    wayland::xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    xwayland::{xwm::XwmId, X11Surface, X11Wm, XWayland, XWaylandEvent},
};

use crate::state::AbyssState;

/// Everything the compositor owns on behalf of the X server.
#[derive(Default)]
pub struct XWaylandState {
    /// The window manager, once XWayland has signalled ready.
    pub wm: Option<X11Wm>,
    /// The Wayland client XWayland itself connects back as.
    pub client: Option<Client>,
    /// `:N`, once known.
    pub display: Option<u32>,
    /// `_NET_WM_SYNC_REQUEST` sender on a second connection to `:N`; `None`
    /// if that connection could not be opened (resizes then go unannounced).
    pub sync: Option<sync::SyncRequests>,
    /// Override-redirect surfaces: menus, tooltips, drag icons. Mapped for
    /// the human to see, excluded from the managed window set and (later)
    /// from the agent scene (COMP-07 §1).
    pub unmanaged: Vec<X11Surface>,
    /// A managed window being mapped whose fullscreen state is
    /// already known: placement must not configure it (the first configure the
    /// client sees has to be the final rect). Set only across `place_new_window`.
    pub mapping: Option<smithay::desktop::Window>,
    /// The size an X11 window asked to be mapped at, logical pixels. Set only
    /// across `place_new_window`, so a floating X11 window opens at its
    /// requested size (a dialog is not squashed to half the output).
    pub requested: Option<smithay::utils::Rectangle<i32, Logical>>,
    /// Override-redirect windows whose geometry is still the creation-time
    /// one (no `ConfigureNotify` yet); see [`creation_geometry`].
    pub unrefreshed: Vec<X11Surface>,
    /// Managed windows that asked for fullscreen before they
    /// were mapped. There is no `Window` to act on yet, so the request is
    /// parked here and applied at map, the way `map_toplevel` replays the xdg
    /// pending state.
    pub wants_fullscreen: Vec<X11Surface>,
    /// Likewise for maximize, honoured at map under `mode "de"` only.
    pub wants_maximized: Vec<X11Surface>,
    /// Windows that explicitly asked to leave fullscreen. The screen-sized
    /// heuristic ([`xwm::legacy_fullscreen`]) must not pull them back in on the
    /// next map, or the client and the compositor fight in a loop.
    pub declined_fullscreen: Vec<X11Surface>,
    /// The managed-window order (bottom to top) last pushed to the X server by
    /// [`sync_stacking`], so an unchanged stack costs no X round trip.
    pub stacking: Vec<u32>,
    /// Client-side scale currently advertised through XSETTINGS.
    pub advertised_scale: Option<i32>,
    /// What the X root cursor was last drawn with: `(accent, size in px)`.
    pub root_cursor: Option<(u32, i32)>,
    /// The `client_scale` handed to smithay for the XWayland client: X pixels
    /// per logical pixel. `None` (read as 1.0) in compositor mode. Set once
    /// when the X server comes up; reload semantics are `restart`, so live
    /// windows never see it change under them.
    pub client_scale: Option<f64>,
}

/// X pixels per logical pixel for the X11 domain; 1.0 unless `scaling "client"`.
pub fn client_scale(state: &AbyssState) -> f64 {
    state.xwayland.client_scale.unwrap_or(1.0)
}

/// A rectangle in X space (physical pixels at `scale`) as abyss logical space.
///
/// smithay's `X11Surface` already converts at every boundary it owns
/// (`configure`, `configure_request`, `configure_notify`, `geometry`, size
/// hints), so abyss works in logical space throughout. The one place it does
/// not is a window's geometry at creation, which smithay divides by the
/// *truncated* scale; [`creation_geometry`] undoes that.
pub fn from_x11(rect: Rectangle<i32, Logical>, scale: f64) -> Rectangle<i32, Logical> {
    if scale == 1.0 {
        return rect;
    }
    Rectangle::new(
        (
            (rect.loc.x as f64 / scale).round() as i32,
            (rect.loc.y as f64 / scale).round() as i32,
        )
            .into(),
        (
            ((rect.size.w as f64 / scale).round() as i32).max(1),
            ((rect.size.h as f64 / scale).round() as i32).max(1),
        )
            .into(),
    )
}

/// The inverse of [`from_x11`].
#[cfg(test)]
pub fn to_x11(rect: Rectangle<i32, Logical>, scale: f64) -> Rectangle<i32, Logical> {
    if scale == 1.0 {
        return rect;
    }
    Rectangle::new(
        (
            (rect.loc.x as f64 * scale).round() as i32,
            (rect.loc.y as f64 * scale).round() as i32,
        )
            .into(),
        (
            ((rect.size.w as f64 * scale).round() as i32).max(1),
            ((rect.size.h as f64 * scale).round() as i32).max(1),
        )
            .into(),
    )
}

/// A window's geometry as smithay stored it at creation, before any
/// `ConfigureNotify` refreshed it: X pixels divided by `scale as i32`
/// (smithay `xwm/mod.rs:1455`), so only correct when `scale` is integral.
/// Redo the division with the real scale.
pub fn creation_geometry(raw: Rectangle<i32, Logical>, scale: f64) -> Rectangle<i32, Logical> {
    let truncated = (scale as i32).max(1) as f64;
    if scale == truncated {
        return raw;
    }
    let x = Rectangle::new(
        (
            (raw.loc.x as f64 * truncated).round() as i32,
            (raw.loc.y as f64 * truncated).round() as i32,
        )
            .into(),
        (
            (raw.size.w as f64 * truncated).round() as i32,
            (raw.size.h as f64 * truncated).round() as i32,
        )
            .into(),
    );
    from_x11(x, scale)
}

/// The compositor is about to configure managed X11 window `surface` to
/// `rect`: announce a size change with `_NET_WM_SYNC_REQUEST` first, so the
/// client sees the request before the configure. Never holds the configure.
pub fn sync_on_configure(state: &mut AbyssState, surface: &X11Surface, rect: Rectangle<i32, Logical>) {
    let size_changed = surface.geometry().size != rect.size;
    if let Some(sync) = state.xwayland.sync.as_mut() {
        sync.on_configure(surface.window_id(), size_changed);
    }
}

/// Mirror the compositor's stacking of managed X11 windows into the X stack
/// (`_NET_CLIENT_LIST_STACKING`, `XQueryTree`). Without it the two diverge: the
/// compositor raises a window on focus or relayout, X keeps its old order, and
/// clients that read the X stack (or XTEST-driven tools) act on the wrong one.
pub fn sync_stacking(state: &mut AbyssState) {
    if state.xwayland.wm.is_none() {
        return;
    }
    let order: Vec<X11Surface> = state
        .space
        .elements()
        .filter(|w| !crate::shell::is_unmanaged_x11(state, w))
        .filter_map(|w| w.x11_surface().cloned())
        .collect();
    let ids: Vec<u32> = order.iter().map(|s| s.window_id()).collect();
    if ids == state.xwayland.stacking {
        return;
    }
    state.xwayland.stacking = ids;
    // Raise each in turn, bottom first: the last one raised ends on top, so
    // the X stack ends up exactly the compositor's. (smithay's
    // `update_stacking_order_*` only moves windows it finds out of order
    // relative to each other and left this one reversed.)
    if let Some(wm) = state.xwayland.wm.as_mut() {
        for surface in &order {
            if let Err(e) = wm.raise_window(surface) {
                tracing::debug!(error = %e, "could not sync the X stacking order");
                break;
            }
        }
    }
}

/// Spawn the X server and arm the event source (COMP-07 §1).
///
/// A `false` return is not fatal: abyss runs fine with no X11 domain at all,
/// which is exactly the isolation posture `xwayland { enable #false }` buys.
pub fn start(state: &mut AbyssState) -> bool {
    if !state.config.xwayland.enable {
        tracing::info!("xwayland disabled by config; no X11 trust domain will exist");
        return false;
    }

    // smithay spawns `Xwayland` from $PATH and its failure path panics inside
    // the child reaper ("wait() should either return Ok or panic") rather than
    // returning Err, which kills the compositor outright on a system where the
    // X server is simply not installed. Check first and degrade as designed.
    if !xwayland_on_path() {
        tracing::warn!("Xwayland not found in PATH; continuing without X11 support");
        return false;
    }

    let res = XWayland::spawn(
        &state.display_handle,
        None,
        std::iter::empty::<(String, String)>(),
        true,
        std::process::Stdio::null(),
        std::process::Stdio::null(),
        |_| {},
    );
    let (xwayland, client) = match res {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(%e, "could not spawn Xwayland; continuing without X11 support");
            return false;
        }
    };

    let inserted = state
        .loop_handle
        .insert_source(xwayland, move |event, _, state| match event {
            XWaylandEvent::Ready {
                x11_socket,
                display_number,
            } => ready(state, x11_socket, display_number),
            XWaylandEvent::Error => {
                tracing::error!("Xwayland failed to start; X11 clients will not run");
                state.xwayland.client = None;
            }
        });
    if let Err(e) = inserted {
        tracing::warn!(%e, "could not register the Xwayland event source");
        return false;
    }

    state.xwayland.client = Some(client);
    true
}

/// XWayland is up: start the window manager and publish `DISPLAY`.
fn ready(state: &mut AbyssState, socket: std::os::unix::net::UnixStream, dpy: u32) {
    let Some(client) = state.xwayland.client.clone() else {
        tracing::error!("xwayland ready without a client; ignoring");
        return;
    };
    let wm = match X11Wm::start_wm::<AbyssState>(state.loop_handle.clone(), socket, client) {
        Ok(wm) => wm,
        Err(e) => {
            tracing::error!(error = %e, "could not start the X11 window manager");
            return;
        }
    };
    state.xwayland.wm = Some(wm);
    state.xwayland.display = Some(dpy);
    state.xwayland.sync = match sync::SyncRequests::connect(dpy) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(error = %e, "no sync-request connection; resizes will not be announced");
            None
        }
    };

    // Children spawned from binds must find the X server. Safe here: the
    // compositor core is single-threaded and no thread has been started yet
    // that reads the environment concurrently.
    std::env::set_var("DISPLAY", format!(":{dpy}"));
    crate::session::import_display();

    apply_scale(state);
    tracing::info!(x11_display = format!(":{dpy}"), "xwayland ready");
}

/// Cursor scale / DPI hints for X11 clients (COMP-07 §4).
///
/// Default is client scaling (ADR 0078): the focused output's scale is handed
/// out and the client renders natively. `xwayland { scaling "compositor" }`
/// instead tells clients the world is 96 dpi at scale 1 and the compositor
/// upscales the result, which is blurry but sizes DPI-unaware apps correctly.
pub fn apply_scale(state: &mut AbyssState) {
    use smithay::xwayland::xwm::settings::Value;

    let scale = if state.config.xwayland.scaling_client {
        crate::shell::focused_output(state)
            .map(|o| o.current_scale().fractional_scale())
            .unwrap_or(1.0)
    } else {
        1.0
    };
    let dpi = (96.0 * scale).round() as i32;
    if state.xwayland.advertised_scale == Some(dpi) {
        return;
    }
    if state.xwayland.wm.is_none() {
        return;
    }
    if state.config.xwayland.scaling_client && state.xwayland.client_scale.is_none() {
        // Map X pixels 1:1 to physical pixels: smithay then reads X sizes and
        // positions as `x / scale` logical, and X buffers as that logical size.
        if let Some(client) = state.xwayland.client.clone() {
            use smithay::wayland::compositor::CompositorHandler;
            state.client_compositor_state(&client).set_client_scale(scale);
            state.xwayland.client_scale = Some(scale);
            // Outputs the X server already bound only see the new scale on
            // the next state change; without this its root stays logical-sized.
            let outputs: Vec<_> = state.space.outputs().cloned().collect();
            for output in outputs {
                output.change_current_state(None, None, None, None);
            }
        }
    }
    let Some(wm) = state.xwayland.wm.as_mut() else {
        return;
    };
    let cursor = cursor_size(std::env::var("XCURSOR_SIZE").ok().as_deref(), scale);
    let settings = [
        // XSETTINGS carries Xft.dpi multiplied by 1024.
        ("Xft/DPI".to_string(), Value::Integer(dpi * 1024)),
        (
            "Gdk/WindowScalingFactor".to_string(),
            Value::Integer(scale.round().max(1.0) as i32),
        ),
        ("Gdk/UnscaledDPI".to_string(), Value::Integer(96 * 1024)),
        ("Gtk/CursorThemeSize".to_string(), Value::Integer(cursor)),
        (
            "Gtk/CursorThemeName".to_string(),
            Value::String(CURSOR_THEME.to_string()),
        ),
    ];
    if let Err(e) = wm.set_xsettings(settings.into_iter()) {
        tracing::warn!(error = %e, "could not publish XSETTINGS");
        return;
    }
    state.xwayland.advertised_scale = Some(dpi);
    tracing::debug!(dpi, cursor, scale, "xwayland scaling updated");
    if let Some(dpy) = state.xwayland.display {
        publish_resource_manager(dpy, dpi, cursor);
    }
    set_root_cursor(state, ec_abyss_render::cursor::accent(), cursor);
}

/// The xcursor theme the compositor generates (`cursor_sync`) and tells X
/// clients to use.
const CURSOR_THEME: &str = ec_abyss_render::xcursor_gen::THEME_NAME;

/// Draw the X root cursor (what X windows show where they set none) as the
/// Nib arrow in `accent`, `px` being the X cursor size. smithay's default is
/// the core font arrow. The pixels are the premultiplied BGRA the renderer
/// produces: that is the byte order of a little-endian 32-bit ARGB X pixmap,
/// which is what `X11Wm::set_cursor` uploads (its doc says "rgba", but it is a
/// plain Z-pixmap `put_image` into a Render ARGB32 picture). One blocking X
/// round trip, taken only at start, on a scale change or on an accent change.
fn set_root_cursor(state: &mut AbyssState, accent: u32, px: i32) {
    use ec_abyss_render::{
        cursor::fill_rgb_for,
        nib::{render, unit_px_for_nominal, Shape},
    };
    if state.xwayland.root_cursor == Some((accent, px)) {
        return;
    }
    let Some(wm) = state.xwayland.wm.as_mut() else {
        return;
    };
    // Size `px` is an xcursor nominal size, drawn exactly as the generated
    // theme's frame of that size and as the compositor's own pointer.
    let img = render(
        Shape::Default,
        unit_px_for_nominal(px.max(1) as u32),
        fill_rgb_for(accent),
    );
    let (Ok(w), Ok(h), Ok(hx), Ok(hy)) = (
        u16::try_from(img.width),
        u16::try_from(img.height),
        u16::try_from(img.hot.0),
        u16::try_from(img.hot.1),
    ) else {
        return;
    };
    match wm.set_cursor(&img.bgra, (w, h).into(), (hx, hy).into()) {
        Ok(()) => state.xwayland.root_cursor = Some((accent, px)),
        Err(e) => tracing::warn!(error = %e, "could not set the X root cursor"),
    }
}

/// The accent changed: redraw the X root cursor if the X server is up.
pub fn refresh_root_cursor(state: &mut AbyssState, accent: u32) {
    if let Some((_, px)) = state.xwayland.root_cursor {
        set_root_cursor(state, accent, px);
    }
}

/// X cursor size in pixels: the session's `XCURSOR_SIZE` (24 if unset or
/// unparsable, clamped as the compositor's own pointer clamps it) times the
/// client scale. X pixels are device pixels here, so this is the nominal size
/// whose generated frame is the pointer the compositor draws at that scale.
fn cursor_size(base: Option<&str>, scale: f64) -> i32 {
    let base = ec_abyss_render::cursor_theme::Env {
        size: base.map(str::to_owned),
        ..Default::default()
    }
    .base_size();
    (f64::from(base) * scale).round().max(1.0) as i32
}

/// The resources we own on the X root: libXcursor and Chromium/CEF read them.
fn resource_manager(dpi: i32, cursor: i32) -> String {
    format!("Xft.dpi:\t{dpi}\nXcursor.size:\t{cursor}\nXcursor.theme:\t{CURSOR_THEME}\n")
}

/// `existing` (the root's current `RESOURCE_MANAGER`) with our three resources
/// replaced by `ours`, everything else kept: an `xrdb -merge` by a user or a
/// client must not be wiped by a scale change.
fn merge_resources(existing: &str, ours: &str) -> String {
    let owned = |l: &str| {
        let key = l.split(':').next().unwrap_or("").trim();
        matches!(key, "Xft.dpi" | "Xcursor.size" | "Xcursor.theme")
    };
    let mut out: String = existing
        .lines()
        .filter(|l| !l.trim().is_empty() && !owned(l))
        .map(|l| format!("{l}\n"))
        .collect();
    out.push_str(ours);
    out
}

/// Write `RESOURCE_MANAGER` on the X root. smithay keeps its X connection
/// private, so this opens a short-lived one, off the loop thread.
fn publish_resource_manager(dpy: u32, dpi: i32, cursor: i32) {
    let text = resource_manager(dpi, cursor);
    std::thread::spawn(move || {
        use x11rb::{
            connection::Connection,
            protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode},
            wrapper::ConnectionExt,
        };
        let run = || -> Result<(), Box<dyn std::error::Error>> {
            let (conn, screen) = x11rb::connect(Some(&format!(":{dpy}")))?;
            let root = conn.setup().roots[screen].root;
            let current = conn
                .get_property(
                    false,
                    root,
                    AtomEnum::RESOURCE_MANAGER,
                    AtomEnum::STRING,
                    0,
                    1 << 16,
                )?
                .reply()?;
            let text = merge_resources(&String::from_utf8_lossy(&current.value), &text);
            conn.change_property8(
                PropMode::REPLACE,
                root,
                AtomEnum::RESOURCE_MANAGER,
                AtomEnum::STRING,
                text.as_bytes(),
            )?
            .check()?;
            Ok(())
        };
        if let Err(e) = run() {
            tracing::warn!(error = %e, "could not set RESOURCE_MANAGER on the X root");
        }
    });
}

impl XWaylandShellHandler for AbyssState {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    fn surface_associated(
        &mut self,
        _xwm: XwmId,
        _wl_surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        surface: X11Surface,
    ) {
        tracing::debug!(
            class = surface.class(),
            "x11 surface associated with a wl_surface"
        );
        // `place_new_window` names an X11 window as focused at map time, but
        // the keyboard cannot follow until the wl_surface exists, so
        // `focus_window` bailed. Finish the move now that it does.
        let pending = self.focus.clone().filter(|w| w.x11_surface() == Some(&surface));
        if let Some(window) = pending {
            if !self.lock.locked {
                crate::shell::focus_window(self, &window);
            }
        }
    }
}

smithay::delegate_xwayland_shell!(AbyssState);

/// Whether an executable `Xwayland` exists on `PATH`.
fn xwayland_on_path() -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| std::fs::metadata(dir.join("Xwayland")).is_ok_and(|m| m.is_file()))
}

#[cfg(test)]
mod scale_tests {
    use super::*;

    #[test]
    fn cursor_size_scales_the_session_base() {
        assert_eq!(cursor_size(None, 1.9), 46);
        assert_eq!(cursor_size(Some("32"), 2.0), 64);
        assert_eq!(cursor_size(Some("junk"), 1.0), 24);
        assert_eq!(cursor_size(Some("0"), 1.0), 24);
    }

    #[test]
    fn cursor_size_matches_the_compositors_own_clamping() {
        assert_eq!(cursor_size(Some("1"), 1.0), 8);
        assert_eq!(cursor_size(Some("99999"), 1.0), 256);
        // 24 * scale is the nominal size whose generated frame is the pointer
        // the compositor draws at that scale (see `xcursor_gen`).
        for scale in [1.0, 1.25, 1.5, 1.898_438, 2.0, 2.5, 3.0] {
            let n = cursor_size(None, scale);
            let want = ec_abyss_render::nib::unit_px(scale as f32);
            let got = ec_abyss_render::nib::unit_px_for_nominal(n as u32);
            assert!((want - got).abs() / want < 0.03, "{scale}: {n}");
        }
    }

    #[test]
    fn our_resources_replace_ours_and_keep_everyone_elses() {
        let ours = resource_manager(182, 46);
        let existing = "Xft.dpi:\t96\nXterm*faceName:\tmono\n\nXcursor.size:\t24\nXcursor.theme:\tAdwaita\n";
        assert_eq!(
            merge_resources(existing, &ours),
            "Xterm*faceName:\tmono\nXft.dpi:\t182\nXcursor.size:\t46\nXcursor.theme:\tEclipse\n"
        );
        assert_eq!(merge_resources("", &ours), ours);
        assert_eq!(merge_resources(&ours, &ours), ours, "idempotent");
    }

    #[test]
    fn resource_manager_text() {
        assert_eq!(
            resource_manager(182, 46),
            "Xft.dpi:\t182\nXcursor.size:\t46\nXcursor.theme:\tEclipse\n"
        );
    }
}
