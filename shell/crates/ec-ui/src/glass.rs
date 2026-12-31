// SPDX-License-Identifier: AGPL-3.0-only
//! Compositor-drawn glass panes (`eclipse_glass_v1`, COMP-02 section 9).
//!
//! A cell's ground (the blurred, bent backdrop, the lit hairline, the seam)
//! is drawn by the compositor, under the client's surface, in step with its
//! commits. The client draws only the cell's content. This module is the
//! client half: it binds the protocol, collects the panes a frame draws and
//! sends them just before the frame is presented.
//!
//! Fail-soft by construction. With no `eclipse_glass_manager_v1` global (a
//! non-abyss host, a client the compositor did not allowlist, a blur mode
//! other than glass) [`available`] is `false`, [`push`] does nothing and the
//! view draws its own ground exactly as it always has.
//!
//! Wiring, once per process, before the application runs:
//!
//! ```ignore
//! let conn = ec_ui::glass::bootstrap();            // Option<wayland Connection>
//! iced_layershell::set_surface_hook(ec_ui::glass::surface_created);
//! // ... Settings { with_connection: conn.map(Into::into), .. }
//! ```
//!
//! In a view, wrap the window's root once and have every cell push its pane
//! while it draws:
//!
//! ```ignore
//! ec_ui::glass::root(id, content)                  // root widget, per window id
//! if ec_ui::glass::available() { ec_ui::glass::push(Pane::new(bounds, r, tone).status(s)); }
//! ```
//!
//! `bounds` are in surface-local logical pixels, which is what a widget's
//! `layout.bounds()` is for a root-level cell (no scroll offset).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::ops::RangeInclusive;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

use ec_protocols::glass::client::eclipse_glass_manager_v1::{self, EclipseGlassManagerV1};
use ec_protocols::glass::client::eclipse_glass_surface_v1::{self, EclipseGlassSurfaceV1};
use ec_protocols::glass::{clamp_bevel_scale, BEVEL_SCALE_DEFAULT, BEVEL_SCALE_SINCE};
use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::widget::button;
use iced::{mouse, window, Element, Event, Length, Rectangle, Size, Theme, Vector};
use wayland_client::backend::protocol::Message;
use wayland_client::backend::{Backend, ObjectData, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_surface::WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};

use crate::theme::CellTone;

/// Bytes in one pane record: nine native-endian 32-bit fields.
pub const RECORD_BYTES: usize = 36;
/// Most panes one `set_panes` may carry.
pub const MAX_PANES: usize = 64;
/// Bytes in one join record: three native-endian 32-bit fields (protocol v3).
pub const JOIN_BYTES: usize = 12;
/// Most joins one `set_joins` may carry.
pub const MAX_JOINS: usize = 64;
/// Largest fillet radius the compositor honours, logical px.
pub const MAX_JOIN_RADIUS: f32 = 64.0;

/// State bit: the pointer is over the pane.
pub const HOVERED: u32 = 1;
/// State bit: the pane is being pressed.
pub const PRESSED: u32 = 2;
/// State bit (protocol v2): the pane is cut to the surface's clip rectangle.
pub const CLIPPED: u32 = 4;

/// The app's own `scale_factor` (iced `Application::scale_factor`), as f32 bits.
/// Widget bounds are in iced's scaled logical pixels and the protocol wants
/// surface-local ones, so a panel that scales its UI (the installer) must say
/// so here or its panes land in the wrong place at the wrong size.
static UI_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Tell the glass the app multiplies its logical pixels by `factor`. Once, at
/// start; 1.0 (the default) is no scaling.
pub fn set_ui_scale(factor: f32) {
    UI_SCALE.store(factor.max(0.1).to_bits(), Ordering::Relaxed);
}

fn ui_scale() -> f32 {
    f32::from_bits(UI_SCALE.load(Ordering::Relaxed))
}

/// The bevel scale the process's glass panes ask for (`set_bevel_scale`,
/// ADR 0141): a multiplier on the compositor's global lens bevel band. 1.0 is
/// the global width, unchanged, and is what nothing sends by default.
static BEVEL_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Set the bevel scale for this process's glass panes, clamped to 0.0..=4.0
/// as the compositor clamps it. Applied with the next pane send to a
/// compositor at protocol v4; older compositors ignore it and draw the global
/// width. Default 1.0.
pub fn set_bevel_scale(scale: f32) {
    let clamped = clamp_bevel_scale(f64::from(scale));
    BEVEL_SCALE.store(clamped.to_bits(), Ordering::Relaxed);
}

fn bevel_scale() -> f32 {
    f32::from_bits(BEVEL_SCALE.load(Ordering::Relaxed))
}

/// Whether this process is the taskbar, whose cells take the light scheme's
/// lighter pane alpha ([`cell_scale`]). Set once at start by the bar; every
/// other app leaves it off, so no other pane's cells change.
static TASKBAR_CELLS: AtomicBool = AtomicBool::new(false);

/// Mark this process as the taskbar: its cells in the light scheme draw at
/// `tokens::pane::CELL_PANE_ALPHA_LIGHT`. Once, at start.
pub fn mark_taskbar_cells() {
    TASKBAR_CELLS.store(true, Ordering::Relaxed);
}

/// The pane-alpha factor for a cell on the taskbar: `1.0` everywhere except
/// the light scheme in the taskbar process. Dark is the exact `1.0`, so a
/// dark cell's alpha is the same integer it always was.
pub fn cell_scale() -> f32 {
    if TASKBAR_CELLS.load(Ordering::Relaxed) && crate::surface::is_light() {
        f32::from(crate::tokens::pane::CELL_PANE_ALPHA_LIGHT) / 255.0
    } else {
        1.0
    }
}

/// One glass pane: a rounded box in surface-local logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pane {
    pub rect: Rectangle,
    /// Corner radius, logical px.
    pub radius: f32,
    /// Bezel width, logical px; 0 is the compositor's default.
    pub bezel: f32,
    pub tone: CellTone,
    /// [`HOVERED`] | [`PRESSED`].
    pub state: u32,
    /// Ground opacity, 0..=255.
    pub alpha: u8,
}

impl Pane {
    /// A pane at rest with the default bezel and a fully opaque ground.
    pub fn new(rect: Rectangle, radius: f32, tone: CellTone) -> Self {
        Self {
            rect,
            radius,
            bezel: 0.0,
            tone,
            state: 0,
            alpha: 255,
        }
    }

