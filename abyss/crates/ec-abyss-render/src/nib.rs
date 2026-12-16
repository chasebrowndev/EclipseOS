// SPDX-License-Identifier: AGPL-3.0-only
//! Pointer art, direction C "Nib" (COMP-02 §2), rasterised on the CPU.
//!
//! The shapes are the owner-approved set from the design sheet
//! (`ec-ui/src/cursor_art.rs`, direction C): vector paths on a 32-unit grid
//! whose origin is the hotspot (`+x` right, `+y` down). Legibility comes from
//! a thin crisp rim of the dark scheme's base ink; there is no light outline
//! and no halo. The fill is the shared accent, secondary facets are the accent
//! mixed toward the ink (a second tone, never a second hue), and the single
//! exception is the not-allowed bar, which takes the `danger` token.
//!
//! This module is pure: no smithay, no disk, no globals. [`render`] turns a
//! shape, a scale (device px per grid unit) and a fill colour into
//! premultiplied Argb8888 bytes with an integer hotspot. Callers cache the
//! result (see [`crate::cursor::Fallback`]), so nothing here runs per frame.
//!
//! The rasteriser is a deliberately small one: every layer is a polyline or
//! polygon with an optional round-capped stroke, and each pixel is resolved
//! from a 4x4 sample grid, topmost layer wins. That is all these paths need.

use ec_theme::{derive, DARK_SEEDS};

/// Nib's corner rounding, grid units: a same-colour stroke this wide turns
/// every tip and corner into a round of half the width.
const NIB: f32 = 0.9;
/// Rim thickness in grid units, with a floor in device px so it survives 1x.
const RIM_UNITS: f32 = 0.9;
const RIM_FLOOR_PX: f32 = 0.6;
/// Facet shade: the accent mixed this far toward the ink.
const DEEP_MIX: f32 = 0.34;
/// Samples per pixel edge.
const SS: usize = 4;

/// Device px per grid unit at output scale 1 (the sheet's "1x arrow = 12
/// logical px" with the arrow 20 units long).
pub const UNIT_PX_AT_1X: f32 = 0.6;

/// Every shape the pointer can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Default,
    Beam,
    Clickable,
    Grab,
    Grabbing,
    ResizeH,
    ResizeV,
    ResizeNwse,
    ResizeNesw,
    Busy,
    NotAllowed,
    Crosshair,
    Move,
}

impl Shape {
    pub const ALL: [Shape; 13] = [
        Shape::Default,
        Shape::Clickable,
        Shape::Beam,
        Shape::Grab,
        Shape::Grabbing,
        Shape::ResizeH,
        Shape::ResizeV,
        Shape::ResizeNwse,
        Shape::ResizeNesw,
        Shape::Busy,
        Shape::NotAllowed,
        Shape::Crosshair,
        Shape::Move,
    ];
}

/// A rendered pointer image.
#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Hotspot, device px from the top-left; always inside the image.
    pub hot: (u32, u32),
    /// Premultiplied Argb8888 little-endian bytes (B, G, R, A).
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Tone {
    Accent,
    Deep,
    Danger,
}

/// A source path in grid units.
struct Item {
    pts: Vec<(f32, f32)>,
    closed: bool,
    /// Interior is filled.
    fill: bool,
    /// Stroke width in grid units (0 = none).
    width: f32,
    tone: Tone,
}

fn poly(pts: &[(f32, f32)], closed: bool, tone: Tone, fill: bool, width: f32) -> Item {
    Item {
        pts: pts.to_vec(),
        closed,
        fill,
        width,
        tone,
    }
}
fn line(pts: &[(f32, f32)], tone: Tone, w: f32) -> Item {
    poly(pts, false, tone, false, w)
}
fn closed_line(pts: &[(f32, f32)], tone: Tone, w: f32) -> Item {
    poly(pts, true, tone, false, w)
}
fn facet(pts: &[(f32, f32)], tone: Tone) -> Item {
    poly(pts, true, tone, true, NIB)
}

