// SPDX-License-Identifier: AGPL-3.0-only
//! Pointer rendering (COMP-02 §2). A client that sets its own cursor surface
//! gets that surface drawn at its hotspot; everything else — named shapes from
//! `wp_cursor_shape_v1`, and clients that never set one — gets the built-in
//! arrow below. An xcursor theme ([`crate::cursor_theme`]) may replace the named
//! shapes, but it is decoded once at startup and handed in through
//! [`Fallback::with_theme`], so the render path never reads the disk; any shape
//! the theme lacks, and every shape when there is no theme, is the built-in
//! arrow, so the pointer is drawable whatever the theme directory holds. The
//! arrow's fill is the shared accent (see [`set_accent`]) with a legibility floor.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::GlesRenderer,
        },
    },
    desktop::utils::{output_update, send_frames_surface_tree},
    input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::compositor::with_states,
};

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
    sync::Arc,
    time::Duration,
};

use ec_theme::Rgba;

use crate::{
    cursor_anim::Pose,
    cursor_theme::Theme,
    nib::{self, Shape},
    AbyssRenderElement,
};

/// The shared accent (`0xRRGGBB`) the arrow is filled with; defaults to the
/// built-in gold. Process-global because this crate is state-free: the
/// compositor sets it when the effective accent changes and [`Fallback`]
/// rebuilds its buffer when it sees a different value.
static ACCENT: AtomicU32 = AtomicU32::new(ec_style_tokens::accent::FILL);

/// The pointer's current accent (`0xRRGGBB`), as last set.
pub fn accent() -> u32 {
    ACCENT.load(Ordering::Relaxed)
}

/// Set the pointer's accent (`0xRRGGBB`). Cheap; call on every theme refresh.
pub fn set_accent(rgb: u32) {
    ACCENT.store(rgb & 0x00ff_ffff, Ordering::Relaxed);
}

/// Minimum WCAG relative luminance of the fill, so the arrow stays visible
/// on any accent (the black outline already covers light fills).
const MIN_FILL_LUMINANCE: f32 = 0.2;

/// The fill for `accent`: the accent itself, mixed toward white in sRGB just
/// far enough to reach [`MIN_FILL_LUMINANCE`] when it is darker than that.
/// Returns Argb8888 little-endian bytes (B, G, R, A).
pub(crate) fn fill_for(accent: u32) -> [u8; 4] {
    let ch = |shift: u32| ((accent >> shift) & 0xff) as f32 / 255.0;
    let base = Rgba::new(ch(16), ch(8), ch(0), 1.0);
    let mut out = base;
    for step in 0..=20 {
        let t = step as f32 / 20.0;
        out = Rgba::new(
            base.r() + (1.0 - base.r()) * t,
            base.g() + (1.0 - base.g()) * t,
            base.b() + (1.0 - base.b()) * t,
            1.0,
        );
        if out.luminance() >= MIN_FILL_LUMINANCE {
            break;
        }
    }
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [b(out.b()), b(out.g()), b(out.r()), 255]
}

/// The largest cursor plane any KMS driver exposes is at least this big; a
/// shape must fit or `DrmCompositor` composites it instead of scanning it out.
/// Holds for every shape up to output scale 3 (see the tests).
#[cfg(test)]
const MIN_CURSOR_PLANE: u32 = 64;

/// A pointer image ready to be drawn pixel for pixel on one output scale.
struct Sprite {
    buffer: MemoryRenderBuffer,
    /// The element size that scales back to exactly the buffer's pixels.
    size: Size<i32, Logical>,
    /// The whole padded buffer. Smithay otherwise takes the source to be
    /// `size`, which crops the image and stretches what is left.
    src: Rectangle<f64, Logical>,
}

/// The logical size along one axis for an image `px` device pixels long, and
/// the device pixels smithay draws that size as (`round(logical * scale)`),
/// never fewer than `px`.
fn fit(px: i32, scale: f64) -> (i32, i32) {
    let logical = (f64::from(px) / scale).ceil() as i32;
    (logical, (f64::from(logical) * scale).round() as i32)
}

