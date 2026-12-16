// SPDX-License-Identifier: AGPL-3.0-only
//! `wallpapers`: the procedural EclipseOS wallpapers, corona rings over colour.
//!
//! Port of the former `gen-eclipse.py`, with the same composition, variants and
//! flags. The image is rendered once at 3840x2160 and the 1920x1080
//! size is a box-filtered downscale, so both have one composition. Dither is a
//! faint monochrome grain from numpy's `default_rng(7)` (see `rng.rs`), added
//! before the 8-bit quantisation. Shapes are evaluated per pixel in the same
//! order the Python applied them, in f32, as numpy did.
//!
//! The PNG encoder differs (the `png` crate, not ffmpeg), so the bytes differ
//! from the Python output; the pixels are what must match.

use crate::rng::Pcg64;
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

const W: usize = 3840;
const H: usize = 2160;
/// The light scheme's rim lines: near-black, under an orange glow.
const INK: [f64; 3] = [16.0, 13.0, 26.0];
const GLOW: [f64; 3] = [255.0, 132.0, 62.0];
const DARK_GROUND: [f64; 3] = [14.0, 16.0, 40.0];
const LIGHT_GROUND: [f64; 3] = [214.0, 214.0, 238.0];

const fn rgb(r: u32, g: u32, b: u32) -> [f64; 3] {
    [r as f64, g as f64, b as f64]
}