/// An arc (radians, clockwise from `+x`) as a polyline; a full turn is closed.
fn arc(cx: f32, cy: f32, r: f32, a0: f32, a1: f32, tone: Tone, w: f32) -> Item {
    const N: usize = 72;
    let full = (a1 - a0).abs() >= std::f32::consts::TAU - 1e-3;
    let n = if full {
        N
    } else {
        (N as f32 * (a1 - a0).abs() / std::f32::consts::TAU).ceil() as usize + 1
    };
    let pts: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * (i as f32 / n as f32);
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .take(if full { n } else { n + 1 })
        .collect();
    Item {
        pts,
        closed: full,
        fill: false,
        width: w,
        tone,
    }
}

fn rot(p: (f32, f32), deg: f32) -> (f32, f32) {
    let (s, c) = deg.to_radians().sin_cos();
    (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
}

/// A chevron dart, tip at `pts[0]`, rotated by `deg` and nudged by `shift` so
/// the rounded point (not the vertex) sits on the hotspot.
fn dart(pts: [(f32, f32); 4], deg: f32, shift: (f32, f32), v: &mut Vec<Item>) {
    let q: Vec<(f32, f32)> = pts
        .iter()
        .map(|p| {
            let r = rot(*p, deg);
            (r.0 + shift.0, r.1 + shift.1)
        })
        .collect();
    v.push(facet(&[q[0], q[1], q[2]], Tone::Accent));
    v.push(facet(&[q[0], q[2], q[3]], Tone::Deep));
}

/// An outward-pointing dart on the `+x` axis.
fn head(tip: f32, wing: f32, half: f32, notch: f32) -> [(f32, f32); 4] {
    [(tip, 0.0), (wing, -half), (notch, 0.0), (wing, half)]
}

fn items(shape: Shape) -> Vec<Item> {
    use std::f32::consts::PI;
    let mut v = Vec::new();
    match shape {
        Shape::Default | Shape::Clickable => {
            let clickable = shape == Shape::Clickable;
            if clickable {
                let gc = 60.0_f32.to_radians();
                let h = 36.0_f32.to_radians();
                v.push(arc(0.0, 0.0, 9.5, gc + h, gc - h + 2.0 * PI, Tone::Accent, 2.0));
            }
            let (w, l) = if clickable { (6.2, 17.5) } else { (7.0, 20.0) };
            // After the -30 degree tilt the body axis is (0.5, 0.866); the
            // round of radius NIB/2 reaches that far past the vertex.
            let s = NIB * 0.5;
            dart(
                [(0.0, 0.0), (-w, l), (0.0, l * 0.74), (w, l)],
                -30.0,
                (s * 0.5, s * 0.866),
                &mut v,
            );
        }
        Shape::Beam => {
            v.push(line(&[(0.0, -9.5), (0.0, 9.5)], Tone::Accent, 2.0));
            v.push(line(&[(-4.2, -9.5), (4.2, -9.5)], Tone::Accent, 2.0));
            v.push(line(&[(-4.2, 9.5), (4.2, 9.5)], Tone::Accent, 2.0));
        }
        Shape::Grab | Shape::Grabbing => {
            let grabbing = shape == Shape::Grabbing;
            let (d, arm) = if grabbing { (5.4, 4.6) } else { (11.0, 6.0) };
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let pts = [
                    (sx * (d - arm), sy * d),
                    (sx * d, sy * d),
                    (sx * d, sy * (d - arm)),
                ];
                v.push(line(&pts, Tone::Accent, 2.4));
            }
            if grabbing {
                let k = 3.0;
                v.push(facet(&[(0.0, -k), (k, 0.0), (0.0, k), (-k, 0.0)], Tone::Accent));
            }
        }
        Shape::ResizeH | Shape::ResizeV | Shape::ResizeNwse | Shape::ResizeNesw => {
            let a = match shape {
                Shape::ResizeH => 0.0,
                Shape::ResizeV => 90.0,
                Shape::ResizeNwse => 45.0,
                _ => 135.0,
            };
            let shaft = [rot((-9.0, 0.0), a), rot((9.0, 0.0), a)];
            v.push(line(&shaft, Tone::Accent, 2.0));
            for sgn in [-1.0_f32, 1.0] {
                dart(
                    head(sgn * 13.5, sgn * 8.2, 4.4, sgn * 10.0),
                    a,
                    (0.0, 0.0),
                    &mut v,
                );
            }
        }
        Shape::Busy => {
            for k in 0..4 {
                let l = if k % 2 == 0 { 12.0 } else { 8.5 };
                let a = k as f32 * PI * 0.5;
                let tip = (l * a.cos(), l * a.sin());
                let side = |da: f32| (3.6 * (a + da).cos(), 3.6 * (a + da).sin());
                let (s1, s2) = (side(-PI * 0.25), side(PI * 0.25));
                v.push(facet(&[tip, s1, (0.0, 0.0)], Tone::Accent));
                v.push(facet(&[tip, (0.0, 0.0), s2], Tone::Deep));
            }
        }
        Shape::NotAllowed => {
            v.push(closed_line(
                &[(0.0, -10.5), (10.5, 0.0), (0.0, 10.5), (-10.5, 0.0)],
                Tone::Accent,
                2.4,
            ));
            v.push(line(&[(-5.4, 0.0), (5.4, 0.0)], Tone::Danger, 2.4));
        }
        Shape::Crosshair => {
            for k in 0..4 {
                let a = k as f32 * 90.0;
                v.push(line(
                    &[rot((4.0, 0.0), a), rot((11.0, 0.0), a)],
                    Tone::Accent,
                    2.2,
                ));
            }
            let c = arc(0.0, 0.0, 1.4, 0.0, 2.0 * PI, Tone::Accent, 0.0);
            v.push(Item { fill: true, ..c });
        }
        Shape::Move => {
            for k in 0..4 {
                dart(head(13.5, 7.6, 4.6, 9.8), k as f32 * 90.0, (0.0, 0.0), &mut v);
            }
        }
    }
    v
}

