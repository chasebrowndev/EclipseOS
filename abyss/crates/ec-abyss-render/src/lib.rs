// SPDX-License-Identifier: AGPL-3.0-only
//! Shared render-element collection for every backend (COMP-02 §4).
//!
//! Both the winit and DRM backends build their frame from [`collect_elements`];
//! the stacking order lives here once, not per backend.
//!
//! `capture.rs` is not here: it reads `AbyssState` and is TCB, so it stays in
//! `ec-abyss` (`ec-abyss/src/render/capture.rs`).

#![deny(unsafe_code)]

pub mod anim;
pub mod annotation;
pub mod blur;
pub mod capture_eye;
pub mod context;
pub mod cursor;
pub mod cursor_anim;
pub mod cursor_theme;
pub mod curve;
pub mod deadline;
pub mod drop;
pub mod effects;
pub mod font;
pub mod glass;
pub mod glass_profile;
pub mod glyphs;
pub mod gpu_timer;
pub mod groups;
pub mod hud;
pub mod hud_font;
pub mod keyed_lens;
pub mod menu;
pub mod nib;
pub mod output_overscan;
pub mod overscan;
pub mod overview;
pub mod palette;
pub mod partial;
pub mod popup_shape;
pub mod prompt;
pub mod xcursor_gen;
pub use prompt::{
    prompt_backdrop, prompt_backdrop_release, PromptMember, PROMPT_MIN_PASSES, PROMPT_MIN_TINT_ALPHA,
};
pub mod redact;
pub mod sanitize;
pub mod select;
pub mod stats;
pub mod still;
pub mod text;
pub mod thumb;
pub mod titlebar;
pub mod userdata;
pub mod wallpaper;

use std::collections::HashMap;

use smithay::backend::renderer::element::{
    default_primary_scanout_output_compare, Element, RenderElementStates,
};
use smithay::{
    backend::renderer::{
        element::{
            solid::{SolidColorBuffer, SolidColorRenderElement},
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            utils::CropRenderElement,
            AsRenderElements, Kind,
        },
        gles::{element::PixelShaderElement, GlesRenderer},
        ContextId,
    },
    desktop::{
        layer_map_for_output,
        space::SpaceRenderElements,
        utils::{
            send_frames_surface_tree, surface_presentation_feedback_flags_from_states,
            surface_primary_scanout_output, take_presentation_feedback_surface_tree,
            update_surface_primary_scanout_output, with_surfaces_surface_tree, OutputPresentationFeedback,
        },
        PopupManager, Space, Window,
    },
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{with_states, SurfaceAttributes},
        dmabuf::DmabufFeedback,
        shell::wlr_layer::{Anchor, ExclusiveZone, Layer},
    },
};

use smithay::desktop::space::SpaceElement;

use ec_abyss_config::{BlurMode, Config};

/// Top-left of the popup in global logical coordinates, or `None` if it is
/// gone or has no parent yet.
pub fn popup_location(
    popup: &smithay::wayland::input_method::PopupSurface,
) -> Option<smithay::utils::Point<i32, Logical>> {
    if !popup.alive() {
        return None;
    }
    let parent = popup.get_parent()?;
    let rect = popup.text_input_rectangle();
    let offset: smithay::utils::Point<i32, Logical> = (rect.loc.x, rect.loc.y + rect.size.h).into();
    Some(parent.location.loc + offset)
}

smithay::backend::renderer::element::render_elements! {
    pub AbyssRenderElement<=GlesRenderer>;
    Space=SpaceRenderElements<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>,
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Solid=SolidColorRenderElement,
    Texture=smithay::backend::renderer::element::texture::TextureRenderElement<smithay::backend::renderer::gles::GlesTexture>,
    // Memory-backed, so `DrmCompositor` can scan it out on a plane (a texture
    // element has no underlying storage and never can). Used by the cursor.
    Memory=smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<GlesRenderer>,
    Rounded=effects::RoundedElement,
    // A group-popup thumbnail with rounded corners (`overview::RoundedTexture`).
    RoundedTexture=overview::RoundedTexture,
    Shader=smithay::backend::renderer::gles::element::PixelShaderElement,
    Blur=blur::BlurElement,
    // A tiled window that overhangs its tile, cut back to it (see `window_elements`).
    Cropped=CropRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    CroppedRounded=CropRenderElement<effects::RoundedElement>,
    // A tiled window's decorations (dim, border, shadow, glow, backdrop), cut to its tile.
    CroppedSolid=CropRenderElement<SolidColorRenderElement>,
    CroppedShader=CropRenderElement<PixelShaderElement>,
    CroppedBlur=CropRenderElement<blur::BlurElement>,
    // A window drawn at an animation scale (open, morph), and one cut to its
    // tile or output; see `anim::ScaledElement`. Only while it animates.
    Scaled=anim::ScaledElement,
    CroppedScaled=CropRenderElement<anim::ScaledElement>,
    // A closed window's last frame, played out as a ghost (`anim::Ghost`).
    ScaledBar=anim::ScaledElement<smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<GlesRenderer>>,
    ScaledTexture=anim::ScaledElement<smithay::backend::renderer::element::texture::TextureRenderElement<smithay::backend::renderer::gles::GlesTexture>>,
    // A window's offscreen copy drawn through an add-on transition shader
    // (ADR 0073); see `anim::shader`. Only while that run plays.
    Transition=anim::ShaderElement,
}

/// A surface that wants a blurred backdrop: what it belongs to, the index in
/// the element list directly below its surfaces, the region it blurs, the
/// mode it is drawn in (never `Off`), the logical corner radius its backdrop
/// is masked with, the window's glass bezel if it has one, and the layer's
/// input-region shape if it has one (Vol 1 §5.2), and the physical rect its
/// backdrop is cut to (a tiled window's tile, a layer's output), if any.
type BlurRequest = (
    blur::BlurKey,
    usize,
    Rectangle<i32, Physical>,
    BlurMode,
    i32,
    Option<Bezel>,
    Option<blur::Shape>,
    Option<Rectangle<i32, Physical>>,
);

/// One toplevel's place in the element list (Phase 1a): where its own
/// elements start and end (`end` is also the index of its backdrop) and its
/// frame rectangle, output-local physical.
#[derive(Clone)]
struct WinRec {
    window: Window,
    start: usize,
    end: usize,
    rect: Rectangle<i32, Physical>,
}

/// Whether a layer sheet at element `index` over `region` samples no window: it
/// sits above the bottom layers (`index <= base_start`) and overlaps no window's
/// frame. Such a sheet is a member of the wallpaper-only tier-0 pyramid.
fn layer_sees_no_window(
    index: usize,
    base_start: usize,
    region: Rectangle<i32, Physical>,
    mut windows: impl Iterator<Item = Rectangle<i32, Physical>>,
) -> bool {
    index <= base_start && !windows.any(|w| w.overlaps(region))
}

/// The keyed lens (ADR 0132) that goes just above `backdrop`, if its window
/// asked for one and it can be built. `None` leaves the flat key as it was.
#[allow(clippy::too_many_arguments)]
fn lens_for(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output: &Output,
    config: &Config,
    scale: Scale<f64>,
    lenses: &[keyed_lens::LensRequest],
    key: &blur::BlurKey,
    backdrop: &blur::BlurElement,
    crop: Option<Rectangle<i32, Physical>>,
) -> Option<AbyssRenderElement> {
    let req = lenses.iter().find(|l| &l.key == key)?;
    let (_, _, glass) = store.gpu.keyed_lens.get(renderer)?;
    let mode = output.current_mode()?.size;
    let upscale = scale.x.max(scale.y);
    let blur = &config.decoration.blur;
    let lens = keyed_lens::element(
        renderer,
        &glass,
        req,
        backdrop,
        scale,
        &blur.glass,
        config.appearance.glass_light(),
        blur.adaptive.effective(),
        upscale,
        (mode.w, mode.h),
    )?;
    wrap_blur(lens, crop, scale)
}

/// Wrap a backdrop element as the list holds it: cut to its tile if it has one.
fn wrap_blur(
    element: blur::BlurElement,
    crop: Option<Rectangle<i32, Physical>>,
    scale: Scale<f64>,
) -> Option<AbyssRenderElement> {
    match crop {
        Some(crop) => {
            CropRenderElement::from_element(element, scale, crop).map(AbyssRenderElement::CroppedBlur)
        }
        None => Some(AbyssRenderElement::Blur(element)),
    }
}

/// An empty `Vec` of references, reusing `v`'s allocation whatever the old and
/// new lifetime: the scratch vector outlives the frame, the references do not.
fn recycle<'a, 'b>(mut v: Vec<&'a AbyssRenderElement>) -> Vec<&'b AbyssRenderElement> {
    v.clear();
    v.into_iter()
        .map(|_| -> &'b AbyssRenderElement { unreachable!("the vector is empty") })
        .collect()
}

/// A window's record is closed at the next window (or the end): by then every
/// `continue` of the loop has had its say about whether it drew anything.
type OpenRec = (Window, usize, Option<Rectangle<i32, Physical>>);

fn close_rec(open: &mut Option<OpenRec>, end: usize, wins: &mut Vec<WinRec>) {
    if let Some((window, start, Some(rect))) = open.take() {
        wins.push(WinRec {
            window,
            start,
            end,
            rect,
        });
    }
}

/// One blurred surface prepared for the splice: what its final draw needs,
/// decided before the requests are grouped (Phase 1a).
struct BlurPrep {
    key: blur::BlurKey,
    index: usize,
    region: Rectangle<i32, Physical>,
    shape: Option<blur::Shape>,
    crop: Option<Rectangle<i32, Physical>>,
    /// The final draw's program (its uniforms are `blur_uniforms[n]` for this
    /// prep's index `n`); taken when the element is built.
    draw: Option<smithay::backend::renderer::gles::GlesTexProgram>,
    reach: i32,
    ring: Option<(i32, i32, i32)>,
    /// Which glass program draws it (sets its pyramid's passes and packing).
    preset: effects::GlassPreset,
}

/// A window's border drawn as a ring of glass instead of paint (COMP-02 §9).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bezel {
    /// Ring width, physical px: the border size at the output scale.
    inner: i32,
    /// Nothing shows through the window itself, so only the ring is glass.
    opaque: bool,
    /// Titlebar depth from the region's top, physical px (0: none). The bar is
    /// glass whatever the client is, so it is drawn even where the bezel is not.
    bar: i32,
    /// The hairline colour, premultiplied white, dimmed while unfocused and
    /// crossfading with focus like the painted border does.
    rim: [f32; 4],
}

/// The bezel width (physical px) a window's border becomes, or `None` when it
/// stays painted: only in `glass` mode, with the glass program available on
/// this output, a border to replace, and a window that is not
/// maximized or fullscreen (those have no border inset to fill).
fn bezel_width(mode: BlurMode, glass: bool, fullscreen: bool, border: i32, upscale: f64) -> Option<i32> {
    (matches!(mode, BlurMode::Glass | BlurMode::Frost) && glass && !fullscreen && border > 0)
        .then(|| ((border as f64 * upscale).round() as i32).max(1))
}

/// One window's backdrop, if it gets one: region, logical mask radius and
/// the bezel's `(width, opaque)`. `rect` is the window's physical rect,
/// `corner` its physical corner radius and `opaque` its opaque regions (see
/// [`wants_backdrop`]). A bezel always asks — its ring is glass even over an
/// opaque window — for the window rect grown by the bezel, rounded to the
/// outer radius the painted border would have had; square stays square.
type WindowBackdrop = (Rectangle<i32, Physical>, i32, Option<(i32, bool)>);

#[allow(clippy::too_many_arguments)]
fn window_backdrop(
    mode: BlurMode,
    alpha: f32,
    rect: Rectangle<i32, Physical>,
    corner: i32,
    opaque: Vec<Rectangle<i32, Physical>>,
    rounding: i32,
    border: i32,
    bezel: Option<i32>,
) -> Option<WindowBackdrop> {
    let translucent = wants_backdrop(mode, alpha, rect, corner, opaque);
    match bezel {
        Some(inner) if !rect.is_empty() => {
            let radius = if rounding > 0 { rounding + border } else { 0 };
            Some((blur::grow(rect, inner), radius, Some((inner, !translucent))))
        }
        _ => translucent.then_some((rect, rounding, None)),
    }
}

/// `region` grown to take in the titlebar `strip`.
pub(crate) fn union_with_bar(
    region: Rectangle<i32, Physical>,
    strip: Rectangle<i32, Physical>,
) -> Rectangle<i32, Physical> {
    if region.contains_rect(strip) {
        region
    } else {
        region.merge(strip)
    }
}

/// How far down from `region`'s top the titlebar `strip` reaches, physical px.
fn bar_depth(region: Rectangle<i32, Physical>, strip: Rectangle<i32, Physical>) -> i32 {
    (strip.loc.y + strip.size.h - region.loc.y).max(0)
}

/// A layer surface's glass panes waiting for their backdrop (`eclipse_glass_v1`):
/// where they go in the element list (directly below the surface's own
/// elements), the pane list, and the surface's logical size and output-local
/// physical origin they are placed against.
struct PaneRequest {
    key: blur::BlurKey,
    index: usize,
    set: glass::PaneSet,
    size: Size<i32, Logical>,
    loc: Point<i32, Physical>,
    crop: Option<Rectangle<i32, Physical>>,
    /// A window's panes go directly above that window's own backdrop and bezel
    /// (same splice index, inserted after them), as do a shaped layer's above
    /// its sheet; an unshaped layer's replace its glass. `false` when there is
    /// no backdrop at the index (the window's panes replaced it, see
    /// [`glass_source`]): then they sample from the index down.
    over: bool,
    /// The window's own glass fills what the panes sample (it has a backdrop
    /// that is not an opaque window's ring): they sample it too and take the
    /// stacked look (`glass::STACKED_SMOKE`). Never for a layer.
    stacked: bool,
    /// The set sits on a subsurface, directly below that surface's elements:
    /// it samples everything from `index` down, parent surface included.
    sub: bool,
    /// The window's animation scale about its pivot (output-local physical),
    /// applied to every pane box; `None` at rest and for layers.
    scaled: Option<(Point<i32, Physical>, Scale<f64>)>,
    /// The window's animation alpha; 1.0 at rest and for layers.
    alpha: f32,
    /// The layer is the taskbar strip ([`is_bar_strip`]): a pill with cells on
    /// it, so its small focused panes are drops and nothing on it is a card's
    /// cell. Fixed by what the layer is, never by its input region, so the bar
    /// is drawn the same closed and with a drawer out. False for windows and
    /// for every other layer.
    sheet: bool,
    /// Depth of the compositor's titlebar above the surface, physical px at
    /// rest (0: undecorated). The window-sized pane (a client's root lens) is
    /// one shape with the bar: its SHAPE box reaches up under the bar so the
    /// top corners and the lit top edge sit there, hidden, and the pane meets
    /// the bar square and flush. Only the bottom corners carry the radius.
    bar: i32,
}

/// Whether `pane` is a surface-sized one (a client's whole-window glass): it
/// starts at the surface origin and spans the whole surface.
fn covers_surface(pane: &glass::Pane, size: Size<i32, Logical>) -> bool {
    pane.state & glass::CLIPPED == 0 && pane.x <= 0 && pane.y <= 0 && pane.w >= size.w && pane.h >= size.h
}

impl PaneRequest {
    /// Where the set's clip falls, output-local physical, carried through the
    /// window's animation scale like the boxes are. `None`: no clip.
    /// `Some(None)`: the clip misses the surface.
    fn clip_phys(&self, scale: Scale<f64>) -> Option<Option<Rectangle<i32, Physical>>> {
        let c = glass::clip_rect(self.set.clip, self.size, self.loc, scale)?;
        Some(c.map(|r| match self.scaled {
            Some((origin, by)) => anim::track::scale_about(r, origin, by),
            None => r,
        }))
    }

    /// What cuts a pane's box before it is drawn: the surface and, for a
    /// `CLIPPED` pane, the set's clip.
    fn drawn_cut(&self) -> glass::Cut {
        glass::Cut {
            surface: self.size,
            clip: self.set.clip,
        }
    }

    /// Pane `pane`'s SHAPE box: what its corner radius, rim and bezel are
    /// computed from. A `CLIPPED` pane (ADR 0127) keeps its whole box, not cut
    /// to the surface or the crop; any other is placed, carried through the
    /// window's animation scale, and cut to the crop (a cut edge rounds).
    fn shape(&self, pane: &glass::Pane, scale: Scale<f64>) -> Option<Rectangle<i32, Physical>> {
        self.shape_at(pane, scale, true)
    }

    /// [`Self::shape`] with or without the titlebar extension (`bar`).
    fn shape_at(
        &self,
        pane: &glass::Pane,
        scale: Scale<f64>,
        with_bar: bool,
    ) -> Option<Rectangle<i32, Physical>> {
        let clipped = pane.state & glass::CLIPPED != 0 && self.set.clip.is_some();
        let r = if clipped {
            glass::pane_full_rect(pane, self.loc, scale)?
        } else {
            glass::pane_rect(pane, self.size, self.loc, scale)?
        };
        let r = match self.scaled {
            Some((origin, by)) => anim::track::scale_about(r, origin, by),
            None => r,
        };
        if clipped {
            return Some(r);
        }
        let r = if with_bar && self.bar > 0 && covers_surface(pane, self.size) {
            let up = match self.scaled {
                Some((_, by)) => (self.bar as f64 * by.y).round() as i32,
                None => self.bar,
            };
            Rectangle::new(
                Point::from((r.loc.x, r.loc.y - up)),
                Size::from((r.size.w, r.size.h + up)),
            )
        } else {
            r
        };
        match self.crop {
            Some(crop) => r.intersection(crop),
            None => Some(r),
        }
    }

    /// The part of pane `pane` that is drawn: its shape cut to the clip (and
    /// the surface) if it is `CLIPPED`, and to the crop. This, not the shape,
    /// is the backdrop region and the element's box. `None` when nothing of
    /// it shows.
    fn rect(&self, pane: &glass::Pane, scale: Scale<f64>) -> Option<Rectangle<i32, Physical>> {
        let shape = self.shape(pane, scale)?;
        if pane.state & glass::CLIPPED == 0 {
            // Drawn where the pane is, not up under the bar.
            return self.shape_at(pane, scale, false);
        }
        let shown = match self.clip_phys(scale) {
            Some(clip) => shape.intersection(clip?)?,
            None => shape,
        };
        match self.crop {
            Some(crop) => shown.intersection(crop),
            None => Some(shown),
        }
    }

    /// What a drawn effect that is not tied to one pane's box (a contact
    /// shadow) is cut to for pane `pane`: the output crop and, for a
    /// `CLIPPED` pane, the clip. `None`: uncut; an empty rectangle: hidden.
    fn cut(&self, pane: &glass::Pane, scale: Scale<f64>) -> Option<Rectangle<i32, Physical>> {
        let clip = (pane.state & glass::CLIPPED != 0)
            .then(|| self.clip_phys(scale))
            .flatten()
            .map(|c| c.unwrap_or_default());
        match (self.crop, clip) {
            (Some(a), Some(b)) => Some(a.intersection(b).unwrap_or_default()),
            (a, b) => a.or(b),
        }
    }

    /// Whether this set is spliced in before a backdrop request at `index`
    /// is. Both lists are consumed back to front; a set at or below the
    /// request's index goes first, except a window's, which at exactly the
    /// request's index must land above the backdrop it just got.
    fn before(&self, index: usize) -> bool {
        self.index > index || (self.index == index && !self.over)
    }

    /// Where in the element list the backdrop these panes blur starts. A
    /// window's own backdrop sits at `index` (the panes were spliced after
    /// it): stacked and subsurface panes sample it and everything under it,
    /// the rest skip it, or they re-smoke to a slab.
    fn behind_start(&self) -> usize {
        self.index + usize::from(self.over && !self.stacked && !self.sub)
    }
}

/// Whether a window's panes sit on its own glass: it has a backdrop, and that
/// is not just the ring of an opaque window (`bezel_opaque`).
fn panes_stacked(bezel_opaque: Option<bool>) -> bool {
    bezel_opaque != Some(true)
}

/// Where a window's glass comes from once its `eclipse_glass_v1` panes are
/// judged (see [`glass_source`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GlassSource {
    /// The window keeps its own backdrop and bezel, as it did before panes.
    Window,
    /// The panes carry the glass: the window's whole-body backdrop and its
    /// bezel are not drawn, so only the tiles are glass.
    Panes,
}

/// Whether a window's own glass gives way to its panes. `panes_drawn`: its
/// root surface's panes draw this frame (see [`window_takes_panes`], a
/// committed set, and the glass program ready). `had_glass`: the window would
/// have drawn a backdrop (and bezel) of its own anyway. `asked_blur`: the
/// client committed an `ext_background_effect` region over the window, so the
/// whole body is glass by request and its panes are chips on top of it (a
/// terminal's tab strip), not the only glass it has (the greeter's tiles).
/// Panes replace glass only where there was glass to replace and none was
/// asked for. A window with no panes, or whose panes cannot draw, keeps its
/// backdrop and bezel exactly as before, and so does an opaque window with
/// panes, which never had glass to give up.
fn glass_source(panes_drawn: bool, had_glass: bool, asked_blur: bool) -> GlassSource {
    if panes_drawn && had_glass && !asked_blur {
        GlassSource::Panes
    } else {
        GlassSource::Window
    }
}

/// Whether a window with a backdrop draws its `eclipse_glass_v1` panes: only
/// in glass mode, on an output the glass program can draw to, and not when the
/// window is keyed-glass (ADR 0080), carries a translucent strip, or is
/// fullscreen — those keep their behaviour as it was.
fn window_takes_panes(mode: BlurMode, keyed: bool, strip: bool, fullscreen: bool, drawable: bool) -> bool {
    mode == BlurMode::Glass && !keyed && !strip && !fullscreen && drawable
}

/// Whether `surface` has committed a non-empty `eclipse_glass_v1` pane list.
pub fn has_panes(surface: &WlSurface) -> bool {
    committed_panes(surface).is_some()
}

/// The non-empty pane list `surface` has committed, if it has one.
fn committed_panes(surface: &WlSurface) -> Option<glass::PaneSet> {
    with_states(surface, |states| {
        let mut cached = states.cached_state.get::<glass::GlassState>();
        cached.current().panes.clone().filter(|p| !p.is_empty())
    })
}

/// The committed bevel scale of a layer's `eclipse_lens_v1` (ADR 0141); 1.0
/// when the surface has no lens object.
fn layer_lens_scale(layer: &smithay::desktop::LayerSurface) -> f32 {
    with_states(layer.wl_surface(), |states| {
        let mut cached = states.cached_state.get::<glass::LayerLensState>();
        cached.current().bevel_scale
    })
}

/// One subsurface's committed pane list, with where its elements sit in the
/// window's surface list and the surface origin they are placed against.
struct SubPanes {
    surface: WlSurface,
    /// Position of the subsurface's own element in the surface list, front
    /// to back.
    at: usize,
    set: glass::PaneSet,
    size: Size<i32, Logical>,
    loc: Point<i32, Physical>,
}

/// The subsurfaces of `root` that carry `eclipse_glass_v1` panes, front to
/// back, found among `surfaces` (the window's surface elements). A subsurface
/// with no element yet (unmapped, no buffer) has nothing to sit under and is
/// skipped.
fn subsurface_panes(
    root: &WlSurface,
    surfaces: &[WaylandSurfaceRenderElement<GlesRenderer>],
    scale: Scale<f64>,
) -> Vec<SubPanes> {
    use smithay::backend::renderer::utils::RendererSurfaceStateUserData;
    use smithay::wayland::compositor::{with_surface_tree_downward, TraversalAction};
    let mut found = Vec::new();
    with_surface_tree_downward(
        root,
        (),
        |_, _, _| TraversalAction::DoChildren(()),
        |surface, states, _| {
            if surface == root {
                return;
            }
            let set = {
                let mut cached = states.cached_state.get::<glass::GlassState>();
                cached.current().panes.clone().filter(|p| !p.is_empty())
            };
            let Some(set) = set else { return };
            let id = smithay::backend::renderer::element::Id::from_wayland_resource(surface);
            let Some(at) = surfaces.iter().position(|e| *e.id() == id) else {
                return;
            };
            let size = states
                .data_map
                .get::<RendererSurfaceStateUserData>()
                .and_then(|d| d.lock().unwrap().surface_size());
            let Some(size) = size else { return };
            found.push(SubPanes {
                surface: surface.clone(),
                at,
                set,
                size,
                loc: surfaces[at].location(scale),
            });
        },
        |_, _, _| true,
    );
    found.sort_by_key(|s| s.at);
    found
}

/// The element-list index a subsurface's panes splice at: directly below its
/// own element, which sits at `base + at` (`base` is where the window's
/// surfaces start in the list).
fn sub_index(base: usize, at: usize) -> usize {
    base + at + 1
}

/// The `ext_background_effect_v1` blur area `surface` has committed, or `None`
/// when it has no such object (the compositor then picks the backdrop itself).
/// `loc` is the surface origin, output-local physical; `fallback` clips the
/// region when the surface has no size yet.
fn explicit_blur(
    surface: &WlSurface,
    fallback: Size<i32, Logical>,
    loc: Point<i32, Physical>,
    scale: Scale<f64>,
) -> Option<blur::BlurArea> {
    use smithay::backend::renderer::utils::RendererSurfaceStateUserData;
    with_states(surface, |states| {
        let mut cached = states.cached_state.get::<blur::BackgroundEffectState>();
        let region = cached.current().blur.as_ref()?;
        let size = states
            .data_map
            .get::<RendererSurfaceStateUserData>()
            .and_then(|d| d.lock().unwrap().surface_size())
            .unwrap_or(fallback);
        Some(blur::blur_area(region, size, loc, scale))
    })
}

/// `area` drawn at an animation scale about `origin`. A shape is not carried
/// through the animation: it is drawn as its bounds, like a layer's input shape.
fn scale_area(area: blur::BlurArea, origin: Point<i32, Physical>, by: Scale<f64>) -> blur::BlurArea {
    match area.bounds() {
        None => blur::BlurArea::Nothing,
        Some(r) => blur::BlurArea::Rect(anim::track::scale_about(r, origin, by)),
    }
}

