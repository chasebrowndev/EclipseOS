// SPDX-License-Identifier: AGPL-3.0-only
//! Nested backend: one output inside a host Wayland/X11 window.

use anyhow::{Context, Result};
use smithay::{
    backend::{
        egl::EGLDevice,
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer, ImportDma, ImportEgl},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{generic::Generic, EventLoop, Interest, Mode as CalloopMode, PostAction},
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
        wayland_server::Display,
        winit::{
            dpi::LogicalSize,
            platform::{wayland::WindowAttributesExtWayland, x11::WindowAttributesExtX11},
            window::WindowAttributes,
        },
    },
    utils::Transform,
    wayland::{
        dmabuf::{DmabufFeedbackBuilder, DmabufState},
        presentation::Refresh,
        socket::ListeningSocketSource,
    },
};

use crate::{
    config::Config,
    render::{collect_elements, presentation_feedback, send_frames, update_primary_scanout},
    state::{client_state, AbyssState},
};

const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The live winit backend, owned by [`AbyssState`].
///
/// A newtype rather than the smithay type directly so that no
/// `smithay::backend::winit` path escapes this module (root invariant).
pub struct WinitData(WinitGraphicsBackend<GlesRenderer>);

impl super::Backend for WinitData {
    fn import_dmabuf(&mut self, buf: &smithay::backend::allocator::dmabuf::Dmabuf) -> bool {
        self.0.renderer().import_dmabuf(buf, None).is_ok()
    }
}

