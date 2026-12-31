// SPDX-License-Identifier: AGPL-3.0-only
//! The compositor's side of the pointer's motion (COMP-02 §2) and of a client's
//! cursor surface. The motion itself is `render::cursor_anim`; here are its
//! clock and its timer. Only the human seat comes through: an agent seat has
//! its own pointer and no drawn cursor.

use std::time::Duration;

use smithay::{
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle},
};

use crate::{render::cursor_anim::Pose, state::AbyssState};

/// A cursor image reaches this far past the pointer, logical px: an output this
/// close redraws with it.
const REACH: i32 = 64;

/// A human pointer button went down. Keeps a time and nothing about the input;
/// no allocation.
pub fn press(state: &mut AbyssState) {
    state.cursor_anim.press(state.start_time.elapsed());
    redraw(state);
}

/// The pose to draw the pointer in now, and a timer for the next one if it is
/// moving. Called by a backend that is about to draw the cursor, so a dark
/// output or an inactive session draws nothing and the timer is not re-armed.
///
/// `builtin` is false when what is drawn is not the built-in art of
/// `cursor_status`: a theme image, or the arrow over a trusted prompt.
pub fn tick(state: &mut AbyssState, builtin: bool) -> Pose {
    let now = state.start_time.elapsed();
    let moving = state.config.animations.motion() && !state.lock.locked;
    let shape = match &state.cursor_status {
        CursorImageStatus::Named(icon) if builtin => Some(crate::render::cursor::shape_for(*icon)),
        _ => None,
    };
    state.cursor_anim.observe(shape, moving, now);
    if let Some(wait) = state.cursor_anim.next_change(now) {
        arm(state, wait);
    }
    state.cursor_anim.pose(now)
}

/// At most one timer. It only asks for a frame: the frame's [`tick`] arms the
/// next, so nothing wakes once nothing moves or nothing draws.
fn arm(state: &mut AbyssState, wait: Duration) {
    if state.cursor_anim.ticking {
        return;
    }
    // Past the boundary, not on it, so the frame it draws is a new one.
    let timer = Timer::from_duration(wait + Duration::from_millis(1));
    state.cursor_anim.ticking = state
        .loop_handle
        .insert_source(timer, |_, _, state| {
            state.cursor_anim.ticking = false;
            redraw(state);
            TimeoutAction::Drop
        })
        .is_ok();
}

/// Whether a cursor at `pointer` can show on an output covering `area`.
fn reaches(area: Rectangle<i32, Logical>, pointer: Point<f64, Logical>) -> bool {
    let grown = Rectangle::new(
        area.loc - Point::from((REACH, REACH)),
        (area.size.w + 2 * REACH, area.size.h + 2 * REACH).into(),
    );
    grown.to_f64().contains(pointer)
}

/// Redraw only where the pointer is: an empty frame on another output would
/// cost it a full repaint. The nested backends draw every frame anyway.
fn redraw(state: &mut AbyssState) {
    #[cfg(feature = "drm")]
    crate::backend::drm::schedule_cursor_render(state, reaches);
    #[cfg(not(feature = "drm"))]
    let _ = (state, reaches);
}