/// A window's backdrop when its client asked for exactly this `area`
/// (`ext_background_effect_v1`): the area's box, the logical mask `rounding`
/// and the shape if it has several boxes. Empty areas get none. The client has
/// declared where it is translucent, so the opaque region only vetoes it where
/// it covers the whole area. No bezel: the ring would not be where the client
/// asked for glass. [`explicit_bezel`] is the exception: an area that is the
/// whole window gets the compositor-chosen backdrop and its bezel instead.
fn explicit_window_backdrop(
    area: blur::BlurArea,
    alpha: f32,
    corner: i32,
    opaque: Vec<Rectangle<i32, Physical>>,
    rounding: i32,
) -> Option<(Rectangle<i32, Physical>, i32, Option<blur::Shape>)> {
    let region = area.bounds().filter(|r| !r.is_empty())?;
    let shows = alpha < 1.0
        || match &area {
            blur::BlurArea::Shape(shape) => blur::shape_shows_through(shape, &opaque),
            _ => blur::shows_through(region, corner, opaque),
        };
    shows.then(|| {
        let shape = match area {
            blur::BlurArea::Shape(s) => Some(s),
            _ => None,
        };
        (region, rounding, shape)
    })
}

/// Does a client's explicit `area` take the compositor-chosen backdrop, bezel
/// included? Only an unshaped box that covers the whole window `rect` (a pixel
/// of slack for the area's own rounding) does: the ring then sits where the
/// client asked for glass, and the window looks the same as one that asked for
/// nothing. A partial or shaped area keeps its own box and no bezel.
fn explicit_bezel(area: &blur::BlurArea, rect: Rectangle<i32, Physical>, bezel: Option<i32>) -> bool {
    bezel.is_some() && matches!(area, blur::BlurArea::Rect(r) if blur::grow(*r, 1).contains_rect(rect))
}

/// Is `window` fullscreen? It fills its area with no border inset and is drawn
/// square (COMP-05 §3.1). A maximized window is not: under `mode "de"` it takes
/// the frame of a lone tile and looks like one. Read from the state the client
/// was last configured with.
fn fills_area(window: &Window) -> bool {
    use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State;
    if let Some(toplevel) = window.toplevel() {
        let states = toplevel.current_state().states;
        return states.contains(State::Fullscreen);
    }
    window.x11_surface().is_some_and(|x| x.is_fullscreen())
}

/// Whether a bezel may be drawn on an output with `transform`. The painted
/// border stays on a rotated output (VOL1 C-15, owner decision), so only the
/// two transforms the glass is verified on count.
fn painted_bezel_transform(transform: Transform) -> bool {
    matches!(transform, Transform::Normal | Transform::Flipped180)
}

/// Whether `mode`'s backdrop program (glass or frost) can draw a bezel on
/// `output` this frame: compiled on first use. A bezel stays off a rotated
/// output: COMP-02 / VOL1 C-15 keeps the painted border there (owner decision).
fn bezel_ready(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output: &Output,
    mode: BlurMode,
) -> bool {
    if !painted_bezel_transform(output.current_transform()) || output.current_mode().is_none() {
        return false;
    }
    let gpu = &mut *store.gpu;
    let failed = &mut gpu.compile_failed;
    let (slot, compile, what): (_, fn(&mut GlesRenderer) -> _, _) = match mode {
        BlurMode::Frost => (&mut gpu.frost, effects::compile_frost, "frost"),
        _ => (&mut gpu.glass, effects::compile_glass, "glass"),
    };
    if slot.is_none() && !failed.contains(&what) {
        match compile(renderer) {
            Ok(program) => *slot = Some(program),
            Err(err) => {
                failed.push(what);
                tracing::warn!(?err, shader = what, "compiling a bezel shader; painted borders");
            }
        }
    }
    slot.is_some()
}

/// The corner radius a layer-shell surface's backdrop is masked with.
///
/// A layer-shell surface anchored to three-plus edges, or to both edges of an
/// axis, usually spans that axis corner-to-corner; fewer/adjacent anchors
/// (launcher, toasts, notification centre) get the same radius as a window.
///
/// "Usually" because a 3-edge/opposite-pair anchor alone isn't proof of a
/// flush slab: wlr-layer-shell's own `exclusive-zone` semantics carry that
/// distinction already. `ExclusiveZone::DontCare` (or no reservation at all)
/// means "extend it all the way to the edges it is anchored to" in the
/// protocol's own words — a genuine flush edge, so it stays square. A
/// *positive* exclusive zone instead asks the compositor to reserve a bounded
/// strip, which is what a taskbar does — hyperion anchors top+left+right for
/// layout (`size: (0, HEIGHT)` stretches it edge to edge) but reserves only
/// `HEIGHT` px and draws a floating rounded pill inset within that strip, not
/// a flush bar. No other layer client anchors 3+ edges with a positive
/// exclusive zone today, so this shape structurally identifies the bar
/// without a namespace/app-id check, and gets its own radius since its content
/// draws at a different radius than every other pane's.
fn layer_radius(surface: &smithay::desktop::LayerSurface, config: &Config) -> i32 {
    if is_bar_strip(surface) {
        config.bar.rounding as i32
    } else if is_edge_layer(surface) {
        0
    } else {
        config.decoration.rounding
    }
}

/// A layer anchored to three edges or an opposite pair (an edge-spanning
/// layer, whatever it reserves).
fn is_edge_layer(surface: &smithay::desktop::LayerSurface) -> bool {
    let anchor = surface.cached_state().anchor;
    let opposite_pair = (anchor.contains(Anchor::LEFT) && anchor.contains(Anchor::RIGHT))
        || (anchor.contains(Anchor::TOP) && anchor.contains(Anchor::BOTTOM));
    let edges = [Anchor::LEFT, Anchor::RIGHT, Anchor::TOP, Anchor::BOTTOM]
        .into_iter()
        .filter(|edge| anchor.contains(*edge))
        .count();
    edges >= 3 || opposite_pair
}

/// Whether `surface` is the taskbar strip: an edge-spanning layer that reserves
/// a positive exclusive zone (see [`layer_radius`]). True in every state of the
/// bar, closed or with a drawer out, which is what the per-pane taskbar rules
/// (the drop look, cell parenting) are keyed on, so they never switch with the
/// input region.
pub fn is_bar_strip(surface: &smithay::desktop::LayerSurface) -> bool {
    is_edge_layer(surface)
        && matches!(surface.cached_state().exclusive_zone, ExclusiveZone::Exclusive(z) if z > 0)
}

/// *(C-17)* A surface anchored to all four edges and as big as the output is
/// a scrim or a selection overlay (slurp), not a sheet: glass behind it would
/// smear the whole output it asks the human to read. A sized sheet merely
/// centred by those anchors still gets its glass.
fn is_scrim(
    surface: &smithay::desktop::LayerSurface,
    size: Size<i32, Logical>,
    output: Size<i32, Logical>,
) -> bool {
    let anchored = surface.cached_state().anchor.contains(Anchor::all());
    // Below the windows, a four-edge surface is the desktop itself (ec-desktop
    // fills the usable area, which is smaller than the output once a bar
    // reserves its zone), never a sheet.
    let desktop = matches!(
        surface.layer(),
        smithay::wayland::shell::wlr_layer::Layer::Background
            | smithay::wayland::shell::wlr_layer::Layer::Bottom
    );
    anchored && (size == output || desktop)
}

/// Vol 1 §5.2: a layer whose input region is 2..=4 boxes (a bar pill and the
/// panel hanging off it) gets glass in that shape, joined by `bar.rounding`
/// fillets; any other region keeps the single rounded box (`None`). `loc` is
/// the surface's output-local physical origin.
fn layer_shape(
    surface: &smithay::desktop::LayerSurface,
    size: Size<i32, Logical>,
    loc: Point<i32, Physical>,
    scale: Scale<f64>,
    config: &Config,
) -> Option<blur::Shape> {
    let fillet = (config.bar.rounding as f64 * scale.x.max(scale.y)) as f32;
    with_states(surface.wl_surface(), |states| {
        let mut attrs = states.cached_state.get::<SurfaceAttributes>();
        blur::Shape::from_region(attrs.current().input_region.as_ref(), size, loc, scale, fillet)
    })
}

/// Whether a layer's glass shows anywhere its opaque region leaves uncovered.
fn layer_shows(
    region: Rectangle<i32, Physical>,
    shape: Option<&blur::Shape>,
    opaque: Vec<Rectangle<i32, Physical>>,
) -> bool {
    match shape {
        Some(shape) => blur::shape_shows_through(shape, &opaque),
        None => blur::shows_through(region, 0, opaque),
    }
}

/// Four solid quads (top, bottom, left, right) per window.
type Border = [SolidColorBuffer; 4];
/// A pane's contact shadow kept between frames: its element, the uniforms it was
/// last given (range, radius, drop, colour), the alpha it was built with and the
/// area it covers.
type PaneShadow = (PixelShaderElement, [f32; 6], f32, Rectangle<i32, Logical>);

/// Whether a kept pane shadow no longer matches what the pane asks for. The
/// cache is keyed by pane index, so the pane under an index can move, resize or
/// give way to another one between frames; a shadow kept on alpha alone would
/// go on drawing the old box where a pane used to be.
/// The two boxes a sheet's pane backdrop is clamped to: the first pane's box (the
/// bar's pill, which the client lists first) and the bounding box of every pane
/// that does not lie inside it (a drawer's panel). The cells on the pill are
/// inside it, so the closed bar has no second box and the first comes back
/// twice, which is one clamp. `None` only for an empty list.
fn clamp_boxes(
    mut rects: impl Iterator<Item = Rectangle<i32, Physical>> + Clone,
) -> Option<[Rectangle<i32, Physical>; 2]> {
    let first = rects.next()?;
    let rest = rects
        .filter(|r| !first.contains_rect(*r))
        .reduce(|a, b| a.merge(b))
        .unwrap_or(first);
    Some([first, rest])
}

fn pane_shadow_stale(
    kept: (&[f32; 6], f32, Rectangle<i32, Logical>),
    now: (&[f32; 6], f32, Rectangle<i32, Logical>),
) -> bool {
    kept != now
}

/// The GPU objects of a [`BorderStore`]: programs, and the elements and
/// backdrop chains built on them. A program belongs to the renderer that
/// compiled it, so there is one set per renderer ([`context::PerContext`],
/// ADR 0084).
#[derive(Default)]
pub struct BorderGpu {
    /// The redaction card's textures (ADR 0106).
    pub(crate) redact: redact::Textures,
    /// Rounded-corner texture program, compiled on the first frame that rounds.
    rounded: Option<smithay::backend::renderer::gles::GlesTexProgram>,
    /// Tint-keyed texture program (ADR 0079), compiled on the first frame a
    /// keyed strip draws; `Err` once it failed, so it is not retried per frame.
    keyed: Option<Result<smithay::backend::renderer::gles::GlesTexProgram, ()>>,
    /// The keyed lens's label, distance and glass programs (ADR 0132).
    keyed_lens: keyed_lens::Programs,
    /// Frost and glass backdrop programs, compiled on the first frame that
    /// draws a backdrop in that mode.
    frost: Option<smithay::backend::renderer::gles::GlesTexProgram>,
    glass: Option<smithay::backend::renderer::gles::GlesTexProgram>,
    /// The window/layer glass programs per preset (`effects::GlassPreset`),
    /// compiled on first use, plain and shaped.
    glass_presets: [Option<smithay::backend::renderer::gles::GlesTexProgram>; 3],
    shaped_glass_presets: [Option<smithay::backend::renderer::gles::GlesTexProgram>; 3],
    /// The glass program failed to compile; layers with panes keep the
    /// whole-surface glass instead (and it is not retried per frame).
    glass_failed: bool,
    /// The joined glass program (ADR 0130) and whether its compile failed;
    /// joined panes then draw apart (not retried per frame).
    joined_glass: Option<smithay::backend::renderer::gles::GlesTexProgram>,
    joined_failed: bool,
    /// Backdrop programs (by name) whose compile failed: warned once, not
    /// retried every frame.
    compile_failed: Vec<&'static str>,
    /// The same three (blur, frost, glass) masked to a layer's input-region
    /// shape (Vol 1 §5.2), compiled on the first frame that draws one.
    shaped: [Option<smithay::backend::renderer::gles::GlesTexProgram>; 3],
    /// Drop-shadow pixel program, compiled on the first frame that shadows.
    shadow: Option<smithay::backend::renderer::gles::GlesPixelProgram>,
    /// Glow ring pixel program, compiled on the first frame that glows.
    glow: Option<smithay::backend::renderer::gles::GlesPixelProgram>,
    /// Rounded border-ring program, compiled on the first frame that rounds.
    ring: Option<smithay::backend::renderer::gles::GlesPixelProgram>,
    /// One rounded border ring per window when rounding is on, kept alive
    /// between frames so its damage is tracked; the last-applied colour,
    /// radius, width and scale are kept to skip no-op uniform updates.
    rings: HashMap<(Output, Window), (PixelShaderElement, [f32; 7])>,
    /// One drop shadow per window when shadows are on, kept alive between
    /// frames for the same reason; the last-applied range, radius, drop and
    /// focus weight are kept to skip no-op uniform updates.
    shadows: HashMap<(Output, Window), (PixelShaderElement, [f32; 7])>,
    /// One contact shadow per glass pane (`insert_panes`), keyed by output,
    /// pane set and pane index; the last-applied shader uniforms (range,
    /// radius, drop, colour) and element alpha. Alpha is fixed at element
    /// creation, so a change rebuilds the element.
    pane_shadows: HashMap<(Output, blur::BlurKey, usize), PaneShadow>,
    /// One border glow per window when glow is on, drawn by the ring
    /// program; the last-applied colour, range and radius are kept to skip
    /// no-op uniform updates.
    glows: HashMap<(Output, Window), (PixelShaderElement, [f32; 6])>,
    /// Blur chain, programs and per-window backdrops (COMP-02 §9), one store
    /// per output so one output's retain, clear or chain size never touches
    /// another's (BLUR-04).
    blur: HashMap<Output, blur::BlurStore>,
    /// The trusted prompt's private backdrop store per output (ADR 0128),
    /// apart from `blur` so the per-frame `retain` of window backdrops never
    /// touches it and it never shares a tier with a window.
    prompt: HashMap<Output, blur::BlurStore>,
}

/// Border quads kept alive between frames, keyed by output and window: one
/// window can be drawn on several outputs, each at its own geometry.
#[derive(Default)]
pub struct BorderStore {
    borders: HashMap<(Output, Window), Border>,
    /// In-flight window moves (COMP-02 §9).
    pub anim: anim::AnimStore,
    /// One dim-inactive overlay quad per window, kept alive between frames.
    dims: HashMap<(Output, Window), SolidColorBuffer>,
    /// Programs and the elements built on them, per renderer (ADR 0084).
    gpu: context::PerContext<BorderGpu>,
    /// Glass pane elements built this frame, kept to reuse the allocation.
    pane_scratch: Vec<blur::BlurElement>,
    /// Joined shapes of the pane set this frame (ADR 0130), and their elements,
    /// kept to reuse the allocations.
    pane_shapes: glass::Shapes,
    pane_shape_scratch: Vec<blur::BlurElement>,
    /// Blur requests prepared this frame, kept to reuse the allocation (Phase 1a).
    blur_prep: Vec<BlurPrep>,
    blur_cull: Vec<bool>,
    /// Each request's uniforms, by its index in `blur_prep`: refilled in place
    /// every frame, so building them allocates nothing once warm.
    blur_uniforms: Vec<Vec<smithay::backend::renderer::gles::Uniform<'static>>>,
    blur_live: Vec<blur::BlurKey>,
    blur_tiers: Vec<u8>,
    blur_assign: Vec<Option<u8>>,
    blur_req_win: Vec<Option<usize>>,
    blur_win_req: Vec<Option<usize>>,
    blur_glass: Vec<Option<AbyssRenderElement>>,
    blur_refs: Vec<&'static AbyssRenderElement>,
    blur_wins: Vec<WinRec>,
    /// This frame's ghost backdrops and the alpha each fades by (`ghost_elements`).
    ghost_fade: Vec<(u64, f32)>,
    /// Titlebar textures under `mode "de"` (COMP-05 §7.1), per output and window.
    pub bars: titlebar::BarCache,
    /// Each output's wallpaper, the bottom-most element (ADR 0104).
    pub wallpaper: wallpaper::Store,
}

impl BorderStore {
    /// Prompt backdrops held, across renderer contexts (for tests and leaks).
    pub fn gpu_prompt_count(&self) -> usize {
        self.gpu.prompt.len()
    }

    /// Drop the GPU objects of renderer contexts not in `keep` (a GPU went
    /// away, ADR 0084).
    pub fn retain_contexts(&mut self, keep: &[ContextId<smithay::backend::renderer::gles::GlesTexture>]) {
        self.gpu.retain_contexts(keep);
        self.anim.retain_contexts(keep);
    }

    pub fn remove(&mut self, window: &Window) {
        self.borders.retain(|(_, w), _| w != window);
        self.gpu.each_mut(|g| {
            g.rings.retain(|(_, w), _| w != window);
            g.shadows.retain(|(_, w), _| w != window);
            g.glows.retain(|(_, w), _| w != window);
        });
        self.dims.retain(|(_, w), _| w != window);
        self.bars.remove(window);
    }

    /// Draw with `renderer` from here on: its programs and per-output
    /// elements become the live ones (ADR 0084). Call before building a
    /// frame's elements.
    pub fn bind(&mut self, renderer: &GlesRenderer) {
        self.gpu
            .bind(&smithay::backend::renderer::Renderer::context_id(renderer));
    }
}

/// One popup of a keyed window: its index, its physical rect (output-local)
/// its backdrop's logical corner radius and its surface elements.
type PopupGroup = (
    usize,
    Rectangle<i32, Physical>,
    i32,
    Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
);

/// The logical corner radius for the glass behind a keyed popup: read off the
/// popup's own texture alpha ([`popup_shape`]), else the window's `fallback`
/// rounding for a texture that cannot be read back (an external-OES import).
fn popup_blur_radius(renderer: &mut GlesRenderer, popup: &smithay::desktop::PopupKind, fallback: i32) -> i32 {
    popup_shape::popup_radius(renderer, popup.wl_surface()).map_or(fallback, |r| r.round() as i32)
}

/// The keyed program and the output's framebuffer axis, if keying can draw on
/// `output` (a rotated output cannot place the key region and keeps the strip
/// opaque). Compiles on first use.
fn keyed_target(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output: &Output,
) -> Option<(smithay::backend::renderer::gles::GlesTexProgram, effects::FbMap)> {
    let fb = effects::output_fb_map(output)?;
    let program = store.gpu.keyed.get_or_insert_with(|| {
        effects::compile_keyed(renderer)
            .map_err(|err| tracing::warn!(?err, "compiling the keyed-glass shader; strip stays opaque"))
    });
    Some((program.clone().ok()?, fb))
}

fn phys(p: Point<i32, Logical>, scale: Scale<f64>) -> Point<i32, Physical> {
    p.to_f64().to_physical(scale).to_i32_round()
}

/// The `translucent-region` strip of a window: the top `top` logical px of its
/// physical `rect`, at the output `scale`, never taller than the window.
pub fn strip_rect(rect: Rectangle<i32, Physical>, top: i32, scale: Scale<f64>) -> Rectangle<i32, Physical> {
    let h = ((top.max(0) as f64 * scale.y).round() as i32).clamp(0, rect.size.h.max(0));
    Rectangle::new(rect.loc, (rect.size.w, h).into())
}

/// The blur region behind a window's strip when the window is otherwise
/// opaque: the strip grown down by the corner radius, so the backdrop's own
/// rounded bottom corners fall under the opaque page and not in the strip.
/// Never past the window. `None` for an empty strip.
pub(crate) fn strip_backdrop(
    strip: Rectangle<i32, Physical>,
    rect: Rectangle<i32, Physical>,
    corner: i32,
) -> Option<Rectangle<i32, Physical>> {
    let h = (strip.size.h + corner.max(0)).min(rect.size.h);
    let region = Rectangle::new(strip.loc, (strip.size.w, h).into());
    (!strip.is_empty() && !region.is_empty()).then_some(region)
}

/// Where a window's surface elements are cut so the strip and the rest can be
/// drawn at different alphas: the output-wide band down to the strip's bottom
/// edge, and the band below it, each cut to `crop` (the tile or output) too.
pub(crate) fn strip_crops(
    strip: Rectangle<i32, Physical>,
    out_rect: Rectangle<i32, Physical>,
    crop: Option<Rectangle<i32, Physical>>,
) -> [Rectangle<i32, Physical>; 2] {
    let edge = strip.loc.y + strip.size.h;
    let above = Rectangle::new(
        out_rect.loc,
        (out_rect.size.w, (edge - out_rect.loc.y).max(0)).into(),
    );
    let below = Rectangle::new(
        (out_rect.loc.x, edge).into(),
        (out_rect.size.w, (out_rect.loc.y + out_rect.size.h - edge).max(0)).into(),
    );
    [above, below].map(|band| match crop {
        Some(c) => band.intersection(c).unwrap_or_default(),
        None => band,
    })
}

/// The opaque regions of a surface tree's elements, output-local physical.
/// Each element reports them relative to its own location.
fn opaque_of(
    els: &[WaylandSurfaceRenderElement<GlesRenderer>],
    scale: Scale<f64>,
) -> Vec<Rectangle<i32, Physical>> {
    els.iter()
        .flat_map(|e| {
            let at = e.geometry(scale).loc;
            e.opaque_regions(scale)
                .into_iter()
                .map(move |r| Rectangle::new(r.loc + at, r.size))
        })
        .collect()
}

/// The window blur gate (COMP-02 §9): a window gets a backdrop when blur is
/// on and anything shows through it, either because it is drawn below full
/// alpha (a fade or an opacity rule) or because its opaque region leaves some
/// of `region` uncovered. `radius` is the physical corner radius it is masked
/// with (see [`blur::shows_through`]). An alpha-less buffer is wholly opaque
/// and never pays for a pass.
fn wants_backdrop(
    mode: BlurMode,
    alpha: f32,
    region: Rectangle<i32, Physical>,
    radius: i32,
    opaque: Vec<Rectangle<i32, Physical>>,
) -> bool {
    mode != BlurMode::Off
        && !region.is_empty()
        && (alpha < 1.0 || blur::shows_through(region, radius, opaque))
}

