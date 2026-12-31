// SPDX-License-Identifier: AGPL-3.0-only
//! Pointer art, direction C "Nib" (COMP-02 §2), rasterised on the CPU.
//!
//! Every shape is a handful of sharp polygons whose vertices sit on the device
//! pixel grid: hard corners, pointed tips, no rounded joins or caps and no
//! strokes (a bar is a rectangle). Legibility comes from a rim of exactly one
//! device pixel in the dark scheme's base ink; there is no light outline and no
//! halo. The fill is the shared accent, secondary facets are the accent mixed
//! toward the ink (a second tone, never a second hue), and the not-allowed
//! pointer takes the `danger` token instead.
//!
//! The family reads as one pen nib:
//!
//! * **Default**: the closed point.
//! * **Clickable**: the same nib with its tip opened a little, a slit between
//!   two tines. Same size and hotspot, no ring, no hand.
//! * **Grab**: the nib fully split apart, the tines separated.
//! * **Grabbing**: the tines closed to touch at the tip.
//! * **NotAllowed**: the opened nib in the `danger` fill.
//! * **Beam, Resize\*, Move, Busy, Crosshair**: the same sharp vocabulary
//!   (rectangles, 45 degree arrowheads, needle-point wedges, kites).
//!
//! This module is pure: no smithay, no disk, no globals. [`render`] turns a
//! shape, a scale (device px per grid unit) and a fill colour into
//! premultiplied Argb8888 bytes with an integer hotspot. Callers cache the
//! result (see [`crate::cursor::Fallback`]), so nothing here runs per frame.
//! [`render_posed`] draws the in-between frames of the pointer's motion
//! ([`crate::cursor_anim`]); at [`Pose::REST`] it is [`render`].
//!
//! # How it stays sharp
//!
//! * **The geometry is built in device pixels.** Every metric is rounded to
//!   whole pixels first, then the polygons are assembled from those integers,
//!   so a bar's edges fall on pixel boundaries and a 45 degree edge is an
//!   exact one-pixel staircase (arrowheads, the diagonal shafts, the badge-less
//!   facets). A bar's width is whole pixels and its centre is anchored by the
//!   parity of that width.
//! * **A tight ramp only where an edge cannot align.** Coverage is the signed
//!   distance of the pixel centre to the polygon through a half-pixel ramp,
//!   biased so a centre lying exactly on an edge counts as inside. Axis-aligned
//!   and 45 degree edges therefore come out fully on or fully off; the arrow's
//!   tilted edges and the needle wedges get one soft pixel.
//! * **A rim of one pixel.** The rim is the 3x3 dilation of the union of the
//!   fills, so it is one pixel everywhere, with square corners.
//! * **Linear-light blending** where fill meets rim and between the two facet
//!   tones, so the accent does not turn muddy brown against the dark ink.
//!
//! # Size
//!
//! Every shape is drawn at `s = unit_px(scale)` device px per grid unit, and
//! the generated xcursor theme (`xcursor_gen`) draws nominal size `n` at
//! `unit_px_for_nominal(n)`. The compositor quantises its own scale to the same
//! nominal size ([`nominal_for_scale`]), so it and an X client that asks for
//! `24 * scale` get identical pixels.

use ec_theme::{derive, DARK_SEEDS};

use crate::cursor_anim::{Pose, SPIN_STEPS, SQUISH};

/// Rim thickness in device px, at every scale.
pub const RIM_PX: f32 = 1.0;
/// Facet shade: the accent mixed this far toward the ink.
const DEEP_MIX: f32 = 0.34;
/// The one bar weight, grid units, rounded to whole device px.
const STROKE: f32 = 2.2;

/// Device px per grid unit at output scale 1 (the sheet's "1x arrow = 12
/// logical px" with the arrow 20 units long).
pub const UNIT_PX_AT_1X: f32 = 0.6;
/// The xcursor nominal size that is the compositor's 1x size.
pub const NOMINAL_1X: u32 = 24;

/// Device px per grid unit at output scale `scale`.
pub fn unit_px(scale: f32) -> f32 {
    UNIT_PX_AT_1X * scale
}

/// Device px per grid unit for xcursor nominal size `n`: the size a client
/// asking for `n` is meant to get, which is what the compositor draws at
/// `scale = n / NOMINAL_1X`.
pub fn unit_px_for_nominal(n: u32) -> f32 {
    unit_px(n as f32 / NOMINAL_1X as f32)
}

/// The xcursor nominal size for a pointer of logical size `base` (24 by
/// default) at output `scale`: `base * scale`, rounded. The compositor draws
/// its own pointer at [`unit_px_for_nominal`] of this, so it is pixel for pixel
/// the frame an X client gets for the same request.
pub fn nominal_for_scale(base: u32, scale: f32) -> u32 {
    (base as f32 * scale).round().max(1.0) as u32
}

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

type P = (f32, f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tone {
    Accent,
    Deep,
    Danger,
}

/// A filled polygon in device px, origin at the hotspot's pixel corner.
struct Item {
    pts: Vec<P>,
    tone: Tone,
    /// Two facets: the line through `.0` along the unit vector `.1`; the side
    /// facing up-left takes the tone, the other the deeper tone.
    split: Option<(P, P)>,
}

fn solid(pts: &[P], tone: Tone) -> Item {
    Item {
        pts: pts.to_vec(),
        tone,
        split: None,
    }
}

/// A polygon lit from the upper left: split along `a -> b`.
fn lit(pts: &[P], a: P, b: P, tone: Tone) -> Item {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = (dx * dx + dy * dy).sqrt().max(1e-6);
    let mut dir = (dx / l, dy / l);
    // The side where `dir.0 * (y - a.1) - dir.1 * (x - a.0)` is positive has
    // its normal along `(-dir.1, dir.0)`; keep that pointing up-left.
    if dir.1 - dir.0 < -1e-4 {
        dir = (-dir.0, -dir.1);
    }
    Item {
        pts: pts.to_vec(),
        tone,
        split: Some((a, dir)),
    }
}

fn rect(x0: f32, y0: f32, x1: f32, y1: f32, tone: Tone) -> Item {
    solid(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)], tone)
}