impl Sprite {
    /// `bgra` is `width * height` device pixels. It is padded right and below
    /// with transparency to the size smithay will draw, so nothing is
    /// resampled and the hotspot does not move.
    fn new(bgra: &[u8], (width, height): (i32, i32), scale: f64) -> Self {
        let ((lw, pw), (lh, ph)) = (fit(width, scale), fit(height, scale));
        let mut padded = vec![0; pw as usize * ph as usize * 4];
        for (src, dst) in bgra
            .chunks_exact(width as usize * 4)
            .zip(padded.chunks_exact_mut(pw as usize * 4))
        {
            dst[..src.len()].copy_from_slice(src);
        }
        Self {
            buffer: MemoryRenderBuffer::from_slice(
                &padded,
                Fourcc::Argb8888,
                (pw, ph),
                1,
                Transform::Normal,
                None,
            ),
            size: (lw, lh).into(),
            src: Rectangle::from_size((f64::from(pw), f64::from(ph)).into()),
        }
    }

    /// The element with `hot` (device px) on `location`.
    fn element(
        &self,
        renderer: &mut GlesRenderer,
        location: Point<f64, Logical>,
        hot: Point<i32, Physical>,
        scale: Scale<f64>,
    ) -> Vec<AbyssRenderElement> {
        let tip: Point<i32, Physical> = location.to_physical_precise_round(scale);
        match MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            tip.to_f64() - hot.to_f64(),
            &self.buffer,
            None,
            Some(self.src),
            Some(self.size),
            Kind::Cursor,
        ) {
            Ok(element) => vec![AbyssRenderElement::Memory(element)],
            Err(err) => {
                tracing::error!(?err, "uploading the cursor");
                Vec::new()
            }
        }
    }
}

/// An uploaded pointer image and its hotspot.
type Raster = (Sprite, Point<i32, Physical>);

/// The built-in Nib shapes, rasterised once per `(shape, scale, accent, pose)`
/// and kept. They are memory buffers rather than textures on purpose: smithay only
/// scans an element out on a plane when it has underlying storage (COMP-02 §5),
/// and a texture element has none, so the pointer would always be composited.
/// A new accent drops the whole cache (new ids, so the renderer re-uploads and
/// the cursor plane updates); an unchanged one reuses buffers with no
/// allocation.
#[derive(Default)]
pub struct Fallback {
    accent: Option<u32>,
    /// `XCURSOR_SIZE` (logical px, 24 when unset): the built-ins scale by
    /// `base / 24`, the same factor an X client or a theme applies.
    base: Option<u32>,
    shapes: HashMap<(Shape, u32, Pose), Raster>,
    themed: Themed,
}

/// The decoded xcursor theme and its uploaded images, keyed by shape, the
/// nominal size picked and the scale, so each image is built once.
#[derive(Default)]
struct Themed {
    theme: Option<Arc<Theme>>,
    sprites: HashMap<(CursorIcon, u32, u32), Sprite>,
}

impl std::fmt::Debug for Fallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fallback").finish_non_exhaustive()
    }
}

/// Which built-in shape draws `icon`. Anything without a glyph of its own
/// (help, context menu, copy, alias, zoom ...) is the default arrow: the shape
/// is advisory and a plain pointer is better than none.
pub fn shape_for(icon: CursorIcon) -> Shape {
    use CursorIcon as I;
    if let Some(axis) = resize_axis(icon) {
        return match axis {
            Axis::Ew => Shape::ResizeH,
            Axis::Ns => Shape::ResizeV,
            Axis::Nesw => Shape::ResizeNesw,
            Axis::Nwse => Shape::ResizeNwse,
        };
    }
    match icon {
        I::Pointer => Shape::Clickable,
        I::Text | I::VerticalText => Shape::Beam,
        I::Grab => Shape::Grab,
        I::Grabbing => Shape::Grabbing,
        I::Crosshair | I::Cell => Shape::Crosshair,
        I::Move | I::AllScroll => Shape::Move,
        I::Wait | I::Progress => Shape::Busy,
        I::NotAllowed | I::NoDrop => Shape::NotAllowed,
        _ => Shape::Default,
    }
}