/// Collect one frame's elements, front to back.
///
/// Order (topmost first) follows COMP-02 §4: overlay layer surfaces, top layer
/// surfaces, toplevels (each followed by its own border, glow, shadow and
/// blurred backdrop), then bottom and background layers.
/// Trusted UI is prepended by the caller once COMP-10 lands.
///
/// `fullscreen` says a fullscreen toplevel owns this output, which drops the
/// `Top` layer — the bar — below the window stack so the surface actually covers
/// it. `Overlay` stays on top: it is the layer reserved for things that outrank a
/// fullscreen window, such as a lock screen.
#[allow(clippy::too_many_arguments)]
pub fn collect_elements(
    renderer: &mut GlesRenderer,
    space: &Space<Window>,
    borders: &mut BorderStore,
    output: &Output,
    config: &Config,
    focus: Option<&Window>,
    im_popup: Option<&smithay::wayland::input_method::PopupSurface>,
    fullscreen: bool,
) -> Vec<AbyssRenderElement> {
    // ADR 0084: each output draws with its own GPU's renderer; the programs
    // and per-output elements in the store follow it.
    borders.bind(renderer);
    let scale = Scale::from(output.current_scale().fractional_scale());
    let output_geo = space.output_geometry(output).unwrap_or_default();
    let output_loc = output_geo.loc;
    let mut elements: Vec<AbyssRenderElement> = Vec::new();
    // (window, index in `elements` directly below its surfaces, region).
    // Filled front to back; `insert_blur` consumes it in reverse.
    let mut blur_requests: Vec<BlurRequest> = Vec::new();
    let mut pane_requests: Vec<PaneRequest> = Vec::new();

    // Layers have no rules: they take the global mode.
    let layer_mode = config.decoration.blur.mode;
    let blur_layers = layer_mode != BlurMode::Off;
    // A layer surface bigger than its output (or hanging off it) is cut to it,
    // so it never draws onto a neighbouring output's area of the shared space.
    let output_rect = Rectangle::new(
        Point::from((0, 0)),
        output_geo.size.to_f64().to_physical(scale).to_i32_round(),
    );
    // `eclipse_glass_v1` panes need the glass program; without it the layer
    // keeps its whole-surface glass.
    let panes_ok = layer_mode == BlurMode::Glass && ensure_glass(renderer, borders);
    let layers = |elements: &mut Vec<AbyssRenderElement>,
                  requests: &mut Vec<BlurRequest>,
                  pane_requests: &mut Vec<PaneRequest>,
                  which: &[Layer],
                  anim: &anim::AnimStore,
                  renderer: &mut GlesRenderer| {
        let map = layer_map_for_output(output);
        for &layer in which {
            // A layer surface that has just closed, played out in front of
            // whatever is left on its layer (`layer-close`).
            for ghost in anim.ghosts.iter().rev() {
                let anim::Ghost::Layer {
                    layer: on,
                    surfaces,
                    output: on_output,
                    geometry,
                    ..
                } = ghost
                else {
                    continue;
                };
                if *on != layer || on_output != output {
                    continue;
                }
                let t = anim.ghost_transform(ghost);
                let pivot = anim::track::pivot(&t, *geometry);
                snapshot_elements(
                    elements,
                    &smithay::backend::renderer::Renderer::context_id(&*renderer),
                    surfaces,
                    geometry.loc + t.loc(),
                    scale,
                    pivot.to_physical(scale).to_i32_round(),
                    Scale::from(t.scale),
                    None,
                    t.alpha,
                );
            }
            for surface in map.layers_on(layer).rev() {
                let Some(geo) = userdata::layer_geometry(&map, surface) else {
                    continue;
                };
                // `layer-open`: drawn displaced, scaled and faded while it
                // opens; the identity (and so exactly the plain path) otherwise.
                // Layer geometry is already output-local.
                let t = anim.layer_transform(output, surface);
                let pivot = anim::track::pivot(&t, geo);
                let drawn = t.map(geo, pivot);
                let scaled = t
                    .scaled()
                    .then(|| (pivot.to_physical(scale).to_i32_round(), Scale::from(t.scale)));
                let loc = phys(drawn.loc, scale);
                let layer_rect = Rectangle::new(loc, drawn.size.to_f64().to_physical(scale).to_i32_round());
                let crop = (!output_rect.contains_rect(layer_rect)).then_some(output_rect);
                let render_loc = match scaled {
                    // The scale is about the pivot; the surface is laid out
                    // at its target plus the offset.
                    Some(_) => phys(geo.loc + t.loc(), scale),
                    None => loc,
                };
                let els = surface.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer, render_loc, scale, t.alpha,
                );
                // Vol 1 §5.2 asks for blur behind layer-shell too. A layer
                // client declares its own translucency through the surface's
                // opaque region; anything it leaves uncovered is glass and
                // wants a backdrop. COMP-02 §9: opaque surfaces are skipped
                // entirely, so a bar that paints a solid ground costs nothing.
                // *(C-17)* Nor does a surface anchored to all four edges and
                // as big as the output: that is a scrim or a selection overlay
                // (slurp), not a sheet, and glass behind it would smear the
                // whole output it asks the human to read. A sized sheet merely
                // centred by those anchors still gets its glass.
                let scrim = is_scrim(surface, geo.size, output_geo.size);
                // Cropping can drop surfaces, so the splice index is counted on
                // what is actually pushed.
                let pushed =
                    |els: Vec<WaylandSurfaceRenderElement<GlesRenderer>>| -> Vec<AbyssRenderElement> {
                        match (scaled, crop) {
                            (Some((origin, by)), crop) => els
                                .into_iter()
                                .filter_map(|e| {
                                    let e = anim::ScaledElement::new(e, origin, by, None);
                                    match crop {
                                        Some(crop) => CropRenderElement::from_element(e, scale, crop)
                                            .map(AbyssRenderElement::CroppedScaled),
                                        None => Some(AbyssRenderElement::Scaled(e)),
                                    }
                                })
                                .collect(),
                            (None, Some(crop)) => els
                                .into_iter()
                                .filter_map(|e| CropRenderElement::from_element(e, scale, crop))
                                .map(AbyssRenderElement::Cropped)
                                .collect(),
                            (None, None) => els.into_iter().map(AbyssRenderElement::Surface).collect(),
                        }
                    };
                // `ext_background_effect_v1`: where the client says its glass
                // is replaces the whole layer rect (and the input-region
                // shape). An empty region is no blur, a scrim included.
                let explicit =
                    explicit_blur(surface.wl_surface(), geo.size, render_loc, scale).map(
                        |area| match scaled {
                            Some((origin, by)) => scale_area(area, origin, by),
                            None => area,
                        },
                    );
                // `eclipse_glass_v1`: a surface with panes gets glass under
                // each pane and none under the whole surface. Only at rest (the
                // panes are laid out at the target) and where the glass program
                // can draw (an unrotated output).
                let panes = (panes_ok && t.is_identity())
                    .then(|| effects::pane_fb_map(output))
                    .flatten()
                    .and_then(|_| committed_panes(surface.wl_surface()));
                if let Some(set) = panes {
                    let els = pushed(els);
                    let index = elements.len() + els.len();
                    // A surface with panes is only its panes, shaped by its input
                    // region or not. The bar with a drawer or the start menu out
                    // joins its panes into one glass shape (ADR 0130), and the
                    // closed bar is the same panes; a layer-level glass under
                    // them (and the sheet look it brought) made the open strip
                    // lighter, gave it a second rim, and switched on for the few
                    // frames where the input region leads the panes, which read
                    // as the whole bar flickering. So there is none, in any
                    // state: the material never depends on the region.
                    pane_requests.push(PaneRequest {
                        key: blur::BlurKey::LayerPanes(surface.clone()),
                        index,
                        set,
                        size: geo.size,
                        loc,
                        crop,
                        over: false,
                        stacked: false,
                        sub: false,
                        scaled: None,
                        alpha: 1.0,
                        sheet: is_bar_strip(surface),
                        bar: 0,
                    });
                    elements.extend(els);
                    continue;
                }
                let wants = match explicit {
                    Some(area) => area != blur::BlurArea::Nothing,
                    None => !scrim,
                };
                if blur_layers && wants {
                    // The input-region shape is laid out at the target; while
                    // the surface animates, the backdrop is its drawn box.
                    let shape = t
                        .is_identity()
                        .then(|| layer_shape(surface, geo.size, loc, scale, config))
                        .flatten();
                    let (region, shape) = match explicit {
                        Some(blur::BlurArea::Rect(r)) => (r, None),
                        Some(blur::BlurArea::Shape(s)) => (s.bounds().unwrap_or(layer_rect), Some(s)),
                        _ => (layer_rect, shape),
                    };
                    let opaque = match scaled {
                        Some((origin, by)) => opaque_of(&els, scale)
                            .into_iter()
                            .map(|r| anim::track::scale_about(r, origin, by))
                            .collect::<Vec<_>>(),
                        None => opaque_of(&els, scale),
                    };
                    if layer_shows(region, shape.as_ref(), opaque) {
                        let els = pushed(els);
                        requests.push((
                            blur::BlurKey::Layer(surface.clone()),
                            elements.len() + els.len(),
                            region,
                            layer_mode,
                            layer_radius(surface, config),
                            None,
                            shape,
                            crop,
                        ));
                        elements.extend(els);
                        continue;
                    }
                }
                elements.extend(pushed(els));
            }
        }
    };

    // The input-method popup sits above everything the shell draws (COMP-06 §1).
    if let Some((popup, loc)) = im_popup.and_then(|p| popup_location(p).map(|l| (p, l))) {
        elements.extend(
            smithay::backend::renderer::element::surface::render_elements_from_surface_tree(
                renderer,
                popup.wl_surface(),
                phys(loc - output_loc, scale),
                scale,
                1.0,
                Kind::Unspecified,
            )
            .into_iter()
            .map(AbyssRenderElement::Surface),
        );
    }

    let (above, below): (&[Layer], &[Layer]) = if fullscreen {
        (&[Layer::Overlay], &[Layer::Top, Layer::Bottom, Layer::Background])
    } else {
        (&[Layer::Overlay, Layer::Top], &[Layer::Bottom, Layer::Background])
    };
    // The shell snapshots closing windows against this context; a renderer
    // rebuilt after a GPU reset hands out a new one.
    let context = smithay::backend::renderer::Renderer::context_id(renderer);
    borders.anim.note_context(context);
    borders.anim.sync(space, &config.animations, focus);
    // Compiles the add-on shaders this frame's runs need (once per style) so
    // every query below agrees on which windows a shader draws.
    borders.anim.prepare_shaders(renderer);
    borders
        .anim
        .sync_layers(output, &config.animations, output_geo.size);
    layers(
        &mut elements,
        &mut blur_requests,
        &mut pane_requests,
        above,
        &borders.anim,
        renderer,
    );

    // Toplevels go one window at a time so each one's border and shadow stack
    // directly under its own surfaces rather than under the whole window stack
    // (COMP-02 §9). With no effect configured every surface is still emitted
    // unwrapped at alpha 1.0, so damage tracking and direct scanout are what
    // `space_render_elements` gave.
    ghost_elements(
        renderer,
        borders,
        output,
        space,
        config,
        &mut elements,
        &mut blur_requests,
    );
    let mut wins = std::mem::take(&mut borders.blur_wins);
    wins.clear();
    let mut lenses: Vec<keyed_lens::LensRequest> = Vec::new();
    window_elements(
        renderer,
        space,
        borders,
        output,
        config,
        focus,
        &mut elements,
        &mut blur_requests,
        &mut pane_requests,
        &mut lenses,
        &mut wins,
    );
    // Everything from here down lies below every window.
    let base_start = elements.len();

    layers(
        &mut elements,
        &mut blur_requests,
        &mut pane_requests,
        below,
        &borders.anim,
        renderer,
    );

    // The wallpaper is the very last element, so everything above it, and
    // every backdrop `insert_blur` builds from what lies below a window,
    // sees it. A background-layer client is drawn above it and covers it.
    elements.extend(borders.wallpaper.element(renderer, output, scale));

    insert_blur(
        renderer,
        output,
        borders,
        config,
        blur_requests,
        pane_requests,
        lenses,
        &mut elements,
        &wins,
        base_start,
    );
    wins.clear();
    borders.blur_wins = wins;

    elements
}

/// The session lock's frame with glass (ADR 0129): the locker's surface tree
/// over the compositor's own ground (the wallpaper, else `ground`), with the
/// surface's `eclipse_glass_v1` panes spliced between so each pane's backdrop
/// is that ground and nothing else.
///
/// SECURITY: this function takes no `Space`, no layer map, no focus, no popup
/// or cursor state, and builds its list from exactly three things: the lock
/// surface tree, the wallpaper element, and the ground quad. No window, layer
/// surface, popup, drag icon or other client content can reach it, so none
/// can be drawn or sampled by the lock's glass (`scan_tests` keeps it so).
///
/// `None` means the glass path is not available (not `glass` mode, no glass
/// program, a rotated output, or the locker has no panes): the caller draws
/// the locker's surface alone, as before. Never a reason to skip the lock.
pub fn lock_glass_elements(
    renderer: &mut GlesRenderer,
    borders: &mut BorderStore,
    config: &Config,
    output: &Output,
    lock_surface: &WlSurface,
    ground: &SolidColorBuffer,
) -> Option<Vec<AbyssRenderElement>> {
    if !lock_glass_possible(
        config.decoration.blur.mode,
        effects::output_fb_map(output).is_some(),
        committed_panes(lock_surface).is_some(),
    ) || !ensure_glass(renderer, borders)
    {
        return None;
    }
    let set = committed_panes(lock_surface)?;
    borders.bind(renderer);
    let scale = Scale::from(output.current_scale().fractional_scale());
    let mode = output.current_mode()?;
    let size: Size<i32, Logical> = output
        .current_transform()
        .transform_size(mode.size)
        .to_f64()
        .to_logical(scale)
        .to_i32_round();
    let mut elements: Vec<AbyssRenderElement> =
        render_elements_from_surface_tree(renderer, lock_surface, (0, 0), scale, 1.0, Kind::Unspecified);
    let index = elements.len();
    // The ground: the wallpaper, else the compositor's solid. Last, so the
    // panes' backdrop (`elements[index..]`) is this and only this.
    elements.push(
        borders
            .wallpaper
            .element(renderer, output, scale)
            .unwrap_or_else(|| {
                AbyssRenderElement::Solid(SolidColorRenderElement::from_buffer(
                    ground,
                    (0, 0),
                    scale,
                    1.0,
                    Kind::Unspecified,
                ))
            }),
    );
    let req = PaneRequest {
        key: blur::BlurKey::LockPanes(lock_surface.clone()),
        index,
        set,
        size,
        loc: Point::from((0, 0)),
        crop: None,
        over: false,
        stacked: false,
        sub: false,
        scaled: None,
        alpha: 1.0,
        sheet: false,
        bar: 0,
    };
    insert_blur(
        renderer,
        output,
        borders,
        config,
        Vec::new(),
        vec![req],
        Vec::new(),
        &mut elements,
        // No windows under the lock: nothing to cull.
        &[],
        0,
    );
    Some(elements)
}

/// Whether the lock's glass path may run: glass mode, an output the glass
/// program can draw to, and a locker that asked for panes. Anything else is
/// the plain locker surface (fail soft, never fail open: the ground is only
/// ever the wallpaper).
pub fn lock_glass_possible(mode: BlurMode, drawable: bool, has_panes: bool) -> bool {
    mode == BlurMode::Glass && drawable && has_panes
}

/// Drop the window backdrops that are hidden (see [`blur::hidden_behind`]) from
/// `requests`; returns how many. Layer and annotation backdrops are never culled.
fn cull_hidden(
    store: &mut BorderStore,
    cfg: &ec_abyss_config::Blur,
    scale: Scale<f64>,
    requests: &mut Vec<BlurRequest>,
    panes: &[PaneRequest],
    elements: &[AbyssRenderElement],
    wins: &[WinRec],
) -> usize {
    let mut cull = std::mem::take(&mut store.blur_cull);
    cull.clear();
    // How far another backdrop samples: its kernel and the glass bend.
    let sample = blur::kernel_radius(cfg)
        + effects::GlassPreset::ALL
            .iter()
            .map(|p| effects::preset_reach(*p, &cfg.glass, scale.x.max(scale.y)))
            .max()
            .unwrap_or(0);
    for (n, (key, index, region, ..)) in requests.iter().enumerate() {
        let blur::BlurKey::Window(window) = key else {
            cull.push(false);
            continue;
        };
        // Above the window's own elements, which carry its own opaque body.
        let above = wins
            .iter()
            .find(|r| &r.window == window && r.end == *index)
            .map_or(*index, |r| r.start);
        let hidden = elements
            .get(..above)
            .is_some_and(|a| blur::hidden_behind(*region, a, scale))
            && !requests
                .iter()
                .enumerate()
                .any(|(m, o)| m != n && o.1 < *index && blur::grow(o.2, sample).overlaps(*region))
            && !panes.iter().any(|p| p.index < *index);
        cull.push(hidden);
    }
    let count = cull.iter().filter(|c| **c).count();
    if count > 0 {
        let mut i = 0;
        requests.retain(|_| {
            i += 1;
            !cull[i - 1]
        });
    }
    store.blur_cull = cull;
    count
}

/// Build and splice in one blurred backdrop per translucent surface (COMP-02 §9).
///
/// Requests arrive in the order the windows were drawn (front to back); they are
/// consumed back to front so each insertion leaves the earlier indices — and the
/// backdrop of every window further back, already spliced in — intact.
#[allow(clippy::too_many_arguments)]
fn insert_blur(
    renderer: &mut GlesRenderer,
    output: &Output,
    store: &mut BorderStore,
    config: &Config,
    requests: Vec<BlurRequest>,
    panes: Vec<PaneRequest>,
    lenses: Vec<keyed_lens::LensRequest>,
    elements: &mut Vec<AbyssRenderElement>,
    wins: &[WinRec],
    base_start: usize,
) {
    let cfg = &config.decoration.blur;
    if requests.is_empty() && panes.is_empty() {
        // Nothing asked for a backdrop (blur `off`, or nothing translucent):
        // the chain must not sit in GPU memory for a frame that draws none.
        store.gpu.blur.remove(output);
        store.gpu.pane_shadows.retain(|(o, _, _), _| o != output);
        return;
    }
    let scale = Scale::from(output.current_scale().fractional_scale());
    // Occlusion cull: a window's glass wholly under an opaque rectangle above it
    // is not built, kept or drawn. It is also not in `live`, so its state is
    // dropped and it is rebuilt from scratch (a fresh member of its tier) when it
    // shows again, never from a stale backdrop. Nothing above may sample it: no
    // other backdrop whose reach touches it, no pane.
    let mut requests = requests;
    let culled = cull_hidden(store, cfg, scale, &mut requests, &panes, elements, wins);
    let mut live = std::mem::take(&mut store.blur_live);
    live.clear();
    live.extend(requests.iter().map(|(key, ..)| key.clone()));
    live.extend(panes.iter().map(|p| p.key.clone()));
    crate::gpu_timer::begin_frame(renderer);
    store.gpu.blur.entry(output.clone()).or_default().retain(&live);
    store
        .gpu
        .pane_shadows
        .retain(|(o, k, _), _| o != output || live.contains(k));
    live.clear();
    store.blur_live = live;

    // Same framebuffer-space mask as `window_elements`: needs the output's own
    // height and the sense of its vertical axis (COMP-02 §9).
    let fb_map = effects::output_fb_map(output);
    // The backdrop texture is the whole framebuffer (`gl_FragCoord` space).
    let fb_size = output
        .current_mode()
        .map(|mode| mode.size)
        .map(|size| (size.w, size.h))
        .unwrap_or((1, 1));
    let upscale = scale.x.max(scale.y);

    // Both lists are front to back, so both are consumed from the back: a pane
    // set goes in before any request whose index is not above its own.
    //
    // Phase 1a: first every request is prepared (program, uniforms, reach), then
    // the requests are grouped (`groups`), then spliced back to front. The
    // vectors live in the store, so a steady frame allocates nothing new here.
    let mut preps = std::mem::take(&mut store.blur_prep);
    preps.clear();
    let mut pool = std::mem::take(&mut store.blur_uniforms);
    for (key, index, region, mode, radius, bezel, shape, crop) in requests.into_iter().rev() {
        // The final draw's program: plain `blur` only needs one to round
        // (a square backdrop draws with smithay's own); frost and glass
        // always do, radius 0 included. A shaped layer (Vol 1 §5.2) takes
        // the shaped variant of its mode's program, plain `blur` included.
        // A rotated output (`fb_map` None) keeps the plain square
        // backdrop in every mode.
        let scaled_radius = (radius as f64 * upscale) as f32;
        let preset = if mode == BlurMode::Glass {
            match &key {
                // A single-rectangle layer sheet: geometric rule, no name match.
                blur::BlurKey::Layer(_) if shape.is_none() && bezel.is_none() => {
                    let short = region.size.w.min(region.size.h) as f32 / upscale as f32;
                    effects::GlassPreset::of_sheet(short)
                }
                // A window body in glass mode takes the Regular optics (the lit,
                // backdrop-coloured rim and edge bend, in the bevel only) with
                // its own cheap interior, so it reads as the same material as
                // the bar and the launcher; Frost stays for the other modes.
                _ => match effects::GlassPreset::of(shape.is_some(), bezel.is_some()) {
                    effects::GlassPreset::Frost => effects::GlassPreset::Regular,
                    p => p,
                },
            }
        } else {
            effects::GlassPreset::Frost
        };
        let gpu = &mut *store.gpu;
        if pool.len() <= preps.len() {
            pool.push(Vec::new());
        }
        let uniforms = &mut pool[preps.len()];
        uniforms.clear();
        let program = fb_map.and_then(|fb| {
            let (slot, compile, what): (_, fn(&mut GlesRenderer) -> _, _) = match (mode, shape.is_some()) {
                (BlurMode::Off, _) => return None,
                (BlurMode::Blur, false) if radius <= 0 => return None,
                (BlurMode::Blur, false) => (&mut gpu.rounded, effects::compile_rounded, "rounded-corner"),
                (BlurMode::Frost, false) => (&mut gpu.frost, effects::compile_frost, "frost"),
                (BlurMode::Glass, false) => {
                    let (compile, what): (fn(&mut GlesRenderer) -> _, _) = match preset {
                        effects::GlassPreset::Lens => (effects::compile_glass_lens, "glass (lens)"),
                        effects::GlassPreset::Regular => (effects::compile_glass_regular, "glass (regular)"),
                        effects::GlassPreset::Frost => (effects::compile_glass_frost, "glass (frost)"),
                    };
                    (&mut gpu.glass_presets[preset.index()], compile, what)
                }
                (BlurMode::Blur, true) => (
                    &mut gpu.shaped[0],
                    effects::compile_rounded_shaped,
                    "shaped rounded-corner",
                ),
                (BlurMode::Frost, true) => {
                    (&mut gpu.shaped[1], effects::compile_frost_shaped, "shaped frost")
                }
                (BlurMode::Glass, true) => {
                    let (compile, what): (fn(&mut GlesRenderer) -> _, _) = match preset {
                        effects::GlassPreset::Lens => {
                            (effects::compile_glass_shaped_lens, "shaped glass (lens)")
                        }
                        effects::GlassPreset::Regular => {
                            (effects::compile_glass_shaped_regular, "shaped glass (regular)")
                        }
                        effects::GlassPreset::Frost => {
                            (effects::compile_glass_shaped_frost, "shaped glass (frost)")
                        }
                    };
                    (&mut gpu.shaped_glass_presets[preset.index()], compile, what)
                }
            };
            if slot.is_none() && !gpu.compile_failed.contains(&what) {
                match compile(renderer) {
                    Ok(program) => *slot = Some(program),
                    Err(err) => {
                        gpu.compile_failed.push(what);
                        tracing::warn!(?err, shader = what, "compiling a blur shader; plain backdrop")
                    }
                }
            }
            let program = slot.clone()?;
            match mode {
                BlurMode::Frost => effects::frost_uniforms_into(
                    uniforms,
                    region,
                    fb,
                    scaled_radius,
                    cfg.frost.tint,
                    bezel.map(|b| (b.inner, b.opaque, b.rim, b.bar)),
                    fb_size,
                    config.appearance.glass_light(),
                    cfg.adaptive.effective(),
                ),
                BlurMode::Glass => {
                    let look = effects::preset_look(preset, &cfg.glass, upscale);
                    // A bezel bends across its ring only.
                    let (strength, bevel) = match bezel {
                        Some(b) if b.opaque => (look.strength, b.inner as f32),
                        Some(_) => (look.strength, look.bevel),
                        None => (look.strength, look.bevel),
                    };
                    // A lens layer (shaped, or a thin sheet) takes its bevel from
                    // `eclipse_lens_v1` (ADR 0141): the global band times the
                    // surface's scale. A zero band is a flat edge: no bend.
                    let (strength, bevel) = match (&key, preset) {
                        (blur::BlurKey::Layer(layer), effects::GlassPreset::Lens) => glass::flat_bevel_bend(
                            strength,
                            glass::scaled_lens_bevel(bevel, layer_lens_scale(layer)),
                        ),
                        _ => (strength, bevel),
                    };
                    // A joined shape (a bar and its drawer) bends and bevels by its
                    // own boxes, not its bounding box: opening a drawer must not
                    // change how deep the bar's own edge refracts.
                    let (strength, bevel) = match shape.as_ref().and_then(blur::Shape::shortest_box) {
                        Some(short) => (
                            effects::lens_strength(strength, short as f32),
                            effects::lens_bevel(bevel, short as f32),
                        ),
                        None => (strength, bevel),
                    };
                    let mut tuned = cfg.glass.clone();
                    tuned.dispersion = look.dispersion;
                    tuned.rim = look.rim;
                    // A light layer sheet of regular glass (a launcher card) is the
                    // near-white slab; windows' bezels and everything else lift 0.
                    let light = config.appearance.glass_light();
                    let slab = matches!(&key, blur::BlurKey::Layer(_))
                        && preset == effects::GlassPreset::Regular
                        && light > 0.0;
                    effects::glass_uniforms_lifted_into(
                        uniforms,
                        preset,
                        region,
                        fb,
                        scaled_radius,
                        fb_size,
                        strength,
                        bevel,
                        &tuned,
                        bezel.map(|b| (b.inner, b.opaque, b.rim, b.bar)),
                        if slab { glass::SLAB_LIFT_LIGHT } else { 0.0 },
                        0.0,
                        1.0,
                        light,
                        cfg.adaptive.effective(),
                        1.0,
                    );
                    effects::set_shade_ref(uniforms, upscale);
                }
                _ => effects::rounding_uniforms_into(uniforms, region, fb, scaled_radius),
            };
            // The boxes ride in the uniforms, so a new shape changes the
            // backdrop's `look` and bumps its commit.
            if let Some(shape) = &shape {
                uniforms.extend(effects::shape_uniforms(shape, fb));
            }
            Some(program)
        });
        // COMP-02 §3: refraction samples up to this far outside the region,
        // so damage that far out must invalidate the backdrop too.
        let glass = mode == BlurMode::Glass && program.is_some();
        let frost = mode == BlurMode::Frost && program.is_some();
        let reach = if glass {
            effects::preset_reach(preset, &cfg.glass, upscale)
        } else {
            0
        };

        // Over an opaque window only the bezel's ring is ever seen.
        let ring = bezel.filter(|b| b.opaque && (glass || frost)).map(|b| {
            (
                b.inner,
                (config.decoration.rounding.max(0) as f64 * upscale).ceil() as i32,
                b.bar,
            )
        });
        preps.push(BlurPrep {
            key,
            index,
            region,
            shape,
            crop,
            draw: program,
            reach,
            ring,
            preset,
        });
    }

    // Depth tiers (Phase 1a, `groups`): each window's tier comes from the
    // regions of the windows below it, and a blurred window of tier `d` draws
    // from the one pyramid of tier `d`.
    let mut tiers = std::mem::take(&mut store.blur_tiers);
    groups::assign_tiers(wins.len(), |k| wins[k].rect, &mut tiers);
    let mut assign = std::mem::take(&mut store.blur_assign);
    let mut req_win = std::mem::take(&mut store.blur_req_win);
    let mut win_req = std::mem::take(&mut store.blur_win_req);
    assign.clear();
    req_win.clear();
    win_req.clear();
    win_req.resize(wins.len(), None);
    for (p, prep) in preps.iter().enumerate() {
        // Only a window's own backdrop is tiered; layers, popups and anything
        // shaped keep the per-window path; a window deeper than the last tier
        // samples the last pyramid (`groups::pyramid_of`).
        let k = match &prep.key {
            blur::BlurKey::Window(w) if prep.shape.is_none() && prep.index <= base_start => {
                wins.iter().position(|r| &r.window == w && r.end == prep.index)
            }
            _ => None,
        };
        req_win.push(k);
        if let Some(k) = k {
            win_req[k] = Some(p);
        }
        // A layer sheet (the bar) that overlaps no window is a tier-0 member:
        // it samples the wallpaper-only pyramid, so window damage near it
        // rebuilds nothing and only wallpaper / bottom-layer damage does.
        // Overlapping a window (a drawer, the launcher, toasts over windows)
        // keeps the per-surface path, which sees the windows below it.
        let layer_t0 = matches!(&prep.key, blur::BlurKey::Layer(_))
            && layer_sees_no_window(prep.index, base_start, prep.region, wins.iter().map(|w| w.rect));
        assign.push(match k {
            Some(k) => Some(groups::pyramid_of(tiers[k])),
            None if layer_t0 => Some(0),
            None => None,
        });
    }

    let tiered = assign.iter().filter(|a| a.is_some()).count();
    store
        .gpu
        .blur
        .entry(output.clone())
        .or_default()
        .note_tiers(tiered, assign.len() - tiered, culled);

    // Build the pyramids, lowest tier first: tier `d` composites the windows
    // of lower tiers (their glass included) over what lies below every window.
    // Every window's own glass element is made here, from its pyramid, and
    // spliced below.
    let mut glass = std::mem::take(&mut store.blur_glass);
    glass.clear();
    glass.resize_with(preps.len(), || None);
    // Each prep's keyed lens (ADR 0132), spliced just above its backdrop.
    let mut lens_out: Vec<Option<AbyssRenderElement>> = Vec::new();
    lens_out.resize_with(preps.len(), || None);
    let mut refs = std::mem::take(&mut store.blur_refs);
    for d in 0..groups::MAX_TIERS as u8 {
        // The topmost member (last in back-to-front order) sets how much of
        // the stack the pyramid is composed from: the windows below it.
        let Some(top) = assign.iter().rposition(|a| *a == Some(d)) else {
            continue;
        };
        // A tier-0 layer member has no window; tier 0 is the base alone, which
        // ignores `k_top`.
        let Some(k_top) = req_win[top].or((d == 0).then_some(0)) else {
            continue;
        };
        let mut v = recycle(refs);
        groups::pyramid_parts(
            d,
            k_top,
            &tiers,
            |k| win_req[k].is_some_and(|pp| glass[pp].is_some()),
            |part| match part {
                groups::Part::Window(k) => v.extend(elements[wins[k].start..wins[k].end].iter()),
                groups::Part::Glass(k) => {
                    if let Some(g) = win_req[k].and_then(|pp| glass[pp].as_ref()) {
                        v.push(g);
                    }
                }
                groups::Part::Base => v.extend(elements[base_start..].iter()),
            },
        );
        let key = blur::BlurKey::Tier(d);
        let members = preps
            .iter()
            .zip(assign.iter())
            .filter(|(_, a)| **a == Some(d))
            .map(|(m, _)| blur::GroupMember {
                key: &m.key,
                region: m.region,
                reach: m.reach,
                ring: m.ring,
                shape: m.shape.as_ref(),
                preset: m.preset,
            });
        let ok = store
            .gpu
            .blur
            .entry(output.clone())
            .or_default()
            .group_refresh(renderer, output, &key, members, &v, cfg, scale)
            .is_some();
        refs = recycle(v);
        // A pyramid that could not be built hands its members to the
        // per-window path, which samples what lies below each of them.
        if !ok {
            for a in assign.iter_mut().filter(|a| **a == Some(d)) {
                *a = None;
            }
            continue;
        }
        for p in 0..preps.len() {
            if assign[p] != Some(d) {
                continue;
            }
            let draw = preps[p].draw.take().map(|program| (program, &mut pool[p]));
            let element = store.gpu.blur.entry(output.clone()).or_default().group_element(
                renderer,
                &key,
                &preps[p].key,
                preps[p].region,
                draw,
                preps[p].ring,
                scale,
            );
            lens_out[p] = element.as_ref().and_then(|e| {
                lens_for(
                    renderer,
                    store,
                    output,
                    config,
                    scale,
                    &lenses,
                    &preps[p].key,
                    e,
                    preps[p].crop,
                )
            });
            glass[p] = element.and_then(|e| wrap_blur(e, preps[p].crop, scale));
        }
    }
    store.blur_refs = recycle(refs);

    let mut panes = panes.into_iter().rev().peekable();
    for p in 0..preps.len() {
        let index = preps[p].index;
        while let Some(req) = panes.next_if(|q| q.before(index)) {
            insert_panes(renderer, output, store, config, req, elements);
        }
        let element = if assign[p].is_some() {
            glass[p].take()
        } else {
            let draw = preps[p].draw.take().map(|program| (program, &mut pool[p]));
            let behind = &elements[index..];
            let raw = store.gpu.blur.entry(output.clone()).or_default().element(
                renderer,
                output,
                &preps[p].key,
                preps[p].region,
                behind,
                cfg,
                scale,
                draw,
                preps[p].reach,
                preps[p].ring,
                preps[p].shape.as_ref(),
                match &preps[p].key {
                    blur::BlurKey::Ghost(id) => store
                        .ghost_fade
                        .iter()
                        .find(|(g, _)| g == id)
                        .map_or(1.0, |(_, a)| *a),
                    _ => 1.0,
                },
                preps[p].preset,
            );
            lens_out[p] = raw.as_ref().and_then(|e| {
                lens_for(
                    renderer,
                    store,
                    output,
                    config,
                    scale,
                    &lenses,
                    &preps[p].key,
                    e,
                    preps[p].crop,
                )
            });
            raw.and_then(|e| wrap_blur(e, preps[p].crop, scale))
        };
        if let Some(element) = element {
            elements.insert(index, element);
            if let Some(lens) = lens_out[p].take() {
                elements.insert(index, lens);
            }
        }
    }
    preps.clear();
    glass.clear();
    store.blur_prep = preps;
    store.blur_uniforms = pool;
    store.blur_glass = glass;
    store.blur_tiers = tiers;
    store.blur_assign = assign;
    store.blur_req_win = req_win;
    store.blur_win_req = win_req;
    for req in panes {
        insert_panes(renderer, output, store, config, req, elements);
    }
}