/// Colours, straight sRGB `0..=1`.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub accent: [f32; 3],
    pub deep: [f32; 3],
    pub ink: [f32; 3],
    pub danger: [f32; 3],
}

impl Look {
    /// From the (legibility-floored) accent fill as `0xRRGGBB`.
    pub fn from_fill(rgb: u32) -> Look {
        let ch = |s: u32| ((rgb >> s) & 0xff) as f32 / 255.0;
        let accent = [ch(16), ch(8), ch(0)];
        let rgb3 = |c: ec_theme::Rgba| [c.r(), c.g(), c.b()];
        let ink = rgb3(DARK_SEEDS.base);
        let deep = [0, 1, 2].map(|i| accent[i] + (ink[i] - accent[i]) * DEEP_MIX);
        Look {
            accent,
            deep,
            ink,
            danger: rgb3(derive(&DARK_SEEDS).danger),
        }
    }

    fn tone(&self, t: Tone) -> [f32; 3] {
        match t {
            Tone::Accent => self.accent,
            Tone::Deep => self.deep,
            Tone::Danger => self.danger,
        }
    }
}

/// One painted layer in device px.
struct Layer {
    pts: Vec<(f32, f32)>,
    closed: bool,
    fill: bool,
    half: f32,
    color: [f32; 3],
    bbox: (f32, f32, f32, f32),
}

impl Layer {
    fn new(pts: Vec<(f32, f32)>, closed: bool, fill: bool, half: f32, color: [f32; 3]) -> Layer {
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in &pts {
            b = (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1));
        }
        let b = (b.0 - half, b.1 - half, b.2 + half, b.3 + half);
        Layer {
            pts,
            closed,
            fill,
            half,
            color,
            bbox: b,
        }
    }

    fn covers(&self, x: f32, y: f32) -> bool {
        let b = self.bbox;
        if x < b.0 || x > b.2 || y < b.1 || y > b.3 {
            return false;
        }
        if self.fill && inside(&self.pts, x, y) {
            return true;
        }
        if self.half <= 0.0 {
            return false;
        }
        let lim = self.half * self.half;
        let n = self.pts.len();
        let segs = if self.closed { n } else { n.saturating_sub(1) };
        if n == 1 {
            return dist2(self.pts[0], self.pts[0], (x, y)) <= lim;
        }
        (0..segs).any(|i| dist2(self.pts[i], self.pts[(i + 1) % n], (x, y)) <= lim)
    }
}

