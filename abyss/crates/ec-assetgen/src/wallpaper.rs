// SPDX-License-Identifier: AGPL-3.0-only
//! `wallpapers`: the procedural EclipseOS wallpapers, a solar eclipse in black
//! and gold (v0.5.0 "Xanthic").
//!
//! One hue only. Dark scheme: a black ground, the moon a black disc, and gold
//! the only colour (a hot rim, a corona that falls off into black). Light
//! scheme: a warm paper-white ground that keeps the same contrast: the same
//! black disc and the corona laid on the paper in gold, with no outlines. No
//! rainbow hues anywhere: every stop of both ramps sits between 35 and 48
//! degrees of hue.
//!
//! The picture is low frequency on purpose: the compositor's blur and the lens
//! glass panes read it, so it is a few large bright regions and large black
//! ones, not detail. Every length is a fraction of the screen height, so every
//! size is the same picture.
//!
//! The image is rendered once at 3840x2160 and the 1920x1080 size is a
//! box-filtered downscale, so both have one composition. A faint monochrome
//! grain (a seeded PCG, `rng.rs`) is added before the 8-bit quantisation so
//! the long dark gradients do not band. Output is deterministic.

use crate::rng::Pcg64;
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

const W: usize = 3840;
const H: usize = 2160;

/// The moon on the light scheme: warm ink, never blue-black. Nothing else uses it.
const INK: [f32; 3] = [22.0, 17.0, 9.0];

/// Gold ramp on black: `t` (0 black .. 1 hot rim) to colour, sRGB 0..255. Gold
/// (#f2c33c) sits at 0.70; only the top stops go towards cream.
const DARK_RAMP: [(f32, [f32; 3]); 7] = [
    (0.00, [7.0, 5.0, 2.0]),
    (0.12, [26.0, 17.0, 4.0]),
    (0.30, [78.0, 54.0, 9.0]),
    (0.50, [160.0, 114.0, 22.0]),
    (0.70, [242.0, 195.0, 60.0]),
    (0.88, [255.0, 226.0, 140.0]),
    (1.00, [255.0, 244.0, 208.0]),
];

/// The same corona on paper: from paper white (#faf9f6) up to gold. It never
/// goes darker than gold, so nothing reads as a dark edge beside the moon.
const LIGHT_RAMP: [(f32, [f32; 3]); 6] = [
    (0.00, [250.0, 249.0, 246.0]),
    (0.18, [252.0, 240.0, 204.0]),
    (0.42, [250.0, 222.0, 134.0]),
    (0.70, [242.0, 195.0, 60.0]),
    (0.88, [246.0, 192.0, 52.0]),
    (1.00, [250.0, 204.0, 84.0]),
];

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ramp(stops: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    for pair in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = (t - t0) / (t1 - t0);
            return std::array::from_fn(|i| c0[i] + (c1[i] - c0[i]) * f);
        }
    }
    stops[stops.len() - 1].1
}

/// A broad soft glow of gold at a screen fraction, to keep the black from
/// going flat far from the moon.
#[derive(Clone, Copy)]
struct Wash {
    cx: f32,
    cy: f32,
    radius: f32,
    amp: f32,
}

/// One composition. Lengths are fractions of the screen height; centres are
/// screen fractions (x of the width, y of the height).
#[derive(Clone, Copy)]
struct Scene {
    /// The glow's centre: the sun.
    sun: (f32, f32),
    /// Radius of a lit sun disc, 0 for a total eclipse (the moon is the sun).
    sun_r: f32,
    /// The moon's centre, as an offset from the sun in screen heights.
    moon_off: (f32, f32),
    moon_r: f32,
    /// Vertical reach of the corona relative to the horizontal (> 1 squeezes it flat).
    squash: f32,
    /// Corona: bright inner part and wide outer part (amplitude, e-fold length).
    inner: (f32, f32),
    outer: (f32, f32),
    /// Strength of the hot rim at the moon's edge (total eclipse only).
    rim: f32,
    /// A bead of light on the rim (diamond ring): angle and strength, 0 for none.
    bead: (f32, f32),
    washes: &'static [Wash],
}

impl Scene {
    fn moon_centre(&self, w: f32, h: f32) -> (f32, f32) {
        (
            self.sun.0 * w + self.moon_off.0 * h,
            self.sun.1 * h + self.moon_off.1 * h,
        )
    }

