// SPDX-License-Identifier: AGPL-3.0-only
//! Root compositor state. Single-threaded, owned by the calloop loop.

use std::{collections::HashSet, sync::Arc, time::Instant};

use smithay::{
    desktop::{PopupManager, Space, Window},
    input::{Seat, SeatState},
    reexports::{
        calloop::{LoopHandle, LoopSignal},
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            Display, DisplayHandle,
        },
    },
    utils::{Clock, Logical, Monotonic, Point},
    wayland::{
        alpha_modifier::AlphaModifierState,
        commit_timing::CommitTimingManagerState,
        compositor::{CompositorClientState, CompositorState},
        content_type::ContentTypeState,
        cursor_shape::CursorShapeManagerState,
        fifo::FifoManagerState,
        foreign_toplevel_list::ForeignToplevelListState,
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        input_method::{InputMethodManagerState, PopupSurface},
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        security_context::SecurityContextState,
        selection::{
            data_device::DataDeviceState, primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState,
        },
        session_lock::SessionLockManagerState,
        shell::xdg::decoration::XdgDecorationState,
        shell::{wlr_layer::WlrLayerShellState, xdg::XdgShellState},
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        socket::ListeningSocketSource,
        tablet_manager::TabletManagerState,
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
        xdg_foreign::XdgForeignState,
        xdg_system_bell::XdgSystemBellState,
        xdg_toplevel_icon::XdgToplevelIconManager,
        xwayland_shell::XWaylandShellState,
    },
};

pub struct AbyssState {
    pub start_time: Instant,
    /// CLOCK_MONOTONIC, the clock `wp_presentation` timestamps are given in.
    pub clock: Clock<Monotonic>,
    pub display_handle: DisplayHandle,
    /// Keeps the `WeakDh` handed to global user data upgradable. Dropped with
    /// the state, which is what breaks the display <-> global-data cycle.
    _dh_owner: std::sync::Arc<DisplayHandle>,
    pub loop_signal: LoopSignal,
    pub loop_handle: LoopHandle<'static, Self>,
    pub socket_name: String,

    pub space: Space<Window>,
    pub popups: PopupManager,

    /// Windows currently fullscreen (COMP-05 §4), with the placement to restore
    /// on unfullscreen: `Some(rect)` for a floating window's prior rectangle,
    /// `None` for a window that was tiled. Abyss has no maximized state.
    pub fullscreen: std::collections::HashMap<Window, Option<smithay::utils::Rectangle<i32, Logical>>>,

    /// `mode "de"`: which windows to tile again and which to place afresh when
    /// the mode is left (`shell::de`, COMP-17 §2).
    pub de: crate::shell::de::DeLift,
    /// Titlebar hover and press (COMP-05 §7.1).
    pub bar_ui: crate::shell::titlebar::BarUi,
    /// Keep above/below, shade and sticky (`mode "de"`, `shell::winops`).
    pub winops: crate::shell::winops::WinOps,
    /// The window menu, when open (`shell::winmenu`).
    pub winmenu: crate::shell::winmenu::WinMenu,
    /// A scripted drag (`drag_at` with `hold-ms`) holding its button down until
    /// a timer releases it (`input::inject`). `None` between calls.
    pub drag_hold: Option<crate::input::inject::DragHold>,
    /// Keys a control client holds down with `press_key` `action: "down"`;
    /// each is let go when the client disconnects, the session locks, the
    /// client says `up`, or its timeout passes.
    pub held_keys: Vec<crate::input::inject::HeldKeys>,
    /// The window menu's textures (`ec_abyss_render::menu`).
    pub menu_cache: ec_abyss_render::menu::MenuCache,
    /// Counts focus moves; stamps each workspace's last one so the window
    /// switcher can order windows across desktops (`overview::switcher`).
    pub focus_clock: u64,
    /// The window switcher, when open (COMP-05 §7.1; `overview::switcher`).
    pub switcher: crate::overview::switcher::Switcher,
    /// The overview, when open (`overview`).
    pub overview: crate::overview::Overview,
    /// The hover preview, when shown (`overview::preview`).
    pub preview: crate::overview::preview::Preview,
    /// Hot corners: rects, dwell and cooldown (`overview::corners`).
    pub corners: crate::overview::corners::Corners,
    /// Thumbnail textures and their refresh clock (`overview::thumbs`).
    pub thumbs: crate::overview::thumbs::Thumbs,
    /// The overlays' chrome textures (`ec_abyss_render::overview`).
    pub overlay_cache: ec_abyss_render::overview::OverlayCache,
    /// Resize-band hover and the cursor it set (`shell::edge`).
    pub edge: crate::shell::edge::EdgeUi,

