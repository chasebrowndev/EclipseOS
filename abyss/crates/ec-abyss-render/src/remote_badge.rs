// SPDX-License-Identifier: AGPL-3.0-only
//! The remote-shell indicator (ADR 0134): a small glass pill with a `>_` prompt, drawn by the
//! compositor while the remote-shell lease is running or a phone is attached.
//!
//! Two looks, so the owner can tell "a shell could be opened right now" from "someone is in it":
//! - [`Mode::Unlocked`]: the theme's base fill, an accent rim and an accent prompt;
//! - [`Mode::Attached`]: an accent fill and a base-coloured prompt.
//!
//! Crisp rim, brighter fill: no glow, no halo. The accent is opaque always, so no window's own
//! glass can hide it. Like the capture eye, this is state-free: the pill is a pure function of
//! its mode and colours ([`pixel`]), so it is tested without a GPU, and the textures are cached
//! by the caller in [`BadgeTextures`].

use ec_theme::Palette;
use smithay::backend::renderer::element::texture::{TextureBuffer, TextureRenderElement};
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::{ContextId, Renderer};
use smithay::utils::{Logical, Point, Size};

use crate::text::Rgba;
use crate::AbyssRenderElement;

/// The texture box in logical pixels. The pill is one pixel inside it on every side so the
/// antialiased edge is never clipped.
pub const W: i32 = 34;
pub const H: i32 = 20;
/// Distance from the output's edge.
pub const MARGIN: f64 = 12.0;
/// The rim's width.
const RIM: f32 = 1.25;
/// The prompt's stroke width.
const STROKE: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A lease is running and nobody is attached.
    Unlocked,
    /// A remote view is attached.
    Attached,
}

/// The two colours the pill uses, straight RGBA, both opaque.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colours {
    pub accent: Rgba,
    pub base: Rgba,
}

impl Colours {
    /// The accent is the configured colour with alpha forced to 1; the base is the theme's
    /// base colour flattened opaque, so a translucent theme cannot fade the pill.
    pub fn from_palette(p: &Palette, accent: Rgba) -> Colours {
        let b = p.base.0;
        Colours {
            accent: [accent[0], accent[1], accent[2], 1.0],
            base: [b[0], b[1], b[2], 1.0],
        }
    }
}

/// Where the pill's top-left goes, output-local logical: the top-right corner when the bar is
/// at the bottom, the bottom-right when it is at the top, so it never sits on the bar or on the
/// session-lock pills (top right) the trusted UI draws.
pub fn anchor(output: Size<f64, Logical>, bar_at_bottom: bool) -> Point<f64, Logical> {
    let x = output.w - MARGIN - f64::from(W);
    let y = if bar_at_bottom {
        MARGIN
    } else {
        output.h - MARGIN - f64::from(H)
    };
    Point::from((x, y))
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// Distance from `p` to the segment `a`-`b`.
fn seg(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let len2 = abx * abx + aby * aby;
    let t = if len2 == 0.0 {
        0.0
    } else {
        clamp01(((p.0 - a.0) * abx + (p.1 - a.1) * aby) / len2)
    };
    let (qx, qy) = (a.0 + t * abx, a.1 + t * aby);
    ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
}

/// Coverage of a shape whose signed distance at the pixel centre is `sd` (negative inside).
fn cover(sd: f32) -> f32 {
    clamp01(0.5 - sd)
}

/// Premultiplied-over: `top` (straight colour, coverage `a`) onto `dst` (premultiplied).
fn over(dst: [f32; 4], c: Rgba, a: f32) -> [f32; 4] {
    let k = 1.0 - a;
    [
        c[0] * a + dst[0] * k,
        c[1] * a + dst[1] * k,
        c[2] * a + dst[2] * k,
        a + dst[3] * k,
    ]
}

/// One pixel of the pill, premultiplied RGBA, at `(x, y)` in a box scaled by `bs`.
pub fn pixel(x: i32, y: i32, bs: i32, mode: Mode, c: Colours) -> [f32; 4] {
    let s = bs as f32;
    let p = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
    let (cx, cy) = (W as f32 / 2.0, H as f32 / 2.0);
    let r = H as f32 / 2.0 - 1.0;
    let hw = W as f32 / 2.0 - 1.0;
    // The pill: a capsule, the segment between the two cap centres grown by `r`.
    let sd = seg(p, (cx - (hw - r), cy), (cx + (hw - r), cy)) - r;
    let (fill, rim, glyph) = match mode {
        Mode::Unlocked => (c.base, c.accent, c.accent),
        Mode::Attached => (c.accent, c.accent, c.base),
    };
    let mut px = over([0.0; 4], fill, cover(sd));
    // The rim is its own band just inside the edge, so it never doubles the edge coverage.
    px = over(px, rim, cover((sd + RIM / 2.0).abs() - RIM / 2.0).min(cover(sd)));
    // The prompt: a chevron and an underscore.
    let half = STROKE / 2.0;
    let chev = seg(p, (12.0, 6.5), (17.0, 10.0)).min(seg(p, (17.0, 10.0), (12.0, 13.5)));
    let under = seg(p, (19.5, 14.0), (24.5, 14.0));
    px = over(px, glyph, cover(chev.min(under) - half) * cover(sd + 1.0));
    px
}

fn raster(bs: i32, mode: Mode, c: Colours) -> crate::text::Raster {
    let (w, h) = (W * bs, H * bs);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            for v in pixel(x, y, bs, mode, c) {
                px.push((clamp01(v) * 255.0).round() as u8);
            }
        }
    }
    crate::text::Raster { w, h, px }
}