/// Make sure the glass program is compiled; false if it cannot be.
fn ensure_glass(renderer: &mut GlesRenderer, store: &mut BorderStore) -> bool {
    let lens = effects::GlassPreset::Lens.index();
    if store.gpu.glass_presets[lens].is_none() && !store.gpu.glass_failed {
        match effects::compile_glass_lens(renderer) {
            Ok(program) => store.gpu.glass_presets[lens] = Some(program),
            Err(err) => {
                store.gpu.glass_failed = true;
                tracing::warn!(
                    ?err,
                    "compiling the glass shader; layers keep whole-surface glass"
                );
            }
        }
    }
    store.gpu.glass_presets[lens].is_some()
}

/// Splice one layer surface's glass panes into the element list (`eclipse_glass_v1`).
///
/// The backdrop is blurred once over the union of the panes' boxes; the cache
/// is keyed on that union, so a pane resizing inside it re-blurs nothing. Then
/// the glass program draws once per pane, in array order (the last on top),
/// each with its own box, radius and look. A pane is the window bezel's glass
/// with its bend confined to its band, dispersion off, and no seam; tone and
/// state only move the rim and a small fill lift, scaled by the pane's alpha.
fn insert_panes(
    renderer: &mut GlesRenderer,
    output: &Output,
    store: &mut BorderStore,
    config: &Config,
    req: PaneRequest,
    elements: &mut Vec<AbyssRenderElement>,
) {
    let cfg = &config.decoration.blur;
    let scale = Scale::from(output.current_scale().fractional_scale());
    let upscale = scale.x.max(scale.y);
    let Some(fb) = effects::pane_fb_map(output) else {
        return;
    };
    let fb_size = output
        .current_mode()
        .map(|mode| mode.size)
        .map(|size| (size.w, size.h))
        .unwrap_or((1, 1));
    let Some(program) = store.gpu.glass_presets[effects::GlassPreset::Lens.index()].clone() else {
        return;
    };
    let panes = req.set.as_slice();
    let rect_of = |p: &glass::Pane| req.rect(p, scale);
    // The whole box: shape, radius and band come from it, so a clipped pane's
    // cut edge is straight (ADR 0127).
    let shape_of = |p: &glass::Pane| req.shape(p, scale);
    let light = config.appearance.glass_light();
    // A light pane's hairline is ink (STYLE.md Light); dark keeps the white one.
    let rim = (light > 0.0).then_some((0, false, glass::LIGHT_RIM_INK, 0));
    // A scaled window's corner radii scale with it.
    let grown = req.scaled.map_or(1.0, |(_, by)| by.x.max(by.y));
    // Every pane's box, drawn or not: a hover must not move the cache key.
    let Some(union) = panes.iter().filter_map(rect_of).reduce(|a, b| a.merge(b)) else {
        return;
    };
    // Panes are lenses: the lens preset's bend and fringe, from a light blur.
    let lens = effects::preset_look(effects::GlassPreset::Lens, &cfg.glass, upscale);
    let strength = lens.strength;
    // The bevel of a pane that takes the global width (bezel 0): the global
    // lens bevel times this surface's scale (ADR 0141). Refraction, rim and
    // dispersion stay global.
    let bevel_global = glass::scaled_lens_bevel(lens.bevel, req.set.bevel_scale());
    let short = panes
        .iter()
        .filter_map(shape_of)
        .map(|r| r.size.w.min(r.size.h))
        .max()
        .unwrap_or(1) as f32;
    let reach = effects::preset_reach_for(effects::GlassPreset::Lens, &cfg.glass, upscale, short);
    let mut blurs = std::mem::take(&mut store.pane_scratch);
    blurs.clear();
    // Joined shapes (ADR 0130): touching panes drawn as one piece of glass, each
    // at its lowest member's place. Without the joined program they draw apart.
    let drawn = |i: usize| {
        glass::look_on(&panes[i], light > 0.0, req.stacked).is_some() && rect_of(&panes[i]).is_some()
    };
    let mut shapes = std::mem::take(&mut store.pane_shapes);
    glass::find_shapes(panes, req.set.joins(), req.set.clip.is_some(), drawn, &mut shapes);
    let joined = if shapes.list.is_empty() {
        None
    } else {
        ensure_joined_glass(renderer, store)
    };
    if joined.is_none() {
        shapes.list.clear();
        shapes.of = [glass::ALONE; glass::MAX_PANES];
    }
    let mut shape_blurs = std::mem::take(&mut store.pane_shape_scratch);
    shape_blurs.clear();
    // A bare window's panes skip its glass; stacked ones sample it and take a
    // lighter smoke (`PaneRequest::behind_start`).
    let behind = &elements[req.behind_start()..];
    // The taskbar's blur is clamped to its panes' boxes, not their bounding box:
    // with a drawer out the bounding box holds the desktop beside the panel, and
    // mixing that into the pill's lower edge made the open bar differ from the
    // closed one (and read whatever window lay below it).
    store.gpu.blur.entry(output.clone()).or_default().set_pane_clamp(
        req.sheet
            .then(|| clamp_boxes(panes.iter().filter_map(rect_of)))
            .flatten(),
    );
    store.gpu.blur.entry(output.clone()).or_default().pane_elements(
        renderer,
        output,
        fb,
        &req.key,
        union,
        behind,
        cfg,
        scale,
        reach,
        &program,
        panes.len(),
        req.alpha,
        |i, uniforms| {
            // A joined member draws as its shape (below), not alone.
            if shapes.of[i] != glass::ALONE {
                return None;
            }
            let card_drop = req.sheet && glass::is_card_drop_cut(panes, i, Some(req.drawn_cut()));
            let pane = &glass::drop_neutral(&panes[i], card_drop);
            let mut look = glass::look_on(pane, light > 0.0, req.stacked)?;
            if light == 0.0 && card_drop {
                look.lift = look.lift.max(glass::DROP_LIFT_DARK);
            }
            if card_drop {
                look.shade = 0.0;
                look.rim *= if light > 0.0 {
                    glass::DROP_RIM_GAIN_LIGHT
                } else {
                    glass::DROP_RIM_GAIN
                };
            }
            let rect = rect_of(pane)?;
            let shape = shape_of(pane)?;
            let mut tuned = cfg.glass.clone();
            tuned.dispersion = lens.dispersion;
            tuned.rim = lens.rim * look.rim;
            // A control nested in a card pane is a fill on the card, not glass.
            {
                if let (Some(parent), Some(cell)) = (
                    glass::cell_parent_on_cut(panes, i, req.sheet, Some(req.drawn_cut())),
                    glass::cell_look(pane, light > 0.0),
                ) {
                    tuned.rim = lens.rim * cell.rim;
                    effects::glass_uniforms_lifted_into(
                        uniforms,
                        effects::GlassPreset::Lens,
                        rect,
                        fb,
                        (pane.radius as f64 * upscale * grown) as f32,
                        fb_size,
                        0.0,
                        4.0 * (upscale * grown) as f32,
                        &tuned,
                        rim,
                        cell.fill,
                        // `shade` is the ink ramp of a rest pane; a cell is flat.
                        0.0,
                        1.0,
                        light,
                        0.0,
                        2.0,
                    );
                    let margin = glass::cell_shadow_margin(pane, &panes[parent]) as f64 * upscale * grown;
                    let shadow = if light > 0.0 {
                        glass::CELL_SHADOW_ALPHA_LIGHT
                    } else {
                        glass::CELL_SHADOW_ALPHA_DARK
                    };
                    effects::mark_cell(
                        uniforms,
                        margin as f32,
                        if margin > 0.5 {
                            shadow * pane.alpha as f32 / 255.0
                        } else {
                            0.0
                        },
                    );
                    let m = margin.round() as i32;
                    return Some(Rectangle::new(
                        (rect.loc.x - m, rect.loc.y - m).into(),
                        (rect.size.w + 2 * m, rect.size.h + 2 * m).into(),
                    ));
                }
            }
            {
                // A zero band is a flat edge (ADR 0141): no bend at all.
                let bevel_px = if pane.bezel == 0 {
                    bevel_global * grown as f32
                } else {
                    glass::band(pane, shape, upscale * grown)
                };
                let (bend, bevel_px) = glass::flat_bevel_bend(strength * glass::lens_scale(pane), bevel_px);
                effects::glass_uniforms_capped_into(
                    uniforms,
                    effects::GlassPreset::Lens,
                    shape,
                    fb,
                    (pane.radius as f64 * upscale * grown) as f32,
                    fb_size,
                    bend,
                    bevel_px,
                    &tuned,
                    rim,
                    glass::slab_lift(pane, light > 0.0, look.lift),
                    look.shade,
                    look.smoke,
                    light,
                    cfg.adaptive.effective(),
                    2.0,
                    effects::LENS_STRENGTH_FRACTION_PANE,
                );
                effects::set_shade_ref(uniforms, upscale * grown);
                if card_drop {
                    effects::set_rim_neutral(uniforms, glass::DROP_RIM_NEUTRAL);
                }
            }
            Some(rect)
        },
        &mut blurs,
        effects::GlassPreset::Lens,
    );
    if let Some(joined) = &joined {
        let common = effects::JoinedCommon {
            dispersion: lens.dispersion,
            rim_color: rim.map_or([1.0; 4], |r| r.2),
            scheme_light: light,
            adapt: cfg.adaptive.effective(),
            layers: 2.0,
            // The reference control size in physical px, as `set_shade_ref` gives
            // a single pane: 40 logical at this scale. Passing the bare scale
            // (about 1) made the joined edge band ~2 px and its rim 23% strong.
            shade_ref: effects::SHADE_REF * (upscale * grown) as f32,
        };
        let count = shapes.list.len();
        store.gpu.blur.entry(output.clone()).or_default().shape_elements(
            renderer,
            output,
            fb,
            &req.key,
            union,
            behind,
            cfg,
            scale,
            reach,
            joined,
            count,
            req.alpha,
            |s, uniforms| {
                let shape = shapes.list[s];
                let mut members = Vec::with_capacity(shape.len);
                let mut bbox_shape: Option<Rectangle<i32, Physical>> = None;
                let mut bbox_drawn: Option<Rectangle<i32, Physical>> = None;
                // A layer sheet's bar-sized member (the pill) sets the look of
                // its panel members: see `glass::size_class_look`.
                let pill = if req.sheet {
                    shape
                        .members()
                        .iter()
                        .map(|&m| &panes[m as usize])
                        .find(|p| p.w.min(p.h) < glass::SLAB_MIN_SHORT)
                        .and_then(|p| glass::look_on(p, light > 0.0, req.stacked))
                } else {
                    None
                };
                // The same bend the single pane gets, from its own box.
                let bend_of = |pane: &glass::Pane, shape_box: Rectangle<i32, Physical>| {
                    let bend_bevel = if pane.bezel == 0 {
                        bevel_global * grown as f32
                    } else {
                        glass::band(pane, shape_box, upscale * grown)
                    };
                    // A zero band is a flat edge (ADR 0141).
                    let (bend, bend_bevel) =
                        glass::flat_bevel_bend(strength * glass::lens_scale(pane), bend_bevel);
                    effects::effective_bend(
                        effects::GlassPreset::Lens,
                        shape_box,
                        bend,
                        bend_bevel,
                        0.0,
                        0.0,
                        effects::LENS_STRENGTH_FRACTION_PANE,
                    )
                };
                // The bar-sized pill's own bend, when the sheet has one.
                let pill_bend = if req.sheet {
                    shape
                        .members()
                        .iter()
                        .map(|&m| &panes[m as usize])
                        .find(|p| p.w.min(p.h) < glass::SLAB_MIN_SHORT)
                        .and_then(|p| Some(bend_of(p, shape_of(p)?)))
                } else {
                    None
                };
                for (k, &m) in shape.members().iter().enumerate() {
                    let pane = &panes[m as usize];
                    let own = glass::look_on(pane, light > 0.0, req.stacked)?;
                    let look = glass::size_class_look(own, pane, pill);
                    let rect = rect_of(pane)?;
                    let shape_box = shape_of(pane)?;
                    bbox_shape = Some(bbox_shape.map_or(shape_box, |b| b.merge(shape_box)));
                    bbox_drawn = Some(bbox_drawn.map_or(rect, |b| b.merge(rect)));
                    // A drawer panel joined to the bar's pill takes the pill's bend
                    // (as it takes its look, `size_class_look`): its own bevel is
                    // far wider, so the rim's width would jump at the fillet.
                    let (member_strength, member_bevel) = match pill_bend {
                        Some(b) if pane.w.min(pane.h) >= glass::SLAB_MIN_SHORT => b,
                        _ => bend_of(pane, shape_box),
                    };
                    members.push(effects::JoinedMember {
                        rect: shape_box,
                        radius: (pane.radius as f64 * upscale * grown) as f32,
                        fillet: (shape.fillet[k] as f64 * upscale * grown) as f32,
                        bevel: member_bevel,
                        strength: member_strength,
                        lift: glass::joined_lift(pane, light > 0.0, look.lift, pill.is_some()),
                        shade: look.shade,
                        smoke: look.smoke,
                        rim: lens.rim * look.rim,
                    });
                }
                effects::joined_uniforms_into(uniforms, fb, bbox_shape?, &members, &common, fb_size);
                bbox_drawn
            },
            &mut shape_blurs,
            effects::GlassPreset::Lens,
        );
    }
    store
        .gpu
        .blur
        .entry(output.clone())
        .or_default()
        .set_pane_clamp(None);
    // The contact shadows go in before the glass, at the same index, so they
    // lie under every pane's glass (STYLE.md Light; the shell cell's drop).
    // A pressed or resting cell casts none (`glass::casts_shadow`).
    if let Some(shadow) = pane_shadow_program(renderer, store) {
        let rgb = config.appearance.shadow_rgb();
        for (i, pane) in panes.iter().enumerate() {
            let Some(rect) = rect_of(pane).filter(|_| {
                glass::casts_shadow(pane)
                    && glass::cell_parent_on_cut(panes, i, req.sheet, Some(req.drawn_cut())).is_none()
            }) else {
                continue;
            };
            let rect = shape_of(pane).unwrap_or(rect);
            let cell = rect.to_f64().to_logical(scale).to_i32_round();
            let area = glass::shadow_area(cell, light > 0.0);
            let [range, radius, drop] = glass::shadow_params(pane.radius as f32 * grown as f32, light > 0.0);
            let alpha = pane.alpha as f32 / 255.0
                * req.alpha
                * if light > 0.0 {
                    glass::SHADOW_ALPHA_LIGHT
                } else {
                    1.0
                };
            let params = [range, radius, drop, rgb[0], rgb[1], rgb[2]];
            let uniforms = || effects::shadow_uniforms([range, radius, drop], 0.0, rgb);
            let (element, applied, applied_alpha, applied_area) = store
                .gpu
                .pane_shadows
                .entry((output.clone(), req.key.clone(), i))
                .or_insert_with(|| {
                    (
                        PixelShaderElement::new(
                            shadow.clone(),
                            area,
                            None,
                            alpha,
                            uniforms(),
                            Kind::Unspecified,
                        ),
                        params,
                        alpha,
                        area,
                    )
                });
            if pane_shadow_stale((applied, *applied_alpha, *applied_area), (&params, alpha, area)) {
                *element =
                    PixelShaderElement::new(shadow.clone(), area, None, alpha, uniforms(), Kind::Unspecified);
                *applied = params;
                *applied_alpha = alpha;
                *applied_area = area;
            }
            let element = match req.cut(pane, scale) {
                Some(crop) => CropRenderElement::from_element(element.clone(), scale, crop)
                    .map(AbyssRenderElement::CroppedShader),
                None => Some(AbyssRenderElement::Shader(element.clone())),
            };
            if let Some(element) = element {
                elements.insert(req.index, element);
            }
        }
    }
    // A pane list that shrank drops its stale shadows.
    store
        .gpu
        .pane_shadows
        .retain(|(o, k, i), _| o != output || k != &req.key || *i < panes.len());
    // Inserting each at the same index leaves the last pane in front. `blurs`
    // holds one element per drawn pane, in pane order.
    let mut glass_of = blurs.drain(..);
    let mut shape_glass = shape_blurs.drain(..);
    for i in 0..panes.len() {
        if !drawn(i) {
            continue;
        }
        let element = if shapes.of[i] == glass::ALONE {
            glass_of.next()
        } else {
            let shape = &shapes.list[shapes.of[i] as usize];
            // A shape sits at its lowest member; the rest draw nothing of their own.
            if shape.members()[0] as usize != i {
                continue;
            }
            shape_glass.next()
        };
        let Some(element) = element else { break };
        let element = match req.crop {
            Some(crop) => {
                CropRenderElement::from_element(element, scale, crop).map(AbyssRenderElement::CroppedBlur)
            }
            None => Some(AbyssRenderElement::Blur(element)),
        };
        if let Some(element) = element {
            elements.insert(req.index, element);
        }
    }
    drop(glass_of);
    drop(shape_glass);
    store.pane_scratch = blurs;
    store.pane_shape_scratch = shape_blurs;
    store.pane_shapes = shapes;
}

/// The joined glass program (ADR 0130), compiled on first use and kept per
/// renderer. `None` when it failed to compile: joined panes draw apart.
fn ensure_joined_glass(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
) -> Option<smithay::backend::renderer::gles::GlesTexProgram> {
    if store.gpu.joined_glass.is_none() && !store.gpu.joined_failed {
        match effects::compile_glass_joined(renderer) {
            Ok(program) => store.gpu.joined_glass = Some(program),
            Err(err) => {
                store.gpu.joined_failed = true;
                tracing::warn!(?err, "compiling the joined glass shader; joined panes draw apart");
            }
        }
    }
    store.gpu.joined_glass.clone()
}

/// The drop-shadow program for pane contact shadows, compiled on first use and
/// shared with the window shadow (`store.shadow`). Not gated on
/// `decoration.shadow`: a cell's shadow is part of its look, as the shell
/// draws it, whether or not windows shadow.
fn pane_shadow_program(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
) -> Option<smithay::backend::renderer::gles::GlesPixelProgram> {
    if store.gpu.shadow.is_none() {
        match effects::compile_shadow(renderer) {
            Ok(program) => store.gpu.shadow = Some(program),
            Err(err) => {
                tracing::warn!(?err, "compiling the shadow shader; pane shadows disabled");
                return None;
            }
        }
    }
    store.gpu.shadow.clone()
}

/// How much of the neutral hairline an unfocused window's bezel keeps.
const BEZEL_DIM: f32 = 0.6;