    /// The state bits of a button's status.
    pub fn status(mut self, status: button::Status) -> Self {
        self.state = match status {
            button::Status::Hovered => HOVERED,
            button::Status::Pressed => HOVERED | PRESSED,
            _ => 0,
        };
        self
    }

    pub fn bezel(mut self, bezel: f32) -> Self {
        self.bezel = bezel;
        self
    }

    pub fn alpha(mut self, alpha: u8) -> Self {
        self.alpha = alpha;
        self
    }
}

fn tone_code(tone: CellTone) -> u32 {
    match tone {
        CellTone::Plain => 0,
        CellTone::Focused => 1,
        CellTone::Away => 2,
        CellTone::Latent => 3,
    }
}

/// The panes of one frame, already packed for `set_panes`.
#[derive(Debug, Default)]
pub struct GlassPanes {
    bytes: Vec<u8>,
    /// Packed `set_joins` records for this frame (protocol v3).
    joins: Vec<u8>,
    /// Panes refused for want of room this frame.
    dropped: usize,
}

impl GlassPanes {
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.joins.clear();
        self.dropped = 0;
    }

    /// Panes past [`MAX_PANES`] that this frame could not carry.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    pub fn len(&self) -> usize {
        self.bytes.len() / RECORD_BYTES
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// The packed records.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The packed join records, for `set_joins`.
    pub fn joins_bytes(&self) -> &[u8] {
        &self.joins
    }

    /// Joins this frame carries.
    pub fn join_count(&self) -> usize {
        self.joins.len() / JOIN_BYTES
    }

    /// Ask the compositor to draw panes `a` and `b` (indices [`push`] returned)
    /// as one shape, with a concave fillet of `radius` logical px where they
    /// meet. Joins chain. Ignored, never an error: an index that is not a pane
    /// of this frame, a pane joined to itself, a non-finite radius, or the 65th
    /// join (the compositor would raise `bad_join` or `too_many_joins`).
    pub fn join(&mut self, a: usize, b: usize, radius: f32) {
        let n = self.len();
        if a == b || a >= n || b >= n || !radius.is_finite() || self.join_count() >= MAX_JOINS {
            return;
        }
        let r = (radius.max(0.0) * ui_scale()).round().min(MAX_JOIN_RADIUS) as u32;
        for f in [a as u32, b as u32, r] {
            self.joins.extend_from_slice(&f.to_ne_bytes());
        }
    }

    /// Append `pane`, returning its index in this frame for [`GlassPanes::join`].
    /// An empty or non-finite box, or the 65th pane, is dropped (`None`); the
    /// compositor would reject it as a protocol error.
    pub fn push(&mut self, pane: &Pane) -> Option<usize> {
        if self.len() >= MAX_PANES {
            self.dropped += 1;
            return None;
        }
        let k = ui_scale();
        let r = Rectangle {
            x: pane.rect.x * k,
            y: pane.rect.y * k,
            width: pane.rect.width * k,
            height: pane.rect.height * k,
        };
        let pane = &Pane {
            radius: pane.radius * k,
            bezel: pane.bezel * k,
            ..*pane
        };
        if ![r.x, r.y, r.width, r.height, pane.radius, pane.bezel]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        let (w, h) = (r.width.round() as i32, r.height.round() as i32);
        if w <= 0 || h <= 0 {
            return None;
        }
        let index = self.len();
        let fields: [[u8; 4]; 9] = [
            (r.x.round() as i32).to_ne_bytes(),
            (r.y.round() as i32).to_ne_bytes(),
            w.to_ne_bytes(),
            h.to_ne_bytes(),
            (pane.radius.round().max(0.0) as u32).to_ne_bytes(),
            (pane.bezel.round().max(0.0) as u32).to_ne_bytes(),
            tone_code(pane.tone).to_ne_bytes(),
            (pane.state & (HOVERED | PRESSED | CLIPPED)).to_ne_bytes(),
            u32::from(pane.alpha).to_ne_bytes(),
        ];
        for f in fields {
            self.bytes.extend_from_slice(&f);
        }
        Some(index)
    }
}

// ---- protocol state ------------------------------------------------------

static AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Set while a [`Root::lens`] window draws its lens pane: the compositor then
/// supplies the window's material, so [`crate::theme::window_pane`] paints no
/// tint of its own over it.
static LENS_ROOT: AtomicBool = AtomicBool::new(false);

/// Whether the window being drawn is a lens window ([`Root::lens`]).
pub fn lens_root() -> bool {
    LENS_ROOT.load(Ordering::Relaxed)
}

/// Whether the compositor is drawing glass panes right now. Draw code reads
/// this to decide whether to paint its own ground.
pub fn available() -> bool {
    AVAILABLE.load(Ordering::Relaxed)
}

/// The first protocol version with `set_joins` (ADR 0130).
pub const JOINS_SINCE: u32 = 3;

/// Whether the compositor bound for this process takes `set_joins`. A caller
/// that needs a joined shape to look right (a drawer hung off its bar) draws
/// the shape itself when this is false, since [`join`] is then a no-op and
/// the panes draw apart.
static JOINS_OK: AtomicBool = AtomicBool::new(false);

/// [`available`] and a compositor that joins panes (protocol v3).
pub fn joins_available() -> bool {
    available() && JOINS_OK.load(Ordering::Relaxed)
}

/// The index of a pane, shared between the card that pushes it and the card
/// that joins it to another ([`crate::widget::CardLink`]). It holds the index
/// the most recent draw of the publishing card got, and only within that
/// draw: a joint read in a later frame, or before its publisher is drawn,
/// reads as `None`, so a stale index never joins the wrong pane.
#[derive(Clone, Default)]
pub struct Joint(Rc<Cell<Option<(u32, usize)>>>);

impl Joint {
    /// Record the index `push` returned for the pane being drawn (`None` if it
    /// drew no pane this frame).
    pub fn publish(&self, index: Option<usize>) {
        self.0.set(index.map(|i| (FRAME_NO.with(|n| n.get()), i)));
    }

    /// The index published by this frame's draw, if there is one.
    pub fn this_frame(&self) -> Option<usize> {
        let now = FRAME_NO.with(|n| n.get());
        self.0.get().filter(|(f, _)| *f == now).map(|(_, i)| i)
    }
}