fn smooth(a: f64, b: f64, x: f32) -> f32 {
    let t = ((x - a as f32) / ((b - a) as f32)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The light-scheme twin of a dark-ground colour: the same hue, lifted.
fn pastel(c: [f64; 3]) -> [f32; 3] {
    c.map(|v| (v * 0.86 + 255.0 * 0.14).min(255.0) as f32)
}

/// Shape centre and ellipse, in screen fractions: x of the width, y and every
/// length of the height.
#[derive(Clone, Copy)]
struct Geo {
    cx: f64,
    cy: f64,
    ax: f64,
    ay: f64,
    rot: f64,
}

impl Geo {
    fn at(cx: f64, cy: f64) -> Self {
        Geo {
            cx,
            cy,
            ax: 1.0,
            ay: 1.0,
            rot: 0.0,
        }
    }

    fn ellipse(self, ax: f64, ay: f64, rot: f64) -> Self {
        Geo { ax, ay, rot, ..self }
    }
}

/// Distance from a shape's centre, in units of the screen height.
fn dist_fn(g: Geo, w: f32, h: f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let mut dx = (x - (g.cx * w as f64) as f32) / h;
        let mut dy = (y - (g.cy * h as f64) as f32) / h;
        if g.rot != 0.0 {
            let (c, s) = (g.rot.cos() as f32, g.rot.sin() as f32);
            let (ndx, ndy) = (c * dx + s * dy, -s * dx + c * dy);
            dx = ndx;
            dy = ndy;
        }
        let (ax, ay) = (g.ax as f32, g.ay as f32);
        ((dx / ax) * (dx / ax) + (dy / ay) * (dy / ay)).sqrt()
    }
}

/// How a shape is inked: its colour and strength, and on the light scheme its
/// own colour and strength when given.
#[derive(Clone, Copy)]
struct Ink {
    col: [f64; 3],
    k: f64,
    lcol: Option<[f64; 3]>,
    lk: Option<f64>,
}

impl Ink {
    fn new(col: [f64; 3], k: f64) -> Self {
        Ink {
            col,
            k,
            lcol: None,
            lk: None,
        }
    }

    fn lit(self, lcol: [f64; 3], lk: f64) -> Self {
        Ink {
            lcol: Some(lcol),
            lk: Some(lk),
            ..self
        }
    }

    fn lk(self, lk: f64) -> Self {
        Ink { lk: Some(lk), ..self }
    }
}

/// The frame: the image so far, in 0..255 units, and which scheme it is.
struct Canvas {
    w: usize,
    h: usize,
    light: bool,
    img: Vec<[f32; 3]>,
}

impl Canvas {
    fn new(w: usize, h: usize, light: bool) -> Self {
        Canvas {
            w,
            h,
            light,
            img: vec![[0.0; 3]; w * h],
        }
    }

    fn ground(&mut self, dark: [f64; 3], light: [f64; 3]) {
        let (w, h, is_light) = (self.w, self.h as f32, self.light);
        let (d, l) = (dark.map(|v| v as f32), light.map(|v| v as f32));
        for (i, px) in self.img.iter_mut().enumerate() {
            let yn = (i / w) as f32 / h;
            *px = if is_light {
                [l[0] + 14.0 * yn, l[1] + 12.0 * yn, l[2] - 4.0 * yn]
            } else {
                [d[0] + 10.0 * yn, d[1] + 14.0 * yn, d[2] + 30.0 * yn]
            };
        }
    }

    /// Dark: add light. Light: lay colour over the ground.
    fn put(&mut self, mask: impl Fn(f32, f32) -> f32, ink: Ink) {
        let w = self.w;
        if self.light {
            let c = match ink.lcol {
                Some(l) => l.map(|v| v as f32),
                None => pastel(ink.col),
            };
            let lk = ink.lk.unwrap_or(ink.k) as f32;
            for (i, px) in self.img.iter_mut().enumerate() {
                let a = (mask((i % w) as f32, (i / w) as f32) * lk).clamp(0.0, 1.0);
                for (p, cv) in px.iter_mut().zip(c) {
                    *p = *p * (1.0 - a) + cv * a;
                }
            }
        } else {
            let col = ink.col.map(|v| v as f32);
            let k = ink.k as f32;
            for (i, px) in self.img.iter_mut().enumerate() {
                let m = mask((i % w) as f32, (i / w) as f32);
                for (p, cv) in px.iter_mut().zip(col) {
                    *p += m * cv * k;
                }
            }
        }
    }

    /// Replace the ground under `mask`: `lcol` on the light scheme when given.
    fn cover(&mut self, mask: impl Fn(f32, f32) -> f32, col: [f64; 3], lcol: Option<[f64; 3]>, k: f64) {
        let w = self.w;
        let c = match (self.light, lcol) {
            (true, Some(l)) => l,
            _ => col,
        }
        .map(|v| v as f32);
        let k = k as f32;
        for (i, px) in self.img.iter_mut().enumerate() {
            let a = (mask((i % w) as f32, (i / w) as f32) * k).clamp(0.0, 1.0);
            for (p, cv) in px.iter_mut().zip(c) {
                *p = *p * (1.0 - a) + cv * a;
            }
        }
    }

    fn dist(&self, g: Geo) -> impl Fn(f32, f32) -> f32 {
        dist_fn(g, self.w as f32, self.h as f32)
    }

    fn glow(&mut self, g: Geo, r: f64, ink: Ink) {
        let d = self.dist(g);
        let r = r as f32;
        self.put(move |x, y| (1.0 - d(x, y) / r).clamp(0.0, 1.0).powf(1.6), ink);
    }

    fn ring(&mut self, g: Geo, rad: f64, w: f64, ink: Ink) {
        let d = self.dist(g);
        let (rad, w) = (rad as f32, w as f32);
        self.put(
            move |x, y| {
                let t = (d(x, y) - rad) / w;
                (-(t * t)).exp()
            },
            ink,
        );
    }

    fn disc(&mut self, g: Geo, rad: f64, soft: f64, ink: Ink) {
        let d = self.dist(g);
        self.put(move |x, y| 1.0 - smooth(rad - soft, rad + soft, d(x, y)), ink);
    }

    /// A small bright point with a faint horizontal streak, at a screen fraction.
    fn diamond(&mut self, px: f64, py: f64, size: f64) {
        let h = self.h as f32;
        let (sx, sy) = ((px * self.w as f64) as f32, (py * self.h as f64) as f32);
        let size = size as f32;
        self.put(
            move |x, y| {
                let d = (x - sx).hypot(y - sy) / h;
                let dia =
                    (-((d / size).powf(1.2))).exp() * 3.0 + 0.6 * (-((d / (size * 6.5)).powf(1.1))).exp();
                let streak =
                    (-((y - sy).abs()) / (0.0018 * h)).exp() * (-((x - sx).abs()) / (0.40 * h)).exp();
                dia + 0.5 * streak
            },
            Ink::new(rgb(255, 240, 215), 1.0).lit(rgb(255, 252, 240), 0.9),
        );
    }

    fn done(self) -> Vec<[f32; 3]> {
        self.img
            .into_iter()
            .map(|p| p.map(|v| (v / 255.0).clamp(0.0, 1.0)))
            .collect()
    }
}

type Variant = fn(&mut Canvas);

fn v_arc(c: &mut Canvas) {
    c.ground(DARK_GROUND, LIGHT_GROUND);
    c.glow(
        Geo::at(0.729, 0.25),
        0.75,
        Ink::new(rgb(255, 170, 40), 0.9).lk(0.85),
    );
    c.glow(Geo::at(0.156, 0.75), 0.667, Ink::new(rgb(40, 140, 255), 0.8));
    c.glow(
        Geo::at(0.5, 0.0),
        0.583,
        Ink::new(rgb(255, 70, 140), 0.6).lk(0.65),
    );
    c.ring(
        Geo::at(0.5, 0.75),
        0.7833,
        0.0333,
        Ink::new(rgb(255, 120, 60), 0.7).lit(rgb(255, 132, 62), 0.85),
    );
    c.ring(
        Geo::at(0.5, 0.75),
        0.7333,
        0.0117,
        Ink::new(rgb(255, 225, 150), 1.0).lit(INK, 0.95),
    );
}

/// The arc, with the ring holding a second colour.
fn v_fill(c: &mut Canvas) {
    c.ground(rgb(10, 12, 34), LIGHT_GROUND);
    c.glow(
        Geo::at(0.729, 0.25),
        0.75,
        Ink::new(rgb(255, 170, 40), 0.7).lk(0.7),
    );
    c.glow(
        Geo::at(0.5, 0.0),
        0.583,
        Ink::new(rgb(255, 70, 140), 0.5).lk(0.55),
    );
    c.disc(
        Geo::at(0.5, 0.75),
        0.7333,
        0.05,
        Ink::new(rgb(70, 50, 190), 0.80).lit(rgb(150, 128, 238), 0.62),
    );
    c.glow(
        Geo::at(0.156, 0.75),
        0.667,
        Ink::new(rgb(40, 160, 255), 0.7).lk(0.7),
    );
    c.ring(
        Geo::at(0.5, 0.75),
        0.7833,
        0.0333,
        Ink::new(rgb(255, 120, 60), 0.7).lit(rgb(255, 132, 62), 0.85),
    );
    c.ring(
        Geo::at(0.5, 0.75),
        0.7333,
        0.0117,
        Ink::new(rgb(255, 225, 150), 1.0).lit(INK, 0.95),
    );
}

/// A moon right of centre with its corona.
fn v_totality(c: &mut Canvas) {
    c.ground(rgb(8, 10, 30), LIGHT_GROUND);
    c.glow(
        Geo::at(0.70, 0.42),
        0.75,
        Ink::new(rgb(255, 150, 50), 0.80).lk(0.8),
    );
    c.glow(Geo::at(0.12, 0.85), 0.60, Ink::new(rgb(40, 130, 255), 0.75));
    c.glow(
        Geo::at(0.40, 0.0),
        0.50,
        Ink::new(rgb(255, 70, 150), 0.55).lk(0.6),
    );
    c.ring(
        Geo::at(0.70, 0.42),
        0.235,
        0.040,
        Ink::new(rgb(255, 130, 60), 0.85).lit(rgb(255, 138, 70), 0.85),
    );
    c.ring(
        Geo::at(0.70, 0.42),
        0.205,
        0.008,
        Ink::new(rgb(255, 235, 170), 1.2).lit(INK, 0.95),
    );
    let moon = c.dist(Geo::at(0.70, 0.42));
    c.cover(
        move |x, y| 1.0 - smooth(0.199, 0.205, moon(x, y)),
        rgb(4, 5, 16),
        Some(rgb(34, 28, 80)),
        1.0,
    );
    let (w, h) = (c.w as f64, c.h as f64);
    c.diamond(
        0.70 + 0.205 * (-0.75f64).cos() * h / w,
        0.42 + 0.205 * (-0.75f64).sin(),
        0.012,
    );
}

fn v_crescent(c: &mut Canvas) {
    c.ground(rgb(10, 10, 30), LIGHT_GROUND);
    c.glow(
        Geo::at(0.27, 0.58),
        0.85,
        Ink::new(rgb(255, 140, 40), 0.55).lk(0.7),
    );
    c.glow(Geo::at(0.85, 0.20), 0.60, Ink::new(rgb(80, 90, 255), 0.7));
    c.glow(
        Geo::at(0.70, 0.95),
        0.60,
        Ink::new(rgb(255, 70, 140), 0.55).lk(0.6),
    );
    let a = c.dist(Geo::at(0.30, 0.55));
    let b = c.dist(Geo::at(0.35, 0.50));
    let b2 = c.dist(Geo::at(0.35, 0.50));
    c.put(
        move |x, y| {
            ((1.0 - smooth(0.329, 0.341, a(x, y))) - (1.0 - smooth(0.329, 0.341, b(x, y)))).clamp(0.0, 1.0)
        },
        Ink::new(rgb(255, 215, 140), 1.5).lit(rgb(226, 140, 30), 0.95),
    );
    c.ring(
        Geo::at(0.30, 0.55),
        0.352,
        0.030,
        Ink::new(rgb(255, 140, 70), 0.35).lit(rgb(255, 138, 70), 0.6),
    );
    c.cover(
        move |x, y| 1.0 - smooth(0.329, 0.341, b2(x, y)),
        rgb(6, 7, 22),
        Some(rgb(56, 48, 110)),
        0.92,
    );
}

fn v_twin(c: &mut Canvas) {
    c.ground(rgb(12, 10, 36), LIGHT_GROUND);
    c.glow(Geo::at(0.5, 0.5), 0.85, Ink::new(rgb(150, 70, 240), 0.55).lk(0.6));
    c.glow(
        Geo::at(0.15, 0.1),
        0.55,
        Ink::new(rgb(255, 80, 140), 0.55).lk(0.6),
    );
    c.glow(Geo::at(0.90, 0.95), 0.55, Ink::new(rgb(40, 170, 220), 0.60));
    let a = c.dist(Geo::at(0.405, 0.5));
    let b = c.dist(Geo::at(0.595, 0.5));
    c.put(
        move |x, y| (1.0 - smooth(0.33, 0.345, a(x, y))) * (1.0 - smooth(0.33, 0.345, b(x, y))),
        Ink::new(rgb(255, 255, 255), 0.30).lit(rgb(255, 255, 255), 0.45),
    );
    c.ring(
        Geo::at(0.405, 0.5),
        0.34,
        0.009,
        Ink::new(rgb(255, 200, 110), 1.0).lit(INK, 0.95),
    );
    c.ring(
        Geo::at(0.595, 0.5),
        0.34,
        0.009,
        Ink::new(rgb(120, 190, 255), 1.0).lit(rgb(60, 90, 215), 0.95),
    );
    c.ring(
        Geo::at(0.405, 0.5),
        0.37,
        0.030,
        Ink::new(rgb(255, 140, 60), 0.45).lit(rgb(255, 138, 70), 0.65),
    );
    c.ring(
        Geo::at(0.595, 0.5),
        0.37,
        0.030,
        Ink::new(rgb(70, 150, 255), 0.45).lit(rgb(120, 160, 255), 0.4),
    );
}

fn v_orbit(c: &mut Canvas) {
    c.ground(rgb(10, 12, 34), LIGHT_GROUND);
    c.glow(
        Geo::at(0.95, 0.95),
        0.95,
        Ink::new(rgb(255, 160, 50), 0.85).lk(0.85),
    );
    c.glow(Geo::at(0.10, 0.15), 0.60, Ink::new(rgb(80, 100, 255), 0.65));
    c.glow(
        Geo::at(0.45, 0.0),
        0.50,
        Ink::new(rgb(255, 70, 150), 0.45).lk(0.55),
    );
    let rings = [
        (0.20, 0.006, rgb(255, 235, 170), INK),
        (0.38, 0.012, rgb(255, 150, 70), INK),
        (0.60, 0.006, rgb(255, 110, 170), rgb(225, 100, 150)),
        (0.86, 0.020, rgb(120, 130, 255), rgb(110, 110, 230)),
        (1.20, 0.008, rgb(255, 235, 170), INK),
    ];
    for (r, w, col, lc) in rings {
        c.ring(Geo::at(1.0, 1.0), r, w, Ink::new(col, 1.0).lit(lc, 0.9));
        let halo = if lc == INK { GLOW } else { lc };
        c.ring(
            Geo::at(1.0, 1.0),
            r + 0.035,
            w * 4.0,
            Ink::new(col, 0.25).lit(halo, 0.55),
        );
    }
}

fn v_horizon(c: &mut Canvas) {
    c.ground(rgb(8, 10, 34), LIGHT_GROUND);
    c.glow(
        Geo::at(0.5, 0.62),
        0.80,
        Ink::new(rgb(255, 140, 40), 0.85).lk(0.85),
    );
    c.glow(Geo::at(0.15, 0.10), 0.60, Ink::new(rgb(70, 100, 255), 0.65));
    c.glow(
        Geo::at(0.90, 0.05),
        0.55,
        Ink::new(rgb(255, 70, 150), 0.55).lk(0.6),
    );
    c.disc(
        Geo::at(0.5, 1.55),
        1.0,
        0.09,
        Ink::new(rgb(255, 170, 60), 0.55).lit(rgb(255, 200, 120), 0.6),
    );
    c.ring(
        Geo::at(0.5, 1.55),
        1.045,
        0.040,
        Ink::new(rgb(255, 110, 60), 0.7).lit(rgb(255, 132, 62), 0.8),
    );
    c.ring(
        Geo::at(0.5, 1.55),
        1.0,
        0.010,
        Ink::new(rgb(255, 235, 175), 1.2).lit(INK, 0.95),
    );
    let (w, h) = (c.w as f64, c.h as f64);
    c.diamond(0.5 + (-1.2f64).cos() * h / w, 1.55 + (-1.2f64).sin(), 0.010);
}

fn v_tilt(c: &mut Canvas) {
    c.ground(rgb(8, 10, 32), LIGHT_GROUND);
    c.glow(
        Geo::at(0.55, 0.45),
        0.80,
        Ink::new(rgb(255, 150, 50), 0.60).lk(0.65),
    );
    c.glow(Geo::at(0.10, 0.90), 0.60, Ink::new(rgb(40, 190, 200), 0.70));
    c.glow(
        Geo::at(0.90, 0.12),
        0.55,
        Ink::new(rgb(255, 70, 150), 0.60).lk(0.65),
    );
    let rot = -0.42;
    let e = Geo::at(0.55, 0.50).ellipse(1.55, 0.50, rot);
    c.ring(
        e,
        0.48,
        0.050,
        Ink::new(rgb(255, 130, 60), 0.50).lit(rgb(255, 138, 70), 0.75),
    );
    c.ring(e, 0.48, 0.0105, Ink::new(rgb(255, 232, 165), 1.2).lit(INK, 0.95));
    c.ring(
        e.ellipse(1.55, 0.50, rot),
        0.34,
        0.006,
        Ink::new(rgb(120, 190, 255), 0.9).lit(rgb(70, 110, 225), 0.8),
    );
    let core = c.dist(Geo::at(0.55, 0.50));
    c.cover(
        move |x, y| 1.0 - smooth(0.099, 0.105, core(x, y)),
        rgb(6, 7, 22),
        Some(rgb(40, 34, 96)),
        1.0,
    );
    c.ring(
        Geo::at(0.55, 0.50),
        0.105,
        0.007,
        Ink::new(rgb(255, 232, 165), 1.0).lit(INK, 0.9),
    );
}

/// Name, then the composition, in the order the Python listed them.
const VARIANTS: [(&str, Variant); 8] = [
    ("arc", v_arc),
    ("fill", v_fill),
    ("totality", v_totality),
    ("crescent", v_crescent),
    ("twin", v_twin),
    ("orbit", v_orbit),
    ("horizon", v_horizon),
    ("tilt", v_tilt),
];

fn render(light: bool, variant: Variant, w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut c = Canvas::new(w, h, light);
    variant(&mut c);
    c.done()
}

/// Box-filter a full-size image to half size, as `reshape(...).mean(axis=(1, 3))`.
fn downscale(big: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let (sw, sh) = (w / 2, h / 2);
    let mut out = vec![[0.0f32; 3]; sw * sh];
    for y in 0..sh {
        for x in 0..sw {
            let p = |dy: usize, dx: usize| big[(2 * y + dy) * w + (2 * x + dx)];
            let (a, b, c, d) = (p(0, 0), p(0, 1), p(1, 0), p(1, 1));
            out[y * sw + x] = std::array::from_fn(|ch| (a[ch] + b[ch] + c[ch] + d[ch]) / 4.0);
        }
    }
    out
}

/// Quantise with the grain, and write an 8-bit RGB PNG.
fn encode(img: &[[f32; 3]], w: usize, h: usize, path: &Path) -> Result<()> {
    let mut rng = Pcg64::seeded(7);
    // One grey grain value per pixel, applied to all channels, on a third of
    // the pixels: enough to break 8-bit banding, cheap for deflate.
    let grain: Vec<f32> = (0..w * h).map(|_| rng.next_f32() - 0.5).collect();
    let sel: Vec<bool> = (0..w * h).map(|_| rng.next_f64() < 0.03).collect();
    let mut rgb8 = Vec::with_capacity(w * h * 3);
    for (i, px) in img.iter().enumerate() {
        let n = if sel[i] { grain[i] * 2.0 } else { 0.0 };
        for v in px {
            let q = (v * 255.0 + 0.5 + n).floor().clamp(0.0, 255.0);
            rgb8.push(q as u8);
        }
    }
    let file = File::create(path).with_context(|| format!("cannot write {}", path.display()))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    let mut writer = enc.write_header()?;
    writer.write_image_data(&rgb8)?;
    writer.finish()?;
    Ok(())
}

fn default_out() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../packaging/backgrounds"
    ))
}