fn add(p: P, q: P) -> P {
    (p.0 + q.0, p.1 + q.1)
}

fn rot90(p: P, quarter_turns: u32) -> P {
    (0..quarter_turns).fold(p, |p, _| (-p.1, p.0))
}

/// Device px width of a bar at `s`.
fn stroke_px(s: f32) -> f32 {
    (STROKE * s).round().max(1.0)
}

/// Where the grid origin lands inside its pixel: a bar of odd width is centred
/// on a pixel, an even one on a pixel edge, so its edges are on pixel
/// boundaries either way.
fn anchor(s: f32) -> f32 {
    if stroke_px(s) as i32 % 2 == 1 {
        0.5
    } else {
        0.0
    }
}

/// The nib's four fixed points in device px: the tip on the centre of its hot
/// pixel, the two wings and the back notch snapped to pixel corners. The
/// body is the owner-approved dart (14 wide, 20 long, notch at 74%) tilted
/// 30 degrees. Every state that has the nib shares these.
struct Nib {
    tip: P,
    left: P,
    notch: P,
    right: P,
    /// Unit vector from the tip along the body axis.
    axis: P,
    /// Unit vector across it (towards the right wing).
    perp: P,
}

fn nib(s: f32) -> Nib {
    let tilt = |p: P| {
        let (sn, c) = (-30.0_f32).to_radians().sin_cos();
        (p.0 * c - p.1 * sn, p.0 * sn + p.1 * c)
    };
    let snap = |p: P| {
        let q = tilt(p);
        ((q.0 * s + 0.5).round(), (q.1 * s + 0.5).round())
    };
    Nib {
        tip: (0.5, 0.5),
        left: snap((-7.0, 20.0)),
        notch: snap((0.0, 14.8)),
        right: snap((7.0, 20.0)),
        axis: (0.5, 0.866_025_4),
        perp: (0.866_025_4, -0.5),
    }
}

fn snap_px(p: P) -> P {
    (p.0.round(), p.1.round())
}

fn along(a: P, d: P, k: f32) -> P {
    (a.0 + d.0 * k, a.1 + d.1 * k)
}

/// The pen nib in one of its states.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pen {
    Closed,
    Opened,
    Apart,
    Touching,
}

fn pen(s: f32, state: Pen, tone: Tone) -> Vec<Item> {
    let n = nib(s);
    match state {
        Pen::Closed => vec![closed_nib(&n, tone)],
        Pen::Opened => {
            let pts = opened_points(&n, s);
            vec![lit(&pts, n.tip, along(n.tip, n.axis, 10.0), tone)]
        }
        Pen::Apart | Pen::Touching => {
            let [a, b] = tine_points(&n, s, state == Pen::Apart);
            tines(&a, &b, tone)
        }
    }
}

fn closed_nib(n: &Nib, tone: Tone) -> Item {
    lit(
        &[n.tip, n.left, n.notch, n.right],
        n.tip,
        along(n.tip, n.axis, 10.0),
        tone,
    )
}

/// Tip split into two tines a pixel or so apart, slit along the axis.
fn opened_points(n: &Nib, s: f32) -> [P; 6] {
    let g = (1.2 * s).max(1.5);
    let tl = snap_px(along(n.tip, n.perp, -g));
    let tr = snap_px(along(n.tip, n.perp, g));
    let slit = snap_px(along(n.tip, n.axis, (8.5 * s).round()));
    [tl, n.left, n.notch, n.right, tr, slit]
}

/// The left and right tines, split apart or touching at the tip.
fn tine_points(n: &Nib, s: f32, apart: bool) -> [[P; 3]; 2] {
    let (tip_gap, back_gap) = if apart {
        ((2.2 * s).round().max(2.0), (0.6 * s).round().max(1.0))
    } else {
        (0.0, (1.7 * s).round().max(2.0))
    };
    let tl = snap_px(along(n.tip, n.perp, -tip_gap));
    let tr = snap_px(along(n.tip, n.perp, tip_gap));
    let nl = snap_px(along(n.notch, n.perp, -back_gap));
    let nr = snap_px(along(n.notch, n.perp, back_gap));
    let (tl, tr) = if apart { (tl, tr) } else { (n.tip, n.tip) };
    [[tl, n.left, nl], [tr, nr, n.right]]
}

fn tines(left: &[P], right: &[P], tone: Tone) -> Vec<Item> {
    let shade = if tone == Tone::Danger {
        Tone::Danger
    } else {
        Tone::Deep
    };
    vec![solid(left, tone), solid(right, shade)]
}

fn mix(a: P, b: P, t: f32) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The nib with its tip `open` of the way from closed to opened, `0 < open < 1`.
fn opening(s: f32, open: f32) -> Vec<Item> {
    let n = nib(s);
    let to = opened_points(&n, s);
    let from = [n.tip, n.left, n.notch, n.right, n.tip, n.tip];
    let pts: [P; 6] = std::array::from_fn(|i| mix(from[i], to[i], open));
    vec![lit(&pts, n.tip, along(n.tip, n.axis, 10.0), Tone::Accent)]
}