impl Fallback {
    /// A fallback that draws named shapes from `theme` where it has them.
    pub fn with_theme(theme: Arc<Theme>) -> Self {
        Self {
            base: Some(theme.base_size()),
            themed: Themed {
                theme: (!theme.is_empty()).then_some(theme),
                sprites: HashMap::new(),
            },
            ..Self::default()
        }
    }

    /// A fallback over the theme the backend installed, or the built-in shapes
    /// alone when none was. Screen capture uses this so a copy that asks for the
    /// cursor shows the same pointer as the screen.
    pub fn with_shared_theme() -> Self {
        crate::cursor_theme::shared().map_or_else(Self::default, Self::with_theme)
    }

    /// The themed image and hotspot (device px) for `icon` at `scale`, or
    /// `None` when there is no theme or it lacks the shape.
    fn themed(&mut self, icon: CursorIcon, scale: f64) -> Option<(&Sprite, Point<i32, Physical>)> {
        let Themed { theme, sprites } = &mut self.themed;
        let frame = theme.as_ref()?.frame(icon, scale)?;
        let sprite = sprites
            .entry((icon, frame.size, scale_key(scale)))
            .or_insert_with(|| Sprite::new(&frame.bgra, (frame.width, frame.height), scale));
        Some((&*sprite, Point::from(frame.hot)))
    }

    /// Device px per grid unit at output `scale`: the xcursor nominal size
    /// `XCURSOR_SIZE * scale` (rounded, as an X client asks for it), drawn at
    /// `nib::unit_px_for_nominal`. The generated xcursor theme and the X root
    /// cursor draw that same nominal size the same way, so every path is pixel
    /// for pixel the same pointer.
    fn unit_px(&self, scale: f64) -> f32 {
        let base = self.base.unwrap_or(nib::NOMINAL_1X);
        nib::unit_px_for_nominal(nib::nominal_for_scale(base, scale as f32))
    }

    /// Whether a theme image, not the built-in art, draws `icon` at `scale`.
    /// Theme images do not animate.
    pub fn is_themed(&self, icon: CursorIcon, scale: f64) -> bool {
        self.themed
            .theme
            .as_ref()
            .is_some_and(|t| t.frame(icon, scale).is_some())
    }

    /// The built-in buffer and hotspot (device px) for `shape` in `pose` at
    /// output `scale` in the current accent. Rasterised on first use only. The
    /// hotspot returned includes the pose's shake, so subtracting it from the
    /// pointer position moves the image and nothing else.
    fn builtin(&mut self, shape: Shape, scale: f64, pose: Pose) -> (&Sprite, Point<i32, Physical>) {
        let accent = ACCENT.load(Ordering::Relaxed);
        if self.accent != Some(accent) {
            self.shapes.clear();
            self.accent = Some(accent);
        }
        let key = (shape, scale_key(scale), pose.raster());
        let px_per_unit = self.unit_px(scale);
        let (sprite, hot) = self.shapes.entry(key).or_insert_with(|| {
            let img = nib::render_posed(shape, px_per_unit, fill_rgb(fill_for(accent)), pose.raster());
            let sprite = Sprite::new(&img.bgra, (img.width as i32, img.height as i32), scale);
            (sprite, Point::from((img.hot.0 as i32, img.hot.1 as i32)))
        });
        let shake = (f32::from(pose.shake) * px_per_unit).round() as i32;
        (&*sprite, Point::from((hot.x - shake, hot.y)))
    }
}