    /// How much light (unbounded, 0 is black) a pixel carries on the dark
    /// scheme, and how much of it the moon covers.
    fn sample(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
        let (sx, sy) = (self.sun.0 * w, self.sun.1 * h);
        let (dx, dy) = ((x - sx) / h, (y - sy) / h);
        let ds = dx.hypot(dy);
        let glow_r = if self.sun_r > 0.0 { self.sun_r } else { self.moon_r };
        // The corona stretches along the horizontal, like the equatorial streamers.
        let vert = if ds > 1e-6 { dy * dy / (ds * ds) } else { 0.0 };
        let u = (ds - glow_r).max(0.0) * (1.0 + (self.squash - 1.0) * vert);
        let mut light = self.inner.0 * (-u / self.inner.1).exp() + self.outer.0 * (-u / self.outer.1).exp();
        if self.sun_r > 0.0 {
            light += 0.45 * (1.0 - smooth(self.sun_r - 0.004, self.sun_r + 0.004, ds));
        }
        for g in self.washes {
            let d = ((x - g.cx * w).hypot(y - g.cy * h) / h / g.radius).min(1.0);
            light += g.amp * (1.0 - d).powf(1.8);
        }
        // The moon.
        let (mx, my) = self.moon_centre(w, h);
        let dm = ((x - mx) / h).hypot((y - my) / h);
        let cover = 1.0 - smooth(self.moon_r - 0.0012, self.moon_r + 0.0012, dm);
        if self.rim > 0.0 {
            let e = (dm - self.moon_r - 0.0016) / 0.0075;
            let mut k = self.rim;
            if self.bead.1 > 0.0 {
                // Brighter on the bead's side of the ring.
                let a = ((y - my) / h).atan2((x - mx) / h) - self.bead.0;
                k *= 0.62 + 0.38 * a.cos().max(0.0).powi(2);
                let bx = mx / h + self.moon_r * self.bead.0.cos();
                let by = my / h + self.moon_r * self.bead.0.sin();
                let bd = (x / h - bx).hypot(y / h - by) / 0.030;
                light += self.bead.1 * (-(bd * bd.sqrt())).exp();
            }
            light += k * (-(e * e)).exp();
        }
        (light, cover)
    }
}

const TOTALITY: Scene = Scene {
    sun: (0.665, 0.47),
    sun_r: 0.0,
    moon_off: (0.0, 0.0),
    moon_r: 0.25,
    squash: 1.45,
    inner: (1.45, 0.040),
    outer: (0.85, 0.30),
    rim: 1.5,
    bead: (-0.78, 2.4),
    washes: &[Wash {
        cx: 0.10,
        cy: 0.95,
        radius: 0.75,
        amp: 0.20,
    }],
};

/// The moon's limb across the bottom of the screen: gold sky above the arc.
const HORIZON: Scene = Scene {
    sun: (0.5, 1.62),
    sun_r: 0.0,
    moon_off: (0.0, 0.0),
    moon_r: 1.02,
    squash: 1.0,
    inner: (1.5, 0.050),
    outer: (0.78, 0.30),
    rim: 1.6,
    bead: (-1.22, 2.6),
    washes: &[],
};

/// A partial eclipse: a lit sun with the moon biting it, a gold crescent.
const CRESCENT: Scene = Scene {
    sun: (0.40, 0.50),
    sun_r: 0.31,
    moon_off: (0.115, -0.085),
    moon_r: 0.31,
    squash: 1.25,
    inner: (0.95, 0.050),
    outer: (0.50, 0.24),
    rim: 0.0,
    bead: (0.0, 0.0),
    washes: &[],
};

/// Name and composition. The first is the default; the rest are alternates
/// written by `--all` and not packaged.
const VARIANTS: [(&str, Scene); 3] = [
    ("totality", TOTALITY),
    ("horizon", HORIZON),
    ("crescent", CRESCENT),
];

fn shade(scene: &Scene, light: bool, x: f32, y: f32, w: f32, h: f32) -> [f32; 3] {
    let (l, cover) = scene.sample(x, y, w, h);
    // Tone-map the unbounded light onto the ramp: soft shoulder, no clipping.
    let t = 1.0 - (-l * 0.92).exp();
    if !light {
        let c = ramp(&DARK_RAMP, t);
        let black = DARK_RAMP[0].1;
        return std::array::from_fn(|i| c[i] * (1.0 - cover) + black[i] * 0.6 * cover);
    }
    let c = ramp(&LIGHT_RAMP, t);
    // The moon is the only ink: no outline or dark halo around the gold rim.
    std::array::from_fn(|i| c[i] * (1.0 - cover) + INK[i] * cover)
}