/// Even-odd point in polygon.
fn inside(pts: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut c = false;
    let n = pts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
        j = i;
    }
    c
}

/// Squared distance from `p` to segment `a`-`b`.
fn dist2(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (qx, qy) = (a.0 + dx * t - p.0, a.1 + dy * t - p.1);
    qx * qx + qy * qy
}

/// The rim width in device px for `s` px per grid unit.
pub fn rim_px(s: f32) -> f32 {
    (RIM_UNITS * s).max(RIM_FLOOR_PX)
}

/// Render `shape` at `s` device px per grid unit with the given colours. The
/// hotspot is the grid origin: the dart tip for the arrow, the centre for
/// every other shape.
pub fn render_with(shape: Shape, s: f32, look: &Look) -> Image {
    let rim = rim_px(s);
    let src = items(shape);
    let scaled = |it: &Item| -> Vec<(f32, f32)> { it.pts.iter().map(|p| (p.0 * s, p.1 * s)).collect() };
    let mut layers: Vec<Layer> = Vec::with_capacity(src.len() * 2);
    // Rims first (all of them), then every fill on top, in source order.
    for it in &src {
        let half = it.width * s * 0.5 + rim;
        layers.push(Layer::new(scaled(it), it.closed, it.fill, half, look.ink));
    }
    for it in &src {
        layers.push(Layer::new(
            scaled(it),
            it.closed,
            it.fill,
            it.width * s * 0.5,
            look.tone(it.tone),
        ));
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for l in &layers {
        x0 = x0.min(l.bbox.0);
        y0 = y0.min(l.bbox.1);
        x1 = x1.max(l.bbox.2);
        y1 = y1.max(l.bbox.3);
    }
    let ox = x0.floor() as i32 - 1;
    let oy = y0.floor() as i32 - 1;
    let w = (x1.ceil() as i32 + 1 - ox).max(1) as usize;
    let h = (y1.ceil() as i32 + 1 - oy).max(1) as usize;
    let mut bgra = vec![0u8; w * h * 4];
    let inv = 1.0 / (SS * SS) as f32;
    for py in 0..h {
        for px in 0..w {
            let mut acc = [0.0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = ox as f32 + px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = oy as f32 + py as f32 + (sy as f32 + 0.5) / SS as f32;
                    if let Some(l) = layers.iter().rev().find(|l| l.covers(x, y)) {
                        acc[0] += l.color[0];
                        acc[1] += l.color[1];
                        acc[2] += l.color[2];
                        acc[3] += 1.0;
                    }
                }
            }
            let o = (py * w + px) * 4;
            let b = |v: f32| (v * inv * 255.0).round().clamp(0.0, 255.0) as u8;
            bgra[o] = b(acc[2]);
            bgra[o + 1] = b(acc[1]);
            bgra[o + 2] = b(acc[0]);
            bgra[o + 3] = b(acc[3]);
        }
    }
    Image {
        width: w as u32,
        height: h as u32,
        hot: ((-ox) as u32, (-oy) as u32),
        bgra,
    }
}