struct Entry {
    ctx: ContextId<GlesTexture>,
    bs: i32,
    colours: Colours,
    unlocked: TextureBuffer<GlesTexture>,
    attached: TextureBuffer<GlesTexture>,
}

/// The pill's textures, cached per renderer and raster scale and rebuilt only when a colour
/// changes.
#[derive(Default)]
pub struct BadgeTextures {
    entries: Vec<Entry>,
}

fn build(renderer: &mut GlesRenderer, bs: i32, c: Colours) -> Option<Entry> {
    let up =
        |renderer: &mut GlesRenderer, m| crate::annotation::upload(renderer, &raster(bs, m, c), bs as usize);
    Some(Entry {
        ctx: renderer.context_id(),
        bs,
        colours: c,
        unlocked: up(renderer, Mode::Unlocked)?,
        attached: up(renderer, Mode::Attached)?,
    })
}

/// Push the pill at `top_left` (output-local logical). `scale` is the output's fractional
/// scale. Nothing but the push allocates, and only on a cache miss.
pub fn elements(
    textures: &mut BadgeTextures,
    renderer: &mut GlesRenderer,
    top_left: Point<f64, Logical>,
    scale: f64,
    colours: Colours,
    mode: Mode,
    out: &mut Vec<AbyssRenderElement>,
) {
    let bs = (scale.ceil() as i32).max(1);
    let ctx = renderer.context_id();
    let at = textures.entries.iter().position(|e| e.bs == bs && e.ctx == ctx);
    let at = match at {
        Some(i) if textures.entries[i].colours == colours => i,
        found => {
            let Some(entry) = build(renderer, bs, colours) else {
                return;
            };
            match found {
                Some(i) => {
                    textures.entries[i] = entry;
                    i
                }
                None => {
                    textures.entries.push(entry);
                    textures.entries.len() - 1
                }
            }
        }
    };
    let e = &textures.entries[at];
    let buf = match mode {
        Mode::Unlocked => &e.unlocked,
        Mode::Attached => &e.attached,
    };
    out.push(AbyssRenderElement::Texture(
        TextureRenderElement::from_texture_buffer(
            top_left.to_physical(scale),
            buf,
            None,
            None,
            None,
            Kind::Unspecified,
        ),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: Colours = Colours {
        accent: [1.0, 0.69, 0.18, 1.0],
        base: [0.05, 0.05, 0.08, 1.0],
    };

    fn at(x: f32, y: f32, mode: Mode) -> [f32; 4] {
        pixel((x * 2.0) as i32, (y * 2.0) as i32, 2, mode, C)
    }

    #[test]
    fn the_corners_of_the_box_are_clear() {
        for mode in [Mode::Unlocked, Mode::Attached] {
            for (x, y) in [(0.0, 0.0), (33.0, 0.0), (0.0, 19.0), (33.0, 19.0)] {
                assert_eq!(at(x, y, mode)[3], 0.0, "{mode:?} {x},{y}");
            }
        }
    }

    #[test]
    fn unlocked_is_a_base_fill_with_an_accent_rim_and_prompt() {
        // The middle of the pill, off the prompt: the base colour, opaque.
        let mid = at(28.0, 6.0, Mode::Unlocked);
        assert_eq!(mid[3], 1.0);
        assert!((mid[0] - C.base[0]).abs() < 1e-3);
        // The rim, at the top edge: the accent.
        let rim = at(17.0, 1.6, Mode::Unlocked);
        assert!(rim[3] > 0.9 && rim[0] > 0.7, "{rim:?}");
        // The prompt's underscore: the accent.
        let under = at(22.0, 14.0, Mode::Unlocked);
        assert!(under[0] > 0.7 && under[3] == 1.0, "{under:?}");
    }

    #[test]
    fn attached_is_filled_with_the_accent_and_a_base_prompt() {
        let mid = at(28.0, 6.0, Mode::Attached);
        assert_eq!(mid[3], 1.0);
        assert!((mid[0] - C.accent[0]).abs() < 1e-3 && (mid[1] - C.accent[1]).abs() < 1e-3);
        let under = at(22.0, 14.0, Mode::Attached);
        assert!(under[0] < 0.3, "the prompt reads dark on the accent: {under:?}");
    }

    #[test]
    fn the_two_modes_differ_where_it_matters() {
        let (a, b) = (at(28.0, 6.0, Mode::Unlocked), at(28.0, 6.0, Mode::Attached));
        assert_ne!(a, b, "unlocked and attached must be told apart at a glance");
    }

    #[test]
    fn every_pixel_is_opaque_inside_and_never_translucent_at_the_core() {
        // No glow: alpha is 0 outside, 1 inside, and only the antialiased edge between.
        let mut partial = 0;
        for y in 0..H * 2 {
            for x in 0..W * 2 {
                let a = pixel(x, y, 2, Mode::Attached, C)[3];
                assert!((0.0..=1.0).contains(&a));
                if a > 0.0 && a < 1.0 {
                    partial += 1;
                }
            }
        }
        assert!(partial < (W * 2 * H * 2) as usize / 5, "{partial} edge pixels");
    }

    #[test]
    fn it_sits_in_the_corner_away_from_the_bar() {
        let out = Size::<f64, Logical>::from((1920.0, 1080.0));
        let top_bar = anchor(out, false);
        assert!(
            top_bar.y > 1000.0 && top_bar.x > 1800.0,
            "bottom right: {top_bar:?}"
        );
        let bottom_bar = anchor(out, true);
        assert!(
            bottom_bar.y < 20.0 && bottom_bar.x > 1800.0,
            "top right: {bottom_bar:?}"
        );
    }
}
