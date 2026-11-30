// SPDX-License-Identifier: AGPL-3.0-only
//! Capture rendering with redaction (COMP-02 §7, §8).
//!
//! Capture never reuses the on-screen pass list. It builds its own, and a
//! surface classified sensitive is *excluded from that list* — a solid
//! placeholder of its geometry is drawn instead, so the pixels never reach the
//! target buffer at all. The decision is recorded in [`Redacted`] before any
//! GPU work, so tests can assert on it without reading pixels.
//!
//! Trusted UI (the capture indicator, the lock screen) is drawn by the
//! backends, never here, so it cannot be captured by construction.

use smithay::{
    backend::renderer::{damage::OutputDamageTracker, gles::GlesRenderer, Bind, ExportMem, Offscreen},
    desktop::{layer_map_for_output, Window},
    output::Output,
    reexports::{
        wayland_protocols::ext::image_copy_capture::v1::server::ext_image_copy_capture_frame_v1::{
            self, ExtImageCopyCaptureFrameV1,
        },
        wayland_protocols_wlr::screencopy::v1::server::zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        wayland_server::{
            protocol::{wl_buffer::WlBuffer, wl_output, wl_surface::WlSurface},
            Resource,
        },
    },
    utils::{Buffer as BufferCoord, Logical, Physical, Point, Rectangle, Scale, Transform},
    wayland::shell::wlr_layer::Layer,
};

use crate::{render::AbyssRenderElement, state::AbyssState};

/// The pixel format captured frames are handed to clients in. `Xbgr8888` maps
/// straight onto the GL ES read path (`RGBA`/`UNSIGNED_BYTE`), so the readback
/// needs no channel swizzle on the CPU.
pub const FORMAT: crate::backend::Fourcc = crate::backend::Fourcc::Xbgr8888;
/// The matching `wl_shm` format advertised to clients.
pub const SHM_FORMAT: smithay::reexports::wayland_server::protocol::wl_shm::Format =
    smithay::reexports::wayland_server::protocol::wl_shm::Format::Xbgr8888;

/// Opaque black. A redacted surface must not leak its shape's contents, and an
/// alpha-blended placeholder would let whatever is underneath show through.
const PLACEHOLDER: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Why a surface's pixels were withheld. Recorded alongside the rectangles so
/// the pass list says not just *what* was covered but *which rule* covered it —
/// the three fail-closed reasons are indistinguishable from the geometry alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedactReason {
    /// The surface itself is classified sensitive — it is in `state.sensitive`
    /// or its `app_id` is in `capture.redact_app_id`.
    Surface,
    /// The semantic tree is older than the surface's current generation. Its
    /// rectangles describe content that is no longer on screen, so they are not
    /// trusted and the whole surface is covered instead (COMP-02 §7).
    StaleTree,
    /// A `secret` node is known to exist but no tree places it — either no tree
    /// arrived at all, or the tree that did arrive omits it. Nothing can be
    /// located, so everything is covered. A tree from an untrusted source may
    /// not talk the compositor out of a secret it already knows about (the
    /// ratchet: app-declared sensitivity may only raise a class, never lower
    /// it).
    UnplacedSecret,
    /// The tree named `secret` nodes, but none of them intersected the surface
    /// after clipping. A rectangle outside its own surface is nonsense from an
    /// untrusted source; fail closed rather than emit no placeholder at all.
    NodesOutOfBounds,
    /// The tree was present and current: these are its `secret` node rectangles
    /// (S-05 §4) — a sub-region of an otherwise capturable surface.
    Nodes,
}

/// One redaction decision, recorded when the pass list is built.
///
/// `rects` is in compositor-logical space and is never empty: every reason
/// above covers *something*, and a decision that covered nothing would be a
/// silent leak rather than a redaction.
#[derive(Debug, Clone, PartialEq)]
pub struct Redacted {
    pub app_id: Option<String>,
    pub rects: Vec<Rectangle<i32, Logical>>,
    pub reason: RedactReason,
}

/// What the compositor knows about one surface's semantic tree (COMP-09).
///
/// `Absent` is deliberately distinct from `Present` with an empty node list:
/// "we have never heard from this surface" and "this surface told us it has no
/// secrets" lead to different decisions below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticTree {
    Absent,
    Present {
        /// The surface generation the tree was built against.
        generation: u64,
        /// `secret` node rectangles, in surface-local logical coordinates.
        secret: Vec<Rectangle<i32, Logical>>,
    },
}

/// What must be covered for a surface on node-granularity grounds.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeVerdict {
    /// Nothing at node granularity. Surface-level rules still apply.
    None,
    /// Fail closed: cover the entire surface, for this reason.
    WholeSurface(RedactReason),
    /// Cover these surface-local rectangles.
    Nodes(Vec<Rectangle<i32, Logical>>),
}

/// The fail-closed node-redaction decision (COMP-02 §7, amended by VOL2 §A-10).
///
/// Kept separate from the element walk on purpose: it touches no renderer and
/// no Wayland object, so the corpus-C cases below are exercised directly. Arms
/// are in spec order, and each one that cannot place a rectangle confidently
/// escalates to the whole surface rather than trusting what it has.
pub fn resolve_nodes(tree: &SemanticTree, surface_generation: u64, secret_node_known: bool) -> NodeVerdict {
    match tree {
        // Stale first: a tree we *have* but cannot trust is the case a naive
        // implementation gets wrong, because it looks like a usable answer.
        SemanticTree::Present { generation, .. } if *generation < surface_generation => {
            NodeVerdict::WholeSurface(RedactReason::StaleTree)
        }
        // A known secret the tree cannot place is covered whole, whether the
        // tree is missing entirely or merely silent about it. The silent case
        // is the one that matters: it is the tree trying to lower a class.
        SemanticTree::Present { secret, .. } if secret.is_empty() && secret_node_known => {
            NodeVerdict::WholeSurface(RedactReason::UnplacedSecret)
        }
        SemanticTree::Absent if secret_node_known => NodeVerdict::WholeSurface(RedactReason::UnplacedSecret),
        SemanticTree::Present { secret, .. } if !secret.is_empty() => NodeVerdict::Nodes(secret.clone()),
        SemanticTree::Present { .. } | SemanticTree::Absent => NodeVerdict::None,
    }
}