/// Scales are quantised to 1/256 for cache keys; fractional scales are
/// multiples of 1/120 so this never merges two real ones.
fn scale_key(scale: f64) -> u32 {
    (scale * 256.0).round() as u32
}

/// The legibility-floored fill for `accent` as `0xRRGGBB`.
pub fn fill_rgb_for(accent: u32) -> u32 {
    fill_rgb(fill_for(accent))
}

fn fill_rgb(fill: [u8; 4]) -> u32 {
    u32::from(fill[2]) << 16 | u32::from(fill[1]) << 8 | u32::from(fill[0])
}

/// Which double arrow a resize shape is drawn as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Ns = 0,
    Ew = 1,
    Nesw = 2,
    Nwse = 3,
}

/// The glyph axis of a resize cursor, `None` for any other shape.
pub fn resize_axis(icon: CursorIcon) -> Option<Axis> {
    use CursorIcon as I;
    match icon {
        I::NResize | I::SResize | I::NsResize | I::RowResize => Some(Axis::Ns),
        I::EResize | I::WResize | I::EwResize | I::ColResize => Some(Axis::Ew),
        I::NeResize | I::SwResize | I::NeswResize => Some(Axis::Nesw),
        I::NwResize | I::SeResize | I::NwseResize => Some(Axis::Nwse),
        _ => None,
    }
}

/// A client cursor surface smaller than this (device px, either side) on a
/// scaled output is the X server's built-in core bitmap, 10x16 and never
/// scaled by Xwayland, not an image a toolkit sized for the output.
const TINY_CLIENT_CURSOR: f64 = 24.0;

/// Is `surface` the X server's unscaled core cursor on a scaled output? Only
/// there: at scale 1 that bitmap is the right size, and a Wayland client sizes
/// its own cursor for the output. It is drawn as the built-in arrow instead.
fn is_tiny_client_cursor(surface: &WlSurface, scale: Scale<f64>) -> bool {
    if scale.x < 1.25 {
        return false;
    }
    smithay::backend::renderer::utils::with_renderer_surface_state(surface, |s| s.surface_size())
        .flatten()
        .is_some_and(|size| {
            let (w, h) = (f64::from(size.w) * scale.x, f64::from(size.h) * scale.y);
            w.max(h) < TINY_CLIENT_CURSOR
        })
}

/// Send the client's cursor surface what a drawn surface is owed on `output`:
/// `wl_surface.enter` / `leave` for it and its subsurfaces and, while the
/// pointer is `on_output`, the frame callbacks. A cursor surface is in neither
/// the space nor the layer map, so without this a client animating its pointer
/// with `wl_surface.frame` stops after one image.
pub fn send_frames(surface: &WlSurface, output: &Output, on_output: bool, time: Duration) {
    // Any overlap will do: a cursor belongs to the output its pointer is on.
    let everywhere = Rectangle::new((i32::MIN / 2, i32::MIN / 2).into(), (i32::MAX, i32::MAX).into());
    output_update(output, on_output.then_some(everywhere), surface);
    if on_output {
        send_frames_surface_tree(surface, output, time, Some(Duration::ZERO), |_, _| {
            Some(output.clone())
        });
    }
}

/// Elements for the resting pointer at `location` (output-local, logical).
/// Empty when the cursor is hidden.
pub fn elements(
    renderer: &mut GlesRenderer,
    status: &CursorImageStatus,
    fallback: &mut Fallback,
    location: Point<f64, smithay::utils::Logical>,
    scale: Scale<f64>,
) -> Vec<AbyssRenderElement> {
    elements_posed(renderer, status, fallback, location, scale, Pose::REST)
}

