// SPDX-License-Identifier: AGPL-3.0-only
//! `eclipse_lens_v1` (ADR 0141): a DE layer surface whose glass is a lens (a
//! shaped layer, or a thin sheet the compositor reads as a control pill) asks
//! for its own bevel scale, the multiplier on the global
//! `decoration.blur.glass.lens.bevel` band.
//!
//! Same shape as `glass.rs`. The scale is double-buffered surface state
//! ([`ec_abyss_render::glass::LayerLensState`]): `set_bevel_scale` writes the
//! pending side, `wl_surface.commit` latches it, and the renderer reads the
//! current side. A surface with no object draws the global bevel, unchanged.
//! The request grants nothing and reads nothing from the backdrop.
//!
//! Bind uses the same allow-list as `eclipse_glass_v1`: only the DE shell
//! binaries see the global.

use std::sync::atomic::{AtomicBool, Ordering};

use ec_abyss_render::glass::LayerLensState;
use ec_protocols::glass::{clamp_bevel_scale, BEVEL_SCALE_DEFAULT};
use ec_protocols::lens::server::{
    eclipse_lens_manager_v1::{EclipseLensManagerV1, Error as ManagerError, Request as ManagerRequest},
    eclipse_lens_v1::{EclipseLensV1, Request as LensRequest},
};
use smithay::{
    reexports::wayland_server::{
        backend::{ClientId, GlobalId},
        protocol::wl_surface::WlSurface,
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, Weak,
    },
    wayland::compositor::with_states,
};

use crate::{
    config::Allowlist,
    protocols::standard::{data_control::WeakDh, glass::DEFAULT_ALLOW},
    state::AbyssState,
};

/// The protocol version. Version 1 is the first, and only, version.
const VERSION: u32 = 1;

/// On a surface's data map: whether it already has a lens object, which is
/// what `lens_exists` is raised from.
#[derive(Default)]
struct HasLens(AtomicBool);

/// Global data: enough to identify a client at bind time.
#[derive(Debug)]
pub struct ManagerData {
    dh: WeakDh,
    allow: Allowlist,
}

/// User data on an `eclipse_lens_v1`.
pub struct LensData {
    surface: Weak<WlSurface>,
    /// False for the duplicate that got `lens_exists`: it must not clear the
    /// flag the first object owns when it is destroyed.
    owner: bool,
}

pub struct LensGlobals {
    #[allow(dead_code)] // holds the global alive
    global: GlobalId,
    instances: Vec<EclipseLensManagerV1>,
    /// Who may bind. Shared with the global's filter.
    pub allow: Allowlist,
}

impl LensGlobals {
    pub fn new(display: &DisplayHandle, dh: WeakDh) -> Self {
        let allow = Allowlist::new(DEFAULT_ALLOW.iter().map(|s| s.to_string()).collect());
        let global = display.create_global::<AbyssState, EclipseLensManagerV1, _>(
            VERSION,
            ManagerData {
                dh,
                allow: allow.clone(),
            },
        );
        Self {
            global,
            instances: Vec::new(),
            allow,
        }
    }
}

impl GlobalDispatch<EclipseLensManagerV1, ManagerData> for AbyssState {
    fn bind(
        state: &mut Self,
        _display: &DisplayHandle,
        _client: &Client,
        manager: New<EclipseLensManagerV1>,
        _data: &ManagerData,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(manager, ());
        state.lens.instances.push(manager);
    }

    fn can_view(client: Client, data: &ManagerData) -> bool {
        // Fail-closed: an unknown client, or an empty list, sees nothing.
        let name = data.dh.client_name(&client);
        let allowed = name.as_deref().is_some_and(|n| data.allow.contains(n));
        if !allowed {
            tracing::debug!(
                client = name.as_deref().unwrap_or("<unknown>"),
                "eclipse_lens_v1 hidden"
            );
        }
        allowed
    }
}