    /// Last-seen `Window::geometry().loc` per space element (COMP-05 §3).
    ///
    /// A toplevel that never calls `set_window_geometry` has its geometry
    /// derived from the bounding box of its whole surface tree, so adding a
    /// subsurface that extends left or above the root moves the geometry
    /// origin. A `Space` pins an element by its geometry origin, so without
    /// this the window would silently translate under the client. The delta is
    /// applied back to the stored placement in `shell::reanchor`.
    #[allow(clippy::mutable_key_type)]
    pub geo_loc: std::collections::HashMap<Window, smithay::utils::Point<i32, Logical>>,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    #[allow(dead_code)] // holds the xdg_output global alive
    pub output_manager_state: OutputManagerState,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    #[allow(dead_code)] // holds the zwlr_data_control_manager_v1 global alive
    pub data_control_state: DataControlState,
    #[allow(dead_code)] // holds the zwp_text_input_manager_v3 global alive
    pub text_input_manager_state: TextInputManagerState,
    #[allow(dead_code)] // holds the zwp_input_method_manager_v2 global alive
    pub input_method_manager_state: InputMethodManagerState,
    pub seat_state: SeatState<Self>,
    #[allow(dead_code)] // holds the wp_fractional_scale_manager_v1 global alive
    pub fractional_scale_state: FractionalScaleManagerState,
    #[allow(dead_code)] // holds the wp_viewporter global alive
    pub viewporter_state: ViewporterState,
    #[allow(dead_code)] // holds the wp_presentation global alive
    pub presentation_state: PresentationState,
    #[allow(dead_code)] // holds the wp_single_pixel_buffer_manager_v1 global alive
    pub single_pixel_buffer_state: SinglePixelBufferState,
    #[allow(dead_code)] // holds the wp_content_type_manager_v1 global alive
    pub content_type_state: ContentTypeState,
    #[allow(dead_code)] // holds the wp_alpha_modifier_v1 global alive
    pub alpha_modifier_state: AlphaModifierState,
    #[allow(dead_code)] // holds the zwp_relative_pointer_manager_v1 global alive
    pub relative_pointer_state: RelativePointerManagerState,
    #[allow(dead_code)] // holds the zwp_pointer_gestures_v1 global alive
    pub pointer_gestures_state: PointerGesturesState,
    #[allow(dead_code)] // holds the wp_cursor_shape_manager_v1 global alive
    pub cursor_shape_state: CursorShapeManagerState,
    #[allow(dead_code)] // holds the zwp_tablet_manager_v2 global alive
    pub tablet_state: TabletManagerState,
    #[allow(dead_code)] // holds the zwp_pointer_constraints_v1 global alive
    pub pointer_constraints_state: PointerConstraintsState,
    #[allow(dead_code)] // holds the zxdg_decoration_manager_v1 global alive
    pub xdg_decoration_state: XdgDecorationState,
    #[allow(dead_code)] // holds the wp_security_context_manager_v1 global alive
    pub security_context_state: SecurityContextState,
    pub activation_state: XdgActivationState,
    pub xdg_foreign_state: XdgForeignState,
    pub foreign_toplevel_list: ForeignToplevelListState,
    pub gamma_control: crate::protocols::standard::gamma_control::GammaControlState,
    pub output_management: crate::protocols::standard::output_management::OutputManagementState,
    /// Windows that asked for focus and were refused (COMP-05 §5).
    pub urgent: Vec<smithay::desktop::Window>,

    /// The human seat (`seat0`). Agent seats are in `agent_seats`.
    pub seat: Seat<Self>,