/// Windows that have left the space, still playing out (COMP-02 §9), front
/// to back, above the mapped windows: a closing window was usually on top.
///
/// Each ghost gets its surfaces (through the rounded-corner mask when
/// rounding is on), then the border and drop shadow its window had, in the
/// focus state it left in, all at the ghost's transform and alpha. No glow and
/// no backdrop: a ghost is gone within a few frames. The decorations are built
/// fresh each frame rather than kept, since a ghost moves every frame anyway.
/// With no ghost this does nothing.
fn ghost_elements(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output: &Output,
    space: &Space<Window>,
    config: &Config,
    out: &mut Vec<AbyssRenderElement>,
    blurred: &mut Vec<BlurRequest>,
) {
    store.ghost_fade.clear();
    if store.anim.ghosts.is_empty() {
        return;
    }
    let Some(output_geo) = space.output_geometry(output) else {
        return;
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let rounding = effects::output_fb_map(output)
        .filter(|_| config.decoration.rounding > 0)
        .zip(store.gpu.rounded.clone());
    let radius = (config.decoration.rounding as f64 * scale.x.max(scale.y)) as f32;

    let now = store.anim.now();
    // Compiled before the loop, which borrows the ghosts out of the store.
    let bezel_ready = [
        bezel_ready(renderer, store, output, BlurMode::Glass),
        bezel_ready(renderer, store, output, BlurMode::Frost),
    ];
    let mut fades: Vec<(u64, f32)> = Vec::new();
    let out_rect = Rectangle::new(
        Point::from((0, 0)),
        output_geo.size.to_f64().to_physical(scale).to_i32_round(),
    );
    let context = Some(smithay::backend::renderer::Renderer::context_id(&*renderer));
    let rounded = store
        .gpu
        .rounded
        .clone()
        .filter(|_| config.decoration.rounding > 0);
    for index in (0..store.anim.ghosts.len()).rev() {
        let ghost = &store.anim.ghosts[index];
        if ghost.output() != output {
            continue;
        }
        let mut t = store.anim.ghost_transform(ghost);
        let at = match ghost {
            anim::Ghost::Live { window, from_loc, .. } => Rectangle::new(*from_loc, window.geometry().size),
            anim::Ghost::Snapshot { geometry, .. } => *geometry,
            // Drawn by the `layers` pass, at its layer's depth.
            anim::Ghost::Layer { .. } => continue,
        };
        // An add-on transition shader draws this ghost in place of the
        // built-in style: the window's copy through the shader, the border and
        // shadow fading with the run. If the copy cannot be made the built-in
        // track draws instead, from where it is.
        if let Some(run) = store.anim.ghost_shader(ghost).cloned() {
            let local = Rectangle::new(at.loc - output_geo.loc, at.size);
            let element = context.clone().and_then(|context| {
                transition_quad(
                    renderer,
                    &mut store.anim.shaders,
                    context,
                    now,
                    &run,
                    local,
                    scale,
                    rounded.as_ref().map(|p| (p, radius)),
                    |renderer, origin, mask| match ghost {
                        anim::Ghost::Live { window, .. } if window.alive() => {
                            live_content(renderer, window, origin, scale, 1.0, mask)
                        }
                        anim::Ghost::Snapshot { surfaces, .. } => {
                            let base = origin.to_f64().to_logical(scale).to_i32_round();
                            let mut content = Vec::new();
                            snapshot_elements(
                                &mut content,
                                &smithay::backend::renderer::Renderer::context_id(&*renderer),
                                surfaces,
                                base,
                                scale,
                                Point::default(),
                                Scale::from(1.0),
                                mask,
                                1.0,
                            );
                            content
                        }
                        _ => Vec::new(),
                    },
                )
            });
            if let Some(element) = element {
                // No border or shadow: a rim around the whole rectangle
                // would show the window the shader is burning away.
                out.push(AbyssRenderElement::Transition(element));
                continue;
            }
            t = anim::Transform::identity().compose(ghost.track().at(now).0);
        }
        let pivot = anim::track::pivot(&t, at);
        let drawn = t.map(at, pivot);
        if !drawn.overlaps(output_geo) {
            continue;
        }
        // Base opacity as the window was drawn: the rule, else the pair.
        let deco = &config.decoration;
        let opacity = ghost
            .window()
            .and_then(userdata::opacity_of)
            .unwrap_or(if ghost.active() {
                deco.active_opacity
            } else {
                deco.inactive_opacity
            });
        let alpha = opacity * t.alpha;
        let origin = (pivot - output_geo.loc.to_f64())
            .to_physical(scale)
            .to_i32_round();
        let by = Scale::from(t.scale);
        let mask = rounding.as_ref().map(|(fb, program)| {
            let rect = Rectangle::new(
                phys(drawn.loc - output_geo.loc, scale),
                drawn.size.to_f64().to_physical(scale).to_i32_round(),
            );
            (program.clone(), effects::rounding_uniforms(rect, *fb, radius))
        });
        match ghost {
            anim::Ghost::Live { window, .. } => {
                if !window.alive() {
                    continue;
                }
                let render_loc = at.loc + t.loc() - window.geometry().loc - output_geo.loc;
                let els = window.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    phys(render_loc, scale),
                    scale,
                    alpha,
                );
                out.extend(els.into_iter().map(|s| {
                    AbyssRenderElement::Scaled(anim::ScaledElement::new(s, origin, by, mask.clone()))
                }));
            }
            anim::Ghost::Snapshot { surfaces, .. } => {
                snapshot_elements(
                    out,
                    &smithay::backend::renderer::Renderer::context_id(&*renderer),
                    surfaces,
                    at.loc + t.loc() - output_geo.loc,
                    scale,
                    origin,
                    by,
                    mask.clone(),
                    alpha,
                );
            }
            anim::Ghost::Layer { .. } => {}
        }
        // A live window's decor is drawn opaque whatever its opacity, so the
        // ghost's carries the animation's alpha alone.
        let mode = ghost
            .window()
            .and_then(userdata::blur_of)
            .map_or(config.decoration.blur.mode, |rule| {
                rule.resolve(config.decoration.blur.mode)
            });
        let decor = GhostDecor {
            output_loc: output_geo.loc,
            scale,
            rounded: rounding.is_some(),
            glassy: matches!(mode, BlurMode::Glass | BlurMode::Frost),
            active: ghost.active(),
            alpha: t.alpha,
        };
        ghost_decor(store, config, &decor, drawn, out);

        // The glass it had stays under it while it fades, with the bezel
        // rim a live window has, so a close keeps the window's material.
        let has_panes = match ghost {
            anim::Ghost::Live { window, .. } => {
                smithay::wayland::seat::WaylandFocus::wl_surface(window).is_some_and(|s| has_panes(&s))
            }
            anim::Ghost::Snapshot { panes, .. } => *panes,
            anim::Ghost::Layer { .. } => false,
        };
        if mode != BlurMode::Off && !has_panes {
            let upscale = scale.x.max(scale.y);
            let bezel = bezel_width(
                mode,
                bezel_ready[(mode == BlurMode::Frost) as usize],
                false,
                config.general.border_size,
                upscale,
            );
            let rect = Rectangle::new(
                phys(drawn.loc - output_geo.loc, scale),
                drawn.size.to_f64().to_physical(scale).to_i32_round(),
            );
            let corner = match rounding {
                Some(_) => (deco.rounding as f64 * upscale).ceil() as i32,
                None => 0,
            };
            let backdrop = window_backdrop(
                mode,
                alpha,
                rect,
                corner,
                Vec::new(),
                deco.rounding,
                config.general.border_size,
                bezel,
            );
            if let Some((region, radius, bezel)) = backdrop {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                match ghost {
                    anim::Ghost::Live { window, .. } => window.hash(&mut hasher),
                    anim::Ghost::Snapshot { surfaces, .. } => {
                        surfaces.first().map(|s| s.id.clone()).hash(&mut hasher)
                    }
                    anim::Ghost::Layer { .. } => {}
                }
                let id = hasher.finish();
                let rim = if ghost.active() { 1.0 } else { BEZEL_DIM };
                let bezel = bezel.map(|(inner, opaque)| Bezel {
                    inner,
                    opaque,
                    bar: 0,
                    rim: [rim; 4],
                });
                fades.push((id, t.alpha));
                blurred.push((
                    blur::BlurKey::Ghost(id),
                    out.len(),
                    region,
                    mode,
                    radius,
                    bezel,
                    None,
                    Some(out_rect),
                ));
            }
        }
    }
    store.ghost_fade = fades;
}

/// A window's surface tree for the transition shader's offscreen copy:
/// `origin` is where its geometry's top-left sits inside the copy.
fn live_content(
    renderer: &mut GlesRenderer,
    window: &Window,
    origin: Point<i32, Physical>,
    scale: Scale<f64>,
    alpha: f32,
    mask: Option<anim::track::Mask>,
) -> Vec<AbyssRenderElement> {
    let loc = origin
        + phys(
            Point::from((-window.geometry().loc.x, -window.geometry().loc.y)),
            scale,
        );
    window
        .render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(renderer, loc, scale, alpha)
        .into_iter()
        .map(|s| {
            AbyssRenderElement::Scaled(anim::ScaledElement::new(
                s,
                Point::default(),
                Scale::from(1.0),
                mask.clone(),
            ))
        })
        .collect()
}

/// Draw a window through an add-on transition shader (ADR 0073): `content`
/// builds its elements with the geometry's top-left at the given point inside
/// the offscreen copy, which is the window grown by the run's margin. `at` is
/// the geometry as laid out, output-local logical; `rounded` is the corner
/// program and physical radius, applied to the copy so the shader sees the
/// window's shape. `None` means the copy could not be made.
#[allow(clippy::too_many_arguments)]
fn transition_quad(
    renderer: &mut GlesRenderer,
    shaders: &mut anim::ShaderRegistry,
    context: ContextId<smithay::backend::renderer::gles::GlesTexture>,
    now: std::time::Instant,
    run: &anim::ShaderRun,
    at: Rectangle<i32, Logical>,
    scale: Scale<f64>,
    rounded: Option<(&smithay::backend::renderer::gles::GlesTexProgram, f32)>,
    content: impl FnOnce(
        &mut GlesRenderer,
        Point<i32, Physical>,
        Option<anim::track::Mask>,
    ) -> Vec<AbyssRenderElement>,
) -> Option<anim::ShaderElement> {
    let win: Size<i32, Physical> = at.size.to_f64().to_physical(scale).to_i32_round();
    let quad = run.quad(at.size, scale);
    let origin = quad.origin();
    // The copy is rendered upright, so its rounding mask is unmirrored.
    let mask = rounded.map(|(program, radius)| {
        let rect = Rectangle::new(origin, win);
        (
            program.clone(),
            effects::rounding_uniforms(
                rect,
                effects::FbMap {
                    fb: quad.size(win),
                    transform: Transform::Normal,
                },
                radius,
            ),
        )
    });
    // Built only when the copy is drawn: a frozen ghost's is built once.
    shaders.element(
        renderer,
        context,
        run,
        now,
        win,
        quad,
        phys(at.loc, scale) - origin,
        scale,
        |renderer| content(renderer, origin, mask),
    )
}

/// A snapshot ghost's textures as elements: `base` is the geometry's top-left
/// as drawn, output-local logical; `origin` and `by` scale about the pivot.
#[allow(clippy::too_many_arguments)]
fn snapshot_elements(
    out: &mut Vec<AbyssRenderElement>,
    context: &smithay::backend::renderer::ContextId<smithay::backend::renderer::gles::GlesTexture>,
    surfaces: &[anim::SnapshotSurface],
    base: Point<i32, Logical>,
    scale: Scale<f64>,
    origin: Point<i32, Physical>,
    by: Scale<f64>,
    mask: Option<(
        smithay::backend::renderer::gles::GlesTexProgram,
        Vec<smithay::backend::renderer::gles::Uniform<'static>>,
    )>,
    alpha: f32,
) {
    use smithay::backend::renderer::element::texture::TextureRenderElement;

    // A snapshot's texture belongs to the renderer that drew the window; on
    // another GPU's output it has nothing to show (ADR 0084).
    out.extend(surfaces.iter().filter(|s| &s.context == context).map(|s| {
        let texture = TextureRenderElement::from_static_texture(
            s.id.clone(),
            s.context.clone(),
            (base + s.offset).to_f64().to_physical(scale),
            s.texture.clone(),
            s.buffer_scale,
            s.transform,
            Some(alpha),
            Some(s.src),
            Some(s.size),
            None,
            Kind::Unspecified,
        );
        AbyssRenderElement::ScaledTexture(anim::ScaledElement::new(texture, origin, by, mask.clone()))
    }));
}

/// Where and how one ghost's decor is drawn.
struct GhostDecor {
    output_loc: Point<i32, Logical>,
    scale: Scale<f64>,
    /// Whether the ghost's surfaces go through the rounded mask.
    rounded: bool,
    /// Glass and frost: the bezel is the frame there, so no painted ring.
    glassy: bool,
    active: bool,
    alpha: f32,
}

/// A ghost's border and drop shadow (COMP-02 §9): the same shapes
/// `push_border` and `push_shadow` draw for a live window (no ring in glass
/// or frost, where a live window's frame is its bezel), around `geo`
/// (global, as drawn), at the decor's alpha. A program not compiled yet — no
/// live window has needed it — draws nothing rather than compiling mid-ghost.
fn ghost_decor(
    store: &BorderStore,
    config: &Config,
    decor: &GhostDecor,
    geo: Rectangle<i32, Logical>,
    out: &mut Vec<AbyssRenderElement>,
) {
    let GhostDecor {
        output_loc,
        scale,
        rounded,
        glassy,
        active,
        alpha,
    } = *decor;
    let width = config.general.border_size;
    if width > 0 && !glassy {
        let color = if active {
            config.general.col_active
        } else {
            config.general.col_inactive
        };
        let outer = Rectangle::new(
            (geo.loc.x - width - output_loc.x, geo.loc.y - width - output_loc.y).into(),
            (geo.size.w + 2 * width, geo.size.h + 2 * width).into(),
        );
        match store.gpu.ring.as_ref().filter(|_| rounded) {
            Some(program) => out.push(AbyssRenderElement::Shader(PixelShaderElement::new(
                program.clone(),
                outer,
                None,
                alpha,
                effects::border_uniforms(
                    color,
                    config.decoration.rounding as f32,
                    width as f32,
                    scale.x.max(scale.y) as f32,
                ),
                Kind::Unspecified,
            ))),
            None => {
                let inner_h = (outer.size.h - 2 * width).max(0);
                let quads = [
                    Rectangle::new(outer.loc, (outer.size.w, width).into()),
                    Rectangle::new(
                        (outer.loc.x, outer.loc.y + outer.size.h - width).into(),
                        (outer.size.w, width).into(),
                    ),
                    Rectangle::new((outer.loc.x, outer.loc.y + width).into(), (width, inner_h).into()),
                    Rectangle::new(
                        (outer.loc.x + outer.size.w - width, outer.loc.y + width).into(),
                        (width, inner_h).into(),
                    ),
                ];
                for quad in quads {
                    out.push(AbyssRenderElement::Solid(SolidColorRenderElement::from_buffer(
                        &SolidColorBuffer::new(quad.size, color),
                        phys(quad.loc, scale),
                        scale,
                        alpha,
                        Kind::Unspecified,
                    )));
                }
            }
        }
    }
    let shadow = &config.decoration.shadow;
    if let Some(program) = store
        .gpu
        .shadow
        .as_ref()
        .filter(|_| shadow.enabled && shadow.range > 0)
    {
        let (area, geometry) =
            shadow_geometry(geo, output_loc, shadow.range, shadow_drop(shadow.range), config);
        out.push(AbyssRenderElement::Shader(PixelShaderElement::new(
            program.clone(),
            area,
            None,
            alpha,
            effects::shadow_uniforms(
                geometry,
                if active { 1.0 } else { 0.0 },
                config.appearance.shadow_rgb(),
            ),
            Kind::Unspecified,
        )));
    }
}