/// The split nib `shut` of the way from apart to touching, `0 < shut < 1`.
fn closing(s: f32, shut: f32) -> Vec<Item> {
    let n = nib(s);
    let (from, to) = (tine_points(&n, s, true), tine_points(&n, s, false));
    let [a, b]: [[P; 3]; 2] =
        std::array::from_fn(|k| std::array::from_fn(|i| mix(from[k][i], to[k][i], shut)));
    tines(&a, &b, Tone::Accent)
}

/// A right-pointing arrowhead on the `+x` axis: tip at `(t, 0)`, back edge at
/// `t - m`, both flanks exactly 45 degrees.
fn head(t: f32, m: f32) -> [P; 4] {
    [(t, 0.0), (t - m, -m), (t - m, 0.0), (t - m, m)]
}

fn turned(pts: [P; 4], quarter_turns: u32, shift: f32) -> Item {
    let q = pts.map(|p| {
        let r = rot90(p, quarter_turns);
        (r.0 + shift, r.1 + shift)
    });
    lit(&q, q[0], q[2], Tone::Accent)
}

/// Shaft and two heads along the `+x` axis, turned `quarter_turns`.
fn double_arrow(s: f32, quarter_turns: u32, v: &mut Vec<Item>) {
    let w = stroke_px(s);
    let h = w / 2.0;
    let a = anchor(s);
    let t = (13.5 * s).round();
    let m = (3.8 * s).round() + h;
    let r = t - m + 1.0;
    let shaft = [(-r, -h), (r, -h), (r, h), (-r, h)].map(|p| add(rot90(p, quarter_turns), (a, a)));
    v.push(solid(&shaft, Tone::Accent));
    for sgn in [1.0_f32, -1.0] {
        let hd = head(sgn * t, sgn * m);
        v.push(turned(hd, quarter_turns, a));
    }
}

/// A diagonal double arrow, `mirror` flipping NW-SE to NE-SW.
fn diagonal_arrow(s: f32, mirror: bool, v: &mut Vec<Item>) {
    let d = (9.5 * s).round();
    let l = 2.0 * (3.4 * s).round().max(1.0);
    let t = 2.0 * ((stroke_px(s) * 0.707).round().max(1.0));
    let b = 2.0 * d - l + 2.0;
    let flip = |p: P| if mirror { (-p.0, p.1) } else { p };
    // The band |x - y| <= t/2, cut square at x + y = +-b.
    let corner = |a: f32, b: f32| ((a + b) / 2.0, (b - a) / 2.0);
    let band = [
        corner(-t / 2.0, -b),
        corner(t / 2.0, -b),
        corner(t / 2.0, b),
        corner(-t / 2.0, b),
    ];
    v.push(solid(&band.map(flip), Tone::Accent));
    for sgn in [1.0_f32, -1.0] {
        let tip = (sgn * d, sgn * d);
        let a = (sgn * (d - l), sgn * d);
        let c = (sgn * d, sgn * (d - l));
        let mid = (sgn * (d - l / 2.0), sgn * (d - l / 2.0));
        let pts = [tip, a, mid, c].map(flip);
        v.push(lit(&pts, pts[0], pts[2], Tone::Accent));
    }
}

fn items(shape: Shape, s: f32, pose: Pose) -> Vec<Item> {
    let mut v = Vec::new();
    let w = stroke_px(s);
    let h = w / 2.0;
    let a = anchor(s);
    // How far back towards the partner shape, `0..=1`.
    let back = f32::from(pose.tween.min(100)) / 100.0;
    let between = back > 0.0 && back < 1.0;
    match shape {
        Shape::Default if between => v = opening(s, back),
        Shape::Clickable if between => v = opening(s, 1.0 - back),
        Shape::Grab if between => v = closing(s, back),
        Shape::Grabbing if between => v = closing(s, 1.0 - back),
        Shape::Default if back > 0.0 => v = pen(s, Pen::Opened, Tone::Accent),
        Shape::Default => v = pen(s, Pen::Closed, Tone::Accent),
        Shape::Clickable if back > 0.0 => v = pen(s, Pen::Closed, Tone::Accent),
        Shape::Clickable => v = pen(s, Pen::Opened, Tone::Accent),
        Shape::Grab if back > 0.0 => v = pen(s, Pen::Touching, Tone::Accent),
        Shape::Grab => v = pen(s, Pen::Apart, Tone::Accent),
        Shape::Grabbing if back > 0.0 => v = pen(s, Pen::Apart, Tone::Accent),
        Shape::Grabbing => v = pen(s, Pen::Touching, Tone::Accent),
        Shape::NotAllowed => v = pen(s, Pen::Opened, Tone::Danger),
        Shape::Beam => {
            let y = (9.5 * s).round() + h;
            let x = (4.2 * s).round() + h;
            v.push(rect(-h + a, -y + a, h + a, y + a, Tone::Accent));
            v.push(rect(-x + a, -y + a, x + a, -y + w + a, Tone::Accent));
            v.push(rect(-x + a, y - w + a, x + a, y + a, Tone::Accent));
        }
        Shape::ResizeH => double_arrow(s, 0, &mut v),
        Shape::ResizeV => double_arrow(s, 1, &mut v),
        Shape::ResizeNwse => diagonal_arrow(s, false, &mut v),
        Shape::ResizeNesw => diagonal_arrow(s, true, &mut v),
        Shape::Move => {
            double_arrow(s, 0, &mut v);
            double_arrow(s, 1, &mut v);
        }
        Shape::Busy => {
            let b = (2.6 * s).round().max(1.0);
            for k in 0..4u32 {
                let l = if k % 2 == 0 {
                    (12.0 * s).round()
                } else {
                    (8.5 * s).round()
                };
                let turn = f32::from(pose.spin % SPIN_STEPS) / f32::from(SPIN_STEPS);
                let pts = [(l, 0.0), (b, -b), (0.0, 0.0), (b, b)]
                    .map(|p| add(rotate(rot90(p, k), turn * std::f32::consts::PI), (a, a)));
                v.push(lit(&pts, pts[0], pts[2], Tone::Accent));
            }
        }
        Shape::Crosshair => {
            // Four needle-point wedges, points meeting on the centre, wide
            // end outward.
            let r = (11.0 * s).round() + h;
            for k in 0..4u32 {
                let pts = [(0.0, 0.0), (r, -h), (r, h)].map(|p| add(rot90(p, k), (a, a)));
                v.push(solid(&pts, Tone::Accent));
            }
        }
    }
    if pose.press != 0 {
        squish(
            &mut v,
            origin(shape, s),
            1.0 - SQUISH * f32::from(pose.press) / 100.0,
        );
    }
    v
}