    /// What the focused client last asked the pointer to look like (COMP-02 §2).
    pub cursor_status: smithay::input::pointer::CursorImageStatus,
    /// The built-in pointer's motion (COMP-02 §2, `input::cursor_anim`).
    pub cursor_anim: crate::render::cursor_anim::CursorAnim,
    /// Parsed configuration (COMP-13). Never fails to load; falls back to defaults.
    pub config: crate::config::Config,
    /// Every output, each with its own workspace set (COMP-03).
    pub outputs: crate::outputs::Outputs,
    /// The window holding keyboard focus, if any.
    pub focus: Option<Window>,
    /// Touch points currently down, with the surface each came down on.
    ///
    /// smithay's touch state is private, and a destroyed surface leaves the
    /// point stranded: the client is still holding an id it will never see an
    /// `up` for, and `wl_touch.cancel` is not a substitute (it carries no id).
    /// So the down-time target is kept here and released explicitly.
    pub touch_points: Vec<TouchPoint>,
    /// A touchpad swipe claimed by a gesture binding, from begin to end
    /// (COMP-04 §2). While set, the swipe's events do not reach any client.
    pub gesture_capture: Option<crate::input::GestureCapture>,
    /// A touchpad drag gesture moving a window (COMP-04 §2, amended C-12).
    pub gesture_drag: Option<crate::input::grabs::GestureDrag>,
    /// A finger scroll sequence is in progress and is the app's, so a
    /// modifier pressed mid-scroll does not turn its tail into a drag.
    pub finger_scroll_forwarded: bool,
    /// The pinch or hold in progress was dropped at begin (lock or region
    /// select), so its end is dropped too.
    pub gesture_dropped: bool,
    /// The tablet the tool in proximity is on, resolved once at proximity-in:
    /// building its descriptor allocates, and axis events arrive at the
    /// tablet's report rate (COMP-06 §1).
    pub tablet_in_use: Option<smithay::wayland::tablet_manager::TabletHandle>,
    /// Per-window border quads, kept alive across frames.
    pub borders: crate::render::BorderStore,
    /// The wallpaper's decode worker (ADR 0104); the pixels live in `borders`.
    pub wallpaper: crate::outputs::wallpaper::Loader,
    /// The capture pass's own effect store (CAP-01): never the on-screen
    /// `borders`, so a captured backdrop samples only the redacted list.
    pub capture_fx: crate::render::still::Still,
    /// Built-in screenshots in flight (ADR 0090).
    pub shot: crate::render::screenshot::Shot,
    /// Live annotation overlays (COMP-18). Untrusted text, drawn below trusted
    /// UI and never into a capture target.
    pub annotations: crate::render::annotation::AnnotationStore,
    /// Features turned off for the session by a contained panic (ADR 0102).
    pub contained: crate::contain::Contained,
    /// A modal region selection, while one is running (COMP-18 §1.3). The
    /// compositor owns the interaction so an addon never grabs the seat.
    pub region_select: crate::render::select::RegionSelect,
    /// The trusted prompt, while one is up or pending (COMP-10; the
    /// destructive-action prompt, §3.10, runs on it too). TCB.
    pub trusted_ui: crate::trusted_ui::TrustedUi,
    /// A window being dragged onto the Radiant tree, while one is (COMP-05
    /// §3.1). Its drop guides are drawn from here.
    pub tile_drag: Option<crate::shell::TileDrag>,
    /// The `mode "de"` screen-edge tile preview of a window drag (`shell::quicktile`).
    pub tile_preview: Option<crate::shell::quicktile::Preview>,
    /// A press on the top strip of a floating `mode "de"` window that may
    /// still become a move (`input::grabs::arm_strip_drag`).
    pub strip_drag: Option<crate::input::grabs::StripDrag>,
    /// Whether the layout of a closing tiled window's neighbours is held
    /// until its close ghost is done (COMP-02 §9, ADR 0073).
    pub retile_hold: crate::shell::RetileHold,

    /// Who set the current clipboard (COMP-06 §4). Never holds contents.
    pub clipboard: Option<crate::protocols::standard::data_device::ClipboardSource>,
    /// Surface dragged under the cursor during a client-initiated DnD.
    pub dnd_icon: Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,
    /// The input method's popup surface, when one is mapped.
    pub input_method_popup: Option<PopupSurface>,

    /// Pointer position in the global (logical) coordinate space.
    pub pointer_location: Point<f64, Logical>,
    /// The (surface, rounded surface-relative position) last delivered to the
    /// pointer, so a scene-driven refresh can tell whether anything changed.
    pub last_pointer_focus: Option<(
        smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        Point<i32, Logical>,
    )>,
    /// True while a shell-owned pointer grab (interactive move/resize) is
    /// active. `PointerHandle` holds its internal mutex across the grab
    /// callback, so *any* re-entrant call into it from inside that callback
    /// self-deadlocks; this flag is what keeps `refresh_pointer_focus` out.
    pub pointer_grab_active: bool,
    /// True while a shell-owned touch grab (touch-initiated move/resize) is
    /// active. Kept apart from `pointer_grab_active` so either grab ending
    /// cannot clear the other's re-entrancy guard.
    pub touch_grab_active: bool,
    /// Active `xdg_popup.grab` stack, outermost first (COMP-06 §4).
    pub popup_grabs: Vec<smithay::wayland::shell::xdg::PopupSurface>,