/// Map surface-local node rectangles into compositor-logical space, clip them
/// to the surface, and escalate if nothing survives.
///
/// `origin` is where the surface tree's own (0, 0) lands on the output — *not*
/// the window's placed geometry origin, which differs by `geometry().loc` for
/// any client with CSD shadow insets. `clip` is the surface's full bounding box
/// in the same space, so a node sitting in the shadow margin is still covered.
/// The output transform is applied uniformly at render time, below this.
///
/// A rectangle straddling the edge is clipped, never dropped — dropping it
/// would uncover the half that is on screen. The empty-result escalation lives
/// here rather than at each call site so the "`rects` is never empty" invariant
/// on [`Redacted`] has exactly one place to hold.
fn node_rects(
    local: &[Rectangle<i32, Logical>],
    origin: Point<i32, Logical>,
    clip: Rectangle<i32, Logical>,
) -> (Vec<Rectangle<i32, Logical>>, RedactReason) {
    let rects: Vec<_> = local
        .iter()
        .filter_map(|r| Rectangle::new(r.loc + origin, r.size).intersection(clip))
        .filter(|r| r.size.w > 0 && r.size.h > 0)
        .collect();
    if rects.is_empty() {
        (vec![clip], RedactReason::NodesOutOfBounds)
    } else {
        (rects, RedactReason::Nodes)
    }
}

/// The semantic facts for a surface: its tree, and whether a `secret` node is
/// known to exist for it.
///
/// COMP-09's live tree (`protocols::semantic::capture_facts`). A surface with
/// no tree answers "absent, no secret known", never "present and empty",
/// which would tell [`resolve_nodes`] it had declared itself clean.
fn semantics_for(state: &AbyssState, surface: Option<&WlSurface>) -> (SemanticTree, u64, bool) {
    crate::protocols::semantic::capture_facts(state, surface)
}

/// Where a serviced capture reports back to.
///
/// Two capture protocols share this queue and the whole servicing path below
/// (ADR 0030); only the wire events differ, so the difference is confined to
/// this enum rather than duplicated through `service`.
#[derive(Debug, Clone, PartialEq)]
pub enum Sink {
    /// `zwlr_screencopy_v1` frame.
    Wlr(ZwlrScreencopyFrameV1),
    /// `ext_image_copy_capture_v1` frame.
    Ext(ExtImageCopyCaptureFrameV1),
}

impl Sink {
    pub fn is_alive(&self) -> bool {
        match self {
            Sink::Wlr(f) => f.is_alive(),
            Sink::Ext(f) => f.is_alive(),
        }
    }

    /// Report a runtime failure. The client must destroy the frame after this.
    pub fn failed(&self) {
        match self {
            Sink::Wlr(f) => f.failed(),
            Sink::Ext(f) => f.failed(ext_image_copy_capture_frame_v1::FailureReason::Unknown),
        }
    }

    /// Report success: the protocol-specific metadata, then `ready`.
    /// `transform` is the one [`copy_one`] rendered through.
    fn ready(
        &self,
        region: Rectangle<i32, Physical>,
        transform: Transform,
        with_damage: bool,
        now: std::time::Duration,
    ) {
        let (w, h) = (region.size.w.max(0) as u32, region.size.h.max(0) as u32);
        let secs = now.as_secs();
        let (hi, lo, nsec) = (
            (secs >> 32) as u32,
            (secs & 0xFFFF_FFFF) as u32,
            now.subsec_nanos(),
        );
        match self {
            Sink::Wlr(f) => {
                if with_damage {
                    f.damage(0, 0, w, h);
                }
                f.ready(hi, lo, nsec);
            }
            Sink::Ext(f) => {
                // The order the protocol requires: metadata, then ready.
                // The transform actually applied to the contents, so a client
                // can undo it. Claiming `Normal` hands winit's `Flipped180`
                // frame out upside down, and a rotated output's sideways.
                f.transform(wire_transform(transform));
                f.damage(0, 0, region.size.w, region.size.h);
                f.presentation_time(hi, lo, nsec);
                f.ready();
            }
        }
    }
}

/// A capture request waiting for a renderer. Holding this does not mean the
/// capture was authorised — nothing reaches this queue until the shared gate
/// in [`crate::protocols::standard::screencopy::decide`] has returned `Allow`.
pub struct Pending {
    pub sink: Sink,
    pub buffer: WlBuffer,
    pub output_id: u64,
    /// Region of the output to copy, output-local and physical.
    pub region: Rectangle<i32, Physical>,
    pub with_damage: bool,
    /// Bake the pointer cursor into the copy (`wlr_screencopy`'s
    /// `overlay_cursor`, COMP-02 §8). `ext_image_copy_capture_v1` frames never
    /// set this — that protocol's cursor mechanism is a separate session, not
    /// a flag on the main frame.
    pub overlay_cursor: bool,
}