struct Dispatcher;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Dispatcher {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// The manager's own object data. Its events are not queued for `Dispatch`:
/// [`ObjectData::event`] runs the moment whoever reads the socket takes the
/// event off it (the app's event loop, in practice). So a capability flip is
/// recorded when it arrives, and it can wake the app with no draw in progress
/// (see [`capability_changes`]).
struct CapabilityData;

impl ObjectData for CapabilityData {
    fn event(
        self: Arc<Self>,
        backend: &Backend,
        msg: Message<ObjectId, OwnedFd>,
    ) -> Option<Arc<dyn ObjectData>> {
        // The backend drops its protocol lock around this call, so parsing
        // (which looks the object up) is safe here.
        let conn = Connection::from_backend(backend.clone());
        if let Ok((_, eclipse_glass_manager_v1::Event::Capability { available })) =
            EclipseGlassManagerV1::parse_event(&conn, msg)
        {
            if store_flip(&AVAILABLE, available != 0) {
                // A full slot already holds a wake, and the redraw it causes
                // reads the value just stored, so a dropped send loses nothing.
                let _ = wake().tx.try_send(());
            }
        }
        None
    }

    fn destroyed(&self, _: ObjectId) {}
}

/// Store a capability value and report whether it changed. Pure, so the wake
/// rule is testable without a compositor.
fn store_flip(flag: &AtomicBool, available: bool) -> bool {
    flag.swap(available, Ordering::Relaxed) != available
}

/// A capability flip, handed from the reader to the app's subscription. One
/// slot: a flip while one is pending adds nothing.
struct Wake {
    tx: mpsc::SyncSender<()>,
    rx: Mutex<Option<mpsc::Receiver<()>>>,
}

fn wake() -> &'static Wake {
    static WAKE: OnceLock<Wake> = OnceLock::new();
    WAKE.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        Wake {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    })
}

/// Bind `eclipse_glass_manager_v1` on `globals`' connection at the highest
/// version in `versions` the compositor offers, with [`CapabilityData`] as its
/// object data. `None` when the global is absent or older than `versions`.
fn bind_manager(globals: &GlobalList, versions: RangeInclusive<u32>) -> Option<EclipseGlassManagerV1> {
    let interface = EclipseGlassManagerV1::interface();
    let (name, offered) = globals.contents().with_list(|list| {
        list.iter()
            .find(|g| g.interface == interface.name)
            .map(|g| (g.name, g.version))
    })?;
    if offered < *versions.start() {
        return None;
    }
    let version = offered.min(*versions.end());
    globals
        .registry()
        .send_constructor(
            wl_registry::Request::Bind {
                name,
                id: (interface, version),
            },
            Arc::new(CapabilityData),
        )
        .ok()
}

impl Dispatch<EclipseGlassSurfaceV1, ()> for Dispatcher {
    fn event(
        _: &mut Self,
        _: &EclipseGlassSurfaceV1,
        _: eclipse_glass_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

struct Entry {
    glass: EclipseGlassSurfaceV1,
    /// What was last sent, so an unchanged frame sends nothing.
    last: Vec<u8>,
    /// The joins last sent with `last`.
    last_joins: Vec<u8>,
    /// The clip last sent (`set_clip`, v2).
    last_clip: Option<[i32; 4]>,
    /// The bevel scale last sent (`set_bevel_scale`, v4), 1.0 until changed.
    last_bevel_scale: f32,
}

struct Shared {
    /// Keeps a foreign (winit) display's wrapper alive for the queue below.
    #[allow(dead_code)]
    conn: Option<Connection>,
    queue: EventQueue<Dispatcher>,
    manager: Option<EclipseGlassManagerV1>,
    surfaces: HashMap<window::Id, Entry>,
}

thread_local! {
    // The event loop, the hook and every draw run on one thread.
    //
    // Never dropped: this slot is torn down by `exit()` after winit has already
    // closed its display, and dropping the proxies then calls
    // `wl_proxy_destroy` on freed memory (ec-settings segfaulted on every close).
    // The process is going away; the compositor reaps the objects with the socket.
    static SHARED: RefCell<Option<ManuallyDrop<Shared>>> = const { RefCell::new(None) };
    static FRAME: RefCell<GlassPanes> = RefCell::new(GlassPanes::default());
    // The fade and lift of the subtree being drawn ([`with_fade`]): ground
    // opacity scale and vertical offset, applied to every pane pushed.
    static FADE: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1.0, 0.0)) };
    // The clip rectangle of this frame's `CLIPPED` panes (x, y, w, h), sent as `set_clip`.
    static FRAME_CLIP: std::cell::Cell<Option<[i32; 4]>> = const { std::cell::Cell::new(None) };
    // Visible bounds (surface-local) of the scroll region being drawn, if any.
    static CLIP: std::cell::Cell<Option<Rectangle>> = const { std::cell::Cell::new(None) };
    // Counts the frames drawn on this thread, so a [`Joint`] knows its index is this frame's.
    static FRAME_NO: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Where a pane drawn inside a scroll region lands on the surface.
///
/// iced's scrollable draws its content translated by the scroll offset and
/// hands the content a viewport of `visible + offset`, so
/// `viewport.position - clip.position` is the offset. The pane moves by it
/// and is cut to `clip` (the scrollable's visible bounds); `None` when
/// nothing of it shows. This is the v1 fallback: a cut edge keeps its corner
/// radius. A v2 compositor gets [`scrolled_full`] and the clip instead
/// (ADR 0127), so the cut edge is straight.
pub fn scrolled(rect: Rectangle, viewport: &Rectangle, clip: &Rectangle) -> Option<Rectangle> {
    scrolled_full(rect, viewport, clip)?.intersection(clip)
}

/// The pane moved by the scroll offset, whole and uncut; `None` when none of
/// it falls inside `clip`.
pub fn scrolled_full(rect: Rectangle, viewport: &Rectangle, clip: &Rectangle) -> Option<Rectangle> {
    let off = Vector::new(viewport.x - clip.x, viewport.y - clip.y);
    let moved = Rectangle {
        x: rect.x - off.x,
        y: rect.y - off.y,
        ..rect
    };
    moved.intersection(clip).map(|_| moved)
}