    /// Live only on the DRM backend; `None` under winit/headless.
    #[cfg(feature = "drm")]
    pub drm: Option<Box<crate::backend::drm::DrmData>>,
    /// Live only on the winit backend. Held here so the dmabuf handler can
    /// import into the same renderer that draws the frame.
    #[cfg(feature = "winit")]
    pub winit: Option<Box<crate::backend::winit::WinitData>>,
    /// Live only on the headless backend. Same reason as `winit`: the dmabuf
    /// handler imports into the renderer that draws the frame.
    #[cfg(feature = "headless")]
    pub headless: Option<Box<crate::backend::headless::HeadlessData>>,
    /// `None` when no render node exists, in which case there is no global.
    pub dmabuf_state: Option<smithay::wayland::dmabuf::DmabufState>,
    /// The discrete GPU's PRIME offload environment for commands the compositor
    /// spawns (keybinds, idle locker). Set at startup in `dedicated` GPU mode on
    /// a machine with a non-boot-VGA discrete GPU only; empty otherwise (ADR 0084).
    pub dedicated_env: Vec<(&'static str, String)>,
    /// Default (render) feedback, sent to every surface that cannot scan out.
    pub dmabuf_feedback: Option<smithay::wayland::dmabuf::DmabufFeedback>,
    /// Explicit sync (COMP-02 §3). `None` when the device has no syncobj eventfd.
    #[cfg(feature = "drm")]
    pub syncobj_state: Option<smithay::wayland::drm_syncobj::DrmSyncobjState>,

    /// Surfaces flagged sensitive (COMP-02 §7). Stub until the policy engine
    /// lands: a surface listed here is never handed to a scanout plane, so the
    /// compositor keeps the pixels it can redact.
    pub sensitive: HashSet<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface>,

    /// The `policyd` key grants are verified against, pinned for the session
    /// (COMP-01 §6, F-05). `None` until the `policyd` link has authenticated
    /// its peer; while `None`, `create_agent` fails with `POLICY_UNAVAILABLE`.
    /// Written only by the link in `policy/`.
    pub policy_key: Option<ec_policy_eval::VerifyingKey>,
    pub policy_link: crate::policy::link::Link,
    /// Provenance emission to `policyd` (COMP-12).
    pub audit: crate::audit::Audit,
    /// The privileged agent socket, its manager global and every admitted
    /// agent object (COMP-08). Empty while the `agents` hook is off.
    /// The live enforcement table (COMP-11 §2), `None` until `policyd`
    /// pushes one that verifies.
    pub policy_table: Option<ec_policy_eval::check::Table>,
    /// Tasks `policyd` revoked this session.
    pub revoked: crate::policy::lifecycle::Revoked,
    /// Agents the human paused.
    pub paused: crate::policy::lifecycle::Paused,
    /// Acting requests waiting on a prompt or a deferral.
    pub enforce: crate::policy::enforce::Pending,
    /// Batch tokens the human approved (COMP-08 §4.2).
    pub batches: crate::policy::batch::Batches,
    /// Held window classes (S-05 §5 downgrade grace).
    pub classes: crate::policy::classes::Classes,
    pub agents: crate::protocols::agent::Agents,
    /// `eclipse_semantic_v1` (COMP-09): each toplevel's published tree.
    pub semantic: crate::protocols::semantic::SemanticState,
    /// `eclipse_protected_surface_v1` (COMP-19): protected surfaces and the
    /// commit slots they host.
    pub protected: crate::protocols::protected::Protected,
    /// The origin of the input event being handled, set by the entry point
    /// that created it and read where it is delivered (COMP-19 §3). `None`
    /// outside any entry point; deliveries read that as `Injected`.
    pub input_origin: Option<crate::input::Origin>,
    /// Each agent's virtual seat (COMP-04 §3), by agent id. Created lazily by
    /// `get_seat`; never consulted by the human input paths.
    pub agent_seats: Vec<(u64, crate::protocols::agent::seat::AgentSeat)>,

    /// Live capture allowlist, shared with the `zwlr_screencopy_v1` bind
    /// filter. Written by the config reload path.
    pub capture_allow: crate::config::ExeAllowlist,
    /// Live data-control allowlist, shared with the `zwlr_data_control_v1`
    /// bind filter. Written by the config reload path.
    pub clipboard_allow: crate::config::ExeAllowlist,
    /// Live input-method allowlist, shared with the
    /// `zwp_input_method_manager_v2` bind filter (ADR 0094).
    pub input_method_allow: crate::config::ExeAllowlist,

    /// `zwlr_screencopy_v1` (COMP-06 §3). Holds the global alive; the gate
    /// lives in the dispatch impls.
    #[allow(dead_code)]
    pub screencopy: crate::protocols::standard::screencopy::ScreencopyState,
    /// `ext_image_copy_capture_v1` + `ext_image_capture_source_v1` (COMP-02 §8,
    /// COMP-06 §3). Holds both globals alive and owns the session/frame tables;
    /// the gate is the same `screencopy::decide` (ADR 0030).
    pub image_copy: crate::protocols::standard::image_copy_capture::ImageCopyCaptureState,
    /// Authorised captures awaiting a renderer. Only the backend drains this.
    pub captures: Vec<crate::render::capture::Pending>,
    /// When capture last produced a frame, for the trusted-UI indicator
    /// (COMP-10 §3.6). `None` means nothing has ever been captured.
    pub capture_seen: Option<Instant>,
    /// Executable of the client currently capturing, for the capture-time
    /// re-check. Never a buffer, never window content.
    pub capture_consumer: Option<std::path::PathBuf>,
    /// The capture indicator's eye: textures, clock, wake-up timer.
    pub capture_eye: ec_abyss_render::capture_eye::EyeState,
    /// The remote-shell indicator (ADR 0134): what the session server last reported.
    pub remote_shell: crate::ipc::remote_shell::RemoteShell,
    /// The remote-shell indicator's cached textures.

    /// `ext_session_lock_v1` (COMP-10 §5).
    pub session_lock_state: SessionLockManagerState,
    /// Lock surfaces and the compositor-drawn fallback (ADR 0024).
    pub lock: crate::protocols::standard::session_lock::LockState,
    /// Idle clock: last activity, inhibitors, DPMS state (COMP-03 §7).
    pub idle: crate::input::idle::IdleTracker,
    /// Lid closed/open and whether this closure already asked for suspend.
    pub lid: crate::outputs::power::LidState,
    /// `ext_idle_notify_v1`.
    pub idle_notifier: IdleNotifierState<Self>,
    #[allow(dead_code)] // holds the zwp_idle_inhibit_manager_v1 global alive
    pub idle_inhibit_state: IdleInhibitManagerState,
    /// `zwp_keyboard_shortcuts_inhibit_v1` (COMP-04 §5).
    pub shortcuts_inhibit_state: KeyboardShortcutsInhibitState,
    /// `xdg_system_bell_v1`: keeps the global alive; `bell_limit` coalesces rings.
    #[allow(dead_code)]
    pub bell_state: XdgSystemBellState,
    pub bell_limit: crate::protocols::standard::system_bell::BellLimiter,
    /// `xdg_toplevel_icon_v1`: keeps the global alive; icons live on the surface.
    #[allow(dead_code)]
    pub toplevel_icon_manager: XdgToplevelIconManager,
    /// `wp_fifo_v1` and `wp_commit_timing_v1` globals, managed mode.
    #[allow(dead_code)]
    pub fifo_state: FifoManagerState,
    #[allow(dead_code)]
    pub commit_timing_state: CommitTimingManagerState,
    /// A one-shot wake-up for a pending commit-timer deadline is queued.
    pub timing_wakeup_armed: bool,
    /// `zwlr_virtual_pointer_v1`.
    pub virtual_pointer: crate::protocols::standard::virtual_pointer::VirtualPointerState,
    /// `ext_background_effect_v1` (BLUR-03).
    pub background_effect: crate::protocols::standard::background_effect::BackgroundEffectGlobals,
    /// `eclipse_glass_v1` (COMP-02 §9).
    pub glass: crate::protocols::standard::glass::GlassGlobals,
    /// `eclipse_lens_v1` (ADR 0141): a layer surface's lens bevel scale.
    pub lens: crate::protocols::standard::lens::LensGlobals,
    /// `zwlr_output_power_management_v1`.
    pub output_power: crate::protocols::standard::output_power::OutputPowerState,

    /// `xwayland_shell_v1`: how XWayland associates X windows with surfaces.
    pub xwayland_shell_state: XWaylandShellState,
    /// The X11 trust domain (COMP-07). Empty until XWayland is ready.
    pub xwayland: crate::xwayland::XWaylandState,

    /// Frame timing (COMP-14 §2).
    pub stats: crate::render::stats::FrameStats,
    /// Recommended graphics profile and the frame-time governor.
    pub gfx: crate::backend::gfx::GfxState,

    /// Human control socket (COMP-13 §2).
    pub ipc: crate::ipc::IpcState,
    /// Deadline for the debounced config reload, `None` when nothing is
    /// pending (COMP-13 §1.2).
    pub config_dirty: Option<Instant>,
    /// The debounce timer's source, so repeated edits reuse one timer.
    pub config_timer: Option<smithay::reexports::calloop::RegistrationToken>,
    /// Content hash of each config file this process last wrote itself
    /// (COMP-13 §1.4).
    ///
    /// The write path applies its own edit in-process and then the kernel
    /// tells the inotify watcher the file changed, which would reload and
    /// re-apply the identical config a moment later. Suppression is by content
    /// hash rather than by a time window because a human editing the file in
    /// the same second as the GUI must still win; a window would drop that
    /// edit, a hash cannot.
    pub config_written: std::collections::HashMap<std::path::PathBuf, u64>,
    /// The latest `config-error` event, while it still describes the current
    /// state: the startup refusals of a degraded start (ADR 0064), replaced by
    /// a failed reload's refusals, cleared by a clean load. Replayed to every
    /// new `config-error` subscriber, so a client that connects late hears
    /// what is true now rather than what was true at startup.
    pub config_error: Option<serde_json::Value>,
    /// Installed add-ons and the hooks they turn on (ADR 0066). Empty until
    /// `addons::start`; every hook is off by default.
    pub addons: crate::addons::Addons,
    /// Greeter host (`--kiosk`): one client, no add-ons, no Xwayland, no
    /// control socket, and only the reserved chords act. Set before the loop
    /// runs and never cleared. See `kiosk.rs`.
    pub kiosk: bool,
    /// A debounced re-read of the add-on directory is armed.
    pub addons_pending: bool,
    /// A debounced re-read after a widget catalog change is armed.
    pub catalog_pending: bool,
    /// A debounced re-read after a transition shader catalog change is armed.
    pub transitions_pending: bool,
    /// Withheld command widgets, the prompt queue and the session's Not now
    /// set (ADR 0067). Plain data; see `config::withhold`.
    pub widget_approvals: crate::config::withhold::WidgetApprovals,
    /// The theme in force and its `auto` timer (ADR 0084).
    pub theme: crate::theme::ThemeState,
}

impl AbyssState {
    /// The live backend, as the [`Backend`](crate::backend::Backend) trait.
    ///
    /// Exactly one of the two fields is ever `Some`, so the order here is a
    /// formality rather than a preference. `None` means no backend is up yet.
    pub fn backend_mut(&mut self) -> Option<&mut dyn crate::backend::Backend> {
        #[cfg(feature = "drm")]
        if let Some(drm) = self.drm.as_mut() {
            return Some(&mut **drm);
        }
        #[cfg(feature = "winit")]
        if let Some(winit) = self.winit.as_mut() {
            return Some(&mut **winit);
        }
        #[cfg(feature = "headless")]
        if let Some(headless) = self.headless.as_mut() {
            return Some(&mut **headless);
        }
        None
    }