/// Is this surface sensitive at *surface* granularity? Ratchet rule
/// (COMP-02 §7): every input may only *raise* the class, none can lower it, so
/// this stays a plain `or` — there is no branch in which a `false` term talks a
/// `true` term back down.
///
/// `tree_demands_surface` is the node path escalating: a stale or absent tree
/// (see [`resolve_nodes`]) promotes the whole surface, and an app declaring
/// itself unremarkable cannot undo that.
pub fn is_sensitive(
    in_set: bool,
    app_id: Option<&str>,
    redact: &[String],
    tree_demands_surface: bool,
) -> bool {
    in_set || app_id.is_some_and(|id| redact.iter().any(|r| r == id)) || tree_demands_surface
}

/// Record a newly mapped window in the sensitive set when config says its
/// `app_id` is secret. Called on map, never on the commit path.
pub fn mark_sensitive(state: &mut AbyssState, window: &Window) {
    if state.config.capture.redact_app_id.is_empty() {
        return;
    }
    let Some(surface) = crate::shell::window_surface(window) else {
        return;
    };
    let app_id = crate::protocols::standard::data_device::app_id_of(&surface);
    if is_sensitive(
        false,
        app_id.as_deref(),
        &state.config.capture.redact_app_id,
        false,
    ) {
        tracing::info!(
            app_id = app_id.as_deref().unwrap_or("<none>"),
            "surface marked sensitive"
        );
        state.sensitive.insert(surface);
    }
}

/// Build the capture pass list for one output, with redaction applied.
///
/// Returns the elements front-to-back and the redaction decisions taken. The
/// cursor, borders and trusted UI are deliberately absent: a capture target is
/// the shell's content, not the compositor's own chrome.
///
/// Every redaction decision is taken here, before `still` sees a surface.
/// `still` only adds the effects the screen shows (CAP-01) to what survives,
/// from its own store: a backdrop it builds samples this list, placeholders
/// included, and never the on-screen frame.
pub fn capture_elements(
    renderer: &mut GlesRenderer,
    state: &AbyssState,
    still: &mut crate::render::still::Still,
    output: &Output,
) -> (Vec<AbyssRenderElement>, Vec<Redacted>) {
    let output_geo = state.space.output_geometry(output).unwrap_or_default();
    let output_loc = output_geo.loc;
    let mut elements: Vec<AbyssRenderElement> = Vec::new();
    let mut redacted: Vec<Redacted> = Vec::new();
    let windows: Vec<Window> = state.space.elements().cloned().collect();
    let mut fx = still.begin(renderer, output, output_geo, &state.config, &windows);

    layer_elements(
        renderer,
        state,
        &mut fx,
        output,
        [Layer::Overlay, Layer::Top],
        &mut elements,
        &mut redacted,
    );

    // Topmost first. `space.elements()` is bottom-to-top.
    for window in state.space.elements().rev() {
        let Some(geo) = state.space.element_geometry(window) else {
            continue;
        };
        match classify(state, window, geo) {
            Classified::Protected => continue,
            Classified::Whole {
                app_id,
                reason,
                cover,
            } => {
                redacted.push(Redacted {
                    app_id,
                    rects: vec![cover],
                    reason,
                });
                fx.redaction(renderer, &[cover], output_loc, &mut elements);
                continue;
            }
            Classified::Nodes {
                app_id,
                rects,
                reason,
            } => {
                // Pushed before the surface's own elements: the list is
                // front-to-back, so the placeholders occlude the nodes they cover.
                fx.redaction(renderer, &rects, output_loc, &mut elements);
                redacted.push(Redacted {
                    app_id,
                    rects,
                    reason,
                });
                if reason == RedactReason::NodesOutOfBounds {
                    continue;
                }
            }
            Classified::Clear => {}
        }
        let active = state.focus.as_ref() == Some(window);
        fx.window(renderer, window, geo, active, &mut elements);
    }

    layer_elements(
        renderer,
        state,
        &mut fx,
        output,
        [Layer::Bottom, Layer::Background],
        &mut elements,
        &mut redacted,
    );
    // The compositor wallpaper, bottom-most: `public` chrome, no client behind it.
    let scale = Scale::from(output.current_scale().fractional_scale());
    elements.extend(crate::outputs::wallpaper::capture_element(
        state, renderer, output, scale,
    ));

    fx.finish(renderer, &mut elements);
    (elements, redacted)
}

/// What one window may show in a capture or any compositor-drawn copy of it
/// (COMP-02 §7, §8; COMP-05 §7.1 thumbnails). Decided before any GPU work.
/// Rectangles are global logical.
#[derive(Debug, Clone, PartialEq)]
pub enum Classified {
    /// COMP-19 §4: never in a pass list, not even as a placeholder.
    Protected,
    /// Covered whole, titlebar included.
    Whole {
        app_id: Option<String>,
        reason: RedactReason,
        cover: Rectangle<i32, Logical>,
    },
    /// These rectangles are covered; for `NodesOutOfBounds` the surface is
    /// not drawn at all.
    Nodes {
        app_id: Option<String>,
        rects: Vec<Rectangle<i32, Logical>>,
        reason: RedactReason,
    },
    /// Nothing withheld.
    Clear,
}