/// The clip as the integer rectangle `set_clip` carries; `None` if it is empty.
fn clip_ints(clip: &Rectangle) -> Option<[i32; 4]> {
    let (x0, y0) = (clip.x.round() as i32, clip.y.round() as i32);
    let (x1, y1) = (
        (clip.x + clip.width).round() as i32,
        (clip.y + clip.height).round() as i32,
    );
    (x1 > x0 && y1 > y0 && clip.x.is_finite() && clip.y.is_finite()).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// Whether the compositor bound for the frame in progress takes `set_clip`.
static CLIP_OK: AtomicBool = AtomicBool::new(false);

/// [`push`] for a pane whose `rect` is in the coordinates its widget was laid
/// out in, drawn with `viewport`. Outside a [`scroll_region`] that is
/// surface-local already and the pane is pushed as is. Returns the pane's index
/// for [`join`], `None` when it was cut away or dropped.
pub fn push_in(mut pane: Pane, viewport: &Rectangle) -> Option<usize> {
    if let Some(clip) = CLIP.with(|c| c.get()) {
        if CLIP_OK.load(Ordering::Relaxed) {
            // v2: the whole box plus the clip; the compositor cuts it straight.
            let ints = clip_ints(&clip)?;
            pane.rect = scrolled_full(pane.rect, viewport, &clip)?;
            pane.state |= CLIPPED;
            let (_, dy) = FADE.with(|f| f.get());
            FRAME_CLIP.with(|c| c.set(Some([ints[0], ints[1] + dy.round() as i32, ints[2], ints[3]])));
        } else {
            pane.rect = scrolled(pane.rect, viewport, &clip)?;
        }
    }
    push(pane)
}

/// Connect to the compositor, bind `eclipse_glass_manager_v1` if it is
/// offered to this client, and return the connection for the layer-shell
/// runtime to share (`Settings::with_connection`). `None` means no
/// connection could be made; the caller then runs with its own, unchanged.
///
/// Call on the thread that runs the event loop, before it starts.
pub fn bootstrap() -> Option<Connection> {
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<Dispatcher>(&conn).ok()?;
    // Up to v4: a v2 bind has no `set_joins`, a v3 bind no `set_bevel_scale`.
    let manager = bind_manager(&globals, 1..=4);
    CLIP_OK.store(
        manager.as_ref().is_some_and(|m| m.version() >= 2),
        Ordering::Relaxed,
    );
    JOINS_OK.store(
        manager.as_ref().is_some_and(|m| m.version() >= JOINS_SINCE),
        Ordering::Relaxed,
    );
    if manager.is_some() {
        // The capability event rides the bind: take it before the first frame.
        let _ = queue.roundtrip(&mut Dispatcher);
    }
    SHARED.with(|s| {
        *s.borrow_mut() = Some(ManuallyDrop::new(Shared {
            conn: None,
            queue,
            manager,
            surfaces: HashMap::new(),
        }));
    });
    Some(conn)
}

/// One-line layer-shell setup: [`bootstrap`] plus the surface hook.
/// Pass `iced_layershell::set_surface_hook`; hand the result to
/// `Settings { with_connection: conn.map(Into::into), .. }`. Fail-soft.
pub fn setup(set_hook: fn(fn(window::Id, &WlSurface))) -> Option<Connection> {
    let conn = bootstrap();
    set_hook(surface_created);
    conn
}

/// The `iced_layershell::set_surface_hook` callback: a window's layer surface
/// now exists, so it gets its glass object.
pub fn surface_created(id: window::Id, surface: &WlSurface) {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let Some(sh) = s.as_mut() else { return };
        let Some(manager) = sh.manager.as_ref() else {
            return;
        };
        let glass = manager.get_glass(surface, &sh.queue.handle(), ());
        sh.surfaces.insert(
            id,
            Entry {
                glass,
                last: Vec::new(),
                last_joins: Vec::new(),
                last_clip: None,
                last_bevel_scale: BEVEL_SCALE_DEFAULT,
            },
        );
    });
}

/// A window is gone: destroy its glass object and forget its entry.
/// For apps that open a window per use and so see one id per use; without it
/// the map grows by one entry per window for the process's life. Safe to call
/// for an id with no entry.
pub fn surface_closed(id: window::Id) {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let Some(sh) = s.as_mut() else { return };
        if let Some(entry) = sh.surfaces.remove(&id) {
            entry.glass.destroy();
        }
    });
}

/// For a surface whose toolkit gives no connection to share and no
/// `window::run` (`iced_sessionlock`'s lock surfaces): bind the manager on a
/// private queue of the surface's own connection and give the surface its glass
/// object. Call from the vendored `iced_sessionlock::set_surface_hook`, once per
/// output; the first call binds, the rest only add surfaces. Fail-soft: any
/// failure leaves [`available`] false. Runs before the first frame is drawn and
/// round-trips the bind, so the capability is known before that frame.
pub fn attach_surface(id: window::Id, surface: &WlSurface) -> bool {
    let Some(backend) = surface.backend().upgrade() else {
        return false;
    };
    let conn = Connection::from_backend(backend);
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_none() {
            let Ok((globals, mut queue)) = registry_queue_init::<Dispatcher>(&conn) else {
                return false;
            };
            let manager = bind_manager(&globals, 1..=1);
            if manager.is_some() {
                let _ = queue.roundtrip(&mut Dispatcher);
            }
            *s = Some(ManuallyDrop::new(Shared {
                conn: Some(conn),
                queue,
                manager,
                surfaces: HashMap::new(),
            }));
        }
        let Some(sh) = s.as_mut() else { return false };
        let Some(manager) = sh.manager.as_ref() else {
            return false;
        };
        let glass = manager.get_glass(surface, &sh.queue.handle(), ());
        sh.surfaces.insert(
            id,
            Entry {
                glass,
                last: Vec::new(),
                last_joins: Vec::new(),
                last_clip: None,
                last_bevel_scale: BEVEL_SCALE_DEFAULT,
            },
        );
        if let Some(c) = sh.conn.as_ref() {
            let _ = c.flush();
        }
        available()
    })
}