fn rotate(p: P, angle: f32) -> P {
    if angle == 0.0 {
        return p;
    }
    let (sn, c) = angle.sin_cos();
    (p.0 * c - p.1 * sn, p.0 * sn + p.1 * c)
}

/// The point of the art that stays put under the hot pixel.
fn origin(shape: Shape, s: f32) -> P {
    match shape {
        Shape::Default | Shape::Clickable | Shape::Grab | Shape::Grabbing | Shape::NotAllowed => (0.5, 0.5),
        Shape::ResizeNwse | Shape::ResizeNesw => (0.0, 0.0),
        _ => (anchor(s), anchor(s)),
    }
}

/// Scale the whole glyph by `k` about `o`.
fn squish(items: &mut [Item], o: P, k: f32) {
    let f = |p: P| (o.0 + (p.0 - o.0) * k, o.1 + (p.1 - o.1) * k);
    for item in items {
        for p in &mut item.pts {
            *p = f(*p);
        }
        if let Some((a, _)) = &mut item.split {
            *a = f(*a);
        }
    }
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
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn lin3(c: [f32; 3]) -> [f32; 3] {
    c.map(to_linear)
}

/// Even-odd point in polygon.
fn inside(pts: &[P], x: f32, y: f32) -> bool {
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
fn dist2(a: P, b: P, p: P) -> f32 {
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

/// Half a pixel of ramp, and the bias that makes a pixel centre lying exactly
/// on an edge (every 45 degree edge through pixel corners does) count as
/// inside, so such an edge is a clean staircase rather than a half-covered
/// diagonal.
const RAMP: f32 = 0.5;
const BIAS: f32 = 0.25;

/// Coverage `0..=1` of the pixel centred on `(x, y)` by polygon `pts`.
fn coverage(pts: &[P], bbox: (f32, f32, f32, f32), x: f32, y: f32) -> f32 {
    if x < bbox.0 - 1.0 || x > bbox.2 + 1.0 || y < bbox.1 - 1.0 || y > bbox.3 + 1.0 {
        return 0.0;
    }
    let n = pts.len();
    let d = (0..n)
        .map(|i| dist2(pts[i], pts[(i + 1) % n], (x, y)))
        .fold(f32::MAX, f32::min)
        .sqrt();
    let sd = if inside(pts, x, y) { -d } else { d };
    (0.5 - (sd - BIAS) / RAMP).clamp(0.0, 1.0)
}

/// The colour of `item` at `(x, y)`, linear light.
fn colour(item: &Item, x: f32, y: f32, look: &Look) -> [f32; 3] {
    let (light, shade) = match item.tone {
        Tone::Accent => (look.accent, look.deep),
        Tone::Deep => (look.deep, look.deep),
        Tone::Danger => {
            let d = look.danger;
            (d, [0, 1, 2].map(|i| d[i] + (look.ink[i] - d[i]) * DEEP_MIX))
        }
    };
    let (light, shade) = (lin3(light), lin3(shade));
    match item.split {
        None => light,
        Some((a, dir)) => {
            let sd = dir.0 * (y - a.1) - dir.1 * (x - a.0);
            let w = (0.5 + (sd + BIAS) / RAMP).clamp(0.0, 1.0);
            [0, 1, 2].map(|i| shade[i] + (light[i] - shade[i]) * w)
        }
    }
}

/// Render `shape` at `s` device px per grid unit with the given colours. The
/// hotspot is the pixel holding the grid origin: the nib's tip for the arrow
/// family, the centre for every other shape.
pub fn render_with(shape: Shape, s: f32, look: &Look) -> Image {
    rasterise(&items(shape, s, Pose::REST), look)
}

/// [`render`] for one frame of the pointer's motion. The hotspot stays on the
/// same point of the art in every pose; `pose.shake` is the caller's to apply.
pub fn render_posed(shape: Shape, s: f32, fill_rgb: u32, pose: Pose) -> Image {
    let look = Look::from_fill(fill_rgb);
    rasterise(&items(shape, s, pose), &look)
}

fn rasterise(src: &[Item], look: &Look) -> Image {
    let ink = lin3(look.ink);
    let boxes: Vec<(f32, f32, f32, f32)> = src
        .iter()
        .map(|it| {
            it.pts
                .iter()
                .fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| {
                    (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
                })
        })
        .collect();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for b in &boxes {
        x0 = x0.min(b.0);
        y0 = y0.min(b.1);
        x1 = x1.max(b.2);
        y1 = y1.max(b.3);
    }
    let ox = x0.floor() as i32 - 2;
    let oy = y0.floor() as i32 - 2;
    let w = (x1.ceil() as i32 + 2 - ox).max(1) as usize;
    let h = (y1.ceil() as i32 + 2 - oy).max(1) as usize;

    // Per-item coverage, then the union and its 3x3 dilation (the rim).
    let covs: Vec<Vec<f32>> = src
        .iter()
        .zip(&boxes)
        .map(|(it, b)| {
            let mut c = vec![0.0f32; w * h];
            for py in 0..h {
                for px in 0..w {
                    c[py * w + px] = coverage(
                        &it.pts,
                        *b,
                        (ox + px as i32) as f32 + 0.5,
                        (oy + py as i32) as f32 + 0.5,
                    );
                }
            }
            c
        })
        .collect();
    let union: Vec<f32> = (0..w * h)
        .map(|i| covs.iter().map(|c| c[i]).fold(0.0f32, f32::max))
        .collect();

    let mut bgra = vec![0u8; w * h * 4];
    for py in 0..h {
        for px in 0..w {
            let mut rim = 0.0f32;
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let (nx, ny) = (px as i32 + dx, py as i32 + dy);
                    if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                        rim = rim.max(union[ny as usize * w + nx as usize]);
                    }
                }
            }
            if rim <= 0.0 {
                continue;
            }
            let (x, y) = ((ox + px as i32) as f32 + 0.5, (oy + py as i32) as f32 + 0.5);
            // Premultiplied, linear light.
            let mut a = rim;
            let mut rgb = ink.map(|c| c * rim);
            for (it, c) in src.iter().zip(&covs) {
                let c = c[py * w + px];
                if c > 0.0 {
                    let col = colour(it, x, y, look);
                    for i in 0..3 {
                        rgb[i] = col[i] * c + rgb[i] * (1.0 - c);
                    }
                    a = c + a * (1.0 - c);
                }
            }
            let o = (py * w + px) * 4;
            let enc = |lin: f32| (to_srgb(lin / a) * a * 255.0).round().clamp(0.0, 255.0) as u8;
            bgra[o] = enc(rgb[2]);
            bgra[o + 1] = enc(rgb[1]);
            bgra[o + 2] = enc(rgb[0]);
            bgra[o + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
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

    const GOLD: u32 = 0xf2c33c;
    /// Output scales the compositor can plausibly run at.
    const SCALES: [f32; 7] = [1.0, 1.25, 1.5, 1.898_438, 2.0, 2.5, 3.0];

    fn alpha(img: &Image, x: u32, y: u32) -> u8 {
        img.bgra[((y * img.width + x) * 4 + 3) as usize]
    }

    fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let o = ((y * img.width + x) * 4) as usize;
        [img.bgra[o], img.bgra[o + 1], img.bgra[o + 2], img.bgra[o + 3]]
    }

    /// Is the pixel dark ink (rim or slit), not a fill?
    fn is_ink(p: [u8; 4]) -> bool {
        p[3] > 200 && u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 90
    }

    /// Is the pixel a fill (either facet tone)?
    fn is_fill(p: [u8; 4]) -> bool {
        p[3] == 255 && !is_ink(p)
    }

    fn is_accent(p: [u8; 4]) -> bool {
        p == [0x3c, 0xc3, 0xf2, 255]
    }

    /// Bounding box of the visible pixels relative to the hotspot: x0, y0, x1, y1 (exclusive).
    fn extent(img: &Image) -> (i32, i32, i32, i32) {
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for y in 0..img.height {
            for x in 0..img.width {
                if alpha(img, x, y) > 0 {
                    x0 = x0.min(x as i32);
                    y0 = y0.min(y as i32);
                    x1 = x1.max(x as i32 + 1);
                    y1 = y1.max(y as i32 + 1);
                }
            }
        }
        let (hx, hy) = (img.hot.0 as i32, img.hot.1 as i32);
        (x0 - hx, y0 - hy, x1 - hx, y1 - hy)
    }

    /// The pixel `k` grid units down the nib's body axis from the hotspot.
    fn on_axis(img: &Image, s: f32, k: f32) -> [u8; 4] {
        let (x, y) = (
            img.hot.0 as f32 + 0.5 + 0.5 * k * s,
            img.hot.1 as f32 + 0.5 + 0.866 * k * s,
        );
        px(img, x as u32, y as u32)
    }

    #[test]
    fn every_shape_renders_inside_the_cursor_plane_at_common_scales() {
        for scale in SCALES {
            for shape in Shape::ALL {
                let img = render(shape, unit_px(scale), GOLD);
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
    fn the_nib_tip_is_on_the_hot_pixel() {
        for scale in SCALES {
            for shape in [
                Shape::Default,
                Shape::Clickable,
                Shape::NotAllowed,
                Shape::Grabbing,
            ] {
                let img = render(shape, unit_px(scale), GOLD);
                // An opened tip's hot pixel is the mouth between its tines, which
                // a large scale leaves clear; the touching nib's is solid.
                if matches!(shape, Shape::Default | Shape::Grabbing) {
                    assert_eq!(alpha(&img, img.hot.0, img.hot.1), 255, "{shape:?} {scale}");
                }
            }
            // The closed point is the extreme: nothing up-left of its rim.
            let img = render(Shape::Default, unit_px(scale), GOLD);
            let (hx, hy) = img.hot;
            for k in 0..img.height {
                assert_eq!(alpha(&img, hx.saturating_sub(2), k.min(hy)), 0, "{scale}");
            }
            for x in 0..img.width {
                assert_eq!(alpha(&img, x.min(hx), hy.saturating_sub(2)), 0, "{scale}");
            }
        }
    }

    #[test]
    fn every_nib_state_has_the_same_size_and_hotspot() {
        for scale in SCALES {
            let s = unit_px(scale);
            let plain = render(Shape::Default, s, GOLD);
            let a0 = extent(&plain);
            for shape in [Shape::Clickable, Shape::Grab, Shape::Grabbing, Shape::NotAllowed] {
                let img = render(shape, s, GOLD);
                // (An opened or apart nib's hot pixel is the gap between its tines.)
                if shape == Shape::Grabbing {
                    assert_eq!(
                        alpha(&img, img.hot.0, img.hot.1),
                        255,
                        "{shape:?} {scale}: hot pixel"
                    );
                }
                let e = extent(&img);
                // The wings and the notch are shared, so the far reach is exact;
                // an opened tip may reach a few pixels sideways.
                assert_eq!((e.2, e.3), (a0.2, a0.3), "{shape:?} {scale}: far reach");
                assert!(
                    (e.0 - a0.0).abs() <= 6 && (e.1 - a0.1).abs() <= 6,
                    "{shape:?} {scale}: {e:?} vs {a0:?}"
                );
            }
            // Far from the tip the Clickable nib is pixel for pixel the Default.
            let click = render(Shape::Clickable, s, GOLD);
            let near = 18.0 * s;
            for y in 0..plain.height {
                for x in 0..plain.width {
                    let (dx, dy) = (x as f32 - plain.hot.0 as f32, y as f32 - plain.hot.1 as f32);
                    if (dx * dx + dy * dy).sqrt() > near {
                        // The outer edges lean by a pixel where the tines open, so
                        // an edge pixel may be a shade off, never in or out.
                        let cx = (x + click.hot.0).saturating_sub(plain.hot.0);
                        let cy = (y + click.hot.1).saturating_sub(plain.hot.1);
                        let b = if cx < click.width && cy < click.height {
                            i32::from(alpha(&click, cx, cy))
                        } else {
                            0
                        };
                        let a = i32::from(alpha(&plain, x, y));
                        assert!((a - b).abs() <= 200, "({x},{y}) {scale}: {a} vs {b}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_nib_states_read_as_closed_opened_apart_and_touching() {
        for scale in [1.5_f32, 1.898_438, 2.0, 3.0] {
            let s = unit_px(scale);
            // Down the axis: the closed nib is solid fill, the opened one has
            // its slit at the tip, the split ones are open too.
            let closed = render(Shape::Default, s, GOLD);
            assert!(is_fill(on_axis(&closed, s, 1.5)), "closed {scale}");
            assert!(is_fill(on_axis(&closed, s, 8.0)), "closed {scale}");
            for shape in [Shape::Clickable, Shape::Grab, Shape::NotAllowed] {
                let img = render(shape, s, GOLD);
                assert!(
                    !is_fill(on_axis(&img, s, 1.5)),
                    "{shape:?} {scale}: slit at the tip"
                );
            }
            for shape in [Shape::Grab, Shape::Grabbing] {
                let img = render(shape, s, GOLD);
                assert!(
                    !is_fill(on_axis(&img, s, 8.0)),
                    "{shape:?} {scale}: split further back"
                );
            }
        }
    }

    #[test]
    fn grab_is_two_separate_tines() {
        for scale in [1.5_f32, 1.898_438, 2.0, 3.0] {
            let img = render(Shape::Grab, unit_px(scale), GOLD);
            let fill = |x: u32, y: u32| alpha(&img, x, y) == 255 && !is_ink(px(&img, x, y));
            let mut seen = vec![false; (img.width * img.height) as usize];
            let mut parts = 0;
            for y in 0..img.height {
                for x in 0..img.width {
                    if fill(x, y) && !seen[(y * img.width + x) as usize] {
                        parts += 1;
                        let mut stack = vec![(x, y)];
                        while let Some((cx, cy)) = stack.pop() {
                            let i = (cy * img.width + cx) as usize;
                            if seen[i] || !fill(cx, cy) {
                                continue;
                            }
                            seen[i] = true;
                            for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                                let (nx, ny) = (cx as i32 + dx, cy as i32 + dy);
                                if nx >= 0 && ny >= 0 && (nx as u32) < img.width && (ny as u32) < img.height {
                                    stack.push((nx as u32, ny as u32));
                                }
                            }
                        }
                    }
                }
            }
            assert_eq!(parts, 2, "scale {scale}");
        }
    }

    #[test]
    fn not_allowed_is_the_opened_nib_in_the_danger_fill() {
        for scale in SCALES {
            let s = unit_px(scale);
            let img = render(Shape::NotAllowed, s, GOLD);
            let click = render(Shape::Clickable, s, GOLD);
            assert_eq!(
                (img.width, img.height, img.hot),
                (click.width, click.height, click.hot)
            );
            let d = Look::from_fill(0).danger;
            let want = [d[2], d[1], d[0]].map(|c| (c * 255.0).round() as i32);
            let near = |p: [u8; 4]| p[3] == 255 && (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() <= 2);
            assert!(
                img.bgra.chunks(4).any(|p| near([p[0], p[1], p[2], p[3]])),
                "{scale}: danger fill"
            );
            assert!(
                !img.bgra.chunks(4).any(|p| is_accent([p[0], p[1], p[2], p[3]])),
                "{scale}: no accent"
            );
        }
    }

    #[test]
    fn diagonal_and_axis_edges_are_exact_pixel_steps() {
        // Everything built from bars and 45 degree heads has no partially
        // covered pixel at all: alpha is 0 or 255 everywhere.
        for scale in SCALES {
            let s = unit_px(scale);
            for shape in [
                Shape::Beam,
                Shape::ResizeH,
                Shape::ResizeV,
                Shape::ResizeNwse,
                Shape::ResizeNesw,
                Shape::Move,
            ] {
                let img = render(shape, s, GOLD);
                let soft = img.bgra.chunks(4).filter(|p| p[3] != 0 && p[3] != 255).count();
                assert_eq!(soft, 0, "{shape:?} at {scale}: {soft} soft pixels");
            }
        }
    }

    #[test]
    fn the_rim_is_one_device_pixel_and_survives_a_light_accent() {
        for scale in SCALES {
            let s = unit_px(scale);
            let img = render(Shape::Default, s, 0xffffff);
            assert!(
                img.bgra
                    .chunks(4)
                    .any(|p| p[3] >= 200 && p[..3].iter().all(|c| *c <= 0x50)),
                "no dark rim at scale {scale}"
            );
            assert!(img
                .bgra
                .chunks(4)
                .any(|p| p[3] == 255 && p[..3] == [255, 255, 255]));
            // Across the I-beam stem: one ink pixel, the fill, one ink pixel.
            let beam = render(Shape::Beam, s, 0xffffff);
            let y = beam.hot.1;
            let row: Vec<[u8; 4]> = (0..beam.width).map(|x| px(&beam, x, y)).collect();
            let first = row.iter().position(|p| p[3] > 0).unwrap();
            assert!(is_ink(row[first]), "rim at {scale}");
            assert_eq!(row[first + 1][..3], [255, 255, 255], "one px of rim at {scale}");
            let w = stroke_px(s) as usize;
            assert!(is_ink(row[first + 1 + w]), "rim on the far side at {scale}");
        }
        assert_eq!(RIM_PX, 1.0);
    }

    /// Longest run of accent pixels in a row (`horizontal`) or column.
    fn accent_run(img: &Image, fixed: u32, horizontal: bool) -> u32 {
        let n = if horizontal { img.width } else { img.height };
        let (mut best, mut run) = (0, 0);
        for i in 0..n {
            let p = if horizontal {
                px(img, i, fixed)
            } else {
                px(img, fixed, i)
            };
            let fill = p[3] == 255 && !is_ink(p);
            if fill {
                run += 1;
                best = best.max(run);
            } else {
                run = 0;
            }
        }
        best
    }

    #[test]
    fn every_bar_has_the_same_weight() {
        for scale in SCALES {
            let s = unit_px(scale);
            let want = stroke_px(s) as u32;
            let beam = render(Shape::Beam, s, GOLD);
            assert_eq!(accent_run(&beam, beam.hot.1, true), want, "beam {scale}");
            let rh = render(Shape::ResizeH, s, GOLD);
            assert_eq!(accent_run(&rh, rh.hot.0, false), want, "resize h {scale}");
            let rv = render(Shape::ResizeV, s, GOLD);
            assert_eq!(accent_run(&rv, rv.hot.1, true), want, "resize v {scale}");
            // Move's shaft is the same bar, measured between the heads.
            let mv = render(Shape::Move, s, GOLD);
            let col = mv.hot.0 + (3.0 * s) as u32;
            let run = accent_run(&mv, col, false);
            assert!(run >= want, "move {scale}: {run}");
        }
    }

    #[test]
    fn the_crosshair_is_four_needles_meeting_on_the_centre() {
        for scale in SCALES {
            let s = unit_px(scale);
            let img = render(Shape::Crosshair, s, GOLD);
            assert!(alpha(&img, img.hot.0, img.hot.1) > 0, "centre {scale}");
            // No middle ring: the centre pixel is ink or a sliver, and the
            // arms get wider going outward.
            let thick = |dx: f32| accent_run(&img, img.hot.0 + (dx * s) as u32, false);
            if scale >= 1.5 {
                assert!(thick(9.0) > thick(3.0), "needle widens outward at {scale}");
            }
            assert!(thick(9.0) >= 1);
            // Symmetric about the centre.
            let e0 = extent(&img);
            assert!(
                (e0.0 + e0.2).abs() <= 1 && (e0.1 + e0.3).abs() <= 1,
                "{e0:?} at {scale}"
            );
        }
    }

    #[test]
    fn move_busy_and_crosshair_stay_distinct() {
        let s = unit_px(1.898_438);
        let imgs: Vec<Image> = [Shape::Move, Shape::Busy, Shape::Crosshair]
            .iter()
            .map(|sh| render(*sh, s, GOLD))
            .collect();
        let mass = |i: &Image| {
            i.bgra
                .chunks(4)
                .filter(|p| p[3] == 255 && !is_ink([p[0], p[1], p[2], p[3]]))
                .count()
        };
        let (m, b, c) = (mass(&imgs[0]), mass(&imgs[1]), mass(&imgs[2]));
        // The four-headed arrow carries the most fill, the needles the least,
        // the star sits between.
        assert!(m > b && b > c, "fill px: move {m}, busy {b}, crosshair {c}");
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            assert_ne!(imgs[i].bgra, imgs[j].bgra);
        }
    }

    #[test]
    fn every_glyph_has_comparable_presence() {
        for scale in [1.898_438_f32, 3.0] {
            let s = unit_px(scale);
            let arrow = {
                let e = extent(&render(Shape::Default, s, GOLD));
                ((e.2 - e.0).max(e.3 - e.1)) as f32 / s
            };
            for shape in Shape::ALL {
                let e = extent(&render(shape, s, GOLD));
                let side = ((e.2 - e.0).max(e.3 - e.1)) as f32 / s;
                assert!(
                    side > arrow * 0.7 && side < arrow * 1.8,
                    "{shape:?} {side:.1} vs arrow {arrow:.1} at {scale}"
                );
            }
        }
    }

    #[test]
    fn the_second_facet_is_the_accent_mixed_toward_the_ink() {
        let look = Look::from_fill(GOLD);
        for i in 0..3 {
            let (a, k) = (look.accent[i], look.ink[i]);
            assert!((look.deep[i] - (a + (k - a) * 0.34)).abs() < 1e-6);
        }
        let img = render(Shape::Default, 3.0, GOLD);
        let mut tones = std::collections::HashSet::new();
        for p in img.bgra.chunks(4).filter(|p| p[3] == 255) {
            tones.insert([p[0], p[1], p[2]]);
        }
        assert!(tones.len() >= 3, "ink, accent and deep: {tones:?}");
        for p in img.bgra.chunks(4).filter(|p| p[3] == 255) {
            assert!(p[0] <= 0x3c + 1 && p[1] <= 0xc3 + 1 && p[2] <= 0xf2 + 1);
        }
    }

    #[test]
    fn a_different_accent_changes_the_pixels() {
        let a = render(Shape::Clickable, 1.14, GOLD);
        let b = render(Shape::Clickable, 1.14, 0x4da3ff);
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_ne!(a.bgra, b.bgra);
    }

    #[test]
    fn nominal_size_and_scale_are_the_same_scale() {
        for scale in SCALES {
            let n = nominal_for_scale(NOMINAL_1X, scale);
            let (a, b) = (unit_px(scale), unit_px_for_nominal(n));
            assert!((a - b).abs() / a < 0.03, "{scale}: {a} vs {b}");
        }
        assert_eq!(unit_px_for_nominal(NOMINAL_1X), UNIT_PX_AT_1X);
        assert_eq!(nominal_for_scale(24, 1.898_438), 46);
        assert_eq!(nominal_for_scale(32, 2.0), 64);
    }

    fn posed(shape: Shape, scale: f32, pose: Pose) -> Image {
        render_posed(shape, unit_px(scale), GOLD, pose)
    }

    fn same(a: &Image, b: &Image) -> bool {
        (a.width, a.height, a.hot) == (b.width, b.height, b.hot) && a.bgra == b.bgra
    }

    #[test]
    fn a_resting_pose_is_the_static_pointer() {
        for scale in SCALES {
            for shape in Shape::ALL {
                let rest = render(shape, unit_px(scale), GOLD);
                assert!(same(&posed(shape, scale, Pose::REST), &rest), "{shape:?} {scale}");
            }
        }
    }

    #[test]
    fn a_full_tween_is_the_partner_shape() {
        use Shape::*;
        for scale in SCALES {
            for (a, b) in [(Default, Clickable), (Grab, Grabbing)] {
                for (shape, partner) in [(a, b), (b, a)] {
                    let back = posed(
                        shape,
                        scale,
                        Pose {
                            tween: 100,
                            ..Pose::REST
                        },
                    );
                    assert!(
                        same(&back, &render(partner, unit_px(scale), GOLD)),
                        "{shape:?} {scale}"
                    );
                    let mid = posed(
                        shape,
                        scale,
                        Pose {
                            tween: 55,
                            ..Pose::REST
                        },
                    );
                    assert!(!same(&mid, &back), "{shape:?} {scale}");
                    assert!(
                        !same(&mid, &render(shape, unit_px(scale), GOLD)),
                        "{shape:?} {scale}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_pose_fits_the_cursor_plane_and_keeps_its_hotspot() {
        for scale in SCALES {
            for shape in Shape::ALL {
                for press in [100, 60, -15, -50] {
                    for tween in [0, 30, 80] {
                        let img = posed(
                            shape,
                            scale,
                            Pose {
                                press,
                                tween,
                                ..Pose::REST
                            },
                        );
                        assert!(img.width <= 64 && img.height <= 64, "{shape:?} {scale}");
                        assert!(img.hot.0 < img.width && img.hot.1 < img.height);
                    }
                }
            }
            // The tip stays solid under the pointer through a press.
            for press in [100, 60, -15, -50] {
                let img = posed(Shape::Default, scale, Pose { press, ..Pose::REST });
                assert!(alpha(&img, img.hot.0, img.hot.1) > 128, "{scale} {press}");
            }
            // The star turns about the hot pixel.
            for spin in 0..SPIN_STEPS {
                let img = posed(Shape::Busy, scale, Pose { spin, ..Pose::REST });
                assert!(img.width <= 64 && img.height <= 64, "{scale} {spin}");
                let (x0, y0, x1, y1) = extent(&img);
                assert!(
                    (x0 + x1 - 1).abs() <= 2 && (y0 + y1 - 1).abs() <= 2,
                    "{scale} {spin}"
                );
                assert!(alpha(&img, img.hot.0, img.hot.1) > 128, "{scale} {spin}");
            }
        }
    }

    #[test]
    fn a_press_shrinks_and_a_spin_turns() {
        let full = |img: &Image| {
            let (x0, y0, x1, y1) = extent(img);
            (x1 - x0, y1 - y0)
        };
        let scale = 1.898_438;
        let rest = full(&posed(Shape::Default, scale, Pose::REST));
        let down = full(&posed(
            Shape::Default,
            scale,
            Pose {
                press: 100,
                ..Pose::REST
            },
        ));
        assert!(down.1 < rest.1 && down.0 <= rest.0, "{down:?} vs {rest:?}");
        let mut seen: Vec<Vec<u8>> = (0..SPIN_STEPS)
            .map(|spin| posed(Shape::Busy, scale, Pose { spin, ..Pose::REST }).bgra)
            .collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), usize::from(SPIN_STEPS), "every spin frame differs");
    }
}