/// The single redaction decision for a window placed at `geo`. Capture and
/// every compositor-drawn copy (switcher, overview, previews) read this, so a
/// rule added here applies to all of them.
pub fn classify(state: &AbyssState, window: &Window, geo: Rectangle<i32, Logical>) -> Classified {
    let redact_ids = &state.config.capture.redact_app_id;
    let surface = crate::shell::window_surface(window);
    // COMP-19 §4: a protected surface is never in a pass list. Not
    // redaction (no placeholder, no record): the capture shows what lies
    // beneath. The whole window goes, not just the protected subtree:
    // its elements are generated as one tree, and leaving out exactly
    // the protected part would be a per-element decision that has to
    // fire correctly, which is what exclusion by construction avoids.
    if surface
        .as_ref()
        .is_some_and(|s| crate::protocols::protected::has_protected(state, s))
    {
        return Classified::Protected;
    }
    let app_id = surface
        .as_ref()
        .and_then(crate::protocols::standard::data_device::app_id_of);
    // The policy class counts once a table is live (S-05 §2: `secret` is
    // redacted from capture). With no table the agent-facing answer is
    // "everything secret", which must not black out the human's own
    // screenshots, so only the compositor's own set applies then.
    let in_set = surface.as_ref().is_some_and(|s| state.sensitive.contains(s))
        || (state.policy_table.is_some()
            && crate::policy::classes::class_of(state, window) == ec_policy_eval::Class::Secret);
    // Where the surface tree's own (0, 0) lands, and the box it occupies.
    // `geo` is the *placed* rect; a client with CSD shadow insets draws
    // outside it, so covering `geo` alone would leave those pixels through.
    let origin = geo.loc - window.geometry().loc;
    let bbox = window.bbox();
    let cover = Rectangle::new(origin + bbox.loc, bbox.size);
    // Decided here, before any GPU work touches the surface.
    let bar = ec_abyss_render::titlebar::bar_of(window)
        .map(|info| ec_abyss_render::titlebar::bar_rect(geo, info.height));
    let (tree, generation, secret_known) = semantics_for(state, surface.as_ref());
    let verdict = resolve_nodes(&tree, generation, secret_known);
    let whole = match verdict {
        NodeVerdict::WholeSurface(reason) => Some(reason),
        _ => None,
    };
    let surface_level = in_set
        || app_id
            .as_deref()
            .is_some_and(|id| redact_ids.iter().any(|r| r == id));
    if is_sensitive(in_set, app_id.as_deref(), redact_ids, whole.is_some()) {
        // Skipping the walk entirely is what keeps the pixels off the
        // target: popups and subsurfaces inherit the parent's class here by
        // construction, because none of their elements are ever generated.
        // Surface-level wins the label when both rules fire — it is the
        // standing classification, the tree verdict only the day's reason.
        let reason = if surface_level {
            RedactReason::Surface
        } else {
            whole.unwrap_or(RedactReason::Surface)
        };
        // Its titlebar goes with it (COMP-02 §8), so neither its title nor a
        // bar's outline reaches the target.
        return Classified::Whole {
            app_id,
            reason,
            cover: whole_cover(cover, bar),
        };
    }
    if let NodeVerdict::Nodes(local) = verdict {
        let (rects, reason) = node_rects(&local, origin, cover);
        return Classified::Nodes {
            app_id,
            rects,
            reason,
        };
    }
    Classified::Clear
}

/// What a wholesale redaction covers: the surface tree's box plus its titlebar.
fn whole_cover(
    cover: Rectangle<i32, Logical>,
    bar: Option<Rectangle<i32, Logical>>,
) -> Rectangle<i32, Logical> {
    bar.map_or(cover, |bar| cover.merge(bar))
}

#[allow(clippy::too_many_arguments)]
fn layer_elements(
    renderer: &mut GlesRenderer,
    state: &AbyssState,
    fx: &mut crate::render::still::Frame<'_>,
    output: &Output,
    which: [Layer; 2],
    elements: &mut Vec<AbyssRenderElement>,
    redacted: &mut Vec<Redacted>,
) {
    let map = layer_map_for_output(output);
    for layer in which {
        for surface in map.layers_on(layer).rev() {
            let Some(geo) = crate::shell::layer_geometry(&map, surface) else {
                continue;
            };
            let wl = surface.wl_surface();
            if omitted_layer(state, surface.namespace(), wl, geo.size)
                || crate::protocols::protected::has_protected(state, wl)
            {
                // Not a redaction: nothing of it reaches the target, so there
                // is nothing to cover, and what lies beneath shows instead.
                continue;
            }
            // Layer surfaces carry no `app_id`, so only the sensitive set and
            // the node path can raise them.
            let (tree, generation, secret_known) = semantics_for(state, Some(wl));
            let verdict = resolve_nodes(&tree, generation, secret_known);
            let whole = match verdict {
                NodeVerdict::WholeSurface(reason) => Some(reason),
                _ => None,
            };
            // ADR 0106: a toast can carry a message preview. Unless the owner chose
            // `show`, the stack is covered in every capture; `hold` and `history`
            // cover it too, for a toast already up when a share starts.
            let toast = surface.namespace() == TOASTS_NAMESPACE
                && state.config.ui.capture_toasts != ec_abyss_config::CaptureToasts::Show;
            let in_set = state.sensitive.contains(wl) || toast;
            if is_sensitive(in_set, None, &state.config.capture.redact_app_id, whole.is_some()) {
                let reason = if in_set {
                    RedactReason::Surface
                } else {
                    whole.unwrap_or(RedactReason::Surface)
                };
                redacted.push(Redacted {
                    app_id: None,
                    rects: vec![geo],
                    reason,
                });
                fx.redaction(renderer, &[geo], Point::default(), elements);
                continue;
            }
            if let NodeVerdict::Nodes(local) = verdict {
                let (rects, reason) = node_rects(&local, geo.loc, geo);
                redacted.push(Redacted {
                    app_id: None,
                    rects: rects.clone(),
                    reason,
                });
                fx.redaction(renderer, &rects, Point::default(), elements);
                if reason == RedactReason::NodesOutOfBounds {
                    continue;
                }
            }
            fx.layer(renderer, surface, geo, elements);
        }
    }
}