/// `ec-assetgen wallpapers [OUT_DIR] [--all] [--preview]`.
pub fn run(argv: &[String]) -> Result<i32> {
    let mut all = false;
    let mut preview = false;
    let mut out = None;
    for a in argv {
        match a.as_str() {
            "--all" => all = true,
            "--preview" => preview = true,
            s if s.starts_with("--") => bail!("unknown option {s}"),
            s => {
                if out.is_none() {
                    out = Some(PathBuf::from(s));
                }
            }
        }
    }
    let out = out.unwrap_or_else(default_out);
    std::fs::create_dir_all(&out).with_context(|| format!("cannot create {}", out.display()))?;

    if preview {
        for (name, variant) in VARIANTS {
            for (tag, light) in [("dark", false), ("light", true)] {
                let img = render(light, variant, 1920, 1080);
                encode(
                    &img,
                    1920,
                    1080,
                    &out.join(format!("eclipse-{name}-{tag}-1920x1080.png")),
                )?;
            }
        }
        return Ok(0);
    }

    let chosen: Vec<(&str, Variant)> = if all {
        VARIANTS.to_vec()
    } else {
        VARIANTS.iter().copied().filter(|(n, _)| *n == "arc").collect()
    };
    for (name, variant) in chosen {
        let tag_base = if name == "arc" {
            "eclipse".to_string()
        } else {
            format!("eclipse-{name}")
        };
        for (tag, light) in [("dark", false), ("light", true)] {
            let big = render(light, variant, W, H);
            encode(&big, W, H, &out.join(format!("{tag_base}-{tag}-3840x2160.png")))?;
            let small = downscale(&big, W, H);
            encode(
                &small,
                W / 2,
                H / 2,
                &out.join(format!("{tag_base}-{tag}-1920x1080.png")),
            )?;
        }
    }
    Ok(0)
}