impl Dispatch<EclipseLensManagerV1, ()> for AbyssState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        manager: &EclipseLensManagerV1,
        request: ManagerRequest,
        _data: &(),
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            ManagerRequest::GetLens { id, surface } => {
                let owner = with_states(&surface, |states| {
                    let has = states.data_map.get_or_insert_threadsafe(HasLens::default);
                    !has.0.swap(true, Ordering::SeqCst)
                });
                if owner {
                    // A new object starts at the global width (1.0), latched at
                    // the next commit like any other pending state.
                    with_states(&surface, |states| {
                        states.cached_state.get::<LayerLensState>().pending().bevel_scale =
                            BEVEL_SCALE_DEFAULT;
                    });
                } else {
                    manager.post_error(ManagerError::LensExists, "the surface already has a lens object");
                }
                data_init.init(
                    id,
                    LensData {
                        surface: surface.downgrade(),
                        owner,
                    },
                );
            }
            ManagerRequest::Destroy => {}
            _ => unreachable!(),
        }
    }

    fn destroyed(state: &mut Self, _client: ClientId, manager: &EclipseLensManagerV1, _data: &()) {
        state.lens.instances.retain(|m| m != manager);
    }
}

impl Dispatch<EclipseLensV1, LensData> for AbyssState {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _object: &EclipseLensV1,
        request: LensRequest,
        data: &LensData,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            LensRequest::SetBevelScale { scale } => {
                if !data.owner {
                    return;
                }
                let Ok(surface) = data.surface.upgrade() else {
                    return;
                };
                // Clamped to 0..=4, non-finite as 1.0 (ADR 0141). No error:
                // a bad value never drops the client.
                let scale = clamp_bevel_scale(scale);
                with_states(&surface, |states| {
                    states.cached_state.get::<LayerLensState>().pending().bevel_scale = scale;
                });
            }
            LensRequest::Destroy => {}
            _ => unreachable!(),
        }
    }

    fn destroyed(_state: &mut Self, _client: ClientId, _object: &EclipseLensV1, data: &LensData) {
        // Explicit destroy or the client going away: the scale returns to 1.0
        // on the next commit, and the surface may get a new object.
        if !data.owner {
            return;
        }
        let Ok(surface) = data.surface.upgrade() else {
            return;
        };
        with_states(&surface, |states| {
            states.cached_state.get::<LayerLensState>().pending().bevel_scale = BEVEL_SCALE_DEFAULT;
            if let Some(has) = states.data_map.get::<HasLens>() {
                has.0.store(false, Ordering::SeqCst);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::focus::state_tests::{harness, Harness};
    use ec_protocols::lens::client::{
        eclipse_lens_manager_v1::EclipseLensManagerV1 as CManager, eclipse_lens_v1::EclipseLensV1 as CLens,
    };
    use std::os::unix::net::UnixStream;
    use wayland_client::{
        delegate_noop,
        protocol::{wl_compositor::WlCompositor, wl_registry, wl_surface::WlSurface as CWlSurface},
        Connection, Dispatch as CDispatch, EventQueue, Proxy, QueueHandle,
    };

    #[derive(Default)]
    struct Seen {
        globals: Vec<(u32, String, u32)>,
    }

    impl CDispatch<wl_registry::WlRegistry, ()> for Seen {
        fn event(
            s: &mut Self,
            _: &wl_registry::WlRegistry,
            e: wl_registry::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = e
            {
                s.globals.push((name, interface, version));
            }
        }
    }

    delegate_noop!(Seen: ignore WlCompositor);
    delegate_noop!(Seen: ignore CWlSurface);
    delegate_noop!(Seen: ignore CManager);
    delegate_noop!(Seen: ignore CLens);

    struct Client {
        server: smithay::reexports::wayland_server::Client,
        conn: Connection,
        queue: EventQueue<Seen>,
        seen: Seen,
        compositor: Option<WlCompositor>,
        manager: Option<CManager>,
    }

    impl Client {
        fn pump(&mut self, h: &mut Harness) {
            for _ in 0..8 {
                let _ = self.conn.flush();
                h.dispatch();
                if let Some(g) = self.conn.prepare_read() {
                    let _ = g.read();
                }
                let _ = self.queue.dispatch_pending(&mut self.seen);
            }
        }

        /// Connect and bind the lens manager at `version`. `allowed` puts this
        /// test binary's name on, or off, the allow-list.
        fn connect(h: &mut Harness, allowed: bool) -> Self {
            let me = std::env::current_exe().unwrap();
            let me = me.file_name().unwrap().to_string_lossy().into_owned();
            h.state
                .lens
                .allow
                .set(if allowed { vec![me] } else { Vec::new() });
            let (server, client) = UnixStream::pair().unwrap();
            let server = h
                .state
                .display_handle
                .insert_client(server, crate::state::client_state())
                .unwrap();
            let conn = Connection::from_socket(client).unwrap();
            let queue = conn.new_event_queue();
            let qh = queue.handle();
            let registry = conn.display().get_registry(&qh, ());
            let mut c = Self {
                server,
                conn,
                queue,
                seen: Seen::default(),
                compositor: None,
                manager: None,
            };
            c.pump(h);
            let find = |c: &Client, name: &str| {
                c.seen
                    .globals
                    .iter()
                    .find(|(_, i, _)| i == name)
                    .map(|(n, _, v)| (*n, *v))
            };
            let (n, v) = find(&c, "wl_compositor").unwrap();
            c.compositor = Some(registry.bind(n, v.min(5), &qh, ()));
            if let Some((n, v)) = find(&c, "eclipse_lens_manager_v1") {
                c.manager = Some(registry.bind(n, v, &qh, ()));
            }
            c.pump(h);
            c
        }

        fn error(&self) -> Option<u32> {
            self.conn.protocol_error().map(|e| e.code)
        }

        fn server_surface(&self, h: &Harness, surface: &CWlSurface) -> WlSurface {
            self.server
                .object_from_protocol_id::<WlSurface>(&h.state.display_handle, surface.id().protocol_id())
                .expect("server surface")
        }
    }

    /// The bevel scale a surface's current state carries (ADR 0141).
    fn current_scale(surface: &WlSurface) -> f32 {
        with_states(surface, |states| {
            let mut cached = states.cached_state.get::<LayerLensState>();
            cached.current().bevel_scale
        })
    }

    /// ADR 0141: the scale is double-buffered, clamped to 0..=4, and a
    /// non-finite value is 1.0; a new object starts at 1.0.
    #[test]
    fn the_lens_scale_latches_on_commit_and_clamps() {
        let mut h = harness();
        let mut c = Client::connect(&mut h, true);
        let qh = c.queue.handle();
        let surface = c.compositor.as_ref().unwrap().create_surface(&qh, ());
        let lens = c.manager.clone().unwrap().get_lens(&surface, &qh, ());
        c.pump(&mut h);
        let server = c.server_surface(&h, &surface);
        surface.commit();
        c.pump(&mut h);
        assert_eq!(current_scale(&server), 1.0, "a new object is 1.0");
        lens.set_bevel_scale(0.5);
        c.pump(&mut h);
        assert_eq!(current_scale(&server), 1.0, "pending until the commit");
        surface.commit();
        c.pump(&mut h);
        assert_eq!(current_scale(&server), 0.5);
        lens.set_bevel_scale(9.0);
        surface.commit();
        c.pump(&mut h);
        assert_eq!(current_scale(&server), 4.0);
        lens.set_bevel_scale(-2.0);
        surface.commit();
        c.pump(&mut h);
        assert_eq!(current_scale(&server), 0.0, "zero is a flat edge, kept");
        // A `wl_fixed` cannot carry a non-finite value, so the non-finite
        // case (1.0) is covered by `clamp_bevel_scale`'s own test, not here.
        assert_eq!(c.error(), None, "out of range never drops the client");
    }

    /// One lens per surface: a second `get_lens` is `lens_exists`.
    #[test]
    fn a_second_lens_on_a_surface_is_refused() {
        let mut h = harness();
        let mut c = Client::connect(&mut h, true);
        let qh = c.queue.handle();
        let surface = c.compositor.as_ref().unwrap().create_surface(&qh, ());
        let manager = c.manager.clone().unwrap();
        let _first = manager.get_lens(&surface, &qh, ());
        let _second = manager.get_lens(&surface, &qh, ());
        c.pump(&mut h);
        assert_eq!(c.error(), Some(ManagerError::LensExists as u32));
    }

    /// Only the shell binaries see the global; a lookalike sees nothing.
    #[test]
    fn a_client_off_the_allow_list_does_not_see_the_global() {
        let mut h = harness();
        let c = Client::connect(&mut h, false);
        assert!(c.manager.is_none());
        assert!(!c
            .seen
            .globals
            .iter()
            .any(|(_, i, _)| i == "eclipse_lens_manager_v1"));
    }

    /// The global is advertised at version 1.
    #[test]
    fn the_global_is_version_1() {
        let mut h = harness();
        let c = Client::connect(&mut h, true);
        let v = c
            .seen
            .globals
            .iter()
            .find(|(_, i, _)| i == "eclipse_lens_manager_v1")
            .map(|(_, _, v)| *v);
        assert_eq!(v, Some(VERSION));
    }
}