/// The layer-shell namespace of the notification stack (`ec-toasts`).
const TOASTS_NAMESPACE: &str = "ec-toasts";

/// The largest layer surface `capture.hide-layer` may omit, per side, in
/// logical px (ADR 0056). A surface that can hide from every capture could
/// be a convincing fake dialog that leaves no trace in a screenshot; one
/// icon's worth cannot.
pub const HIDE_LAYER_MAX: i32 = 64;

/// Is this layer surface one the owner listed in `capture.hide-layer`?
///
/// The namespace is the client's own claim, so it only counts alongside the
/// client's executable (the ADR 0022 stopgap identity, same as
/// `capture.allow`). The cheap namespace test runs first, so the `/proc`
/// lookup only ever happens for a surface that already claims a listed name.
fn omitted_layer(
    state: &AbyssState,
    namespace: &str,
    wl: &WlSurface,
    size: smithay::utils::Size<i32, Logical>,
) -> bool {
    let entries = &state.config.capture.hide_layer;
    if !entries.iter().any(|(_, ns)| ns == namespace) {
        return false;
    }
    let exe = wl
        .client()
        .and_then(|c| crate::protocols::standard::data_control::client_name(&state.display_handle, &c));
    let omit = hide_layer(entries, exe.as_deref(), namespace, size);
    if !omit {
        tracing::debug!(
            namespace,
            ?exe,
            w = size.w,
            h = size.h,
            "hide-layer claim refused"
        );
    }
    omit
}

/// The pure half of [`omitted_layer`]: an unknown executable never matches,
/// and an oversized surface is captured like any other.
pub fn hide_layer(
    entries: &[(String, String)],
    exe: Option<&str>,
    namespace: &str,
    size: smithay::utils::Size<i32, Logical>,
) -> bool {
    let Some(exe) = exe else { return false };
    size.w <= HIDE_LAYER_MAX
        && size.h <= HIDE_LAYER_MAX
        && entries.iter().any(|(e, ns)| e == exe && ns == namespace)
}

/// How long after the last captured frame the indicator stays lit. Capture
/// clients pull frames continuously; this only has to outlast one frame
/// interval so the indicator does not flicker.
pub const INDICATOR_LINGER: std::time::Duration = std::time::Duration::from_secs(2);

/// The compositor-drawn capture indicator (COMP-10 §3.6): the taskbar's
/// eclipse eye with a red (configurable) moving pupil, on every output,
/// over the spot where the bar draws its launcher ring, bar running or not,
/// for as long as capture is happening. It is trusted UI, so it is drawn only
/// by the backends into the on-screen frame — never by [`capture_elements`],
/// which is why a capture client cannot see, capture or spoof it.
///
/// The eye is opaque and over the bar's own layer surfaces; a click on it
/// goes to the launcher beneath (the emergency panel opens on the override
/// chord, §3.3). `eye` keeps the textures and the clock: the pupil is a pure
/// function of the time since the indicator lit, and `backend::eye_kick`
/// wakes the loop only while it moves.
pub fn indicator(
    renderer: &mut GlesRenderer,
    eye: &mut ec_abyss_render::capture_eye::EyeState,
    config: &ec_abyss_config::Config,
    seeds: &ec_theme::Seeds,
    output: &Output,
    active: bool,
) -> Vec<AbyssRenderElement> {
    use ec_abyss_render::capture_eye as ce;
    let Some(since) = eye.since(active, std::time::Instant::now()) else {
        return Vec::new();
    };
    let Some(mode) = output.current_mode() else {
        return Vec::new();
    };
    let fractional = output.current_scale().fractional_scale();
    let logical = output
        .current_transform()
        .transform_size(mode.size)
        .to_f64()
        .to_logical(Scale::from(fractional));
    let bottom = config.bar.position == ec_abyss_config::BarPosition::Bottom;
    let centre = ce::centre(
        logical,
        bottom,
        f64::from(config.general.gaps_out),
        f64::from(config.general.gaps_out_y()),
    );
    let colours = ce::Colours::from_palette(&ec_theme::derive(seeds), config.ui.capture_indicator_color);
    let mut out = Vec::with_capacity(2);
    ce::elements(
        &mut eye.textures,
        renderer,
        centre,
        fractional,
        colours,
        ce::pupil(since),
        &mut out,
    );
    out
}

/// The remote-shell indicator (ADR 0134): a glass pill with a `>_` prompt in the corner away
/// from the bar, drawn while a lease is running (rim) or a phone is attached (filled). Trusted
/// UI like the capture eye: the compositor's own pixels, over everything, never in a capture.
pub fn remote_shell_indicator(
    renderer: &mut GlesRenderer,
    badge: &mut ec_abyss_render::remote_badge::BadgeTextures,
    config: &ec_abyss_config::Config,
    seeds: &ec_theme::Seeds,
    output: &Output,
    mode: Option<ec_abyss_render::remote_badge::Mode>,
) -> Vec<AbyssRenderElement> {
    use ec_abyss_render::remote_badge as rb;
    let Some(mode) = mode else {
        return Vec::new();
    };
    let Some(size) = output.current_mode() else {
        return Vec::new();
    };
    let fractional = output.current_scale().fractional_scale();
    let logical = output
        .current_transform()
        .transform_size(size.size)
        .to_f64()
        .to_logical(Scale::from(fractional));
    let bottom = config.bar.position == ec_abyss_config::BarPosition::Bottom;
    let colours = rb::Colours::from_palette(&ec_theme::derive(seeds), config.ui.remote_shell_indicator_color);
    let mut out = Vec::with_capacity(1);
    rb::elements(
        badge,
        renderer,
        rb::anchor(logical, bottom),
        fractional,
        colours,
        mode,
        &mut out,
    );
    out
}