/// Per-window toplevel elements, front to back, with `decoration` opacity and
/// `dim-inactive` applied (COMP-02 §9), pushed straight onto `out`.
///
/// Each window contributes, topmost first: its dim overlay, its surfaces, its
/// border, its drop shadow, and — spliced in afterwards by `insert_blur` at the
/// index recorded in `blurred` — its blurred backdrop. A window's decorations
/// therefore stack directly under its own surfaces and above every window
/// further back, and its backdrop samples only what lies behind the window,
/// never its own border or shadow.
///
/// Any surface drawn at less than full alpha cannot go to a scanout plane; with
/// no effect configured every surface goes out unwrapped at alpha 1.0.
#[allow(clippy::too_many_arguments)]
fn window_elements(
    renderer: &mut GlesRenderer,
    space: &Space<Window>,
    store: &mut BorderStore,
    output: &Output,
    config: &Config,
    focus: Option<&Window>,
    out: &mut Vec<AbyssRenderElement>,
    blurred: &mut Vec<BlurRequest>,
    pane_requests: &mut Vec<PaneRequest>,
    lenses: &mut Vec<keyed_lens::LensRequest>,
    wins: &mut Vec<WinRec>,
) {
    let Some(output_geo) = space.output_geometry(output) else {
        return;
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let deco = &config.decoration;
    // Only windows that reach this output get any decoration work. A window
    // across a seam reaches both outputs and is drawn, cut to each one, on both.
    let mut live = windows_on_output(space, output_geo, |w| store.anim.transform(w).loc());
    // A window travelling in from off its own output's edge is not shown on
    // the display that edge leads to.
    live.retain(|w| store.anim.confined(w).is_none_or(|home| home == output_geo));
    // The output's own rectangle, output-local physical: nothing of a window
    // (surface tree, popups, decorations) is ever drawn outside it.
    let out_rect = Rectangle::new(
        Point::from((0, 0)),
        output_geo.size.to_f64().to_physical(scale).to_i32_round(),
    );
    store.bars.retain_live(output, &live);
    if deco.dim_inactive > 0.0 {
        store.dims.retain(|(o, w), _| o != output || live.contains(w));
    } else {
        store.dims.clear();
    }

    // Rounding masks in framebuffer (`gl_FragCoord`) space, so it needs the
    // output's own height and the sense of its vertical axis under the output
    // transform; see `effects::fb_map` (COMP-02 §9).
    let fb_map = effects::output_fb_map(output).filter(|_| deco.rounding > 0);
    if fb_map.is_some() && store.gpu.rounded.is_none() {
        match effects::compile_rounded(renderer) {
            Ok(program) => store.gpu.rounded = Some(program),
            Err(err) => tracing::warn!(?err, "compiling the rounded-corner shader; rounding disabled"),
        }
    }
    let rounding = fb_map.zip(store.gpu.rounded.clone());
    let border = border_frame(renderer, store, output_geo.loc, scale, output, config, &live);
    let shadow = shadow_program(renderer, store, output, config, &live);
    let glow = glow_program(renderer, store, output, config, &live);
    let upscale = scale.x.max(scale.y);
    // Compiled (and checked) only once some window actually wants a bezel.
    // Whether the bezel's program (glass, frost) can draw here, per mode.
    let mut bezel_ok: [Option<bool>; 2] = [None; 2];

    let keep_frames = {
        use ec_abyss_config::animations::Event;
        [Event::WindowClose, Event::PromptClose]
            .into_iter()
            .any(|ev| anim::resolve(&config.animations, ev, store.anim.now(), store.anim.shed()).is_some())
    };
    if !keep_frames {
        store.anim.forget_frames();
    }
    // `space.elements()` is bottom-to-top; frames are collected front-to-back.
    let mut open: Option<OpenRec> = None;
    for window in live.into_iter().rev() {
        close_rec(&mut open, out.len(), wins);
        open = Some((window.clone(), out.len(), None));
        let Some(loc) = space.element_location(&window) else {
            continue;
        };
        // An X11 window with no wl_surface has nothing to show. An InputOnly
        // one never gets a surface: Wine's screen-sized cursor-clip window would
        // otherwise be drawn as a blurred backdrop and shadow over the game.
        if smithay::wayland::seat::WaylandFocus::wl_surface(&window).is_none() {
            continue;
        }
        // A fullscreen or maximized window is square: a rounded corner would
        // only show the border and the wallpaper behind it.
        // Only abyss's own state counts: it holds those windows floating,
        // untiled. A tiled window that merely carries the X11/xdg fullscreen
        // state (a client that set it itself) keeps its rounding.
        let rounding = rounding
            .clone()
            .filter(|_| !(fills_area(&window) && userdata::tile_clip(&window).is_none()));
        // A tiled client that ignored its configure (Electron holds its own
        // min width) is cut back to its tile rather than drawn under its
        // neighbour. Only a window that actually overhangs is cropped, so one
        // that fits keeps its plain elements and its scanout path.
        let clip = userdata::tile_clip(&window).filter(|c| {
            let g = window.geometry().size;
            g.w > c.size.w || g.h > c.size.h
        });
        // Everything drawn for the window — surfaces, crop, mask, border,
        // shadow, backdrop — goes through its animation transform, scaling
        // about the centre of what it shows. The identity when idle, where
        // `map` is exactly the target rectangle.
        let t = store.anim.transform(&window);
        // A window rolled up to its bar (`shell::winops`) is only the bar: its
        // content has no height and its surfaces are not drawn. The client is
        // not told; it keeps the size it has.
        let rolled = titlebar::bar_of(&window).is_some_and(|b| b.shaded);
        let target = space.element_geometry(&window).map(|mut geo| {
            if let Some(c) = clip {
                geo.size.w = geo.size.w.min(c.size.w);
                geo.size.h = geo.size.h.min(c.size.h);
            }
            if rolled {
                geo.size.h = 0;
            }
            geo
        });
        let pivot = target.map_or_else(|| loc.to_f64() + t.offset, |g| anim::track::pivot(&t, g));
        let content_geo = target.map(|g| t.map(g, pivot));
        // Under `mode "de"` a server-side-decorated window has a titlebar above
        // its content. The shadow, border, rounded mask, dim and glass backdrop
        // follow the frame (bar plus content); the surfaces and a translucent
        // strip stay on the content (COMP-05 §7.1).
        let bar = titlebar::bar_of(&window).filter(|_| content_geo.is_some());
        let geo = match (content_geo, bar) {
            (Some(g), Some(b)) => Some(titlebar::frame_of_content(g, b.height)),
            (g, _) => g,
        };
        if let (Some(g), Some(o)) = (geo, open.as_mut()) {
            o.2 = Some(Rectangle::new(
                phys(g.loc - output_geo.loc, scale),
                g.size.to_f64().to_physical(scale).to_i32_round(),
            ));
        }
        // Decorations are cut to the whole tile (the window plus its border),
        // whether or not the client overhangs it: unlike a surface, a shadow or
        // backdrop would otherwise bleed into the neighbouring tile.
        let deco_crop = Some(
            userdata::tile_clip(&window)
                .map(|c| {
                    let width = config.general.border_size.max(0);
                    let c = t.map(c, pivot);
                    Rectangle::new(
                        phys(c.loc - output_geo.loc, scale)
                            - Point::from((width, width))
                                .to_f64()
                                .to_physical(scale)
                                .to_i32_round(),
                        (c.size + (2 * width, 2 * width).into())
                            .to_f64()
                            .to_physical(scale)
                            .to_i32_round(),
                    )
                })
                .map_or(Some(out_rect), |tile| tile.intersection(out_rect))
                // Wholly outside: an empty rect crops everything away.
                .unwrap_or_default(),
        );
        let active = focus == Some(&window);
        // A matched `windowrule "opacity …"` overrides the global pair.
        let alpha = userdata::opacity_of(&window).unwrap_or(if active {
            deco.active_opacity
        } else {
            deco.inactive_opacity
        }) * t.alpha;
        // `windowrule "translucent-region …"`: the strip's physical rect, the
        // window's, and the strip's own alpha (times the window's). Only a
        // toplevel at rest has one; an animating window draws whole.
        let strip_def = userdata::strip_of(&window)
            .filter(|_| !t.scaled() && window.toplevel().is_some() && !rolled)
            .zip(content_geo);
        // A keyed strip needs the keyed program and a framebuffer axis; where
        // either is missing the window stays opaque rather than fading whole.
        let keyed = match strip_def.as_ref().and_then(|(s, _)| s.keyed().copied()) {
            Some(keys) => keyed_target(renderer, store, output).map(|(program, fb)| (program, fb, keys)),
            None => None,
        };
        let strip_def = strip_def.filter(|(s, _)| s.keyed().is_none() || keyed.is_some());
        let strip = strip_def.map(|(s, geo)| {
            let rect = Rectangle::new(
                phys(geo.loc - output_geo.loc, scale),
                geo.size.to_f64().to_physical(scale).to_i32_round(),
            );
            let fade = match s.fill {
                userdata::StripFill::Fade(a) => alpha * a,
                userdata::StripFill::Keyed(_) => alpha,
            };
            // Blur goes behind the whole window when any key matches everywhere.
            let blur_rect = match s.keyed() {
                Some(k) if k.any_everywhere() => rect,
                _ => strip_rect(rect, s.top, scale),
            };
            (blur_rect, rect, fade)
        });
        let key_region = strip_def.map(|(s, geo)| {
            let rect = Rectangle::new(
                phys(geo.loc - output_geo.loc, scale),
                geo.size.to_f64().to_physical(scale).to_i32_round(),
            );
            strip_rect(rect, s.top, scale)
        });

        // The dim overlay belongs above this window but below the ones in
        // front of it, so it is pushed just before the window's own surfaces.
        if !active && deco.dim_inactive > 0.0 && store.anim.window_shader(&window).is_none() {
            if let Some(geo) = geo {
                let start = out.len();
                push_dim(
                    store,
                    output,
                    &window,
                    geo,
                    output_geo.loc,
                    scale,
                    deco.dim_inactive * alpha,
                    out,
                );
                crop_decor(out, start, scale, deco_crop);
            }
        }

        let render_loc = loc + t.loc() - window.geometry().loc - output_geo.loc;
        // Popups are split off a cropped window so a menu that opens past the
        // tile edge is not cut; smithay's `render_elements` puts them first.
        let mut popup_groups: Vec<PopupGroup> = Vec::new();
        let (popups, surfaces) = match (clip, window.toplevel()) {
            (clip, Some(toplevel)) if clip.is_some() || strip.is_some() => {
                let surface = toplevel.wl_surface();
                let mut popups = Vec::new();
                for (n, (popup, popup_offset)) in PopupManager::popups_for_surface(surface).enumerate() {
                    let offset = (window.geometry().loc + popup_offset - popup.geometry().loc)
                        .to_physical_precise_round(scale);
                    let els = render_elements_from_surface_tree(
                        renderer,
                        popup.wl_surface(),
                        phys(render_loc, scale) + offset,
                        scale,
                        alpha,
                        Kind::Unspecified,
                    );
                    if keyed.is_some() {
                        // Keyed over the whole surface, glass behind it.
                        let at = render_loc + window.geometry().loc + popup_offset;
                        let rect = Rectangle::new(
                            phys(at, scale),
                            popup.geometry().size.to_f64().to_physical(scale).to_i32_round(),
                        );
                        popup_groups.push((n, rect, popup_blur_radius(renderer, &popup, deco.rounding), els));
                    } else {
                        popups.extend(els);
                    }
                }
                let own = render_elements_from_surface_tree(
                    renderer,
                    surface,
                    phys(render_loc, scale),
                    scale,
                    alpha,
                    Kind::Unspecified,
                );
                (popups, own)
            }
            _ => (
                Vec::new(),
                window.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    phys(render_loc, scale),
                    scale,
                    alpha,
                ),
            ),
        };
        let (popups, surfaces) = if rolled {
            popup_groups.clear();
            (Vec::new(), Vec::new())
        } else {
            (popups, surfaces)
        };
        // The strip's copy of the surface tree, at the strip's alpha. A keyed
        // strip is one draw through the keyed program instead.
        let strip_surfaces: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = match (strip, window.toplevel())
        {
            (Some((_, _, strip_alpha)), Some(toplevel)) if keyed.is_none() => {
                render_elements_from_surface_tree(
                    renderer,
                    toplevel.wl_surface(),
                    phys(render_loc, scale),
                    scale,
                    strip_alpha,
                    Kind::Unspecified,
                )
            }
            _ => Vec::new(),
        };
        let tile_crop = clip.map(|c| {
            let c = t.map(c, pivot);
            Rectangle::new(
                phys(c.loc - output_geo.loc, scale),
                c.size.to_f64().to_physical(scale).to_i32_round(),
            )
        });
        // Keep what was just imported for a `window-close` that follows a new
        // commit before the next frame (see `AnimStore::remember`).
        if keep_frames {
            if let (Some(context), Some(surface)) = (
                store.anim.context.as_ref(),
                smithay::wayland::seat::WaylandFocus::wl_surface(&window),
            ) {
                let frame = anim::snapshot(context, &surface, Point::from((0, 0)) - window.geometry().loc);
                store.anim.remember(&window, frame);
            }
        }
        // A window reaching past its output (any size, any placement) is cut
        // to it; one that fits keeps its plain elements and its scanout path.
        let mut bbox = window.bbox();
        bbox.loc += loc - window.geometry().loc;
        let bbox = t.map(bbox, pivot);
        let overhangs = !output_geo.contains_rect(bbox);
        let crop = match (tile_crop, overhangs) {
            (Some(tile), true) => Some(tile.intersection(out_rect).unwrap_or_default()),
            (Some(tile), false) => Some(tile),
            (None, true) => Some(out_rect),
            (None, false) => None,
        };

        // An add-on transition shader draws the open in place of the surfaces
        // (and any popups, which ride in the same copy). When the copy cannot
        // be made the plain surfaces below draw, at full alpha.
        let (popups, surfaces, shaded) = match store.anim.window_shader(&window).cloned() {
            Some(run) => {
                let at = Rectangle::new(loc - output_geo.loc, window.geometry().size);
                let now = store.anim.now();
                let element = store.anim.context.clone().and_then(|context| {
                    transition_quad(
                        renderer,
                        &mut store.anim.shaders,
                        context,
                        now,
                        &run,
                        at,
                        scale,
                        rounding
                            .as_ref()
                            .map(|(_, p)| (p, (deco.rounding as f64 * scale.x.max(scale.y)) as f32)),
                        |renderer, origin, mask| {
                            let base = userdata::opacity_of(&window).unwrap_or(if active {
                                deco.active_opacity
                            } else {
                                deco.inactive_opacity
                            });
                            live_content(renderer, &window, origin, scale, base, mask)
                        },
                    )
                });
                match element {
                    Some(element) => {
                        // Pushed after the popups of the plain path would be;
                        // here there are none, they are inside the copy.
                        out.push(AbyssRenderElement::Transition(element));
                        (Vec::new(), Vec::new(), true)
                    }
                    None => (popups, surfaces, false),
                }
            }
            None => (popups, surfaces, false),
        };

        // Blur follows what shows through the window, not a whole-window
        // alpha (COMP-02 §9): decided here, on the raw surfaces, before the
        // rounding and crop wrappers (which report no opaque region) consume
        // them. A matched `windowrule "blur …"` overrides the global mode.
        let global = config.decoration.blur.mode;
        let mode = userdata::blur_of(&window).map_or(global, |rule| rule.resolve(global));
        // No backdrop behind a window a shader is reshaping.
        let mode = if shaded { BlurMode::Off } else { mode };
        let corner = match rounding {
            Some(_) => (deco.rounding as f64 * scale.x.max(scale.y)).ceil() as i32,
            None => 0,
        };
        let border_size = config.general.border_size;
        let bezel =
            match border.is_some() && matches!(mode, BlurMode::Glass | BlurMode::Frost) && geo.is_some() {
                true => {
                    let slot = (mode == BlurMode::Frost) as usize;
                    let ready =
                        *bezel_ok[slot].get_or_insert_with(|| bezel_ready(renderer, store, output, mode));
                    bezel_width(mode, ready, fills_area(&window), border_size, upscale)
                }
                false => None,
            };
        // A scaled window is drawn through `ScaledElement` about `origin`
        // (output-local physical); its opaque regions scale with it.
        let scaled = t.scaled().then(|| {
            (
                (pivot - output_geo.loc.to_f64())
                    .to_physical(scale)
                    .to_i32_round(),
                Scale::from(t.scale),
            )
        });
        // `ext_background_effect_v1`: the surface origin is `render_loc`, and
        // the area animates with the window.
        let explicit = smithay::wayland::seat::WaylandFocus::wl_surface(&window).and_then(|surface| {
            explicit_blur(&surface, window.bbox().size, phys(render_loc, scale), scale).map(|area| {
                match scaled {
                    Some((origin, by)) => scale_area(area, origin, by),
                    None => area,
                }
            })
        });
        // A `translucent-region` rule asks for glass behind the strip, so a
        // toolkit's empty blur region (GTK declares one) does not veto it.
        let explicit = explicit.filter(|a| strip.is_none() || *a != blur::BlurArea::Nothing);
        // `eclipse_glass_v1` on a window: the root surface's committed panes,
        // and whether they draw this frame. Only a glass-mode window that
        // nothing else claims takes them (`window_takes_panes`).
        let pane_set = window_takes_panes(
            mode,
            keyed.is_some() && !shaded,
            strip.is_some(),
            fills_area(&window),
            effects::pane_fb_map(output).is_some(),
        )
        .then(|| smithay::wayland::seat::WaylandFocus::wl_surface(&window))
        .flatten()
        .and_then(|surface| {
            let set = committed_panes(&surface)?;
            Some((surface, set))
        });
        let panes_drawn = pane_set.is_some() && ensure_glass(renderer, store);
        let backdrop = geo
            .filter(|_| mode != BlurMode::Off)
            .and_then(|geo| {
                let rect = Rectangle::new(
                    phys(geo.loc - output_geo.loc, scale),
                    geo.size.to_f64().to_physical(scale).to_i32_round(),
                );
                let opaque = match scaled {
                    Some((origin, by)) => opaque_of(&surfaces, scale)
                        .into_iter()
                        .map(|r| anim::track::scale_about(r, origin, by))
                        .collect(),
                    None => opaque_of(&surfaces, scale),
                };
                match explicit {
                    Some(area) if !explicit_bezel(&area, rect, bezel) => {
                        // The strip is translucent whatever the client's
                        // opaque region says.
                        let opaque = match strip {
                            Some((strip, _, _)) => Rectangle::subtract_rects_many(opaque, [strip]),
                            None => opaque,
                        };
                        explicit_window_backdrop(area, alpha, corner, opaque, deco.rounding)
                            .map(|(region, radius, shape)| (region, radius, None, shape))
                    }
                    _ => {
                        let backdrop = |opaque| {
                            window_backdrop(
                                mode,
                                alpha,
                                rect,
                                corner,
                                opaque,
                                deco.rounding,
                                border_size,
                                bezel,
                            )
                        };
                        // The client's opaque region must not hide the glass
                        // behind the strip. A bezel already blurs the whole
                        // bordered rect, so the strip only has to stop
                        // counting as opaque there; otherwise a window with
                        // nothing translucent of its own blurs just the strip.
                        match strip {
                            Some((strip, _, _)) if bezel.is_some() => {
                                backdrop(Rectangle::subtract_rects_many(opaque, [strip]))
                            }
                            Some((strip, _, _)) => backdrop(opaque.clone()).or_else(|| {
                                strip_backdrop(strip, rect, corner)
                                    .map(|region| (region, deco.rounding, None))
                            }),
                            None => backdrop(opaque),
                        }
                        .map(|(region, radius, bezel)| (region, radius, bezel, None))
                    }
                }
            })
            .map(|(region, radius, bezel, shape)| {
                let bezel = bezel.map(|(inner, opaque)| {
                    // The layer's neutral white hairline; focus only dims it,
                    // crossfading like the painted border does.
                    let rim = store.anim.border_color(&window, [1.0; 4], [BEZEL_DIM; 4]);
                    Bezel {
                        inner,
                        opaque,
                        bar: 0,
                        rim,
                    }
                });
                (region, radius, bezel, shape)
            });
        // Panes that draw take the whole-body glass with them: a window whose
        // surface is transparent would otherwise be one backdrop and bezel
        // under its tiles. The titlebar below still gets its own glass.
        let asked_blur = matches!(explicit, Some(a) if a != blur::BlurArea::Nothing);
        let panes_replace = glass_source(panes_drawn, backdrop.is_some(), asked_blur) == GlassSource::Panes;
        let backdrop = if panes_replace { None } else { backdrop };
        // The titlebar is glass whatever the client under it is: an opaque
        // window gets a backdrop over just the bar, and a client that asked
        // for glass on its content only (a plain box) has that box grown to
        // take in the bar, so the title never sits over unblurred pixels.
        let backdrop = match (bar, content_geo, geo) {
            (Some(info), Some(content), Some(frame)) if mode != BlurMode::Off => {
                let phys_rect = |r: Rectangle<i32, Logical>| {
                    Rectangle::new(
                        phys(r.loc - output_geo.loc, scale),
                        r.size.to_f64().to_physical(scale).to_i32_round(),
                    )
                };
                // Animating at a scale, the bar rides the window: its rest
                // rect (moved, not scaled) is carried about the same origin
                // the surfaces are.
                let strip = match (scaled, target) {
                    (Some((origin, by)), Some(rest)) => anim::track::scale_about(
                        phys_rect(titlebar::bar_rect(
                            Rectangle::new(rest.loc + t.loc(), rest.size),
                            info.height,
                        )),
                        origin,
                        by,
                    ),
                    _ => phys_rect(titlebar::bar_rect(content, info.height)),
                };
                match backdrop {
                    None => strip_backdrop(strip, phys_rect(frame), corner)
                        .map(|region| (region, deco.rounding, None, None)),
                    Some((region, radius, bezel, None)) => {
                        let region = union_with_bar(region, strip);
                        // An opaque bezel is ring-only; the bar stays glass.
                        let bezel = bezel.map(|b| Bezel {
                            bar: bar_depth(region, strip),
                            ..b
                        });
                        Some((region, radius, bezel, None))
                    }
                    other => other,
                }
            }
            (_, _, _) => backdrop,
        };

        // Every surface of one window is masked by the same rectangle, so a
        // window with subsurfaces rounds as a single shape.
        //
        // Each band is the surfaces drawn within one crop. A window with a
        // translucent strip has two: the strip's copy at the strip's alpha
        // above the strip's bottom edge, the plain one below it. They are
        // disjoint, so the rounded mask (the whole window's) is shared.
        let bands = match strip {
            Some((strip, _, _)) if !shaded && keyed.is_none() => {
                let [above, below] = strip_crops(strip, out_rect, crop);
                vec![(strip_surfaces, Some(above)), (surfaces, Some(below))]
            }
            _ => vec![(surfaces, crop)],
        };
        // Keyed glass draws only when no transition shader reshapes the window;
        // a keyed window's popups otherwise draw plain.
        let keyed_on = keyed.filter(|_| !shaded);
        let mut popups = popups;
        if keyed_on.is_none() {
            for (_, _, _, els) in popup_groups.drain(..) {
                popups.extend(els);
            }
        }
        // Subsurface panes (`eclipse_glass_v1` on a subsurface) are placed by
        // where their element lands in `out`, so they are collected here on
        // the raw surface list and used only when every element of the tree
        // was pushed as is (no crop dropped one, a single band, no keyed
        // strip). Anything else leaves the subsurface without glass.
        let sub_panes: Vec<SubPanes> =
            (bands.len() == 1 && keyed_on.is_none() && (backdrop.is_some() || panes_replace))
                .then(|| {
                    window_takes_panes(
                        mode,
                        false,
                        strip.is_some(),
                        fills_area(&window),
                        effects::pane_fb_map(output).is_some(),
                    )
                    .then(|| smithay::wayland::seat::WaylandFocus::wl_surface(&window))
                    .flatten()
                    .map(|root| subsurface_panes(&root, &bands[0].0, scale))
                })
                .flatten()
                .unwrap_or_default();
        let pushed_from = out.len();
        let pushed_expected = popups.len() + bands.iter().map(|(s, _)| s.len()).sum::<usize>();
        let surface_count: usize = bands.iter().map(|(s, _)| s.len()).sum();
        // A keyed lens (ADR 0132) the backdrop pass below turns into glass.
        let mut keyed_lens_req: Option<keyed_lens::LensRequest> = None;
        match (scaled, &rounding, geo) {
            // Tint-keyed strip (ADR 0079): the popups, then the whole surface
            // tree, each through the keyed program; only key-coloured pixels
            // inside the region turn translucent. Idle windows only.
            (None, _, Some(geo)) if keyed_on.is_some() => {
                let Some((program, fb, keys)) = keyed_on.clone() else {
                    continue;
                };
                let rect = Rectangle::new(
                    phys(geo.loc - output_geo.loc, scale),
                    geo.size.to_f64().to_physical(scale).to_i32_round(),
                );
                let radius = deco.rounding as f64 * scale.x.max(scale.y);
                let mask = rounding.as_ref().map(|_| (rect, radius as f32));
                let region = key_region;
                // ADR 0132: a lens key draws glass over its own pixels, when
                // the lens can be built over the backdrop it covers. Its pixels
                // are then holes, so the lens beneath shows through them.
                let lens_rect = if keys.any_everywhere() { Some(rect) } else { region };
                let backed = match (lens_rect, backdrop.as_ref()) {
                    (Some(lr), Some((bregion, ..)))
                        if keys.any_lens() && keyed_lens::within(lr, *bregion) =>
                    {
                        Some(lr)
                    }
                    _ => None,
                };
                let lens_mask = backed.and_then(|lr| {
                    let programs = store.gpu.keyed_lens.get(renderer)?;
                    let surfaces = bands.first().map(|(s, _)| s)?;
                    keyed_lens::mask(renderer, &programs, surfaces, lr.loc, lr.size, scale, &keys)
                        .map(|m| (lr, m))
                });
                let keys_draw = if lens_mask.is_some() {
                    keys.lens_holes()
                } else {
                    keys
                };
                if let Some((lr, m)) = lens_mask {
                    keyed_lens_req = Some(keyed_lens::LensRequest {
                        key: blur::BlurKey::Window(window.clone()),
                        region: lr,
                        round: rect,
                        radius: radius as f32,
                        fb,
                        keys,
                        mask: m,
                    });
                }
                let popup_crop = overhangs.then_some(out_rect);
                let push_keyed = |out: &mut Vec<AbyssRenderElement>,
                                  els: Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
                                  uniforms: Vec<smithay::backend::renderer::gles::Uniform<'static>>,
                                  crop: Option<Rectangle<i32, Physical>>| {
                    for s in els {
                        let el = effects::RoundedElement::new(s, program.clone(), uniforms.clone());
                        match crop {
                            Some(crop) => out.extend(
                                CropRenderElement::from_element(el, scale, crop)
                                    .map(AbyssRenderElement::CroppedRounded),
                            ),
                            None => out.push(AbyssRenderElement::Rounded(el)),
                        }
                    }
                };
                for (n, prect, pradius, els) in popup_groups.drain(..) {
                    push_keyed(
                        out,
                        els,
                        effects::keyed_uniforms(None, None, fb, &keys),
                        popup_crop,
                    );
                    if mode != BlurMode::Off {
                        blurred.push((
                            blur::BlurKey::Popup(window.clone(), n),
                            out.len(),
                            prect,
                            mode,
                            pradius,
                            None,
                            None,
                            popup_crop,
                        ));
                    }
                }
                push_popups(out, popups, scale, popup_crop);
                for (surfaces, crop) in bands {
                    push_keyed(
                        out,
                        surfaces,
                        effects::keyed_uniforms(mask, region, fb, &keys_draw),
                        crop,
                    );
                }
            }
            // Animating at a scale: the same arms through `ScaledElement`,
            // which carries the mask itself. Idle windows never get here.
            (Some((origin, by)), rounding, _) => {
                let mask = rounding.as_ref().zip(geo).map(|((fb, program), geo)| {
                    let rect = Rectangle::new(
                        phys(geo.loc - output_geo.loc, scale),
                        geo.size.to_f64().to_physical(scale).to_i32_round(),
                    );
                    let radius = deco.rounding as f64 * scale.x.max(scale.y);
                    (
                        program.clone(),
                        effects::rounding_uniforms(rect, *fb, radius as f32),
                    )
                });
                let popup_crop = overhangs.then_some(out_rect);
                for popup in popups {
                    let popup = anim::ScaledElement::new(popup, origin, by, None);
                    match popup_crop {
                        Some(crop) => out.extend(
                            CropRenderElement::from_element(popup, scale, crop)
                                .map(AbyssRenderElement::CroppedScaled),
                        ),
                        None => out.push(AbyssRenderElement::Scaled(popup)),
                    }
                }
                for surface in bands.into_iter().flat_map(|(surfaces, _)| surfaces) {
                    let surface = anim::ScaledElement::new(surface, origin, by, mask.clone());
                    match crop {
                        Some(crop) => out.extend(
                            CropRenderElement::from_element(surface, scale, crop)
                                .map(AbyssRenderElement::CroppedScaled),
                        ),
                        None => out.push(AbyssRenderElement::Scaled(surface)),
                    }
                }
            }
            (None, Some((fb, program)), Some(geo)) => {
                let rect = Rectangle::new(
                    phys(geo.loc - output_geo.loc, scale),
                    geo.size.to_f64().to_physical(scale).to_i32_round(),
                );
                let radius = deco.rounding as f64 * scale.x.max(scale.y);
                let uniforms = effects::rounding_uniforms(rect, *fb, radius as f32);
                let round =
                    |surface| effects::RoundedElement::new(surface, program.clone(), uniforms.clone());
                // Unmasked: the mask follows the tile, and would cut the popup too.
                push_popups(out, popups, scale, overhangs.then_some(out_rect));
                for (surfaces, crop) in bands {
                    match crop {
                        Some(crop) => out.extend(
                            surfaces
                                .into_iter()
                                .filter_map(|s| CropRenderElement::from_element(round(s), scale, crop))
                                .map(AbyssRenderElement::CroppedRounded),
                        ),
                        None => out.extend(
                            surfaces
                                .into_iter()
                                .map(|s| AbyssRenderElement::Rounded(round(s))),
                        ),
                    }
                }
            }
            _ => {
                push_popups(out, popups, scale, overhangs.then_some(out_rect));
                for (surfaces, crop) in bands {
                    match crop {
                        Some(crop) => out.extend(
                            surfaces
                                .into_iter()
                                .filter_map(|s| CropRenderElement::from_element(s, scale, crop))
                                .map(AbyssRenderElement::Cropped),
                        ),
                        None => out.extend(surfaces.into_iter().map(AbyssRenderElement::Surface)),
                    }
                }
            }
        }

        let surfaces_base = (out.len() - pushed_from == pushed_expected).then(|| out.len() - surface_count);
        let Some(geo) = geo else {
            continue;
        };
        // A shader open draws the window alone: no border, glow or shadow
        // around the rectangle it is reshaping.
        if shaded {
            store.gpu.rings.remove(&(output.clone(), window.clone()));
            store.borders.remove(&(output.clone(), window.clone()));
            continue;
        }
        // The titlebar sits with its window: directly above its border and
        // shadow, level with its surfaces, so a window stacked above hides
        // it. It rounds its top corners with the frame; maximized is square.
        // Animating at a scale, it is drawn at its rest size and carried
        // about the same origin as the surfaces (`ScaledElement`).
        if let Some(info) = bar {
            let rest = match (scaled, target) {
                (Some(_), Some(rest)) => Rectangle::new(rest.loc + t.loc(), rest.size),
                _ => content_geo.unwrap_or(geo),
            };
            let bar_rect = titlebar::bar_rect(rest, info.height);
            let radius = match rounding {
                Some(_) => deco.rounding,
                None => 0,
            };
            if let Some(element) = titlebar::bar_element(
                renderer,
                &mut store.bars,
                output,
                &window,
                info,
                phys(bar_rect.loc - output_geo.loc, scale),
                bar_rect.size.w,
                scale,
                active,
                radius,
                alpha,
                config.appearance.glass_light() > 0.0,
            ) {
                out.push(match scaled {
                    Some((origin, by)) => {
                        AbyssRenderElement::ScaledBar(anim::ScaledElement::new(element, origin, by, None))
                    }
                    None => AbyssRenderElement::Memory(element),
                });
            }
        }
        // Border, glow, then shadow, all directly under this window's
        // surfaces. The ring's inner edge is the exact complement of the
        // window's rounded mask, so it never covers window content from below
        // either; glow and shadow draw only outside the bordered rect. A glass
        // bezel replaces the painted ring.
        // In glass and frost the bezel is the frame: a window whose bezel is
        // not drawn yet (no backdrop on its first frames) gets no painted ring
        // either, unless the bezel shader failed to compile.
        let glassy = matches!(mode, BlurMode::Glass | BlurMode::Frost)
            && bezel_ok[(mode == BlurMode::Frost) as usize] != Some(false);
        let bezeled = glassy || backdrop.as_ref().is_some_and(|(_, _, b, _)| b.is_some());
        let start = out.len();
        match &border {
            Some(_) if bezeled => {
                store.gpu.rings.remove(&(output.clone(), window.clone()));
                store.borders.remove(&(output.clone(), window.clone()));
            }
            Some(frame) => {
                // The `border` animation crossfades this on focus change; with
                // the animation off it is the focused/unfocused colour outright.
                let fade = store.anim.transform(&window).alpha;
                let color = store
                    .anim
                    .border_color(&window, config.general.col_active, config.general.col_inactive)
                    .map(|c| c * fade);
                push_border(store, frame, output, &window, geo, color, out)
            }
            None => {}
        }
        if let Some(program) = &glow {
            // Follows the border's focus crossfade, so glow fades with focus.
            let (active, inactive) = glow_colors(config);
            let color = store.anim.border_color(&window, active, inactive);
            push_glow(
                store,
                program,
                output,
                &window,
                geo,
                output_geo.loc,
                config,
                color,
                out,
            );
        }
        if let Some(program) = &shadow {
            // Focus deepens the shadow, following the border's crossfade.
            let focus = store.anim.border_color(&window, [1.0, 0.0, 0.0, 0.0], [0.0; 4])[0];
            push_shadow(
                store,
                program,
                output,
                &window,
                geo,
                output_geo.loc,
                config,
                focus,
                out,
            );
        }
        crop_decor(out, start, scale, deco_crop);

        // An opaque window gets no backdrop pass at all (the gate above)
        // unless its border is a glass bezel. The backdrop goes below the
        // window's own border and shadow, so neither is smeared into it; it
        // covers the window rect only, which the ring does not overlap — or,
        // for a bezel, the bordered rect, which the shadow does not overlap.
        // `eclipse_glass_v1` on a window: glass under each pane, directly above
        // the backdrop and bezel just below. Only where the window is glass
        // already (it has a backdrop, or its panes replaced one); a keyed, strip
        // or fullscreen window is left as it was. The panes ride the window's
        // animation: its scale about the pivot and its alpha.
        //
        // With no backdrop left (`panes_replace`) there is nothing at `out.len()`
        // for them to sample over: they are `over: false` and not stacked, so
        // they sample everything below the window.
        let stacked =
            !panes_replace && panes_stacked(backdrop.as_ref().and_then(|b| b.2.as_ref()).map(|b| b.opaque));
        let panes = pane_set.filter(|_| panes_drawn && (backdrop.is_some() || panes_replace));
        if let Some(base) = surfaces_base.filter(|_| !sub_panes.is_empty() && ensure_glass(renderer, store)) {
            for sub in sub_panes {
                pane_requests.push(PaneRequest {
                    key: blur::BlurKey::SubPanes(window.clone(), sub.surface),
                    index: sub_index(base, sub.at),
                    set: sub.set,
                    size: sub.size,
                    loc: sub.loc,
                    crop: deco_crop,
                    // Ties with the window's backdrop go above it.
                    over: true,
                    stacked,
                    sub: true,
                    scaled,
                    alpha: t.alpha,
                    sheet: false,
                    bar: 0,
                });
            }
        }
        if let Some((surface, set)) = panes {
            use smithay::backend::renderer::utils::RendererSurfaceStateUserData;
            let size = with_states(&surface, |states| {
                states
                    .data_map
                    .get::<RendererSurfaceStateUserData>()
                    .and_then(|d| d.lock().unwrap().surface_size())
            })
            .unwrap_or_else(|| window.bbox().size);
            pane_requests.push(PaneRequest {
                key: blur::BlurKey::Panes(window.clone()),
                index: out.len(),
                set,
                size,
                // The root surface's origin: `render_loc` already carries
                // the window position, its animation offset and the xdg
                // window-geometry offset.
                loc: phys(render_loc, scale),
                crop: deco_crop,
                over: backdrop.is_some(),
                stacked,
                sub: false,
                scaled,
                alpha: t.alpha,
                sheet: false,
                // Under `mode "de"` the titlebar owns the window's top edge.
                bar: bar
                    .filter(|_| !rolled)
                    .map_or(0, |b| (b.height as f64 * scale.y).round() as i32),
            });
        }
        if let Some((region, radius, bezel, shape)) = backdrop {
            if let Some(lens) = keyed_lens_req.take() {
                lenses.push(lens);
            }
            blurred.push((
                blur::BlurKey::Window(window.clone()),
                out.len(),
                region,
                mode,
                radius,
                bezel,
                shape,
                deco_crop,
            ));
        }
    }
    close_rec(&mut open, out.len(), wins);
}

/// Windows whose geometry (moved by their animation `offset`) overlaps
/// `output_geo`, bottom to top. Everything per-output about a window starts
/// from this list. The rule is overlap, the same one `window_on` applies to
/// the scanout and missing-texture checks.
fn windows_on_output<E: SpaceElement + PartialEq + Clone>(
    space: &Space<E>,
    output_geo: Rectangle<i32, Logical>,
    offset: impl Fn(&E) -> Point<i32, Logical>,
) -> Vec<E> {
    space
        .elements()
        .filter(|w| {
            space.element_geometry(w).is_some_and(|mut geo| {
                geo.loc += offset(w);
                geo.overlaps(output_geo)
            })
        })
        .cloned()
        .collect()
}

/// Whether `window`'s geometry overlaps `output`: the one rule for "this
/// window is on this output", shared by drawing and the mixed-GPU checks.
fn window_on(space: &Space<Window>, window: &Window, output: &Output) -> bool {
    space.output_geometry(output).is_some_and(|out| {
        space
            .element_geometry(window)
            .is_some_and(|geo| geo.overlaps(out))
    })
}

/// A cropped window's popups, cut to the output only when they might leave it.
fn push_popups(
    out: &mut Vec<AbyssRenderElement>,
    popups: Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
    scale: Scale<f64>,
    crop: Option<Rectangle<i32, Physical>>,
) {
    match crop {
        Some(crop) => out.extend(
            popups
                .into_iter()
                .filter_map(|p| CropRenderElement::from_element(p, scale, crop))
                .map(AbyssRenderElement::Cropped),
        ),
        None => out.extend(popups.into_iter().map(AbyssRenderElement::Surface)),
    }
}

/// Cut the decoration elements pushed since `start` to `crop` (a tile),
/// dropping any that fall wholly outside it. `None` leaves them be.
/// One window's dim-inactive overlay at `opacity`, over `geo` (global). The
/// quad is kept per window so its Id, and with it damage, is stable.
#[allow(clippy::too_many_arguments)]
fn push_dim(
    store: &mut BorderStore,
    output: &Output,
    window: &Window,
    geo: Rectangle<i32, Logical>,
    output_loc: Point<i32, Logical>,
    scale: Scale<f64>,
    opacity: f32,
    out: &mut Vec<AbyssRenderElement>,
) {
    let color = [0.0, 0.0, 0.0, opacity];
    let buffer = store
        .dims
        .entry((output.clone(), window.clone()))
        .or_insert_with(|| SolidColorBuffer::new(geo.size, color));
    buffer.update(geo.size, color);
    out.push(AbyssRenderElement::Solid(SolidColorRenderElement::from_buffer(
        buffer,
        phys(geo.loc - output_loc, scale),
        scale,
        1.0,
        Kind::Unspecified,
    )));
}

fn crop_decor(
    out: &mut Vec<AbyssRenderElement>,
    start: usize,
    scale: Scale<f64>,
    crop: Option<Rectangle<i32, Physical>>,
) {
    let Some(crop) = crop else {
        return;
    };
    let tail: Vec<AbyssRenderElement> = out.drain(start..).collect();
    out.extend(tail.into_iter().filter_map(|e| match e {
        AbyssRenderElement::Solid(s) => {
            CropRenderElement::from_element(s, scale, crop).map(AbyssRenderElement::CroppedSolid)
        }
        AbyssRenderElement::Shader(s) => {
            CropRenderElement::from_element(s, scale, crop).map(AbyssRenderElement::CroppedShader)
        }
        other => Some(other),
    }));
}