/// Add a pane to the frame being drawn. A no-op while glass is unavailable.
/// Returns the pane's index in this frame, for [`join`]; `None` when nothing
/// was added (glass unavailable, fully faded out, or the pane was dropped).
pub fn push(mut pane: Pane) -> Option<usize> {
    if !available() {
        return None;
    }
    let (alpha, dy) = FADE.with(|f| f.get());
    if alpha <= 0.0 {
        return None;
    }
    pane.alpha = (f32::from(pane.alpha) * alpha.min(1.0)).round() as u8;
    pane.rect.y += dy;
    FRAME.with(|f| f.borrow_mut().push(&pane))
}

/// Draw panes `a` and `b` of the frame being drawn (indices [`push`] returned)
/// as one shape with a concave fillet of `radius` logical px where they meet
/// (ADR 0130). Joins chain. A no-op while glass is unavailable. Against a
/// compositor older than protocol v3 the joins are not sent and the panes draw
/// apart as before, so a caller needs no fallback of its own; the two panes
/// should still look right side by side.
pub fn join(a: usize, b: usize, radius: f32) {
    if !available() {
        return;
    }
    FRAME.with(|f| f.borrow_mut().join(a, b, radius));
}

/// Run `draw` with every pane it pushes faded to `alpha` (`0.0..=1.0`) and
/// moved down by `dy`, nested fades multiplying: the compositor's half of a
/// subtree that fades or rises in ([`crate::widget::Fade`]).
pub fn with_fade<R>(alpha: f32, dy: f32, draw: impl FnOnce() -> R) -> R {
    let prev = FADE.with(|f| f.get());
    FADE.with(|f| f.set((prev.0 * alpha.clamp(0.0, 1.0), prev.1 + dy)));
    let out = draw();
    FADE.with(|f| f.set(prev));
    out
}

fn begin() {
    FRAME.with(|f| f.borrow_mut().clear());
    FRAME_CLIP.with(|c| c.set(None));
    FRAME_NO.with(|n| n.set(n.get().wrapping_add(1)));
}

/// Send the frame's panes for `id` if they changed. Runs in draw, ahead of
/// the present that commits the surface, so the compositor latches panes and
/// buffer together.
fn finish(id: Option<window::Id>) {
    SHARED.with(|s| {
        let mut s = s.borrow_mut();
        let Some(sh) = s.as_mut() else { return };
        // Pick up capability changes the shared connection delivered.
        let _ = sh.queue.dispatch_pending(&mut Dispatcher);
        // `None`: a single-window app, whose view is not told its id.
        let key = match id {
            Some(id) => id,
            None if sh.surfaces.len() == 1 => *sh.surfaces.keys().next().unwrap(),
            None => return,
        };
        let Some(entry) = sh.surfaces.get_mut(&key) else {
            return;
        };
        // The clip rides with the panes it cuts: set only when it changed, and
        // only to a compositor that has it (a v1 object never gets the request).
        let clip = FRAME_CLIP.with(|c| c.get());
        if clip != entry.last_clip && entry.glass.version() >= 2 {
            let k = ui_scale();
            let [x, y, w, h] = clip.unwrap_or([0; 4]).map(|v| (v as f32 * k).round() as i32);
            entry.glass.set_clip(x, y, w, h);
            entry.last_clip = clip;
        }
        // The bevel scale rides with the panes (ADR 0141): set only when it
        // changed, and only to a compositor at v4 (a lower object never gets it).
        let scale = bevel_scale();
        if scale != entry.last_bevel_scale && entry.glass.version() >= BEVEL_SCALE_SINCE {
            entry.glass.set_bevel_scale(f64::from(scale));
            entry.last_bevel_scale = scale;
        }
        FRAME.with(|f| {
            let f = f.borrow();
            // Joins only go to a v3 compositor; a lower one never sees them.
            let joins: &[u8] = if entry.glass.version() >= 3 {
                f.joins_bytes()
            } else {
                &[]
            };
            if entry.last == f.as_bytes() && entry.last_joins == joins {
                return;
            }
            if f.dropped() > 0 {
                eprintln!(
                    "ec-ui glass: {} pane(s) past the {MAX_PANES} cap dropped (the last drawn)",
                    f.dropped()
                );
            }
            entry.last.clear();
            entry.last.extend_from_slice(f.as_bytes());
            entry.glass.set_panes(f.as_bytes().to_vec());
            // `set_panes` clears the pending joins, so they follow it every time.
            entry.last_joins.clear();
            entry.last_joins.extend_from_slice(joins);
            if !joins.is_empty() {
                entry.glass.set_joins(joins.to_vec());
            }
        });
        // A foreign (xdg) display is flushed by winit at present; the
        // layer-shell runtime flushes its own. This is belt and braces.
        if let Some(c) = sh.conn.as_ref() {
            let _ = c.flush();
        }
    });
}

// ---- xdg windows (plain iced, no iced_layershell) -------------------------

static XDG_DONE: AtomicBool = AtomicBool::new(false);

/// For a plain iced window (`ec-settings`): a subscription that yields the
/// window id until [`attach_window`] has run once. Map it to a message and
/// answer that message with `attach_window(id)`:
///
/// ```ignore
/// subs.push(ec_ui::glass::xdg_window().map(Message::GlassWindow));
/// Message::GlassWindow(id) => ec_ui::glass::attach_window(id).map(|_| Message::GlassReady),
/// Message::GlassReady => Task::none(), // any update makes iced redraw
/// ```
pub fn xdg_window() -> iced::Subscription<window::Id> {
    iced::event::listen_with(|_event, _status, id| (!XDG_DONE.load(Ordering::Relaxed)).then_some(id))
}

/// Bind the glass manager for window `id` through its raw `wl_display` and
/// `wl_surface`, on a private queue of winit's own connection. Fail-soft:
/// any failure (not Wayland, no global, not allowlisted) leaves
/// [`available`] false. The result is `true` once glass is on. The first
/// frame is drawn before this runs, so panes land one frame late: the task's
/// answer message makes iced redraw, and that frame carries them.
pub fn attach_window(id: window::Id) -> iced::Task<bool> {
    if XDG_DONE.swap(true, Ordering::Relaxed) {
        return iced::Task::none();
    }
    iced::window::run(id, move |w| attach_raw(id, w))
}