/// Service every queued capture. Called once per composite, from the backend
/// that owns the renderer — the only place a `GlesRenderer` is reachable.
///
/// `seat_held_by_prompt` names no module on purpose: this file must never
/// import the compositor's modal-prompt code, so the backend computes the
/// answer and hands it down as a plain bool instead.
pub fn service(state: &mut AbyssState, renderer: &mut GlesRenderer, seat_held_by_prompt: bool) {
    crate::render::screenshot::service(state, renderer);
    if state.captures.is_empty() {
        return;
    }
    let pending: Vec<Pending> = std::mem::take(&mut state.captures);
    // Out of `state` for the loop, which only reads it; put back after.
    let mut still = std::mem::take(&mut state.capture_fx);
    for p in pending {
        if !p.sink.is_alive() {
            continue;
        }
        // Re-check the gate at service time: the session may have locked
        // between the capture request and this composite.
        if state.lock.locked {
            tracing::warn!("capture denied at service time (session locked)");
            p.sink.failed();
            continue;
        }
        match copy_one(state, &mut still, renderer, &p, seat_held_by_prompt) {
            Ok(transform) => {
                let now = std::time::Duration::from(state.clock.now());
                p.sink.ready(p.region, transform, p.with_damage, now);
                state.capture_seen = Some(std::time::Instant::now());
                // Light the eye now, even if no frame follows (a one-shot grab).
                crate::backend::eye_kick(state);
            }
            Err(e) => {
                tracing::warn!(error = %e, "capture failed");
                p.sink.failed();
            }
        }
    }
    state.capture_fx = still;
}

/// COMP-02 §8: cursor is opt-in, never ambient. `overlay_cursor` is the
/// client's ask; a prompt holding the seat still wins over it, the same as
/// it wins over the client's own cursor surface on screen (never let a
/// capture target learn that a prompt is active from the pointer).
fn cursor_overlay_active(overlay_cursor: bool, seat_held_by_prompt: bool) -> bool {
    overlay_cursor && !seat_held_by_prompt
}

/// Returns the output transform the contents were rendered through.
fn copy_one(
    state: &AbyssState,
    still: &mut crate::render::still::Still,
    renderer: &mut GlesRenderer,
    p: &Pending,
    seat_held_by_prompt: bool,
) -> anyhow::Result<Transform> {
    let Some(entry) = state.outputs.get(p.output_id) else {
        anyhow::bail!("output gone");
    };
    let output = entry.output.clone();
    let mode = output
        .current_mode()
        .ok_or_else(|| anyhow::anyhow!("output has no mode"))?;

    let (mut elements, redacted) = capture_elements(renderer, state, still, &output);
    if cursor_overlay_active(p.overlay_cursor, seat_held_by_prompt) {
        let scale = Scale::from(output.current_scale().fractional_scale());
        let output_loc = state
            .space
            .output_geometry(&output)
            .map(|g| g.loc)
            .unwrap_or_default();
        let cursor_pos = state.pointer_location - output_loc.to_f64();
        let mut fallback = crate::render::cursor::Fallback::default();
        let cursor_elements =
            crate::render::cursor::elements(renderer, &state.cursor_status, &mut fallback, cursor_pos, scale);
        elements.splice(0..0, cursor_elements);
    }
    if !redacted.is_empty() {
        let rects: usize = redacted.iter().map(|r| r.rects.len()).sum();
        tracing::info!(
            decisions = redacted.len(),
            rects,
            "redaction applied to capture pass list"
        );
        for r in &redacted {
            tracing::debug!(
                app_id = r.app_id.as_deref().unwrap_or("<none>"),
                reason = ?r.reason,
                rects = r.rects.len(),
                "redaction decision"
            );
        }
    }

    // The target is the frame the client was told about (the mode as scanned
    // out), and the tracker draws the output's own transform into it exactly as
    // the scanout path does, so the buffer holds the rotated signal and the
    // transform returned below is what a client applies to make it upright. A
    // target of `transform_size(mode.size)` is a different shape from the
    // advertised frame and from the viewport the tracker draws into: on a
    // rotated output the requested region fell partly outside it.
    let transform = output.current_transform();
    let fb_size = mode.size;
    let mut target: smithay::backend::renderer::gles::GlesTexture = Offscreen::create_buffer(
        renderer,
        FORMAT,
        fb_size.to_logical(1).to_buffer(1, Transform::Normal),
    )?;
    {
        let mut fb = Bind::bind(renderer, &mut target)?;
        let mut tracker = OutputDamageTracker::from_output(&output);
        tracker
            .render_output(renderer, &mut fb, 0, &elements, PLACEHOLDER)
            .map_err(|e| anyhow::anyhow!("render capture: {e:?}"))?;
        let region: Rectangle<i32, BufferCoord> = Rectangle::new(
            (p.region.loc.x, p.region.loc.y).into(),
            (p.region.size.w, p.region.size.h).into(),
        );
        let mapping = ExportMem::copy_framebuffer(renderer, &fb, region, FORMAT)?;
        let pixels = ExportMem::map_texture(renderer, &mapping)?;
        write_shm(&p.buffer, p.region, pixels)?;
    }
    Ok(transform)
}