    /// Is a client capturing right now? Drives the trusted-UI indicator.
    pub fn capture_active(&self) -> bool {
        self.capture_seen
            .is_some_and(|t| t.elapsed() < crate::render::capture::INDICATOR_LINGER)
    }

    pub fn new(
        display: &Display<Self>,
        loop_signal: LoopSignal,
        loop_handle: LoopHandle<'static, Self>,
        socket: &ListeningSocketSource,
        config: crate::config::Config,
        stats: bool,
    ) -> Self {
        let dh = display.handle();
        let config_error =
            (!config.errors.is_empty()).then(|| crate::config::error_event(&config.errors, true));
        // The display owns its globals' user data, so anything stored there
        // that needs a handle takes a `WeakDh` upgraded through this `Arc`.
        // A `DisplayHandle` parked in global data would be a strong cycle and
        // leak the display's fds per compositor. See `data_control::WeakDh`.
        let dh_owner = std::sync::Arc::new(dh.clone());
        let weak_dh = crate::protocols::standard::data_control::WeakDh::new(&dh_owner);
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(
            &dh,
            crate::protocols::standard::screencopy::EXTRA_SHM_FORMATS.to_vec(),
        );
        // Live handles, shared with the two global filters so that a config
        // reload retunes them without a restart (ADR 0022 amendment).
        let clipboard_allow = crate::config::ExeAllowlist::new(config.clipboard.data_control_allow.clone());
        let capture_allow = crate::config::ExeAllowlist::new(config.capture.allow.clone());
        let input_method_allow = crate::config::ExeAllowlist::new(config.input_method.allow.clone());
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        // Data control reads every selection: allowlisted, fail-closed (ADR 0022).
        let data_control_state = DataControlState::new::<Self, _>(
            &dh,
            Some(&primary_selection_state),
            crate::protocols::standard::data_control::allow_filter(
                weak_dh.clone(),
                clipboard_allow.clone(),
                "zwlr_data_control_manager_v1",
                "clipboard.data-control-allow",
            ),
        );
        let text_input_manager_state = TextInputManagerState::new::<Self>(&dh);
        // The input method reads the focused text field and commits into it:
        // named executables only, fail-closed (COMP-06 §1, ADR 0094).
        let input_method_manager_state = InputMethodManagerState::new::<Self, _>(
            &dh,
            crate::protocols::standard::data_control::allow_filter(
                weak_dh.clone(),
                input_method_allow.clone(),
                "zwp_input_method_manager_v2",
                "input-method.allow",
            ),
        );
        let fractional_scale_state = FractionalScaleManagerState::new::<Self>(&dh);
        let viewporter_state = ViewporterState::new::<Self>(&dh);
        // CLOCK_MONOTONIC: the clock every backend timestamps frames against.
        let presentation_state = PresentationState::new::<Self>(&dh, libc::CLOCK_MONOTONIC as u32);
        // Passive globals: no handler, no policy, no gate (COMP-06 §1).
        let single_pixel_buffer_state = SinglePixelBufferState::new::<Self>(&dh);
        let content_type_state = ContentTypeState::new::<Self>(&dh);
        let alpha_modifier_state = AlphaModifierState::new::<Self>(&dh);
        let relative_pointer_state = RelativePointerManagerState::new::<Self>(&dh);
        let pointer_gestures_state = PointerGesturesState::new::<Self>(&dh);
        let cursor_shape_state = CursorShapeManagerState::new::<Self>(&dh);
        let tablet_state = TabletManagerState::new::<Self>(&dh);
        let pointer_constraints_state = PointerConstraintsState::new::<Self>(&dh);
        let xdg_decoration_state = XdgDecorationState::new::<Self>(&dh);
        let activation_state = XdgActivationState::new::<Self>(&dh);
        let xdg_foreign_state = XdgForeignState::new::<Self>(&dh);
        let foreign_toplevel_list = ForeignToplevelListState::new::<Self>(&dh);
        let gamma_control = crate::protocols::standard::gamma_control::GammaControlState::new(&dh);
        let output_management =
            crate::protocols::standard::output_management::OutputManagementState::new(&dh);
        // A sandboxed client may not mint further sandbox identities for itself.
        let security_context_state = SecurityContextState::new::<Self, _>(&dh, |client| {
            client
                .get_data::<ClientState>()
                .is_none_or(|s| s.security_context.is_none())
        });
        // Any client may lock the session; a lock only ever removes access.
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_| true);
        let idle_notifier = IdleNotifierState::<Self>::new(&dh, loop_handle.clone());
        let idle_inhibit_state = IdleInhibitManagerState::new::<Self>(&dh);
        let shortcuts_inhibit_state = KeyboardShortcutsInhibitState::new::<Self>(&dh);
        let bell_state = XdgSystemBellState::new::<Self>(&dh);
        let mut toplevel_icon_manager = XdgToplevelIconManager::new::<Self>(&dh);
        toplevel_icon_manager.add_icon_size(crate::protocols::standard::toplevel_icon::ICON_SIZE);
        let fifo_state = FifoManagerState::new::<Self>(&dh);
        let commit_timing_state = CommitTimingManagerState::new::<Self>(&dh);
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&dh);
        let output_power = crate::protocols::standard::output_power::OutputPowerState::new(&dh);
        let background_effect = crate::protocols::standard::background_effect::BackgroundEffectGlobals::new(
            &dh,
            config.decoration.blur.mode != crate::config::BlurMode::Off,
        );
        let glass = crate::protocols::standard::glass::GlassGlobals::new(
            &dh,
            weak_dh.clone(),
            config.decoration.blur.mode == crate::config::BlurMode::Glass,
        );
        let lens = crate::protocols::standard::lens::LensGlobals::new(&dh, weak_dh.clone());
        // Ambient pointer injection: named executables only (COMP-06 §2).
        let virtual_pointer = crate::protocols::standard::virtual_pointer::VirtualPointerState::new(
            &dh,
            weak_dh.clone(),
            crate::config::ExeAllowlist::new(config.virtual_pointer.allow.clone()),
        );
        crate::config::warn_missing_admissions(&[
            ("capture.allow", &capture_allow),
            ("clipboard.data-control-allow", &clipboard_allow),
            ("input-method.allow", &input_method_allow),
            ("virtual-pointer.allow", &virtual_pointer.allow),
        ]);
        // Capture reads every pixel of an output: allowlisted, fail-closed.
        let screencopy = crate::protocols::standard::screencopy::ScreencopyState::new(
            &dh,
            weak_dh.clone(),
            capture_allow.clone(),
        );
        let image_copy = crate::protocols::standard::image_copy_capture::ImageCopyCaptureState::new(
            &dh,
            weak_dh,
            capture_allow.clone(),
        );
        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        // Keyboard settings come from the `input` block (COMP-13 §1.2); a bad
        // layout there must not leave the seat without a keyboard at all.
        let xkb = crate::input::xkb_config(&config.input);
        let (delay, rate) = (config.input.repeat_delay, config.input.repeat_rate);
        seat.add_keyboard(xkb, delay, rate)
            .or_else(|err| {
                tracing::error!(
                    ?err,
                    layout = config.input.kb_layout,
                    "falling back to the default keymap"
                );
                seat.add_keyboard(Default::default(), delay, rate)
            })
            .expect("default xkb keymap must load");
        seat.add_pointer();
        // Touch: no device on this box, but the seat must advertise the
        // capability for injected touch (COMP-04 §6) to reach clients at all.
        seat.add_touch();