/// [`render_with`] for a fill colour `0xRRGGBB`.
pub fn render(shape: Shape, s: f32, fill_rgb: u32) -> Image {
    render_with(shape, s, &Look::from_fill(fill_rgb))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(img: &Image, x: u32, y: u32) -> u8 {
        img.bgra[((y * img.width + x) * 4 + 3) as usize]
    }

    #[test]
    fn every_shape_renders_inside_the_cursor_plane_at_common_scales() {
        for scale in [1.0_f32, 1.898_438, 3.0] {
            for shape in Shape::ALL {
                let img = render(shape, UNIT_PX_AT_1X * scale, 0xf2c33c);
                assert_eq!(img.bgra.len(), (img.width * img.height * 4) as usize);
                assert!(
                    img.width <= 64 && img.height <= 64,
                    "{shape:?}@{scale}: {}x{}",
                    img.width,
                    img.height
                );
                assert!(img.hot.0 < img.width && img.hot.1 < img.height);
                assert!(img.bgra.chunks(4).any(|p| p[3] > 0), "{shape:?}@{scale} is blank");
            }
        }
    }

    #[test]
    fn the_arrow_hotspot_is_on_the_visible_tip() {
        for scale in [1.0_f32, 1.898_438, 3.0] {
            let img = render(Shape::Default, UNIT_PX_AT_1X * scale, 0xf2c33c);
            assert!(alpha(&img, img.hot.0, img.hot.1) > 0, "scale {scale}");
            // Nothing is drawn up-left of the tip beyond the rim.
            let reach = rim_px(UNIT_PX_AT_1X * scale).ceil() as u32 + 1;
            assert!(img.hot.0 <= reach + 1 && img.hot.1 <= reach + 1);
            // The tip pixel is rim ink or fill, never transparent; the first
            // fully opaque pixel along the body axis is the accent.
            let (hx, hy) = img.hot;
            let u = UNIT_PX_AT_1X * scale;
            let probe = (hx + (4.0 * u) as u32, hy + (6.9 * u) as u32);
            assert_eq!(alpha(&img, probe.0, probe.1), 255);
        }
    }

    #[test]
    fn centred_shapes_have_their_hotspot_at_the_centre() {
        for shape in [
            Shape::Beam,
            Shape::Crosshair,
            Shape::Move,
            Shape::ResizeH,
            Shape::Busy,
        ] {
            let img = render(shape, 1.14, 0xf2c33c);
            let (cx, cy) = (img.width as i32 / 2, img.height as i32 / 2);
            assert!(
                (img.hot.0 as i32 - cx).abs() <= 1 && (img.hot.1 as i32 - cy).abs() <= 1,
                "{shape:?}"
            );
        }
    }

    #[test]
    fn the_rim_survives_a_light_accent_and_a_light_accent_is_not_changed() {
        for scale in [1.0_f32, 1.898_438, 3.0] {
            let img = render(Shape::Default, UNIT_PX_AT_1X * scale, 0xffffff);
            let ink = Look::from_fill(0xffffff).ink;
            let want = [
                (ink[2] * 255.0).round() as u8,
                (ink[1] * 255.0).round() as u8,
                (ink[0] * 255.0).round() as u8,
            ];
            let rim_px_count = img
                .bgra
                .chunks(4)
                .filter(|p| {
                    p[3] > 0 && p[3] < 255 && p[..3].iter().all(|c| *c <= 0x40)
                        || p[3] == 255 && p[..3] == want
                })
                .count();
            assert!(rim_px_count > 0, "no dark rim at scale {scale}");
            // And white fill is still there.
            assert!(img
                .bgra
                .chunks(4)
                .any(|p| p[3] == 255 && p[..3] == [255, 255, 255]));
        }
    }

    #[test]
    fn the_second_facet_is_the_accent_mixed_toward_the_ink() {
        let look = Look::from_fill(0xf2c33c);
        for i in 0..3 {
            let (a, k) = (look.accent[i], look.ink[i]);
            assert!((look.deep[i] - (a + (k - a) * 0.34)).abs() < 1e-6);
        }
        let img = render(Shape::Default, 3.0, 0xf2c33c);
        let mut tones = std::collections::HashSet::new();
        for p in img.bgra.chunks(4).filter(|p| p[3] == 255) {
            tones.insert([p[0], p[1], p[2]]);
        }
        assert!(tones.len() >= 3, "ink, accent and deep: {tones:?}");
    }

    #[test]
    fn a_different_accent_changes_the_pixels() {
        let a = render(Shape::Clickable, 1.14, 0xf2c33c);
        let b = render(Shape::Clickable, 1.14, 0x4da3ff);
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_ne!(a.bgra, b.bgra);
    }

    #[test]
    fn not_allowed_carries_a_danger_bar() {
        let img = render(Shape::NotAllowed, 3.0, 0xf2c33c);
        let d = Look::from_fill(0).danger;
        let want = [
            (d[2] * 255.0).round() as u8,
            (d[1] * 255.0).round() as u8,
            (d[0] * 255.0).round() as u8,
        ];
        let (hx, hy) = img.hot;
        let o = ((hy * img.width + hx) * 4) as usize;
        assert_eq!(&img.bgra[o..o + 3], &want);
    }
}