fn attach_raw(id: window::Id, w: &dyn window::Window) -> bool {
    use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
    let (Ok(d), Ok(s)) = (w.display_handle(), w.window_handle()) else {
        return false;
    };
    let (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(s)) = (d.as_raw(), s.as_raw()) else {
        return false;
    };
    // SAFETY: both pointers come from winit through raw-window-handle for this
    // process's own window and are live while `run`'s closure executes; the
    // display outlives the window. The interface check in `from_ptr` rejects
    // a pointer that is not a wl_surface.
    let (conn, surface) = unsafe {
        let backend = wayland_backend::client::Backend::from_foreign_display(d.display.as_ptr().cast());
        let conn = Connection::from_backend(backend);
        let Ok(oid) =
            wayland_backend::client::ObjectId::from_ptr(WlSurface::interface(), s.surface.as_ptr().cast())
        else {
            return false;
        };
        let Ok(surface) = WlSurface::from_id(&conn, oid) else {
            return false;
        };
        (conn, surface)
    };
    let Ok((globals, queue)) = registry_queue_init::<Dispatcher>(&conn) else {
        return false;
    };
    let qh = queue.handle();
    let Some(manager) = bind_manager(&globals, 1..=4) else {
        return false;
    };
    CLIP_OK.store(manager.version() >= 2, Ordering::Relaxed);
    JOINS_OK.store(manager.version() >= JOINS_SINCE, Ordering::Relaxed);
    let mut queue = queue;
    let _ = queue.roundtrip(&mut Dispatcher);
    let glass = manager.get_glass(&surface, &qh, ());
    let mut surfaces = HashMap::new();
    surfaces.insert(
        id,
        Entry {
            glass,
            last: Vec::new(),
            last_joins: Vec::new(),
            last_clip: None,
            last_bevel_scale: BEVEL_SCALE_DEFAULT,
        },
    );
    SHARED.with(|sh| {
        *sh.borrow_mut() = Some(ManuallyDrop::new(Shared {
            conn: Some(conn),
            queue,
            manager: Some(manager),
            surfaces,
        }));
    });
    available()
}

// ---- capability flips -----------------------------------------------------

/// Yield `on_change()` each time the compositor flips the glass capability
/// (`decoration.blur.mode` between glass and anything else). Batch it into the
/// app's `subscription()`, map nothing, and ignore the message in `update`.
/// In an iced_layershell app any message redraws every window, so every pane
/// re-reads [`available`] for the new mode (GLASS-04). Nothing is sent for a
/// value that did not change, so this costs nothing on the socket's other
/// traffic.
///
/// ```ignore
/// subs.push(ec_ui::glass::capability_changes(|| Message::GlassCapability));
/// Message::GlassCapability => Task::none(),
/// ```
///
/// Once per process: the flips are handed to the first stream started.
pub fn capability_changes<M: Send + 'static>(on_change: fn() -> M) -> iced::Subscription<M> {
    iced::Subscription::run_with(on_change, capability_stream::<M>)
}

fn capability_stream<M: Send + 'static>(on_change: &fn() -> M) -> impl iced::futures::Stream<Item = M> {
    let on_change = *on_change;
    iced::stream::channel(4, async move |sender| {
        std::thread::spawn(move || {
            use iced::futures::{executor::block_on, SinkExt};
            let Some(rx) = wake().rx.lock().ok().and_then(|mut r| r.take()) else {
                return;
            };
            let mut sender = sender;
            while rx.recv().is_ok() {
                if block_on(sender.send(on_change())).is_err() {
                    return;
                }
            }
        });
    })
}

// ---- the root widget -----------------------------------------------------

/// Wrap a window's root element: clears the frame before the content draws
/// and sends what the content pushed once it has.
pub fn root<'a, Message>(
    id: window::Id,
    content: impl Into<Element<'a, Message, Theme>>,
) -> Root<'a, Message> {
    Root {
        id: Some(id),
        content: content.into(),
        animating: false,
        lens: None,
    }
}

/// [`root`] for a single-window app whose `view` is not given its window id
/// (`iced::application`, `iced_layershell` `application`): the app's only
/// glass surface is the one meant.
pub fn root_sole<'a, Message>(content: impl Into<Element<'a, Message, Theme>>) -> Root<'a, Message> {
    Root {
        id: None,
        content: content.into(),
        animating: false,
        lens: None,
    }
}

/// See [`root`].
pub struct Root<'a, Message> {
    id: Option<window::Id>,
    content: Element<'a, Message, Theme>,
    /// Keep the window redrawing frame after frame (see [`Root::animating`]).
    animating: bool,
    /// A window-sized lens pane drawn first, `(radius, bezel)` (see [`Root::lens`]).
    lens: Option<(f32, f32)>,
}

impl<Message> Root<'_, Message> {
    /// Draw the whole window as one lens pane with a `bezel` px bend band
    /// (at least 24 to count as a sheet lens for the compositor, which then
    /// keeps most of the lens strength at window size). The pane takes the
    /// place of the compositor's window glass, so the window edge is bent by
    /// the lens preset rather than the regular window bevel. Opt-in: a root
    /// without it draws exactly as before.
    pub fn lens(mut self, radius: f32, bezel: f32) -> Self {
        self.lens = Some((radius, bezel));
        self
    }

    /// While `on`, ask for a redraw after every redraw, so a subscription on
    /// `window::frames()` keeps ticking: iced does not redraw on its own
    /// between events, and a surface with no input (a lock screen) would
    /// otherwise never advance an entrance. Off, nothing is requested.
    pub fn animating(mut self, on: bool) -> Self {
        self.animating = on;
        self
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Root<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if self.animating && matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            shell.request_redraw();
        }
        self.content
            .as_widget_mut()
            .update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        begin();
        let lens = self.lens.filter(|_| available());
        LENS_ROOT.store(lens.is_some(), Ordering::Relaxed);
        if let Some((radius, bezel)) = lens {
            push(Pane::new(layout.bounds(), radius, CellTone::Plain).bezel(bezel));
        }
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
        finish(self.id);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

/// Wrap a `scrollable` so panes drawn inside it are placed by its scroll
/// offset and cut to its visible bounds ([`push_in`]). One level: a scroll
/// region inside another is not supported.
pub fn scroll_region<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    Element::new(ScrollRegion {
        content: content.into(),
    })
}