        Self {
            start_time: Instant::now(),
            clock: Clock::new(),
            display_handle: dh,
            _dh_owner: dh_owner,
            loop_signal,
            loop_handle,
            socket_name: socket.socket_name().to_string_lossy().into_owned(),
            space: Space::default(),
            popups: PopupManager::default(),
            fullscreen: std::collections::HashMap::new(),
            de: Default::default(),
            bar_ui: Default::default(),
            winops: Default::default(),
            winmenu: Default::default(),
            drag_hold: None,
            held_keys: Vec::new(),
            menu_cache: Default::default(),
            focus_clock: 0,
            switcher: Default::default(),
            overview: Default::default(),
            preview: Default::default(),
            corners: Default::default(),
            thumbs: Default::default(),
            overlay_cache: Default::default(),
            edge: Default::default(),
            geo_loc: std::collections::HashMap::new(),
            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            shm_state,
            output_manager_state,
            data_device_state,
            primary_selection_state,
            data_control_state,
            capture_allow,
            clipboard_allow,
            input_method_allow,
            screencopy,
            image_copy,
            captures: Vec::new(),
            capture_seen: None,
            capture_eye: Default::default(),
            remote_shell: Default::default(),
            capture_consumer: None,
            text_input_manager_state,
            input_method_manager_state,
            clipboard: None,
            dnd_icon: None,
            input_method_popup: None,
            fractional_scale_state,
            viewporter_state,
            presentation_state,
            single_pixel_buffer_state,
            content_type_state,
            alpha_modifier_state,
            relative_pointer_state,
            pointer_gestures_state,
            cursor_shape_state,
            tablet_state,
            pointer_constraints_state,
            xdg_decoration_state,
            security_context_state,
            activation_state,
            xdg_foreign_state,
            foreign_toplevel_list,
            gamma_control,
            output_management,
            urgent: Vec::new(),
            seat_state,
            seat,
            pointer_location: (0.0, 0.0).into(),
            last_pointer_focus: None,
            popup_grabs: Vec::new(),
            pointer_grab_active: false,
            lid: Default::default(),
            touch_grab_active: false,
            outputs: crate::outputs::Outputs::new(),
            focus: None,
            touch_points: Vec::new(),
            gesture_capture: None,
            gesture_dropped: false,
            gesture_drag: None,
            finger_scroll_forwarded: false,
            tablet_in_use: None,
            borders: crate::render::BorderStore::default(),
            wallpaper: Default::default(),
            capture_fx: crate::render::still::Still::default(),
            shot: Default::default(),
            annotations: crate::render::annotation::AnnotationStore::default(),
            contained: crate::contain::Contained::default(),
            region_select: crate::render::select::RegionSelect::default(),
            trusted_ui: crate::trusted_ui::TrustedUi::default(),
            tile_drag: None,
            tile_preview: None,
            strip_drag: None,
            retile_hold: crate::shell::RetileHold::None,
            cursor_status: smithay::input::pointer::CursorImageStatus::default_named(),
            cursor_anim: Default::default(),
            config,
            #[cfg(feature = "drm")]
            drm: None,
            #[cfg(feature = "winit")]
            winit: None,
            #[cfg(feature = "headless")]
            headless: None,
            dmabuf_state: None,
            dedicated_env: Vec::new(),
            dmabuf_feedback: None,
            #[cfg(feature = "drm")]
            syncobj_state: None,
            sensitive: HashSet::new(),
            policy_key: None,
            policy_link: Default::default(),
            audit: Default::default(),
            policy_table: None,
            revoked: Default::default(),
            paused: Default::default(),
            enforce: Default::default(),
            batches: Default::default(),
            classes: Default::default(),
            agents: Default::default(),
            semantic: crate::protocols::semantic::SemanticState::new(&display.handle()),
            protected: crate::protocols::protected::Protected::new(&display.handle()),
            input_origin: None,
            agent_seats: Vec::new(),
            session_lock_state,
            lock: Default::default(),
            idle: Default::default(),
            idle_notifier,
            idle_inhibit_state,
            shortcuts_inhibit_state,
            bell_state,
            bell_limit: Default::default(),
            toplevel_icon_manager,
            fifo_state,
            commit_timing_state,
            timing_wakeup_armed: false,
            output_power,
            background_effect,
            glass,
            lens,
            virtual_pointer,
            xwayland_shell_state,
            xwayland: Default::default(),
            stats: crate::render::stats::FrameStats::new(stats),
            gfx: Default::default(),
            ipc: crate::ipc::IpcState::default(),
            config_dirty: None,
            config_timer: None,
            config_written: std::collections::HashMap::new(),
            config_error,
            addons: crate::addons::Addons::default(),
            kiosk: false,
            addons_pending: false,
            catalog_pending: false,
            transitions_pending: false,
            widget_approvals: Default::default(),
            theme: Default::default(),
        }
    }

    pub fn quit(&mut self) {
        tracing::info!("quit requested");
        self.loop_signal.stop();
    }
}