/// Smithay only converts wire → internal; this is the other direction.
fn wire_transform(t: Transform) -> wl_output::Transform {
    match t {
        Transform::Normal => wl_output::Transform::Normal,
        Transform::_90 => wl_output::Transform::_90,
        Transform::_180 => wl_output::Transform::_180,
        Transform::_270 => wl_output::Transform::_270,
        Transform::Flipped => wl_output::Transform::Flipped,
        Transform::Flipped90 => wl_output::Transform::Flipped90,
        Transform::Flipped180 => wl_output::Transform::Flipped180,
        Transform::Flipped270 => wl_output::Transform::Flipped270,
    }
}

/// Copy the readback into the client's shm buffer. The buffer was validated
/// when `copy` arrived; re-validate here because the client may have resized
/// the pool in between.
fn write_shm(buffer: &WlBuffer, region: Rectangle<i32, Physical>, pixels: &[u8]) -> anyhow::Result<()> {
    let w = region.size.w.max(0) as usize;
    let h = region.size.h.max(0) as usize;
    let src_stride = w * 4;
    smithay::wayland::shm::with_buffer_contents_mut(buffer, |ptr, len, data| {
        if data.format != SHM_FORMAT || data.width as usize != w || data.height as usize != h {
            anyhow::bail!("buffer no longer matches the advertised frame");
        }
        let dst_stride = data.stride.max(0) as usize;
        let offset = data.offset.max(0) as usize;
        if dst_stride < src_stride || offset + dst_stride * h > len || pixels.len() < src_stride * h {
            anyhow::bail!("buffer too small");
        }
        for y in 0..h {
            // SAFETY: bounds checked immediately above; `ptr` is valid for `len`
            // bytes for the duration of this closure.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    pixels.as_ptr().add(y * src_stride),
                    ptr.add(offset + y * dst_stride),
                    src_stride,
                );
            }
        }
        Ok(())
    })??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        cursor_overlay_active, hide_layer, is_sensitive, node_rects, resolve_nodes, NodeVerdict,
        RedactReason, SemanticTree, HIDE_LAYER_MAX,
    };
    use smithay::utils::{Logical, Rectangle};

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn present(generation: u64, secret: &[Rectangle<i32, Logical>]) -> SemanticTree {
        SemanticTree::Present {
            generation,
            secret: secret.to_vec(),
        }
    }

    #[test]
    fn cursor_overlay_requires_the_client_to_ask() {
        assert!(!cursor_overlay_active(false, false));
    }

    #[test]
    fn cursor_overlay_follows_the_ask() {
        assert!(cursor_overlay_active(true, false));
    }

    #[test]
    fn a_prompt_holding_the_seat_overrides_the_ask() {
        assert!(!cursor_overlay_active(true, true));
    }

    #[test]
    fn wire_transform_round_trips() {
        use smithay::utils::Transform;
        for t in [
            Transform::Normal,
            Transform::_90,
            Transform::_180,
            Transform::_270,
            Transform::Flipped,
            Transform::Flipped90,
            Transform::Flipped180,
            Transform::Flipped270,
        ] {
            assert_eq!(Transform::from(super::wire_transform(t)), t);
        }
    }

    #[test]
    fn a_wholesale_redaction_covers_the_titlebar() {
        let cover = Rectangle::new((100, 132).into(), (400, 300).into());
        let bar = Rectangle::new((100, 100).into(), (400, 32).into());
        let whole = super::whole_cover(cover, Some(bar));
        assert_eq!(whole, Rectangle::new((100, 100).into(), (400, 332).into()));
        assert_eq!(super::whole_cover(cover, None), cover);
    }

    #[test]
    fn nothing_is_sensitive_by_default() {
        assert!(!is_sensitive(false, Some("firefox"), &[], false));
        assert!(!is_sensitive(false, None, &[], false));
    }

    #[test]
    fn config_raises() {
        let redact = vec!["bitwarden".to_string()];
        assert!(is_sensitive(false, Some("bitwarden"), &redact, false));
        assert!(!is_sensitive(false, Some("firefox"), &redact, false));
    }

    #[test]
    fn the_set_raises_and_config_cannot_lower_it() {
        // Already in the sensitive set: no config value, and no missing
        // app_id, can bring it back down. Ratchet rule.
        assert!(is_sensitive(true, None, &[], false));
        assert!(is_sensitive(
            true,
            Some("firefox"),
            &["bitwarden".to_string()],
            false
        ));
    }

    #[test]
    fn the_tree_raises_and_nothing_can_lower_it() {
        // COMP-02 §7 ratchet: a stale or absent tree promotes the whole
        // surface, and an unremarkable app_id is not an argument against it.
        assert!(is_sensitive(false, None, &[], true));
        assert!(is_sensitive(false, Some("firefox"), &[], true));
    }

    // ---- corpus C (COMP-15, VOL2 §5) -------------------------------------

    #[test]
    fn stale_tree_redacts_the_whole_surface() {
        // The tree describes content that has already been replaced. Its
        // rectangles are not trusted, even though they are *present*.
        let tree = present(3, &[rect(10, 10, 20, 20)]);
        assert_eq!(
            resolve_nodes(&tree, 4, false),
            NodeVerdict::WholeSurface(RedactReason::StaleTree)
        );
        // Stale beats every other consideration, including "no secret known".
        assert_eq!(
            resolve_nodes(&present(0, &[]), 9, false),
            NodeVerdict::WholeSurface(RedactReason::StaleTree)
        );
    }

    #[test]
    fn absent_tree_with_a_known_secret_redacts_the_whole_surface() {
        // Corpus C names this case: something secret exists and nothing can
        // place it, so everything goes.
        assert_eq!(
            resolve_nodes(&SemanticTree::Absent, 7, true),
            NodeVerdict::WholeSurface(RedactReason::UnplacedSecret)
        );
    }

    #[test]
    fn absent_tree_with_no_known_secret_is_not_node_redaction() {
        // Surface-level rules still apply on top of this; the node path just
        // has nothing to say. This is today's runtime state for every surface.
        assert_eq!(resolve_nodes(&SemanticTree::Absent, 7, false), NodeVerdict::None);
    }

    #[test]
    fn a_current_tree_yields_its_secret_nodes() {
        let nodes = [rect(4, 8, 16, 32)];
        assert_eq!(
            resolve_nodes(&present(5, &nodes), 5, true),
            NodeVerdict::Nodes(nodes.to_vec())
        );
    }

    #[test]
    fn a_current_tree_that_declares_no_secrets_redacts_nothing() {
        // Distinct from `Absent`: the surface affirmatively said it is clean
        // at a generation we still believe, and we know of no secret to place.
        assert_eq!(resolve_nodes(&present(5, &[]), 5, false), NodeVerdict::None);
    }

    #[test]
    fn a_tree_cannot_omit_a_secret_the_compositor_already_knows_about() {
        // The ratchet, inverted, is the bug this guards: an untrusted tree
        // that simply declines to mention the secret node would otherwise
        // talk the compositor out of a redaction it had already decided on.
        assert_eq!(
            resolve_nodes(&present(5, &[]), 5, true),
            NodeVerdict::WholeSurface(RedactReason::UnplacedSecret)
        );
    }

    #[test]
    fn a_newer_tree_than_the_surface_is_not_stale() {
        // The tree can legitimately run ahead of the generation the render
        // path last observed; only *older* is untrustworthy.
        let nodes = [rect(0, 0, 4, 4)];
        assert_eq!(
            resolve_nodes(&present(6, &nodes), 5, false),
            NodeVerdict::Nodes(nodes.to_vec())
        );
    }

    #[test]
    fn nodes_move_with_the_surface() {
        let geo = rect(100, 50, 200, 200);
        assert_eq!(
            node_rects(&[rect(10, 10, 20, 20)], geo.loc, geo),
            (vec![rect(110, 60, 20, 20)], RedactReason::Nodes)
        );
    }

    #[test]
    fn nodes_are_placed_against_the_surface_origin_not_the_placed_geometry() {
        // A client with CSD shadow insets draws from (90, 40) while its
        // window geometry sits at (100, 50). Node coordinates are relative to
        // the surface tree's own (0, 0) — placing them against `geo.loc`
        // instead displaces every quad by the inset and uncovers the secret.
        let origin = (90, 40).into();
        let clip = rect(90, 40, 220, 220);
        assert_eq!(
            node_rects(&[rect(10, 10, 20, 20)], origin, clip),
            (vec![rect(100, 50, 20, 20)], RedactReason::Nodes)
        );
    }

    #[test]
    fn nodes_are_clipped_to_the_surface_never_dropped() {
        let geo = rect(0, 0, 100, 100);
        // Straddles the right edge: the on-screen half must stay covered.
        assert_eq!(
            node_rects(&[rect(80, 10, 40, 10)], geo.loc, geo),
            (vec![rect(80, 10, 20, 10)], RedactReason::Nodes)
        );
    }

    #[test]
    fn nodes_wholly_outside_the_surface_escalate_to_the_whole_surface() {
        // Nonsense from an untrusted source: cover everything rather than
        // emit no placeholder at all.
        let geo = rect(0, 0, 100, 100);
        assert_eq!(
            node_rects(&[rect(500, 500, 10, 10)], geo.loc, geo),
            (vec![geo], RedactReason::NodesOutOfBounds)
        );
        assert_eq!(
            node_rects(&[rect(-40, 0, 10, 10)], geo.loc, geo),
            (vec![geo], RedactReason::NodesOutOfBounds)
        );
    }

    #[test]
    fn a_zero_area_node_is_not_a_redaction_rectangle() {
        // It covers nothing, so it cannot stand as the redaction — and a
        // decision that covered nothing would be a silent leak.
        let geo = rect(0, 0, 100, 100);
        assert_eq!(
            node_rects(&[rect(10, 10, 0, 40)], geo.loc, geo),
            (vec![geo], RedactReason::NodesOutOfBounds)
        );
    }

    fn eye() -> Vec<(String, String)> {
        vec![("hyperion".into(), "eclipse-eye".into())]
    }

    #[test]
    fn a_listed_small_layer_is_omitted() {
        assert!(hide_layer(
            &eye(),
            Some("hyperion"),
            "eclipse-eye",
            (24, 24).into()
        ));
        let edge = (HIDE_LAYER_MAX, HIDE_LAYER_MAX).into();
        assert!(hide_layer(&eye(), Some("hyperion"), "eclipse-eye", edge));
    }

    #[test]
    fn the_namespace_alone_hides_nothing() {
        assert!(!hide_layer(&eye(), Some("evil"), "eclipse-eye", (24, 24).into()));
        assert!(!hide_layer(&eye(), None, "eclipse-eye", (24, 24).into()));
        assert!(!hide_layer(&eye(), Some("hyperion"), "hyperion", (24, 24).into()));
    }

    #[test]
    fn an_oversized_layer_is_captured_even_when_listed() {
        let wide = (HIDE_LAYER_MAX + 1, 24).into();
        let tall = (24, HIDE_LAYER_MAX + 1).into();
        assert!(!hide_layer(&eye(), Some("hyperion"), "eclipse-eye", wide));
        assert!(!hide_layer(&eye(), Some("hyperion"), "eclipse-eye", tall));
    }

    #[test]
    fn an_empty_list_hides_nothing() {
        assert!(!hide_layer(&[], Some("hyperion"), "eclipse-eye", (24, 24).into()));
    }
}