/// [`elements`] in one frame of the pointer's motion. Only the built-in shapes
/// move; a client surface and a theme image are drawn as they are.
pub fn elements_posed(
    renderer: &mut GlesRenderer,
    status: &CursorImageStatus,
    fallback: &mut Fallback,
    location: Point<f64, smithay::utils::Logical>,
    scale: Scale<f64>,
    pose: Pose,
) -> Vec<AbyssRenderElement> {
    let default;
    let status = match status {
        CursorImageStatus::Surface(surface) if is_tiny_client_cursor(surface, scale) => {
            default = CursorImageStatus::default_named();
            &default
        }
        other => other,
    };
    match status {
        CursorImageStatus::Hidden => Vec::new(),
        CursorImageStatus::Surface(surface) => {
            // The hotspot is the point inside the surface that tracks the
            // pointer, so the surface is drawn back by that much.
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<CursorImageSurfaceData>()
                    .map(|d| d.lock().unwrap().hotspot)
                    .unwrap_or_default()
            });
            let pos: Point<i32, Physical> = (location - hotspot.to_f64()).to_physical_precise_round(scale);
            smithay::backend::renderer::element::surface::render_elements_from_surface_tree(
                renderer,
                surface,
                pos,
                scale,
                1.0,
                Kind::Cursor,
            )
            .into_iter()
            .map(AbyssRenderElement::Surface)
            .collect()
        }
        // A themed shape is drawn first (its hotspot on the pointer). Without
        // one, the resize shapes (a window edge or corner under `mode "de"`)
        // get a double arrow centred on the pointer and every other named
        // shape gets the arrow; the shape is advisory and a wrong-looking pointer is
        // better than no pointer at all.
        CursorImageStatus::Named(icon) => {
            if let Some((sprite, hot)) = fallback.themed(*icon, scale.x) {
                return sprite.element(renderer, location, hot, scale);
            }
            let (sprite, hot) = fallback.builtin(shape_for(*icon), scale.x, pose);
            sprite.element(renderer, location, hot, scale)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ACCENT` is process-global and one test mutates it: every test that
    /// reads it through `Fallback::builtin` holds this, or a concurrent change
    /// drops the cache mid-test and its buffer pointers stop being comparable.
    static ACCENT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn accent_lock() -> std::sync::MutexGuard<'static, ()> {
        ACCENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn alpha_at(img: &nib::Image, x: u32, y: u32) -> u8 {
        img.bgra[((y * img.width + x) * 4 + 3) as usize]
    }

    #[test]
    fn resize_shapes_map_to_their_axis_and_others_do_not() {
        assert_eq!(resize_axis(CursorIcon::NResize), Some(Axis::Ns));
        assert_eq!(resize_axis(CursorIcon::SResize), Some(Axis::Ns));
        assert_eq!(resize_axis(CursorIcon::WResize), Some(Axis::Ew));
        assert_eq!(resize_axis(CursorIcon::NwResize), Some(Axis::Nwse));
        assert_eq!(resize_axis(CursorIcon::SeResize), Some(Axis::Nwse));
        assert_eq!(resize_axis(CursorIcon::NeResize), Some(Axis::Nesw));
        assert_eq!(resize_axis(CursorIcon::SwResize), Some(Axis::Nesw));
        assert_eq!(resize_axis(CursorIcon::Default), None);
        assert_eq!(resize_axis(CursorIcon::Text), None);
    }

    #[test]
    fn cursor_icons_map_to_their_shapes() {
        use CursorIcon as I;
        let cases = [
            (I::Default, Shape::Default),
            (I::Pointer, Shape::Clickable),
            (I::Text, Shape::Beam),
            (I::VerticalText, Shape::Beam),
            (I::Grab, Shape::Grab),
            (I::Grabbing, Shape::Grabbing),
            (I::Crosshair, Shape::Crosshair),
            (I::Move, Shape::Move),
            (I::AllScroll, Shape::Move),
            (I::Wait, Shape::Busy),
            (I::Progress, Shape::Busy),
            (I::NotAllowed, Shape::NotAllowed),
            (I::NoDrop, Shape::NotAllowed),
            (I::EResize, Shape::ResizeH),
            (I::ColResize, Shape::ResizeH),
            (I::NsResize, Shape::ResizeV),
            (I::NwResize, Shape::ResizeNwse),
            (I::SeResize, Shape::ResizeNwse),
            (I::NeResize, Shape::ResizeNesw),
            (I::NeswResize, Shape::ResizeNesw),
            // No glyph of their own: the default arrow.
            (I::Help, Shape::Default),
            (I::ContextMenu, Shape::Default),
            (I::Copy, Shape::Default),
            (I::ZoomIn, Shape::Default),
        ];
        for (icon, shape) in cases {
            assert_eq!(shape_for(icon), shape, "{icon:?}");
        }
    }

    #[test]
    fn every_builtin_shape_fits_a_cursor_plane_at_common_scales() {
        let _g = accent_lock();
        let mut fallback = Fallback::default();
        for scale in [1.0, 1.898_438, 3.0] {
            for shape in Shape::ALL {
                let img = nib::render(shape, nib::UNIT_PX_AT_1X * scale as f32, 0xf2c33c);
                assert!(img.width <= MIN_CURSOR_PLANE && img.height <= MIN_CURSOR_PLANE);
                assert!(img.bgra.iter().any(|b| *b != 0));
                let (_, hot) = fallback.builtin(shape, scale, Pose::REST);
                assert!(
                    hot.x >= 0 && hot.y >= 0 && (hot.x as u32) < img.width && (hot.y as u32) < img.height
                );
            }
        }
    }

    #[test]
    fn the_arrow_hotspot_is_a_visible_pixel_of_the_tip() {
        for scale in [1.0_f32, 1.898_438, 3.0] {
            let img = nib::render(Shape::Default, nib::UNIT_PX_AT_1X * scale, 0xf2c33c);
            assert!(alpha_at(&img, img.hot.0, img.hot.1) > 0, "scale {scale}");
        }
    }

    #[test]
    fn fallback_builds_once_and_reuses_the_buffer() {
        let _g = accent_lock();
        let mut fallback = Fallback::default();
        let first: *const Sprite = fallback.builtin(Shape::Default, 1.5, Pose::REST).0;
        let second: *const Sprite = fallback.builtin(Shape::Default, 1.5, Pose::REST).0;
        assert!(
            std::ptr::eq(first, second),
            "one buffer, so the texture upload is cached"
        );
        let other: *const Sprite = fallback.builtin(Shape::Default, 2.0, Pose::REST).0;
        assert!(!std::ptr::eq(first, other), "a new scale is its own buffer");
    }

    #[test]
    fn the_builtin_pointer_scales_with_xcursor_size_like_a_theme_does() {
        use crate::cursor_theme::{Env, Theme};
        let size = |base: Option<&str>| {
            let env = Env {
                size: base.map(Into::into),
                ..Env::default()
            };
            Fallback::with_theme(Arc::new(Theme::load(&env))).unit_px(2.0)
        };
        let (plain, same, big) = (size(None), size(Some("24")), size(Some("48")));
        assert_eq!(plain, same);
        assert_eq!(plain, nib::unit_px_for_nominal(48));
        assert!((big - 2.0 * plain).abs() < 1e-4, "{big} vs {plain}");
        // And with no theme at all the built-ins are at 24.
        assert_eq!(Fallback::default().unit_px(2.0), plain);
    }

    /// The pointer is drawn 1:1: the element's size scales to exactly the
    /// buffer, which is the raster plus less than one logical px of padding.
    #[test]
    fn an_image_is_drawn_at_its_own_device_pixel_size() {
        for scale in [1.0, 1.25, 1.5, 1.666_666, 1.898_438, 2.0, 3.0] {
            for px in 1..=128 {
                let (logical, drawn) = fit(px, scale);
                assert_eq!(drawn, (f64::from(logical) * scale).round() as i32);
                assert!(drawn >= px, "{px} at {scale}: {drawn}");
                assert!(f64::from(drawn - px) < scale + 1.0, "{px} at {scale}: {drawn}");
                if scale == 1.0 {
                    assert_eq!((logical, drawn), (px, px));
                }
            }
        }
    }

    #[test]
    fn fill_is_bgra_ordered_and_default_gold_is_unchanged() {
        assert_eq!(fill_for(0xf2c33c), [0x3c, 0xc3, 0xf2, 255]);
        assert_eq!(fill_rgb(fill_for(0xf2c33c)), 0xf2c33c);
    }

    #[test]
    fn dark_accents_are_lifted_and_light_ones_untouched() {
        let lum = |f: [u8; 4]| Rgba::rgb(u32::from_be_bytes([0, f[2], f[1], f[0]])).luminance();
        for a in [0x000000, 0x101010, 0x0a0a30] {
            let f = fill_for(a);
            assert!(lum(f) >= MIN_FILL_LUMINANCE, "{a:06x} -> {f:?}");
            assert_eq!(f[3], 255);
        }
        assert_eq!(fill_for(0xffffff), [255, 255, 255, 255]);
        for a in [0xf2c33c, 0x4da3ff, 0xff5c8a, 0x3ddc84] {
            let f = fill_for(a);
            assert_eq!(
                f,
                [(a & 0xff) as u8, ((a >> 8) & 0xff) as u8, (a >> 16) as u8, 255]
            );
        }
    }

    #[test]
    fn a_dark_accent_still_draws_a_lifted_fill() {
        let lifted = fill_for(0x000000);
        let img = nib::render(Shape::Default, 1.8, fill_rgb(lifted));
        assert!(img.bgra.chunks(4).any(|p| p[3] == 255 && p[..3] == lifted[..3]));
    }

    #[test]
    fn fallback_rebuilds_only_when_the_accent_changes() {
        // ACCENT is process-global: keep every mutation in this one test.
        let _g = accent_lock();
        set_accent(0x4da3ff);
        let mut fallback = Fallback::default();
        let first: *const Sprite = fallback.builtin(Shape::Default, 1.0, Pose::REST).0;
        assert_eq!(fallback.accent, Some(0x4da3ff));
        let again: *const Sprite = fallback.builtin(Shape::Default, 1.0, Pose::REST).0;
        assert!(std::ptr::eq(first, again), "unchanged accent reuses the buffer");
        fallback.builtin(Shape::Beam, 1.0, Pose::REST);
        assert_eq!(fallback.shapes.len(), 2);
        set_accent(0xff5c8a);
        fallback.builtin(Shape::Default, 1.0, Pose::REST);
        assert_eq!(fallback.accent, Some(0xff5c8a), "a new accent rebuilds");
        assert_eq!(fallback.shapes.len(), 1, "the stale accent's buffers are dropped");
        set_accent(0xf2c33c);
    }

    #[test]
    fn posed_frames_are_cached_and_the_shake_only_moves_the_image() {
        let _g = accent_lock();
        let mut fallback = Fallback::default();
        let pose = Pose {
            press: 100,
            ..Pose::REST
        };
        let first: *const Sprite = fallback.builtin(Shape::Default, 2.0, pose).0;
        let again: *const Sprite = fallback.builtin(Shape::Default, 2.0, pose).0;
        assert!(std::ptr::eq(first, again));
        assert_eq!(fallback.shapes.len(), 1);

        let (buf, hot) = fallback.builtin(Shape::NotAllowed, 2.0, Pose::REST);
        let (rest, rest_hot): (*const Sprite, _) = (buf, hot);
        let shaken = Pose {
            shake: -3,
            ..Pose::REST
        };
        let (buf, hot) = fallback.builtin(Shape::NotAllowed, 2.0, shaken);
        assert!(std::ptr::eq(rest, buf), "one raster for every shake offset");
        // -3 grid units at 1.2 px each, to the left.
        assert_eq!((hot.x, hot.y), (rest_hot.x + 4, rest_hot.y));
    }
}