pub struct ClientState {
    pub compositor_state: CompositorClientState,
    /// Set when the client connected through a `wp_security_context` socket:
    /// the sandbox engine, app id and instance id it was launched under.
    pub security_context: Option<smithay::wayland::security_context::SecurityContext>,
    /// Connected through the privileged agent socket (COMP-08 preamble). The
    /// agent globals' `can_view` admits only these clients.
    pub agent: bool,
    /// Order of creation in this process ([`client_seq`] at the time). The
    /// agent seat globals tell clients that existed before them from those
    /// that came after (`protocols::agent::seat_global`).
    pub seq: u64,
}

static NEXT_CLIENT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The `seq` the next [`ClientState`] made will get.
pub fn client_seq() -> u64 {
    NEXT_CLIENT_SEQ.load(std::sync::atomic::Ordering::Relaxed)
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            compositor_state: CompositorClientState::default(),
            security_context: None,
            agent: false,
            seq: NEXT_CLIENT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

impl ClientData for ClientState {
    fn initialized(&self, id: ClientId) {
        tracing::debug!(?id, "client connected");
    }
    fn disconnected(&self, id: ClientId, reason: DisconnectReason) {
        tracing::debug!(?id, ?reason, "client disconnected");
    }
}

pub fn client_state() -> Arc<ClientState> {
    Arc::new(ClientState::default())
}

/// A touch point that is currently down.
///
/// The client handle is kept alongside the surface because a destroyed surface
/// has no client any more (`Resource::client()` returns `None`), and the `up`
/// still has to reach the `wl_touch` that saw the `down`.
#[derive(Debug, Clone)]
pub struct TouchPoint {
    /// Touch id as the client saw it in `wl_touch.down`.
    pub slot: u32,
    /// Surface the point came down on.
    pub surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
    /// Client that owns both the surface and the `wl_touch`.
    pub client: smithay::reexports::wayland_server::Client,
}