/// The drop-shadow program when shadows are on, compiled on first use, with
/// the stored shadows of windows that are gone dropped (COMP-02 §9); `None`
/// draws no shadows.
fn shadow_program(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output: &Output,
    config: &Config,
    live: &[Window],
) -> Option<smithay::backend::renderer::gles::GlesPixelProgram> {
    let shadow = &config.decoration.shadow;
    if !shadow.enabled || shadow.range <= 0 {
        store.gpu.shadows.clear();
        return None;
    }
    store
        .gpu
        .shadows
        .retain(|(o, w), _| o != output || live.contains(w));
    if store.gpu.shadow.is_none() {
        match effects::compile_shadow(renderer) {
            Ok(program) => store.gpu.shadow = Some(program),
            Err(err) => {
                tracing::warn!(?err, "compiling the shadow shader; shadows disabled");
                return None;
            }
        }
    }
    store.gpu.shadow.clone()
}

/// The glow ring program when border glow is on, with the stored glows of
/// windows that are gone dropped (COMP-02 §9); `None` draws no glow.
fn glow_program(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output: &Output,
    config: &Config,
    live: &[Window],
) -> Option<smithay::backend::renderer::gles::GlesPixelProgram> {
    if !config.decoration.glow.on() {
        store.gpu.glows.clear();
        return None;
    }
    store
        .gpu
        .glows
        .retain(|(o, w), _| o != output || live.contains(w));
    if store.gpu.glow.is_none() {
        match effects::compile_ring(renderer) {
            Ok(program) => store.gpu.glow = Some(program),
            Err(err) => {
                tracing::warn!(?err, "compiling the glow shader; glow disabled");
                return None;
            }
        }
    }
    store.gpu.glow.clone()
}

/// Where one window's drop shadow or glow goes and what it is shaded with: its
/// output-local area, grown from the bordered rect by `range` and by `drop`
/// more at the bottom, and its `[range, radius, drop]` uniforms. `geo` is
/// global with the animation offset applied (COMP-02 §9). Glow passes
/// `drop = 0`.
fn shadow_geometry(
    geo: Rectangle<i32, Logical>,
    output_loc: Point<i32, Logical>,
    range: i32,
    drop: i32,
    config: &Config,
) -> (Rectangle<i32, Logical>, [f32; 3]) {
    // The shadow sits outside the border, so it grows from the bordered rect.
    let inset = config.general.border_size;
    // It hugs the border ring's outer edge, whose radius is the window's plus
    // the border width (see `push_border`); square stays square.
    let radius = match config.decoration.rounding {
        r if r > 0 => r + inset.max(0),
        _ => 0,
    };
    let area = Rectangle::new(
        (
            geo.loc.x - output_loc.x - inset - range,
            geo.loc.y - output_loc.y - inset - range,
        )
            .into(),
        (
            geo.size.w + 2 * (inset + range),
            geo.size.h + 2 * (inset + range) + drop,
        )
            .into(),
    );
    (area, [range as f32, radius as f32, drop as f32])
}

/// How far a shadow of `range` drops below its window, logical px.
fn shadow_drop(range: i32) -> i32 {
    (range as f32 * effects::SHADOW_DROP).round() as i32
}

/// One window's drop shadow. The stored element is reused so its Id, and with
/// it damage tracking, is stable across frames: `resize` only bumps its commit
/// when the area actually changes, and the uniforms are only replaced when
/// range, radius or the focus weight do. Focus deepens the shadow, following
/// the border's crossfade; the area is sized for the deepest case, so a
/// focus change never resizes it.
#[allow(clippy::too_many_arguments)]
fn push_shadow(
    store: &mut BorderStore,
    program: &smithay::backend::renderer::gles::GlesPixelProgram,
    output: &Output,
    window: &Window,
    geo: Rectangle<i32, Logical>,
    output_loc: Point<i32, Logical>,
    config: &Config,
    focus: f32,
    out: &mut Vec<AbyssRenderElement>,
) {
    let range = config.decoration.shadow.range;
    let (area, geometry) = shadow_geometry(geo, output_loc, range, shadow_drop(range), config);
    let rgb = config.appearance.shadow_rgb();
    let params = [
        geometry[0],
        geometry[1],
        geometry[2],
        focus,
        rgb[0],
        rgb[1],
        rgb[2],
    ];
    let uniforms = || effects::shadow_uniforms(geometry, focus, rgb);
    let (element, applied) = store
        .gpu
        .shadows
        .entry((output.clone(), window.clone()))
        .or_insert_with(|| {
            (
                PixelShaderElement::new(program.clone(), area, None, 1.0, uniforms(), Kind::Unspecified),
                params,
            )
        });
    element.resize(area, None);
    if *applied != params {
        element.update_uniforms(uniforms());
        *applied = params;
    }
    out.push(AbyssRenderElement::Shader(element.clone()));
}

/// A window's glow colour when focused and when not, premultiplied, with a
/// state whose glow is off as transparent (COMP-02 §9). Config colours are
/// straight alpha; premultiplying before the focus crossfade keeps the fade
/// to transparent linear.
fn glow_colors(config: &Config) -> ([f32; 4], [f32; 4]) {
    let glow = &config.decoration.glow;
    let k = glow.strength as f32 / 100.0;
    let on = |yes: bool, [r, g, b, a]: [f32; 4]| match yes {
        true => [r * a * k, g * a * k, b * a * k, a * k],
        false => [0.0; 4],
    };
    (
        on(glow.active, config.general.col_active),
        on(glow.inactive, config.general.col_inactive),
    )
}

/// One window's border glow: a ring in `color` (see [`glow_colors`]),
/// reaching `GLOW_RANGE` past the border (COMP-02 §9). Stored and updated like
/// `push_shadow`.
#[allow(clippy::too_many_arguments)]
fn push_glow(
    store: &mut BorderStore,
    program: &smithay::backend::renderer::gles::GlesPixelProgram,
    output: &Output,
    window: &Window,
    geo: Rectangle<i32, Logical>,
    output_loc: Point<i32, Logical>,
    config: &Config,
    color: [f32; 4],
    out: &mut Vec<AbyssRenderElement>,
) {
    let (area, [range, radius, _]) = shadow_geometry(geo, output_loc, effects::GLOW_RANGE, 0, config);
    let params = [color[0], color[1], color[2], color[3], range, radius];
    let uniforms = || effects::ring_uniforms(color, range, radius);
    let (element, applied) = store
        .gpu
        .glows
        .entry((output.clone(), window.clone()))
        .or_insert_with(|| {
            (
                PixelShaderElement::new(program.clone(), area, None, 1.0, uniforms(), Kind::Unspecified),
                params,
            )
        });
    element.resize(area, None);
    if *applied != params {
        element.update_uniforms(uniforms());
        *applied = params;
    }
    out.push(AbyssRenderElement::Shader(element.clone()));
}

/// Per-frame border state shared by every window on one output.
struct BorderFrame {
    width: i32,
    radius: i32,
    output_loc: Point<i32, Logical>,
    scale: Scale<f64>,
    /// The ring program when the window is rounded; `None` draws four quads.
    ring: Option<smithay::backend::renderer::gles::GlesPixelProgram>,
}

/// Set up this frame's borders and drop the stored ones of windows that are
/// gone; `None` when `border-size` is off (COMP-02 §9).
fn border_frame(
    renderer: &mut GlesRenderer,
    store: &mut BorderStore,
    output_loc: Point<i32, Logical>,
    scale: Scale<f64>,
    output: &Output,
    config: &Config,
    live: &[Window],
) -> Option<BorderFrame> {
    let width = config.general.border_size;
    if width <= 0 {
        store.borders.clear();
        store.gpu.rings.clear();
        return None;
    }
    store.borders.retain(|(o, w), _| o != output || live.contains(w));
    store
        .gpu
        .rings
        .retain(|(o, w), _| o != output || live.contains(w));

    // The ring only exists where `window_elements` actually rounds the window:
    // same radius, and the same fallback to square corners on an output whose
    // transform the mask does not handle (`effects::fb_map`), so the
    // border and the window it frames never disagree.
    let radius = config.decoration.rounding;
    let rounds = radius > 0 && effects::output_fb_map(output).is_some() && output.current_mode().is_some();
    if rounds && store.gpu.ring.is_none() {
        match effects::compile_border(renderer) {
            Ok(program) => store.gpu.ring = Some(program),
            Err(err) => tracing::warn!(?err, "compiling the border-ring shader; square borders"),
        }
    }
    let ring = store.gpu.ring.clone().filter(|_| rounds);
    if ring.is_some() {
        store.borders.retain(|(o, _), _| o != output);
    } else {
        store.gpu.rings.retain(|(o, _), _| o != output);
    }
    Some(BorderFrame {
        width,
        radius,
        output_loc,
        scale,
        ring,
    })
}

/// One window's border: a single ring whose inner edge follows the window's
/// rounded corners, or four solid quads (COMP-02 §9). `geo` is global with the
/// animation offset applied. The stored element is reused so its Id, and with
/// it damage tracking, is stable across frames.
fn push_border(
    store: &mut BorderStore,
    frame: &BorderFrame,
    output: &Output,
    window: &Window,
    geo: Rectangle<i32, Logical>,
    color: [f32; 4],
    out: &mut Vec<AbyssRenderElement>,
) {
    let BorderFrame {
        width,
        radius,
        output_loc,
        scale,
        ref ring,
    } = *frame;
    // Outer rect: the tile, with the window inset by `width` on every side.
    let outer = Rectangle::new(
        // Window geometry is global; elements are output-local.
        (geo.loc.x - width - output_loc.x, geo.loc.y - width - output_loc.y).into(),
        (geo.size.w + 2 * width, geo.size.h + 2 * width).into(),
    );
    if let Some(program) = ring {
        let [r, g, b, a] = color;
        let params = [
            r,
            g,
            b,
            a,
            radius as f32,
            width as f32,
            scale.x.max(scale.y) as f32,
        ];
        let uniforms = || effects::border_uniforms(color, params[4], params[5], params[6]);
        let (element, applied) = store
            .gpu
            .rings
            .entry((output.clone(), window.clone()))
            .or_insert_with(|| {
                (
                    PixelShaderElement::new(program.clone(), outer, None, 1.0, uniforms(), Kind::Unspecified),
                    params,
                )
            });
        element.resize(outer, None);
        if *applied != params {
            element.update_uniforms(uniforms());
            *applied = params;
        }
        out.push(AbyssRenderElement::Shader(element.clone()));
        return;
    }
    let quads = [
        // top, bottom, left, right
        Rectangle::new(outer.loc, (outer.size.w, width).into()),
        Rectangle::new(
            (outer.loc.x, outer.loc.y + outer.size.h - width).into(),
            (outer.size.w, width).into(),
        ),
        Rectangle::new(
            (outer.loc.x, outer.loc.y + width).into(),
            (width, (outer.size.h - 2 * width).max(0)).into(),
        ),
        Rectangle::new(
            (outer.loc.x + outer.size.w - width, outer.loc.y + width).into(),
            (width, (outer.size.h - 2 * width).max(0)).into(),
        ),
    ];
    let buffers = store
        .borders
        .entry((output.clone(), window.clone()))
        .or_insert_with(|| std::array::from_fn(|i| SolidColorBuffer::new(quads[i].size, color)));
    for (buffer, quad) in buffers.iter_mut().zip(quads) {
        buffer.update(quad.size, color);
        out.push(AbyssRenderElement::Solid(SolidColorRenderElement::from_buffer(
            buffer,
            phys(quad.loc, scale),
            scale,
            1.0,
            Kind::Unspecified,
        )));
    }
}

/// Send frame callbacks to everything that was just drawn.
///
/// `lock` is the session locker's surface for `output` while locked (it is
/// not in the space or the layer map, so it needs its own pass; without it a
/// vsynced locker never gets a frame callback and freezes after one frame).
pub fn send_frames(
    space: &Space<Window>,
    output: &Output,
    lock: Option<&WlSurface>,
    time: std::time::Duration,
) {
    if let Some(surface) = lock {
        send_frames_surface_tree(
            surface,
            output,
            time,
            Some(std::time::Duration::ZERO),
            surface_primary_scanout_output,
        );
    }
    for window in space.elements() {
        window.send_frame(
            output,
            time,
            Some(std::time::Duration::ZERO),
            surface_primary_scanout_output,
        );
    }
    let mut map = layer_map_for_output(output);
    for layer in map.layers() {
        layer.send_frame(
            output,
            time,
            Some(std::time::Duration::ZERO),
            surface_primary_scanout_output,
        );
    }
    map.cleanup();
}

/// Per-surface dmabuf feedback for one render device (COMP-02 §5).
///
/// `render` is what every surface gets by default; `scanout` additionally
/// carries a `Scanout`-flagged tranche built from the formats the output's
/// primary plane accepts, and is handed only to surfaces that are plausible
/// direct-scanout candidates.
#[derive(Debug, Clone)]
pub struct SurfaceFeedback {
    pub render: DmabufFeedback,
    pub scanout: DmabufFeedback,
}

/// Record, per surface, which output actually presented it. Feeds both
/// `wp_presentation` (zero-copy flag) and frame-callback throttling.
pub fn update_primary_scanout(
    space: &Space<Window>,
    output: &Output,
    lock: Option<&WlSurface>,
    states: &RenderElementStates,
) {
    if let Some(surface) = lock {
        with_surfaces_surface_tree(surface, |surface, data| {
            update_surface_primary_scanout_output(
                surface,
                output,
                data,
                states,
                default_primary_scanout_output_compare,
            );
        });
    }
    for window in space.elements() {
        window.with_surfaces(|surface, data| {
            update_surface_primary_scanout_output(
                surface,
                output,
                data,
                states,
                default_primary_scanout_output_compare,
            );
        });
    }
    let map = layer_map_for_output(output);
    for layer in map.layers() {
        layer.with_surfaces(|surface, data| {
            update_surface_primary_scanout_output(
                surface,
                output,
                data,
                states,
                default_primary_scanout_output_compare,
            );
        });
    }
}

/// Collect the `wp_presentation` feedback owed for the frame just composited
/// on `output`. Call after [`update_primary_scanout`].
pub fn presentation_feedback(
    space: &Space<Window>,
    output: &Output,
    lock: Option<&WlSurface>,
    states: &RenderElementStates,
) -> OutputPresentationFeedback {
    let mut feedback = OutputPresentationFeedback::new(output);
    if let Some(surface) = lock {
        take_presentation_feedback_surface_tree(
            surface,
            &mut feedback,
            surface_primary_scanout_output,
            |s, _| surface_presentation_feedback_flags_from_states(s, states),
        );
    }
    for window in space.elements() {
        window.take_presentation_feedback(&mut feedback, surface_primary_scanout_output, |surface, _| {
            surface_presentation_feedback_flags_from_states(surface, states)
        });
    }
    let map = layer_map_for_output(output);
    for layer in map.layers() {
        layer.take_presentation_feedback(&mut feedback, surface_primary_scanout_output, |surface, _| {
            surface_presentation_feedback_flags_from_states(surface, states)
        });
    }
    feedback
}

/// The surface that could plausibly be scanned out directly on `output`: the
/// top-most window whose geometry covers the whole output. Returning `None`
/// means every surface keeps the plain render feedback.
///
/// A configured window effect rules scanout out entirely: opacity, rounding,
/// dim and blur all mean we composite the window's pixels ourselves, and a
/// buffer handed straight to a plane never passes through any of them.
pub fn scanout_candidate(space: &Space<Window>, output: &Output, config: &Config) -> Option<WlSurface> {
    if config.decoration.any_window_effect() || config.decoration.blur.mode != BlurMode::Off {
        return None;
    }
    let geo = space.output_geometry(output)?;
    let window = space.elements().rev().find(|w| window_on(space, w, output))?;
    // A translucent strip is composited by us, like any other alpha.
    if userdata::strip_of(window).is_some() {
        return None;
    }
    let win_geo = space.element_geometry(window)?;
    if !win_geo.contains_rect(geo) {
        return None;
    }
    use smithay::wayland::seat::WaylandFocus;
    window.wl_surface().map(|s| s.into_owned())
}

/// ADR 0084: whether something visible on `output` cannot be drawn by
/// `renderer` -- a client buffer (a window, a popup, a layer surface) that has
/// no texture on this GPU, typically a dmabuf another GPU allocated in a layout
/// this one cannot import. Surfaces are offered to the importer first, so what
/// can be imported is by now cached for the frame's own element build.
///
/// A dmabuf whose format this renderer does not list is reported without being
/// offered to the importer, which would log a warning for it on every frame.
pub fn surfaces_missing_texture(space: &Space<Window>, output: &Output, renderer: &mut GlesRenderer) -> bool {
    use smithay::wayland::seat::WaylandFocus;
    for window in space.elements().filter(|w| window_on(space, w, output)) {
        let Some(root) = window.wl_surface() else {
            continue;
        };
        if tree_missing_texture(renderer, &root) {
            return true;
        }
        for (popup, _) in PopupManager::popups_for_surface(&root) {
            if tree_missing_texture(renderer, popup.wl_surface()) {
                return true;
            }
        }
    }
    let map = layer_map_for_output(output);
    let missing = map
        .layers()
        .any(|layer| tree_missing_texture(renderer, layer.wl_surface()));
    missing
}

/// Whether a client dmabuf must not be drawn by an output's own secondary GPU:
/// an implicit modifier always (only the allocating driver knows the layout,
/// and a texture made from it by another driver is garbage); otherwise only an
/// untextured buffer in a format this GPU does not list.
fn cross_device_unreadable(
    modifier: smithay::backend::allocator::Modifier,
    textured: bool,
    has_format: impl FnOnce() -> bool,
) -> bool {
    modifier == smithay::backend::allocator::Modifier::Invalid || (!textured && !has_format())
}

/// [`surfaces_missing_texture`] for one surface tree.
fn tree_missing_texture(renderer: &mut GlesRenderer, root: &WlSurface) -> bool {
    use smithay::backend::allocator::Buffer;
    use smithay::backend::renderer::{
        buffer_type,
        utils::{import_surface_tree, RendererSurfaceStateUserData},
        BufferType, ImportDma, Renderer,
    };
    use smithay::wayland::compositor::{with_surface_tree_downward, TraversalAction};
    use smithay::wayland::dmabuf::get_dmabuf;

    let context = Renderer::context_id(&*renderer);
    // First: a dmabuf this GPU has no format for is missing, whatever else.
    // So is one with an implicit modifier: its layout is private to the driver
    // that allocated it, and another vendor's driver imports it anyway and
    // samples tiles as if they were rows (colored scribbles on a hybrid box).
    let mut unsupported = false;
    with_surface_tree_downward(
        root,
        (),
        |_, states, _| {
            let Some(data) = states.data_map.get::<RendererSurfaceStateUserData>() else {
                return TraversalAction::SkipChildren;
            };
            let data = data.lock().unwrap();
            if let Some(dmabuf) = data.buffer().and_then(|b| get_dmabuf(b).ok()) {
                let format = Buffer::format(dmabuf);
                let textured = data
                    .texture::<smithay::backend::renderer::gles::GlesTexture>(context.clone())
                    .is_some();
                unsupported |=
                    cross_device_unreadable(format.modifier, textured, || renderer.has_dmabuf_format(format));
            }
            TraversalAction::DoChildren(())
        },
        |_, _, _| {},
        |_, _, _| true,
    );
    if unsupported {
        return true;
    }
    let _ = import_surface_tree(renderer, root);
    let mut missing = false;
    with_surface_tree_downward(
        root,
        (),
        |_, states, _| {
            let Some(data) = states.data_map.get::<RendererSurfaceStateUserData>() else {
                return TraversalAction::SkipChildren;
            };
            let data = data.lock().unwrap();
            let Some(buffer) = data.buffer() else {
                // Nothing attached: not drawn, nor its children.
                return TraversalAction::SkipChildren;
            };
            if data
                .texture::<smithay::backend::renderer::gles::GlesTexture>(context.clone())
                .is_some()
            {
                return TraversalAction::DoChildren(());
            }
            // A single-pixel buffer has no texture by design.
            missing |= !matches!(buffer_type(buffer), Some(BufferType::SinglePixel));
            TraversalAction::SkipChildren
        },
        |_, _, _| {},
        |_, _, _| true,
    );
    missing
}

/// Send dmabuf feedback for every surface on `output`, giving the scanout
/// tranche only to `candidate`.
pub fn send_dmabuf_feedback(
    space: &Space<Window>,
    output: &Output,
    feedback: &SurfaceFeedback,
    candidate: Option<&WlSurface>,
) {
    let select = |surface: &WlSurface, _: &_| {
        if Some(surface) == candidate {
            &feedback.scanout
        } else {
            &feedback.render
        }
    };
    for window in space.elements() {
        window.send_dmabuf_feedback(output, surface_primary_scanout_output, select);
    }
    let map = layer_map_for_output(output);
    for layer in map.layers() {
        layer.send_dmabuf_feedback(output, surface_primary_scanout_output, select);
    }
}

#[cfg(test)]
mod tests {
    /// ADR 0129: the lock's glass runs only in glass mode, on a drawable
    /// output, for a locker that asked for panes. Everything else is the
    /// plain locker surface: the lock still draws, never the desktop.
    #[test]
    fn lock_glass_fails_soft_to_the_plain_surface() {
        assert!(lock_glass_possible(BlurMode::Glass, true, true));
        for (mode, drawable, panes) in [
            (BlurMode::Off, true, true),
            (BlurMode::Blur, true, true),
            (BlurMode::Frost, true, true),
            (BlurMode::Glass, false, true),
            (BlurMode::Glass, true, false),
        ] {
            assert!(
                !lock_glass_possible(mode, drawable, panes),
                "{mode:?} {drawable} {panes}"
            );
        }
    }
    use super::*;

    #[test]
    fn a_kept_pane_shadow_follows_its_pane_not_just_its_alpha() {
        let params = [10.0, 8.0, 2.0, 0.0, 0.0, 0.0];
        let area = Rectangle::<i32, Logical>::new((1, 45).into(), (380, 56).into());
        let moved = Rectangle::<i32, Logical>::new((1, 0).into(), (54, 56).into());
        assert!(!pane_shadow_stale((&params, 1.0, area), (&params, 1.0, area)));
        // The pane under the index moved or resized: same alpha, new box.
        assert!(pane_shadow_stale((&params, 1.0, area), (&params, 1.0, moved)));
        assert!(pane_shadow_stale((&params, 1.0, area), (&params, 0.5, area)));
        let looks = [10.0, 8.0, 3.0, 0.0, 0.0, 0.0];
        assert!(pane_shadow_stale((&params, 1.0, area), (&looks, 1.0, area)));
    }

    fn pane_set(boxes: &[(i32, i32, i32, i32)]) -> glass::PaneSet {
        let bytes: Vec<u8> = boxes
            .iter()
            .flat_map(|&(x, y, w, h)| {
                [x as u32, y as u32, w as u32, h as u32, 8, 0, 0, 0, 255]
                    .into_iter()
                    .flat_map(|v| v.to_ne_bytes())
            })
            .collect();
        glass::parse_panes(&bytes).unwrap()
    }

    fn window_request(
        index: usize,
        over: bool,
        loc: Point<i32, Physical>,
        scaled: Option<(Point<i32, Physical>, Scale<f64>)>,
    ) -> PaneRequest {
        PaneRequest {
            key: blur::BlurKey::Annotation(0),
            index,
            set: pane_set(&[(10, 20, 100, 30)]),
            size: (400, 300).into(),
            loc,
            crop: None,
            over,
            stacked: false,
            sub: false,
            scaled,
            alpha: 1.0,
            sheet: false,
            bar: 0,
        }
    }

    fn clipped_pane(x: i32, y: i32, w: i32, h: i32, r: u32) -> glass::Pane {
        glass::Pane {
            x,
            y,
            w,
            h,
            radius: r,
            state: glass::CLIPPED,
            alpha: 255,
            ..Default::default()
        }
    }

    /// A decorated window's whole-window pane is one shape with the titlebar:
    /// its SHAPE box reaches up under the bar (so the rounded top corners and
    /// the lit top edge are hidden there), and what is drawn stays the body.
    #[test]
    fn a_window_sized_pane_reaches_up_under_the_titlebar() {
        let scale = Scale::from(1.0);
        let mut req = window_request(0, false, (100, 200).into(), None);
        req.set = pane_set(&[(0, 0, 400, 300)]);
        let root = req.set.as_slice()[0];
        assert_eq!(pr(req.shape(&root, scale).unwrap()), (100, 200, 400, 300));
        req.bar = 40;
        assert_eq!(pr(req.shape(&root, scale).unwrap()), (100, 160, 400, 340));
        assert_eq!(pr(req.rect(&root, scale).unwrap()), (100, 200, 400, 300));
        // A card inside the window is its own shape: untouched.
        let card = glass::Pane {
            x: 10,
            y: 0,
            w: 100,
            h: 40,
            ..root
        };
        assert_eq!(req.shape(&card, scale), req.rect(&card, scale));
        assert!(!covers_surface(&card, req.size));
        assert!(covers_surface(&root, req.size));
    }

    fn clip_request(clip: Option<(i32, i32, i32, i32)>) -> PaneRequest {
        let mut req = window_request(0, false, (0, 0).into(), None);
        req.set.clip = clip.map(|(x, y, w, h)| Rectangle::new((x, y).into(), (w, h).into()));
        req
    }

    fn pr(r: Rectangle<i32, Physical>) -> (i32, i32, i32, i32) {
        (r.loc.x, r.loc.y, r.size.w, r.size.h)
    }

    /// ADR 0127: the shape stays the whole box; only the drawn rectangle is
    /// cut to the clip.
    #[test]
    fn a_clip_cuts_the_drawn_box_and_keeps_the_shape_whole() {
        let scale = Scale::from(1.0);
        let req = clip_request(Some((0, 50, 400, 100)));
        let top = clipped_pane(20, 30, 100, 60, 12);
        assert_eq!(pr(req.shape(&top, scale).unwrap()), (20, 30, 100, 60));
        assert_eq!(pr(req.rect(&top, scale).unwrap()), (20, 50, 100, 40));
        let bottom = clipped_pane(20, 120, 100, 60, 12);
        assert_eq!(pr(req.shape(&bottom, scale).unwrap()), (20, 120, 100, 60));
        assert_eq!(pr(req.rect(&bottom, scale).unwrap()), (20, 120, 100, 30));
    }