/// After a frame on `output`: `wl_surface.enter` and frame callbacks for the
/// human's cursor surface, on the output the pointer is on.
pub fn send_surface_frames(state: &AbyssState, output: &Output, time: Duration) {
    let CursorImageStatus::Surface(surface) = &state.cursor_status else {
        return;
    };
    let on_output = state
        .space
        .output_geometry(output)
        .is_some_and(|g| g.to_f64().contains(state.pointer_location));
    if on_output {
        crate::protocols::standard::fractional_scale::send_scale(surface, output);
    }
    crate::render::cursor::send_frames(surface, output, on_output, time);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_outputs_the_cursor_can_show_on_redraw() {
        let area = Rectangle::new((0, 0).into(), (1920, 1080).into());
        assert!(reaches(area, (100.0, 100.0).into()));
        assert!(reaches(area, (1950.0, 100.0).into()));
        assert!(!reaches(area, (2100.0, 100.0).into()));
    }

    use crate::shell::focus::state_tests::{harness, Harness};
    use smithay::reexports::wayland_server::{protocol::wl_surface::WlSurface, Resource};
    use std::os::{fd::AsFd, unix::net::UnixStream};
    use wayland_client::{
        delegate_noop,
        protocol::wl_surface as c_surface,
        protocol::{wl_buffer, wl_callback, wl_compositor, wl_output, wl_registry, wl_shm, wl_shm_pool},
        Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    };

    #[derive(Default)]
    struct Seen {
        globals: Vec<(u32, String)>,
        frames: u32,
        entered: u32,
        left: u32,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for Seen {
        fn event(
            s: &mut Self,
            _: &wl_registry::WlRegistry,
            e: wl_registry::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global { name, interface, .. } = e {
                s.globals.push((name, interface));
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for Seen {
        fn event(
            s: &mut Self,
            _: &wl_callback::WlCallback,
            e: wl_callback::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if matches!(e, wl_callback::Event::Done { .. }) {
                s.frames += 1;
            }
        }
    }

    impl Dispatch<c_surface::WlSurface, ()> for Seen {
        fn event(
            s: &mut Self,
            _: &c_surface::WlSurface,
            e: c_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match e {
                c_surface::Event::Enter { .. } => s.entered += 1,
                c_surface::Event::Leave { .. } => s.left += 1,
                _ => {}
            }
        }
    }

    delegate_noop!(Seen: wl_compositor::WlCompositor);
    delegate_noop!(Seen: ignore wl_output::WlOutput);
    delegate_noop!(Seen: ignore wl_shm::WlShm);
    delegate_noop!(Seen: wl_shm_pool::WlShmPool);
    delegate_noop!(Seen: ignore wl_buffer::WlBuffer);

    fn pump(h: &mut Harness, conn: &Connection, queue: &mut EventQueue<Seen>, seen: &mut Seen) {
        for _ in 0..8 {
            let _ = conn.flush();
            h.dispatch();
            if let Some(g) = conn.prepare_read() {
                let _ = g.read();
            }
            let _ = queue.dispatch_pending(seen);
        }
    }

    /// A client's animated cursor: a surface in neither the space nor the layer
    /// map still gets `wl_surface.enter` and its frame callback, on the output
    /// the pointer is on and no other.
    #[test]
    fn a_client_cursor_surface_gets_enter_and_frame_callbacks() {
        let mut h = harness();
        let output = h.state.outputs.get(h.a).expect("output").output.clone();
        let (server, client) = UnixStream::pair().unwrap();
        let server = h
            .state
            .display_handle
            .insert_client(server, crate::state::client_state())
            .unwrap();
        let conn = Connection::from_socket(client).unwrap();
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let registry = conn.display().get_registry(&qh, ());
        let mut seen = Seen::default();
        pump(&mut h, &conn, &mut queue, &mut seen);
        let name = |seen: &Seen, want: &str| {
            seen.globals
                .iter()
                .find(|(_, i)| i == want)
                .map(|(n, _)| *n)
                .expect("advertised")
        };
        let compositor: wl_compositor::WlCompositor = registry.bind(name(&seen, "wl_compositor"), 5, &qh, ());
        let shm: wl_shm::WlShm = registry.bind(name(&seen, "wl_shm"), 1, &qh, ());
        let _outputs: Vec<wl_output::WlOutput> = seen
            .globals
            .iter()
            .filter(|(_, i)| i == "wl_output")
            .map(|(n, _)| registry.bind(*n, 1, &qh, ()))
            .collect();
        let file = rustix::fs::memfd_create("cursor", rustix::fs::MemfdFlags::empty()).unwrap();
        rustix::fs::ftruncate(&file, 32 * 32 * 4).unwrap();
        let pool = shm.create_pool(file.as_fd(), 32 * 32 * 4, &qh, ());
        let buffer = pool.create_buffer(0, 32, 32, 128, wl_shm::Format::Argb8888, &qh, ());
        let surface = compositor.create_surface(&qh, ());
        surface.attach(Some(&buffer), 0, 0);
        let _cb = surface.frame(&qh, ());
        surface.commit();
        pump(&mut h, &conn, &mut queue, &mut seen);
        let theirs: WlSurface = server
            .object_from_protocol_id(&h.state.display_handle, surface.id().protocol_id())
            .expect("the server's surface");
        assert!(theirs.is_alive());
        h.state.cursor_status = CursorImageStatus::Surface(theirs);

        let area = h.state.space.output_geometry(&output).expect("mapped");
        let off = Point::from((f64::from(area.loc.x) - 10_000.0, f64::from(area.loc.y)));
        h.state.pointer_location = off;
        send_surface_frames(&h.state, &output, Duration::from_millis(5));
        pump(&mut h, &conn, &mut queue, &mut seen);
        assert_eq!((seen.frames, seen.entered), (0, 0), "not on this output");

        h.state.pointer_location = (area.loc + Point::from((10, 10))).to_f64();
        send_surface_frames(&h.state, &output, Duration::from_millis(20));
        pump(&mut h, &conn, &mut queue, &mut seen);
        assert_eq!(seen.frames, 1, "the frame callback is answered");
        assert_eq!(seen.entered, 1);

        h.state.pointer_location = off;
        send_surface_frames(&h.state, &output, Duration::from_millis(35));
        pump(&mut h, &conn, &mut queue, &mut seen);
        assert_eq!(seen.left, 1);
    }
}