fn render(light: bool, scene: &Scene, w: usize, h: usize) -> Vec<[f32; 3]> {
    let (wf, hf) = (w as f32, h as f32);
    let mut img = Vec::with_capacity(w * h);
    for yi in 0..h {
        for xi in 0..w {
            let c = shade(scene, light, xi as f32 + 0.5, yi as f32 + 0.5, wf, hf);
            img.push(c.map(|v| (v / 255.0).clamp(0.0, 1.0)));
        }
    }
    img
}

/// Box-filter a full-size image to half size.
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

/// Quantise to 8 bits with a monochrome grain: one grey value per pixel, the
/// same on all three channels, spread over about one 8-bit step (triangular,
/// so the mean error is zero). That breaks the bands a smooth dark gradient makes.
fn quantise(img: &[[f32; 3]]) -> Vec<u8> {
    let mut rng = Pcg64::seeded(7);
    let mut rgb8 = Vec::with_capacity(img.len() * 3);
    for px in img {
        let n = rng.next_f32() + rng.next_f32() - 1.0;
        for v in px {
            rgb8.push((v * 255.0 + 0.5 + n * 0.75).floor().clamp(0.0, 255.0) as u8);
        }
    }
    rgb8
}

fn encode(img: &[[f32; 3]], w: usize, h: usize, path: &Path) -> Result<()> {
    let rgb8 = quantise(img);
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
///
/// Default: the totality pair, `eclipse-{dark,light}-{3840x2160,1920x1080}.png`.
/// `--all` also writes the other variants as `eclipse-<variant>-*`. `--preview`
/// writes every variant at 1920x1080 only (rendered directly, not downscaled).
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
        for (name, scene) in &VARIANTS {
            for (tag, light) in [("dark", false), ("light", true)] {
                let img = render(light, scene, 1920, 1080);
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

    for (i, (name, scene)) in VARIANTS.iter().enumerate() {
        if i > 0 && !all {
            break;
        }
        let tag_base = if i == 0 {
            "eclipse".to_string()
        } else {
            format!("eclipse-{name}")
        };
        for (tag, light) in [("dark", false), ("light", true)] {
            let big = render(light, scene, W, H);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn hue_deg(c: [f32; 3]) -> Option<f32> {
        let (r, g, b) = (c[0], c[1], c[2]);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        if mx - mn < 6.0 {
            return None; // grey: no hue
        }
        let d = mx - mn;
        let h = if mx == r {
            60.0 * ((g - b) / d)
        } else if mx == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Some(h.rem_euclid(360.0))
    }

    #[test]
    fn ramps_are_monotone_gold() {
        for stops in [DARK_RAMP.as_slice(), LIGHT_RAMP.as_slice()] {
            for s in stops.windows(2) {
                assert!(s[0].0 < s[1].0);
            }
            for (_, c) in stops {
                if let Some(h) = hue_deg(*c) {
                    assert!((35.0..=48.0).contains(&h), "stop {c:?} has hue {h}");
                }
            }
        }
        // Gold is the accent #f2c33c.
        assert_eq!(ramp(&DARK_RAMP, 0.70), [242.0, 195.0, 60.0]);
        assert_eq!(ramp(&LIGHT_RAMP, 0.70), [242.0, 195.0, 60.0]);
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for s in DARK_RAMP.windows(2) {
            assert!(luma(s[0].1) < luma(s[1].1));
        }
    }

    #[test]
    fn every_pixel_is_black_and_gold_only() {
        for (name, scene) in &VARIANTS {
            for light in [false, true] {
                let img = render(light, scene, 192, 108);
                for px in &img {
                    let c = px.map(|v| v * 255.0);
                    assert!(
                        c[0] >= c[1] - 0.01 && c[1] >= c[2] - 0.01,
                        "{name} light={light}: {c:?} is not warm"
                    );
                    if let Some(h) = hue_deg(c) {
                        assert!(
                            (34.0..=50.0).contains(&h),
                            "{name} light={light}: hue {h} at {c:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dark_has_black_and_gold_regions() {
        for (name, scene) in &VARIANTS {
            let img = render(false, scene, 192, 108);
            let luma = |c: &[f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            let dark = img.iter().filter(|c| luma(c) < 0.06).count() as f32 / img.len() as f32;
            let bright = img.iter().filter(|c| luma(c) > 0.55).count() as f32 / img.len() as f32;
            assert!(dark > 0.18, "{name}: only {dark} of the frame is black");
            assert!(bright > 0.01, "{name}: only {bright} of the frame is bright gold");
        }
    }

    #[test]
    fn moon_is_black_on_both_schemes() {
        let (w, h) = (480.0f32, 270.0f32);
        let (x, y) = (TOTALITY.sun.0 * w, TOTALITY.sun.1 * h);
        let dark = shade(&TOTALITY, false, x, y, w, h);
        let light = shade(&TOTALITY, true, x, y, w, h);
        assert!(dark.iter().all(|v| *v < 8.0), "{dark:?}");
        assert!(light.iter().all(|v| *v < 30.0), "{light:?}");
        // The far corners: black on dark, paper on light.
        let corner = shade(&TOTALITY, true, 2.0, 2.0, w, h);
        assert!(corner.iter().all(|v| *v > 225.0), "{corner:?}");
        let corner = shade(&TOTALITY, false, 2.0, 2.0, w, h);
        assert!(corner.iter().all(|v| *v < 40.0), "{corner:?}");
    }

    #[test]
    fn light_has_no_dark_outline_beside_the_moon() {
        // Walk outwards from the limb along many angles: every pixel past the
        // moon's antialiased edge is gold or paper, never ink or dark amber.
        let (w, h) = (1920.0f32, 1080.0f32);
        for (name, s) in &VARIANTS {
            let (mx, my) = s.moon_centre(w, h);
            for k in 0..48 {
                let a = k as f32 * std::f32::consts::TAU / 48.0;
                for i in 0..80 {
                    let r = (s.moon_r + 0.004 + i as f32 * 0.0015) * h;
                    let (x, y) = (mx + r * a.cos(), my + r * a.sin());
                    if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
                        continue;
                    }
                    if s.sample(x, y, w, h).1 > 0.0 {
                        continue; // under another disc (crescent)
                    }
                    let c = shade(s, true, x, y, w, h);
                    assert!(
                        c[1] > 170.0 && c[2] > 40.0,
                        "{name}: dark pixel {c:?} at angle {k}, step {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn render_is_deterministic_and_pinned() {
        let a = render(false, &TOTALITY, 96, 54);
        assert_eq!(a, render(false, &TOTALITY, 96, 54));
        // Pinned pixels (8-bit, before the grain) of the default dark composition
        // at 96x54: the moon, the rim, the corona and the far ground.
        let px = |x: usize, y: usize| a[y * 96 + x].map(|v| (v * 255.0).round() as u32);
        let got = [px(64, 25), px(64, 10), px(80, 25), px(2, 2)];
        assert_eq!(got, PINS);
    }

    /// Moon, rim, corona, far ground.
    const PINS: [[u32; 3]; 4] = [[4, 3, 1], [242, 195, 61], [207, 160, 44], [11, 8, 2]];

    #[test]
    fn grain_breaks_banding_and_is_grey() {
        // A slow ramp over three 8-bit steps: without grain every step is one
        // long run; with it the runs are broken up and the grain is grey.
        let n = 600;
        let img: Vec<[f32; 3]> = (0..n)
            .map(|i| {
                let v = (10.0 + 3.0 * i as f32 / n as f32) / 255.0;
                [v, v, v]
            })
            .collect();
        let q = quantise(&img);
        let mut flips = 0;
        for i in 1..n {
            if q[3 * i] != q[3 * (i - 1)] {
                flips += 1;
            }
            assert_eq!(q[3 * i], q[3 * i + 1]);
            assert_eq!(q[3 * i], q[3 * i + 2]);
        }
        assert!(flips > 20, "only {flips} transitions: banded");
        for i in 0..n {
            let want = 10.0 + 3.0 * i as f32 / n as f32;
            assert!((q[3 * i] as f32 - want).abs() <= 1.6, "pixel {i}");
        }
    }

    #[test]
    fn downscale_is_a_box_mean() {
        let big = vec![[0.0, 0.2, 1.0], [0.4, 0.2, 1.0], [0.4, 0.6, 0.0], [0.0, 0.6, 0.0]];
        let small = downscale(&big, 2, 2);
        assert_eq!(small.len(), 1);
        assert!((small[0][0] - 0.2).abs() < 1e-6);
        assert!((small[0][1] - 0.4).abs() < 1e-6);
        assert!((small[0][2] - 0.5).abs() < 1e-6);
    }
}