    #[test]
    fn a_shape_is_not_cut_to_the_surface_when_clipped() {
        let scale = Scale::from(1.0);
        // The surface is 400x300; the pane hangs 20 px below it.
        let req = clip_request(Some((0, 0, 400, 300)));
        let p = clipped_pane(20, 250, 100, 70, 12);
        assert_eq!(pr(req.shape(&p, scale).unwrap()), (20, 250, 100, 70));
        assert_eq!(pr(req.rect(&p, scale).unwrap()), (20, 250, 100, 50));
        // Unclipped (no clip set) keeps today's surface cut.
        let req = clip_request(None);
        assert_eq!(pr(req.shape(&p, scale).unwrap()), (20, 250, 100, 50));
    }

    #[test]
    fn a_pane_wholly_outside_the_clip_is_dropped() {
        let scale = Scale::from(1.0);
        let req = clip_request(Some((0, 50, 400, 100)));
        assert_eq!(req.rect(&clipped_pane(20, 0, 100, 40, 8), scale), None);
        assert_eq!(req.rect(&clipped_pane(20, 160, 100, 40, 8), scale), None);
        // A clip that misses the surface hides every clipped pane.
        let req = clip_request(Some((0, 500, 400, 100)));
        assert_eq!(req.rect(&clipped_pane(20, 0, 100, 40, 8), scale), None);
    }

    #[test]
    fn unflagged_panes_ignore_the_clip() {
        let scale = Scale::from(1.0);
        let req = clip_request(Some((0, 50, 400, 100)));
        let mut p = clipped_pane(20, 0, 100, 40, 8);
        p.state = 0;
        assert_eq!(pr(req.rect(&p, scale).unwrap()), (20, 0, 100, 40));
        assert_eq!(req.rect(&p, scale), req.shape(&p, scale));
    }

    #[test]
    fn clip_math_zero_and_negative_sizes() {
        assert_eq!(glass::parse_clip(0, 0, 0, 10), Some(None));
        assert_eq!(glass::parse_clip(0, 0, 10, 0), Some(None));
        assert_eq!(glass::parse_clip(0, 0, -1, 10), None);
        assert_eq!(glass::parse_clip(0, 0, 10, -1), None);
        let c = glass::parse_clip(1, 2, 3, 4).unwrap().unwrap();
        assert_eq!((c.loc.x, c.loc.y, c.size.w, c.size.h), (1, 2, 3, 4));
        // The state bit survives the parser.
        let bytes: Vec<u8> = [0u32, 0, 10, 10, 4, 0, 0, glass::CLIPPED | 8, 255]
            .iter()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        assert_eq!(
            glass::parse_panes(&bytes).unwrap().as_slice()[0].state,
            glass::CLIPPED
        );
    }

    #[test]
    fn a_clipped_cut_covers_the_shadow_and_scales_with_the_output() {
        let scale = Scale::from(2.0);
        let req = clip_request(Some((0, 50, 400, 100)));
        let p = clipped_pane(20, 30, 100, 60, 12);
        assert_eq!(pr(req.cut(&p, scale).unwrap()), (0, 100, 800, 200));
        assert_eq!(pr(req.rect(&p, scale).unwrap()), (40, 100, 200, 80));
        let mut q = p;
        q.state = 0;
        assert_eq!(req.cut(&q, scale), None);
    }

    /// Panes are surface-local to the root surface, whose origin is the window
    /// position minus the xdg geometry offset: a cell at (10, 20) under a
    /// client with a (12, 8) shadow margin sits 12 and 8 px left and up of
    /// where it would on the window rect, at the output scale.
    #[test]
    fn a_layer_sheet_over_no_window_is_tier_zero() {
        let rect = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        let bar = rect(0, 6, 2860, 40);
        let below = [rect(0, 64, 1400, 500)];
        assert!(layer_sees_no_window(3, 5, bar, below.iter().copied()));
        // A window under the sheet (a drawer open over it) leaves tier 0, and it returns when it closes.
        let under = [rect(100, 20, 300, 300)];
        assert!(!layer_sees_no_window(3, 5, bar, under.iter().copied()));
        assert!(layer_sees_no_window(3, 5, bar, std::iter::empty()));
        // A bottom layer (inside the base) never samples itself.
        assert!(!layer_sees_no_window(9, 5, bar, std::iter::empty()));
    }

    #[test]
    fn window_panes_follow_the_geometry_offset() {
        let scale = Scale::from(2.0);
        let window_at = Point::<i32, Logical>::from((100, 50));
        let geometry = Point::<i32, Logical>::from((12, 8));
        let origin = phys(window_at - geometry, scale);
        let req = window_request(5, true, origin, None);
        let pane = &req.set.as_slice()[0];
        let r = req.rect(pane, scale).unwrap();
        assert_eq!(
            (r.loc.x, r.loc.y, r.size.w, r.size.h),
            ((88 + 10) * 2, (42 + 20) * 2, 200, 60)
        );
        // Without the offset the same pane lands elsewhere.
        let flat = window_request(5, true, phys(window_at, scale), None);
        assert_ne!(flat.rect(pane, scale).unwrap().loc, r.loc);
    }

    /// An animating window carries its panes with it: scaled about the pivot.
    #[test]
    fn window_panes_ride_the_animation_scale() {
        let scale = Scale::from(1.0);
        let pivot = Point::<i32, Physical>::from((200, 150));
        let req = window_request(0, true, (0, 0).into(), Some((pivot, Scale::from(0.5))));
        let r = req.rect(&req.set.as_slice()[0], scale).unwrap();
        // (10, 20) is (-190, -130) from the pivot, halved to (-95, -65).
        assert_eq!((r.loc.x, r.loc.y, r.size.w, r.size.h), (105, 85, 50, 15));
    }

    /// At one splice index a layer's panes go in before its backdrop (they
    /// replace it), a window's after (they sit above the window's backdrop and
    /// bezel); anything lower in the list always goes in first.
    #[test]
    fn window_panes_land_above_their_backdrop() {
        let at = |index, over| window_request(index, over, (0, 0).into(), None);
        assert!(at(7, false).before(7));
        assert!(!at(7, true).before(7));
        assert!(at(8, true).before(7));
        assert!(!at(6, true).before(7));
        assert!(!at(6, false).before(7));
    }

    /// A subsurface's panes go directly below its own element; a tie with the
    /// window's backdrop goes above the backdrop; they sample from their own
    /// index so the window's glass and the parent surface are both behind.
    #[test]
    fn subsurface_panes_sit_below_their_element_and_sample_everything_under() {
        assert_eq!(sub_index(4, 0), 5);
        assert_eq!(sub_index(4, 2), 7);
        let mut sub = window_request(sub_index(4, 1), true, (0, 0).into(), None);
        sub.sub = true;
        sub.stacked = true;
        assert_eq!(
            sub.behind_start(),
            6,
            "from its own index: glass and parent under it"
        );
        // The window's backdrop at the same index goes first (tie, `over`).
        assert!(!sub.before(6));
        assert!(sub.before(5), "a backdrop further front goes after");
        // A bare window's root panes skip its glass; stacked ones sample it.
        let bare = window_request(3, true, (0, 0).into(), None);
        assert_eq!(bare.behind_start(), 4);
        let mut stacked = window_request(3, true, (0, 0).into(), None);
        stacked.stacked = true;
        assert_eq!(stacked.behind_start(), 3);
        // A layer's sheet panes keep skipping it.
        assert_eq!(window_request(3, true, (0, 0).into(), None).behind_start(), 4);
        assert_eq!(window_request(3, false, (0, 0).into(), None).behind_start(), 3);
    }

    /// Stacked unless the window's glass is only the ring of an opaque window.
    #[test]
    fn panes_stack_on_a_window_that_draws_glass_inside() {
        assert!(panes_stacked(None));
        assert!(panes_stacked(Some(false)));
        assert!(!panes_stacked(Some(true)));
    }

    /// Panes change only a glass-mode window that nothing else claims.
    #[test]
    fn only_plain_glass_windows_take_panes() {
        assert!(window_takes_panes(BlurMode::Glass, false, false, false, true));
        for mode in [BlurMode::Off, BlurMode::Frost] {
            assert!(!window_takes_panes(mode, false, false, false, true));
        }
        assert!(!window_takes_panes(BlurMode::Glass, true, false, false, true));
        assert!(!window_takes_panes(BlurMode::Glass, false, true, false, true));
        assert!(!window_takes_panes(BlurMode::Glass, false, false, true, true));
        assert!(!window_takes_panes(BlurMode::Glass, false, false, false, false));
    }

    /// A transparent surface (the greeter) had a whole-window backdrop and
    /// bezel; its panes take them over. An opaque surface had none, so its
    /// panes change nothing, as before.
    #[test]
    fn a_transparent_window_gives_its_glass_to_its_panes() {
        let body = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let panes = window_takes_panes(BlurMode::Glass, false, false, false, true);
        let had = wants_backdrop(BlurMode::Glass, 1.0, body, 0, vec![]);
        assert!(had);
        assert_eq!(glass_source(panes, had, false), GlassSource::Panes);
        let opaque = wants_backdrop(BlurMode::Glass, 1.0, body, 0, vec![body]);
        assert!(!opaque);
        assert_eq!(glass_source(panes, opaque, false), GlassSource::Window);
    }

    /// The panes take over only when they draw and there is glass to replace;
    /// every other combination keeps the window's own backdrop and bezel.
    #[test]
    fn panes_replace_a_window_backdrop_only_when_they_draw() {
        assert_eq!(glass_source(true, true, false), GlassSource::Panes);
        assert_eq!(
            glass_source(false, true, false),
            GlassSource::Window,
            "no panes, or they cannot draw"
        );
        assert_eq!(
            glass_source(true, false, false),
            GlassSource::Window,
            "nothing to give up"
        );
        assert_eq!(glass_source(false, false, false), GlassSource::Window);
        assert_eq!(
            glass_source(true, true, true),
            GlassSource::Window,
            "a client that asked for whole-window blur keeps it under its chips"
        );
    }

    /// Panes that replaced a window's backdrop have none at their splice index
    /// (`over: false`), so they sample from that index: everything below the
    /// window, not the element just under it skipped.
    #[test]
    fn panes_with_no_backdrop_sample_from_their_index() {
        let bare = window_request(3, false, (0, 0).into(), None);
        assert_eq!(bare.behind_start(), 3);
        assert!(bare.before(2), "still goes in before anything further back");
    }

    fn config(rounding: i32, border: i32, range: i32) -> Config {
        let mut cfg = Config::default();
        cfg.decoration.rounding = rounding;
        cfg.general.border_size = border;
        cfg.decoration.shadow.range = range;
        cfg
    }

    /// `ext_background_effect_v1` on a window: the client's box is the backdrop
    /// (not the window rect), an empty region has none, and only a fully
    /// opaque-covered area is vetoed.
    #[test]
    fn a_window_blurs_where_its_client_asked() {
        let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        let area = blur::BlurArea::Rect(r(10, 10, 100, 40));
        assert_eq!(
            explicit_window_backdrop(area, 1.0, 0, vec![], 12),
            Some((r(10, 10, 100, 40), 12, None))
        );
        assert_eq!(
            explicit_window_backdrop(blur::BlurArea::Nothing, 0.5, 0, vec![], 12),
            None
        );
        let opaque = vec![r(0, 0, 300, 300)];
        assert_eq!(explicit_window_backdrop(area, 1.0, 0, opaque.clone(), 12), None);
        assert!(
            explicit_window_backdrop(area, 0.9, 0, opaque, 12).is_some(),
            "a fade shows through"
        );
    }

    /// An explicit area that is the whole window takes the bezel path (one
    /// glass look for every window); a partial or shaped one keeps its box.
    #[test]
    fn a_whole_window_area_takes_the_bezel() {
        let r = |x, y, w, h| Rectangle::<i32, Physical>::new((x, y).into(), (w, h).into());
        let window = r(10, 10, 400, 300);
        let whole = blur::BlurArea::Rect(r(10, 10, 400, 300));
        assert!(explicit_bezel(&whole, window, Some(2)));
        // A pixel short from the area's own rounding still covers it.
        assert!(explicit_bezel(
            &blur::BlurArea::Rect(r(10, 11, 400, 299)),
            window,
            Some(2)
        ));
        // A CSD surface larger than the window geometry covers it too.
        assert!(explicit_bezel(
            &blur::BlurArea::Rect(r(0, 0, 500, 400)),
            window,
            Some(2)
        ));
        // No bezel on this output (not glass, no border, fullscreen): unchanged.
        assert!(!explicit_bezel(&whole, window, None));
        // A strip or nothing keeps its own box.
        assert!(!explicit_bezel(
            &blur::BlurArea::Rect(r(10, 10, 400, 40)),
            window,
            Some(2)
        ));
        assert!(!explicit_bezel(&blur::BlurArea::Nothing, window, Some(2)));
    }

    fn px(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// The closed bar is its pill and the cells on it: one clamp box, the pill.
    #[test]
    fn a_closed_bars_clamp_is_the_pill_alone() {
        let pill = px(6, 13, 2869, 76);
        let cell = px(20, 18, 64, 66);
        assert_eq!(clamp_boxes([pill, cell].into_iter()), Some([pill, pill]));
        assert_eq!(clamp_boxes(std::iter::empty()), None);
    }

    /// With a drawer out the second box is the panel, however big it is, and the
    /// first stays the pill (the first pane): the pill's box never depends on
    /// the drawer, which is what keeps the open bar the closed bar's pixels.
    #[test]
    fn a_drawers_panel_is_the_second_clamp_box_and_the_pill_stays_first() {
        let pill = px(6, 13, 2869, 76);
        let panel = px(1849, 47, 1025, 600);
        let cell = px(20, 18, 64, 66);
        assert_eq!(clamp_boxes([pill, panel, cell].into_iter()), Some([pill, panel]));
    }

    #[test]
    fn shadow_hugs_the_bordered_rect() {
        let geo = Rectangle::new((100, 50).into(), (300, 200).into());
        let (area, params) = shadow_geometry(geo, (40, 0).into(), 20, 6, &config(13, 6, 20));
        // Grown by range + border on every side, and by the drop at the bottom.
        assert_eq!(area, Rectangle::new((34, 24).into(), (352, 258).into()));
        assert_eq!(params, [20.0, 19.0, 6.0]);
        let (_, params) = shadow_geometry(geo, (40, 0).into(), 20, 6, &config(0, 6, 20));
        assert_eq!(params, [20.0, 0.0, 6.0], "square windows keep a square shadow");
        let (area, params) = shadow_geometry(geo, (40, 0).into(), 24, 0, &config(13, 6, 20));
        assert_eq!(
            area,
            Rectangle::new((30, 20).into(), (360, 260).into()),
            "glow does not drop"
        );
        assert_eq!(params[2], 0.0);
        assert_eq!(shadow_drop(20), 0, "an even halo, not an offset shadow");
    }

    #[test]
    fn shadow_is_only_rebuilt_when_its_inputs_change() {
        let geo = Rectangle::new((100, 50).into(), (300, 200).into());
        let at = |geo, output: (i32, i32), cfg: &Config| {
            let range = cfg.decoration.shadow.range;
            shadow_geometry(geo, output.into(), range, shadow_drop(range), cfg)
        };
        let base = config(13, 6, 20);
        let same = at(geo, (0, 0), &base);
        // A static window: nothing changes, so `resize` and `update_uniforms`
        // are both no-ops and the stored element keeps its commit.
        assert_eq!(at(geo, (0, 0), &config(13, 6, 20)), same);

        let moved = Rectangle::new((101, 50).into(), (300, 200).into());
        let resized = Rectangle::new((100, 50).into(), (300, 201).into());
        for (what, got) in [
            ("move", at(moved, (0, 0), &base)),
            ("resize", at(resized, (0, 0), &base)),
            ("output", at(geo, (0, 1), &base)),
            ("rounding", at(geo, (0, 0), &config(8, 6, 20))),
            ("border", at(geo, (0, 0), &config(13, 3, 20))),
            ("range", at(geo, (0, 0), &config(13, 6, 40))),
            ("drop", shadow_geometry(geo, (0, 0).into(), 20, 7, &base)),
        ] {
            assert_ne!(got, same, "{what} must update the shadow");
        }
    }

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    #[test]
    fn the_strip_is_measured_from_the_top_and_scales() {
        // A 300x200 logical window at (100, 50).
        let rect = r(100, 50, 300, 200);
        assert_eq!(strip_rect(rect, 40, Scale::from(1.0)), r(100, 50, 300, 40));
        // At scale 2 the window is 600x400 physical and the strip doubles.
        let rect2 = r(200, 100, 600, 400);
        assert_eq!(strip_rect(rect2, 40, Scale::from(2.0)), r(200, 100, 600, 80));
        // Fractional scale rounds; a strip taller than the window is the window.
        assert_eq!(strip_rect(rect, 40, Scale::from(1.5)).size.h, 60);
        assert_eq!(strip_rect(rect, 999, Scale::from(1.0)), rect);
        assert!(strip_rect(rect, 0, Scale::from(1.0)).is_empty());
    }

    #[test]
    fn the_strip_blurs_a_region_that_hides_the_bottom_corners() {
        let rect = r(100, 50, 300, 200);
        let strip = strip_rect(rect, 40, Scale::from(1.0));
        // Grown by the corner radius, so the rounded bottom is under the page.
        assert_eq!(strip_backdrop(strip, rect, 12), Some(r(100, 50, 300, 52)));
        // Never past the window.
        let tall = strip_rect(rect, 195, Scale::from(1.0));
        assert_eq!(strip_backdrop(tall, rect, 12), Some(rect));
        assert_eq!(
            strip_backdrop(strip_rect(rect, 0, Scale::from(1.0)), rect, 12),
            None
        );
    }

    #[test]
    fn the_strip_splits_the_surfaces_into_two_disjoint_bands() {
        let out = r(0, 0, 1000, 800);
        let strip = r(100, 50, 300, 40);
        let [above, below] = strip_crops(strip, out, None);
        assert_eq!(above, r(0, 0, 1000, 90));
        assert_eq!(below, r(0, 90, 1000, 710));
        // A tile crop cuts both.
        let tile = r(100, 50, 300, 200);
        let [above, below] = strip_crops(strip, out, Some(tile));
        assert_eq!(above, r(100, 50, 300, 40));
        assert_eq!(below, r(100, 90, 300, 160));
    }

    #[test]
    fn an_opaque_window_at_full_alpha_gets_no_backdrop() {
        let region = r(100, 50, 300, 200);
        assert!(!wants_backdrop(BlurMode::Glass, 1.0, region, 0, vec![region]));
        // GTK leaves its rounded corners out; the mask hides them anyway.
        let cross = vec![r(113, 50, 274, 200), r(100, 63, 300, 174)];
        assert!(!wants_backdrop(BlurMode::Glass, 1.0, region, 13, cross));
    }

    #[test]
    fn a_translucent_window_gets_one() {
        let region = r(100, 50, 300, 200);
        // Faded (or an opacity rule): the explicit alpha gate, whatever smithay
        // reports for the opaque region.
        assert!(wants_backdrop(BlurMode::Blur, 0.9, region, 0, vec![region]));
        // An ARGB client that declares no opaque region.
        assert!(wants_backdrop(BlurMode::Glass, 1.0, region, 13, vec![]));
        // A partly opaque one, e.g. a transparent sidebar.
        assert!(wants_backdrop(
            BlurMode::Frost,
            1.0,
            region,
            13,
            vec![r(180, 50, 220, 200)]
        ));
    }

    #[test]
    fn an_opaque_glass_window_with_a_border_gets_a_bezel() {
        let rect = r(100, 50, 300, 200);
        let bezel = bezel_width(BlurMode::Glass, true, false, 6, 1.0);
        assert_eq!(bezel, Some(6));
        let got = window_backdrop(BlurMode::Glass, 1.0, rect, 9, vec![rect], 9, 6, bezel);
        // One request: the bordered rect, the outer radius, opaque inside.
        assert_eq!(got, Some((r(94, 44, 312, 212), 15, Some((6, true)))));
        // A translucent one keeps its glass inside the ring.
        let got = window_backdrop(BlurMode::Glass, 0.8, rect, 9, vec![rect], 9, 6, bezel);
        assert_eq!(got, Some((r(94, 44, 312, 212), 15, Some((6, false)))));
        // Square windows keep a square bezel; HiDPI scales the width.
        let got = window_backdrop(BlurMode::Glass, 1.0, rect, 0, vec![rect], 0, 6, bezel);
        assert_eq!(got.map(|g| g.1), Some(0));
        assert_eq!(bezel_width(BlurMode::Glass, true, false, 6, 1.5), Some(9));
    }

    /// The titlebar is glass over an opaque window with a bezel: its rect is in
    /// the region and the bezel reports how deep it reaches, so the ring-only
    /// backdrop is not ring-only under the bar.
    #[test]
    fn the_titlebar_stays_glass_inside_an_opaque_bezel() {
        let rect = r(100, 50, 300, 200);
        let (region, ..) = window_backdrop(BlurMode::Glass, 1.0, rect, 9, vec![rect], 9, 6, Some(6)).unwrap();
        let bar = r(100, 50, 300, 40);
        assert!(region.contains_rect(bar));
        assert_eq!(union_with_bar(region, bar), region, "no growth, no double blur");
        assert_eq!(bar_depth(region, bar), 46, "ring above the bar plus the bar");
        // A bar outside the region grows it to cover both.
        let apart = r(100, 20, 300, 40);
        assert_eq!(union_with_bar(rect, apart), r(100, 20, 300, 230));
    }

    /// A pop-open window carries its bar: the bar's rest rect scaled about the
    /// window's origin keeps its edges on the scaled frame's.
    #[test]
    fn the_titlebar_scales_with_its_window() {
        let origin = Point::from((250, 150));
        let by = Scale::from(0.5);
        let frame = r(100, 50, 300, 200);
        let bar = r(100, 50, 300, 40);
        let (f, b) = (
            anim::track::scale_about(frame, origin, by),
            anim::track::scale_about(bar, origin, by),
        );
        assert_eq!((b.loc, b.size.w), (f.loc, f.size.w));
        assert_eq!(b.size.h, 20);
    }

    #[test]
    fn no_bezel_where_the_border_stays_painted() {
        // Fullscreen, no border, no glass program, other modes.
        assert_eq!(bezel_width(BlurMode::Glass, true, true, 6, 1.0), None);
        assert_eq!(bezel_width(BlurMode::Glass, true, false, 0, 1.0), None);
        assert_eq!(bezel_width(BlurMode::Glass, false, false, 6, 1.0), None);
        for mode in [BlurMode::Off, BlurMode::Blur] {
            assert_eq!(bezel_width(mode, true, false, 6, 1.0), None);
        }
        assert_eq!(bezel_width(BlurMode::Frost, true, false, 6, 1.0), Some(6));
        // Without a bezel the window rect is unchanged, and opaque asks nothing.
        let rect = r(100, 50, 300, 200);
        assert_eq!(
            window_backdrop(BlurMode::Glass, 1.0, rect, 9, vec![rect], 9, 6, None),
            None
        );
        assert_eq!(
            window_backdrop(BlurMode::Frost, 0.8, rect, 9, vec![rect], 9, 6, None),
            Some((rect, 9, None))
        );
    }

    /// A stand-in toplevel: `Window` needs a live client, the cull does not.
    #[derive(Clone, PartialEq, Debug)]
    struct Fake(u32);
    impl smithay::utils::IsAlive for Fake {
        fn alive(&self) -> bool {
            true
        }
    }
    impl SpaceElement for Fake {
        fn bbox(&self) -> Rectangle<i32, Logical> {
            Rectangle::new((0, 0).into(), (300, 200).into())
        }
        fn is_in_input_region(&self, _: &Point<f64, Logical>) -> bool {
            true
        }
        fn set_activate(&self, _: bool) {}
        fn output_enter(&self, _: &Output, _: Rectangle<i32, Logical>) {}
        fn output_leave(&self, _: &Output) {}
    }

    fn virtual_output(name: &str) -> Output {
        use smithay::output::{Mode, PhysicalProperties, Scale, Subpixel};
        use smithay::utils::Transform;
        let mode = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        let output = Output::new(
            name.to_string(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "abyss".into(),
                model: "virtual".into(),
            },
        );
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            Some((0, 0).into()),
        );
        output
    }

    #[test]
    fn a_window_across_a_seam_is_drawn_on_both_outputs() {
        let a = virtual_output("A");
        let b = virtual_output("B");
        let mut space: Space<Fake> = Space::default();
        space.map_output(&a, (0, 0));
        space.map_output(&b, (1920, 300));
        let a_geo = space.output_geometry(&a).unwrap();
        let b_geo = space.output_geometry(&b).unwrap();
        let none = |_: &Fake| Point::from((0, 0));
        space.map_element(Fake(1), (2100, 400), false);
        space.map_element(Fake(2), (1820, 400), false);
        let ids = |geo| -> Vec<u32> { windows_on_output(&space, geo, none).iter().map(|w| w.0).collect() };
        // Wholly on B: only B has it.
        assert_eq!(ids(a_geo), vec![2]);
        assert_eq!(ids(b_geo), vec![1, 2]);
        // Fake 2 hangs 100 px into B's rectangle. It is drawn on both outputs,
        // and each output cuts it to its own rectangle, so nothing lands on the
        // wrong one.
        let overhang = space.element_geometry(&Fake(2)).unwrap();
        assert!(!a_geo.contains_rect(overhang) && a_geo.intersection(overhang).is_some());
        // An animation offset can carry a window onto this output.
        let slide = |_: &Fake| Point::from((-400, 0));
        assert_eq!(windows_on_output(&space, a_geo, slide).len(), 2);
    }

    #[test]
    fn blur_off_never_asks() {
        let region = r(100, 50, 300, 200);
        assert!(!wants_backdrop(BlurMode::Off, 0.5, region, 0, vec![]));
    }

    #[test]
    fn implicit_modifier_is_never_read_cross_device() {
        use smithay::backend::allocator::Modifier;
        // Imported fine by the other driver, still unreadable: the layout is private.
        assert!(cross_device_unreadable(Modifier::Invalid, true, || true));
        assert!(cross_device_unreadable(Modifier::Invalid, false, || true));
        // An explicit modifier the GPU lists, or an already-made texture, is fine.
        assert!(!cross_device_unreadable(Modifier::Linear, false, || true));
        assert!(!cross_device_unreadable(Modifier::Linear, true, || false));
        assert!(cross_device_unreadable(Modifier::Linear, false, || false));
    }
}