struct ScrollRegion<'a, Message> {
    content: Element<'a, Message, Theme>,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for ScrollRegion<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content
            .as_widget_mut()
            .update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        // The scrollable's own visible bounds (its draw does the same).
        let prev = CLIP.with(|c| c.replace(layout.bounds().intersection(viewport)));
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
        CLIP.with(|c| c.set(prev));
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a, Message: 'a> From<Root<'a, Message>> for Element<'a, Message, Theme> {
    fn from(root: Root<'a, Message>) -> Self {
        Element::new(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], i: usize) -> u32 {
        u32::from_ne_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
    }

    #[test]
    fn a_record_is_nine_fields_in_protocol_order() {
        let mut p = GlassPanes::default();
        let pane = Pane::new(
            Rectangle::new(iced::Point::new(-3.0, 4.4), Size::new(100.4, 28.0)),
            14.0,
            CellTone::Away,
        )
        .bezel(2.0)
        .alpha(200)
        .status(button::Status::Pressed);
        p.push(&pane);
        let b = p.as_bytes();
        assert_eq!(b.len(), RECORD_BYTES);
        assert_eq!(i32::from_ne_bytes(b[0..4].try_into().unwrap()), -3);
        assert_eq!(u32_at(b, 1), 4);
        assert_eq!(u32_at(b, 2), 100);
        assert_eq!(u32_at(b, 3), 28);
        assert_eq!(u32_at(b, 4), 14);
        assert_eq!(u32_at(b, 5), 2);
        assert_eq!(u32_at(b, 6), 2);
        assert_eq!(u32_at(b, 7), HOVERED | PRESSED);
        assert_eq!(u32_at(b, 8), 200);
    }

    #[test]
    fn push_returns_each_panes_index_and_none_for_a_dropped_one() {
        let mut p = GlassPanes::default();
        let ok = |x: f32| {
            Pane::new(
                Rectangle::new(iced::Point::new(x, 0.0), Size::new(10.0, 10.0)),
                2.0,
                CellTone::Plain,
            )
        };
        assert_eq!(p.push(&ok(0.0)), Some(0));
        let empty = Pane::new(
            Rectangle::new(iced::Point::ORIGIN, Size::new(0.0, 10.0)),
            2.0,
            CellTone::Plain,
        );
        assert_eq!(p.push(&empty), None);
        assert_eq!(p.push(&ok(20.0)), Some(1), "a dropped pane takes no index");
    }

    #[test]
    fn a_join_is_three_fields_and_chains() {
        let mut p = GlassPanes::default();
        for x in [0.0, 10.0, 20.0] {
            p.push(&Pane::new(
                Rectangle::new(iced::Point::new(x, 0.0), Size::new(10.0, 10.0)),
                2.0,
                CellTone::Plain,
            ));
        }
        p.join(0, 1, 16.0);
        p.join(1, 2, 200.0);
        let b = p.joins_bytes();
        assert_eq!(b.len(), 2 * JOIN_BYTES);
        assert_eq!([u32_at(b, 0), u32_at(b, 1), u32_at(b, 2)], [0, 1, 16]);
        assert_eq!(
            [u32_at(b, 3), u32_at(b, 4), u32_at(b, 5)],
            [1, 2, 64],
            "the radius is capped at 64"
        );
        p.clear();
        assert!(p.joins_bytes().is_empty(), "a new frame starts with no joins");
    }

    #[test]
    fn a_join_the_compositor_would_reject_is_dropped_here() {
        let mut p = GlassPanes::default();
        for x in [0.0, 10.0] {
            p.push(&Pane::new(
                Rectangle::new(iced::Point::new(x, 0.0), Size::new(10.0, 10.0)),
                2.0,
                CellTone::Plain,
            ));
        }
        p.join(0, 0, 8.0);
        p.join(0, 2, 8.0);
        p.join(5, 1, 8.0);
        p.join(0, 1, f32::NAN);
        assert_eq!(p.join_count(), 0);
        for _ in 0..(MAX_JOINS + 3) {
            p.join(0, 1, 8.0);
        }
        assert_eq!(p.join_count(), MAX_JOINS);
    }

    #[test]
    fn tones_follow_the_protocol_enum() {
        assert_eq!(
            [
                CellTone::Plain,
                CellTone::Focused,
                CellTone::Away,
                CellTone::Latent
            ]
            .map(tone_code),
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn status_sets_state_bits() {
        let r = Rectangle::new(iced::Point::ORIGIN, Size::new(1.0, 1.0));
        let s = |st| Pane::new(r, 0.0, CellTone::Plain).status(st).state;
        assert_eq!(s(button::Status::Active), 0);
        assert_eq!(s(button::Status::Hovered), HOVERED);
        assert_eq!(s(button::Status::Pressed), HOVERED | PRESSED);
    }

    #[test]
    fn the_collector_caps_at_sixty_four_and_drops_empty_boxes() {
        let mut p = GlassPanes::default();
        let ok = Pane::new(
            Rectangle::new(iced::Point::ORIGIN, Size::new(10.0, 10.0)),
            4.0,
            CellTone::Plain,
        );
        for _ in 0..80 {
            p.push(&ok);
        }
        assert_eq!(p.len(), MAX_PANES);
        assert_eq!(p.as_bytes().len(), MAX_PANES * RECORD_BYTES);
        assert_eq!(p.dropped(), 80 - MAX_PANES);
        let mut q = GlassPanes::default();
        q.push(&Pane {
            rect: Rectangle::new(iced::Point::ORIGIN, Size::new(0.0, 10.0)),
            ..ok
        });
        q.push(&Pane {
            rect: Rectangle::new(iced::Point::ORIGIN, Size::new(-5.0, 10.0)),
            ..ok
        });
        q.push(&Pane {
            radius: f32::NAN,
            ..ok
        });
        assert!(q.is_empty());
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rectangle {
        Rectangle::new(iced::Point::new(x, y), Size::new(w, h))
    }

    #[test]
    fn scrolling_moves_a_pane_up_by_the_offset() {
        let clip = rect(200.0, 50.0, 400.0, 300.0);
        // 120 px scrolled: the content viewport starts 120 below the clip.
        let vp = rect(200.0, 170.0, 400.0, 300.0);
        let got = scrolled(rect(210.0, 250.0, 100.0, 40.0), &vp, &clip).unwrap();
        assert_eq!(got, rect(210.0, 130.0, 100.0, 40.0));
    }

    #[test]
    fn unscrolled_is_identity_inside_the_clip() {
        let clip = rect(200.0, 50.0, 400.0, 300.0);
        let r = rect(210.0, 60.0, 100.0, 40.0);
        assert_eq!(scrolled(r, &clip, &clip), Some(r));
    }

    #[test]
    fn a_pane_is_cut_to_the_visible_bounds_and_dropped_outside() {
        let clip = rect(200.0, 50.0, 400.0, 300.0);
        let vp = rect(200.0, 170.0, 400.0, 300.0);
        // Straddles the top edge: on screen y = 30..70, visible 50..70.
        let top = scrolled(rect(210.0, 150.0, 100.0, 40.0), &vp, &clip).unwrap();
        assert_eq!(top, rect(210.0, 50.0, 100.0, 20.0));
        // Straddles the bottom edge: on screen y = 330..370, visible 330..350.
        let bot = scrolled(rect(210.0, 450.0, 100.0, 40.0), &vp, &clip).unwrap();
        assert_eq!(bot, rect(210.0, 330.0, 100.0, 20.0));
        // Wholly above and wholly below.
        assert_eq!(scrolled(rect(210.0, 100.0, 100.0, 40.0), &vp, &clip), None);
        assert_eq!(scrolled(rect(210.0, 600.0, 100.0, 40.0), &vp, &clip), None);
    }

    #[test]
    fn scrolled_full_keeps_the_whole_box_and_drops_only_outside() {
        let clip = rect(200.0, 50.0, 400.0, 300.0);
        let vp = rect(200.0, 170.0, 400.0, 300.0);
        // Straddles the top edge: the box is whole, on screen y = 30..70.
        assert_eq!(
            scrolled_full(rect(210.0, 150.0, 100.0, 40.0), &vp, &clip),
            Some(rect(210.0, 30.0, 100.0, 40.0))
        );
        assert_eq!(scrolled_full(rect(210.0, 100.0, 100.0, 40.0), &vp, &clip), None);
        assert_eq!(scrolled_full(rect(210.0, 600.0, 100.0, 40.0), &vp, &clip), None);
    }

    #[test]
    fn the_clip_rounds_to_ints_and_an_empty_one_is_none() {
        assert_eq!(clip_ints(&rect(10.4, 20.6, 100.0, 50.0)), Some([10, 21, 100, 50]));
        assert_eq!(clip_ints(&rect(10.0, 20.0, 0.0, 50.0)), None);
        assert_eq!(clip_ints(&rect(f32::NAN, 0.0, 10.0, 10.0)), None);
    }

    /// The v2 path sends the whole pane flagged `CLIPPED` plus the clip; a v1
    /// compositor gets today's cut pane and no flag, and no clip.
    #[test]
    fn push_in_sends_the_whole_pane_on_v2_and_the_cut_one_on_v1() {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        AVAILABLE.store(true, Ordering::Relaxed);
        let clip = rect(200.0, 50.0, 400.0, 300.0);
        let vp = rect(200.0, 170.0, 400.0, 300.0);
        let pane = Pane::new(rect(210.0, 150.0, 100.0, 40.0), 8.0, CellTone::Plain);
        let field = |bytes: &[u8], i: usize| i32::from_ne_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        for v2 in [true, false] {
            CLIP_OK.store(v2, Ordering::Relaxed);
            begin();
            CLIP.with(|c| c.set(Some(clip)));
            push_in(pane, &vp);
            CLIP.with(|c| c.set(None));
            FRAME.with(|f| {
                let f = f.borrow();
                assert_eq!(f.len(), 1);
                let b = f.as_bytes();
                if v2 {
                    assert_eq!((field(b, 1), field(b, 3)), (30, 40), "the whole box");
                    assert_eq!(field(b, 7) as u32 & CLIPPED, CLIPPED);
                } else {
                    assert_eq!((field(b, 1), field(b, 3)), (50, 20), "cut to the viewport");
                    assert_eq!(field(b, 7) as u32 & CLIPPED, 0);
                }
            });
            assert_eq!(FRAME_CLIP.with(|c| c.get()), v2.then_some([200, 50, 400, 300]));
        }
        // A pane wholly outside is dropped on both.
        for v2 in [true, false] {
            CLIP_OK.store(v2, Ordering::Relaxed);
            begin();
            CLIP.with(|c| c.set(Some(clip)));
            push_in(
                Pane::new(rect(210.0, 100.0, 100.0, 40.0), 8.0, CellTone::Plain),
                &vp,
            );
            CLIP.with(|c| c.set(None));
            assert!(FRAME.with(|f| f.borrow().is_empty()));
        }
        AVAILABLE.store(false, Ordering::Relaxed);
        CLIP_OK.store(false, Ordering::Relaxed);
    }

    #[test]
    fn clear_keeps_the_buffer() {
        let mut p = GlassPanes::default();
        let ok = Pane::new(
            Rectangle::new(iced::Point::ORIGIN, Size::new(10.0, 10.0)),
            4.0,
            CellTone::Plain,
        );
        p.push(&ok);
        let cap = p.bytes.capacity();
        p.clear();
        assert!(p.is_empty());
        assert_eq!(p.bytes.capacity(), cap);
    }

    /// A joint names the pane its publisher drew this frame and nothing else:
    /// a frame later, the index is stale and must not join some other pane.
    #[test]
    fn a_joint_names_only_this_frames_pane() {
        let joint = Joint::default();
        assert_eq!(joint.this_frame(), None);
        begin();
        joint.publish(Some(3));
        assert_eq!(joint.this_frame(), Some(3));
        let clone = joint.clone();
        assert_eq!(clone.this_frame(), Some(3), "a clone shares the slot");
        joint.publish(None);
        assert_eq!(joint.this_frame(), None);
        joint.publish(Some(5));
        begin();
        assert_eq!(
            joint.this_frame(),
            None,
            "an index from an earlier frame is stale"
        );
    }

    #[test]
    fn only_a_capability_flip_wakes_the_app() {
        let flag = AtomicBool::new(false);
        assert!(store_flip(&flag, true), "the bind's first value is a flip");
        assert!(!store_flip(&flag, true), "the same value again is not");
        assert!(
            store_flip(&flag, false),
            "blur mode back to a client ground flips"
        );
        assert!(!store_flip(&flag, false));
        assert!(!flag.load(Ordering::Relaxed));
    }
}