pub fn run(config: Config, stats: bool, session: bool) -> Result<()> {
    let mut event_loop: EventLoop<'static, AbyssState> = EventLoop::try_new().context("calloop")?;
    let display: Display<AbyssState> = Display::new().context("wayland display")?;
    let socket = ListeningSocketSource::new_auto().context("bind wayland socket")?;
    // Nested in a host compositor: ec-ctl must not reach the host's sockets.
    super::isolate_sockets(socket.socket_name());
    let mut state = AbyssState::new(
        &display,
        event_loop.get_signal(),
        event_loop.handle(),
        &socket,
        config,
        stats,
    );
    crate::kiosk::init(&mut state);
    if !state.kiosk {
        crate::xwayland::start(&mut state);
    }
    let dh = state.display_handle.clone();

    let attrs = WindowAttributes::default()
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_title("abyss (nested)")
        .with_visible(true);
    // A host compositor (or a screenshot of it) must be able to tell this
    // window from the session it runs in: the app id is `ec-abyss-nested`.
    let attrs = WindowAttributesExtWayland::with_name(attrs, "ec-abyss-nested", "ec-abyss-nested");
    let attrs = WindowAttributesExtX11::with_name(attrs, "ec-abyss-nested", "ec-abyss-nested");
    let (mut backend, winit_loop) =
        winit::init_from_attributes::<GlesRenderer>(attrs).map_err(|e| anyhow::anyhow!("winit init: {e}"))?;

    // COMP-02 §2: advertise dmabuf only when the host EGL sits on a real render
    // node. On llvmpipe there is nothing to import into, so no global at all and
    // clients fall back to shm rather than failing every import.
    let render_node = EGLDevice::device_for_display(backend.renderer().egl_context().display())
        .ok()
        .and_then(|d| d.try_get_render_node().ok().flatten());
    match render_node {
        Some(node) => {
            let formats: Vec<_> = backend
                .renderer()
                .egl_context()
                .dmabuf_texture_formats()
                .iter()
                .copied()
                .collect();
            match DmabufFeedbackBuilder::new(node.dev_id(), formats.iter().copied()).build() {
                Ok(feedback) => {
                    let mut dmabuf_state = DmabufState::new();
                    let _global =
                        dmabuf_state.create_global_with_default_feedback::<AbyssState>(&dh, &feedback);
                    if let Err(e) = backend.renderer().bind_wl_display(&dh) {
                        tracing::debug!(?e, "no wl_drm/EGL display binding");
                    }
                    state.dmabuf_state = Some(dmabuf_state);
                    state.dmabuf_feedback = Some(feedback);
                    tracing::info!(node = ?node.dev_path(), "dmabuf feedback advertised");
                }
                Err(e) => tracing::warn!(?e, "building dmabuf feedback; no dmabuf global"),
            }
        }
        None => tracing::warn!("host EGL has no render node (llvmpipe?); no dmabuf global"),
    }

    let renderer_name = super::gl_renderer_string(backend.renderer());
    super::gfx::set_renderer(&mut state, renderer_name);

    let size = backend.window_size();
    let mode = Mode {
        size,
        refresh: 60_000,
    };
    let output = Output::new(
        "winit".into(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "abyss".into(),
            model: "winit".into(),
        },
    );
    let global = output.create_global::<AbyssState>(&dh);
    output.change_current_state(Some(mode), Some(Transform::Flipped180), None, Some((0, 0).into()));
    output.set_preferred(mode);
    crate::outputs::register(
        &mut state,
        "winit".into(),
        "winit".into(),
        output.clone(),
        crate::outputs::OutputKind::Physical,
        Some(global),
    );
    let damage_tracker = OutputDamageTracker::from_output(&output);

    let handle = event_loop.handle();
    crate::input::idle::start(&mut state, &handle);
    // Kiosk: no control socket and no trusted socket (kiosk.rs).
    if !state.kiosk {
        crate::ipc::start(&mut state, &handle);
        crate::trusted_ui::socket::start(&mut state, &handle);
    }
    // COMP-10 §2: every prompt shows the personal secret, once one is set.
    state.trusted_ui.phrase = crate::trusted_ui::phrase::load();
    crate::config::watch::start(&mut state, &handle);
    crate::addons::start(&mut state, &handle);
    handle
        .insert_source(socket, |stream, _, state| {
            if let Err(e) = state.display_handle.insert_client(stream, client_state()) {
                tracing::warn!(?e, "failed to insert client");
            }
        })
        .map_err(|e| anyhow::anyhow!("socket source: {e}"))?;
    handle
        .insert_source(
            Generic::new(display, Interest::READ, CalloopMode::Level),
            |_, display, state| {
                // SAFETY: the display is only touched from this callback on the loop thread.
                unsafe { display.get_mut().dispatch_clients(state) }?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| anyhow::anyhow!("display source: {e}"))?;

    std::env::set_var("WAYLAND_DISPLAY", &state.socket_name);
    tracing::info!(socket = %state.socket_name, "listening");
    if session {
        crate::session::import(state.config.mode);
    }
    crate::kiosk::launch(&mut state, &handle)?;

    state.winit = Some(Box::new(WinitData(backend)));
    let out = output.clone();
    let mut damage_tracker = damage_tracker;
    handle
        .insert_source(winit_loop, move |event, _, state| match event {
            WinitEvent::Resized { size, .. } => {
                out.change_current_state(
                    Some(Mode {
                        size,
                        refresh: 60_000,
                    }),
                    None,
                    None,
                    None,
                );
                crate::outputs::relayout(state);
            }
            WinitEvent::Input(ev) => state.process_input_event(ev),
            WinitEvent::CloseRequested => state.quit(),
            WinitEvent::Redraw => {
                let Some(mut data) = state.winit.take() else {
                    return;
                };
                redraw(state, &mut data.0, &out, &mut damage_tracker);
                data.0.window().request_redraw();
                state.winit = Some(data);
            }
            WinitEvent::Focus(_) => {}
        })
        .map_err(|e| anyhow::anyhow!("winit source: {e}"))?;

    event_loop
        .run(None, &mut state, |state| {
            let _ = state.display_handle.flush_clients();
            crate::protocols::agent::flush(state);
        })
        .context("event loop")?;
    crate::ipc::announce_end(&mut state);
    crate::ipc::cleanup(&state);
    crate::trusted_ui::socket::cleanup(&state);
    crate::protocols::agent::cleanup(&state);
    if session {
        crate::session::teardown();
    }
    tracing::info!("abyss exited cleanly");
    Ok(())
}

/// Service queued captures without waiting for the host's next frame.
///
/// The nested backend composites only when the host compositor delivers a
/// frame callback, and a host that has the abyss window occluded or on
/// another workspace delivers none. A screen-capture consumer must not stall
/// on that: a queued `copy` renders its own offscreen pass and never touches
/// the on-screen framebuffer, so it can be serviced from an idle instead.
/// The DRM backend has no equivalent problem — there `damage_all` schedules a
/// real render.
pub fn service_captures(state: &mut AbyssState) {
    if state.captures.is_empty() {
        return;
    }
    let Some(mut data) = state.winit.take() else {
        return;
    };
    let prompt = crate::trusted_ui::holds_seat(state);
    crate::render::capture::service(state, data.0.renderer(), prompt);
    state.winit = Some(data);
}

/// One frame on the nested backend.
fn redraw(
    state: &mut AbyssState,
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    out: &Output,
    damage_tracker: &mut OutputDamageTracker,
) {
    crate::shell::tick_retile_hold(state);
    // Commit slots follow their window this frame, not 50 ms later.
    crate::trusted_ui::commit::tick(state);
    crate::trusted_ui::indicator::tick(state);
    crate::outputs::wallpaper::tick(state);
    let frame_start = std::time::Instant::now();
    let age = backend.buffer_age().unwrap_or(0);
    let rendered = {
        let (renderer, mut fb) = match backend.bind() {
            Ok(b) => b,
            Err(e) => {
                tracing::error!(?e, "bind");
                return;
            }
        };
        // A fullscreen toplevel drops the `Top` layer below the window stack.
        let fullscreen = crate::shell::output_has_fullscreen(state, out);
        let mut elements = if state.lock.locked {
            crate::protocols::standard::session_lock::lock_elements(
                renderer,
                &mut state.lock,
                &mut state.borders,
                &state.config,
                out,
            )
        } else {
            collect_elements(
                renderer,
                &state.space,
                &mut state.borders,
                out,
                &state.config,
                state.focus.as_ref(),
                state.input_method_popup.as_ref(),
                fullscreen,
            )
        };
        // Quick Tile edge preview (`mode "de"`, COMP-05 §3.1): a compositor overlay
        // level with the drop guides, never in a capture pass list.
        elements.splice(
            0..0,
            crate::render::drop::preview_elements(
                renderer,
                state.tile_preview.as_ref().map(|p| (&p.output, p.rect)),
                out,
                state
                    .space
                    .output_geometry(out)
                    .map(|g| g.loc)
                    .unwrap_or_default(),
            ),
        );
        // Radiant drop guides (COMP-05 §3.1): above the windows, below
        // annotations and everything spliced after them.
        elements.splice(
            0..0,
            crate::render::drop::drop_elements(
                state.tile_drag.as_ref(),
                state.config.general.drop_guides,
                state.config.general.drop_guide_color,
                out,
                state
                    .space
                    .output_geometry(out)
                    .map(|g| g.loc)
                    .unwrap_or_default(),
            ),
        );
        // The window menu (`mode "de"`, COMP-05 §7.1): compositor chrome above
        // the windows and the drop guides, below annotations and trusted UI,
        // and never in a capture pass list.
        elements.splice(
            0..0,
            crate::render::menu::menu_elements(
                renderer,
                &mut state.menu_cache,
                state.winmenu.view(),
                out,
                state
                    .space
                    .output_geometry(out)
                    .map(|g| g.loc)
                    .unwrap_or_default(),
            ),
        );
        // The window switcher, overview and hover previews (`mode "de"`,
        // COMP-05 §7.1): compositor chrome level with the window menu, below
        // annotations and trusted UI, and never in a capture pass list.
        let overlay = crate::overview::overlay_elements(
            renderer,
            state,
            out,
            state
                .space
                .output_geometry(out)
                .map(|g| g.loc)
                .unwrap_or_default(),
        );
        elements.splice(0..0, overlay);
        // Annotations (COMP-18) go in first so the trusted indicator, spliced
        // after them, stays ahead of them in this front-to-back list. What is
        // already in the list is what their glass panels blur.
        let annotations = crate::render::annotation::annotation_elements(
            renderer,
            &mut state.annotations,
            out,
            state
                .space
                .output_geometry(out)
                .map(|g| g.loc)
                .unwrap_or_default(),
            &state.config,
            Some(&elements),
        );
        elements.splice(0..0, annotations);
        // The region selector (COMP-18 §1.3) sits above the annotation pass
        // it is about to feed, and below trusted UI like everything untrusted.
        elements.splice(
            0..0,
            crate::render::select::selector_elements(
                renderer,
                &mut state.region_select,
                out,
                state
                    .space
                    .output_geometry(out)
                    .map(|g| g.loc)
                    .unwrap_or_default(),
                &state.config,
            ),
        );
        // Trusted UI, drawn on top of everything and never into a capture.
        let active = state.capture_active();
        let remote = state.remote_shell.mode(std::time::Instant::now());
        elements.splice(
            0..0,
            crate::render::capture::indicator(
                renderer,
                &mut state.capture_eye,
                &state.config,
                &state.theme.appearance().seeds,
                out,
                active,
                remote,
            ),
        );
        // A trusted prompt (COMP-10) is front-most of all.
        elements.splice(
            0..0,
            crate::trusted_ui::elements(
                renderer,
                &mut state.trusted_ui,
                state.lock.locked,
                out,
                state
                    .space
                    .output_geometry(out)
                    .map(|g| g.loc)
                    .unwrap_or_default(),
            ),
        );
        // Its glass body, drawn from everything now below the panel
        // (ADR 0128); only a prompt on this output does anything here.
        crate::trusted_ui::splice_glass(
            renderer,
            &mut state.trusted_ui,
            &mut state.borders,
            out,
            &mut elements,
            0,
        );
        // Overscan compensation (COMP-03 §2) — same wrap as the DRM path, so a
        // nested dev session shows exactly what the panel will.
        let (overscan, calibrating) = state
            .outputs
            .by_output(out)
            .map(|e| (e.overscan, e.calibrating.is_some()))
            .unwrap_or_default();
        let mode_size = crate::outputs::mode_size(out);
        let scale = smithay::utils::Scale::from(out.current_scale().fractional_scale());
        let mut elements = crate::render::overscan::frame(elements, overscan, mode_size, scale);
        if calibrating {
            crate::render::overscan::calibration_markers(overscan, mode_size, &mut elements);
        }
        match damage_tracker.render_output(renderer, &mut fb, age, &elements, CLEAR) {
            Ok(r) => (r.damage.map(|d| d.to_vec()), r.states),
            Err(e) => {
                tracing::error!(?e, "render");
                return;
            }
        }
    };
    let render_time = frame_start.elapsed();
    let submit_start = std::time::Instant::now();
    let (damage, states) = rendered;
    let lock = state.lock.frame_surface(out);
    update_primary_scanout(&state.space, out, lock.as_ref(), &states);
    if let Some(damage) = damage {
        if let Err(e) = backend.submit(Some(&damage)) {
            tracing::error!(?e, "submit");
        }
    }
    // Authorised captures are serviced after submit, so a capture never delays
    // the frame the user is looking at.
    let prompt = crate::trusted_ui::holds_seat(state);
    crate::render::capture::service(state, backend.renderer(), prompt);
    // Best effort: winit gives us no page-flip timestamp, so the submit time is
    // reported without a hardware-completion flag.
    let now = state.clock.now();
    let mut feedback = presentation_feedback(&state.space, out, lock.as_ref(), &states);
    feedback.presented::<_, smithay::utils::Monotonic>(
        now,
        Refresh::fixed(std::time::Duration::from_millis(16)),
        0,
        wp_presentation_feedback::Kind::Vsync,
    );
    state.stats.record(render_time, submit_start.elapsed());
    super::gfx::on_frame(
        state,
        render_time + submit_start.elapsed(),
        std::time::Duration::from_micros(16_667),
    );
    state.stats.maybe_report();
    let time = state.start_time.elapsed();
    send_frames(&state.space, out, lock.as_ref(), time);
    crate::input::cursor_anim::send_surface_frames(state, out, time);
    crate::protocols::standard::frame_timing::release(state, out);
    state.space.refresh();
    state.popups.cleanup();
}
