// SPDX-License-Identifier: AGPL-3.0-only
//! `hud-atlas`: rasterise one HUD atlas (format `HUD3`) for the compositor.
//!
//! The compositor has no font engine (ADR 0009), so the face is rasterised
//! here, once, and the 8-bit coverage is checked in and compiled in with
//! `include_bytes!`. Proportional faces: every glyph carries its own advance,
//! measured at the nominal `--px` size whatever `--scale` rasterises at.
//!
//! ```text
//! ec-assetgen hud-atlas --font F --px N --scale S --charset C --out O
//!                       [--fallback G] [--embolden PX]
//! ```
//!
//! `--font` is the primary face; every codepoint it carries comes from it.
//! `--fallback` is a second face for codepoints the primary lacks (Onest has
//! no Greek or maths; the monospace fallback fills in). A codepoint in neither is a
//! hard error. `--scale` (1 or 2) is the raster scale: glyph bitmaps are drawn
//! at `px * scale`, the advance table is unchanged. `--embolden` is extra stem
//! width at 1x in pixels (default 0).
//!
//! `--charset` is the cell order, one entry per line (`#` comments):
//!
//! * `XXXX`: one codepoint (hex, no prefix);
//! * `XXXX-YYYY`: an inclusive run;
//! * `PPPP=B+M`: a composed cell, base letter `B` with combining mark `M`,
//!   drawn at private-use `PPPP`. The mark is centred over the base's advance
//!   box and lifted clear of a tall base.
//!
//! File format `HUD3` (little endian):
//!
//! * `0..4`: magic `HUD3`;
//! * `4`: cell width (px); `5`: cell height (px);
//! * `6`: margin (px left of the pen inside each cell);
//! * `7`: ascent (px, baseline from the cell's top row);
//! * `8..8+2N`: N advances, u16, in 1/64 logical (1x) px, cell order;
//! * then N cells of `cell_w * cell_h` coverage bytes, row-major, top first.
//!
//! A glyph's pen is its cell's column `margin`; ink sits at `margin + left
//! bearing`. Cell width fits the widest ink in the set. Kerning is not applied.
//! The advance table keeps the output reusable for any face and charset.

use crate::ft::{Bitmap, FT_Pos, Face, Library};
use anyhow::{bail, Context, Result};
use freetype::freetype_sys as ffi;
use std::path::{Path, PathBuf};

/// FT_LOAD_NO_SCALE | FT_LOAD_NO_HINTING, as the C advance lookup used.
const ADVANCE_FLAGS: i32 = ffi::FT_LOAD_NO_SCALE | ffi::FT_LOAD_NO_HINTING;
/// Base and mark rasterisation: no bitmaps, light hinting.
const STYLED_FLAGS: i32 = ffi::FT_LOAD_NO_BITMAP | ffi::FT_LOAD_TARGET_LIGHT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Plain(u64),
    Composed { base: u64, mark: u64 },
}

impl Entry {
    fn base(self) -> u64 {
        match self {
            Entry::Plain(c) => c,
            Entry::Composed { base, .. } => base,
        }
    }
}

struct Args {
    font: PathBuf,
    fallback: Option<PathBuf>,
    charset: PathBuf,
    out: PathBuf,
    px: f64,
    scale: i32,
    embolden: f64,
}

/// Round half away from zero, as C `lround`.
fn lround(x: f64) -> i64 {
    x.round() as i64
}

pub fn run(argv: &[String]) -> Result<i32> {
    let args = parse_args(argv)?;
    let set = parse_charset(&args.charset)?;
    let lib = Library::new()?;

    let prim =
        Face::open(&lib, &args.font).with_context(|| format!("cannot open {}", args.font.display()))?;
    let fall = match &args.fallback {
        Some(p) => Some(Face::open(&lib, p).with_context(|| format!("cannot open {}", p.display()))?),
        None => None,
    };
    let scale = args.scale;
    let px = args.px;
    let size = lround(px * scale as f64 * 64.0);
    prim.set_char_size(size);
    if let Some(f) = &fall {
        f.set_char_size(size);
    }
    let bold: FT_Pos = if args.embolden > 0.0 {
        lround(args.embolden * scale as f64 * 64.0)
    } else {
        0
    };

    let em = prim.units_per_em() as f64;
    let mut asc = (prim.ascender() as f64 / em * px * scale as f64).ceil() as i32;
    let mut desc = ((-(prim.descender() as i32)) as f64 / em * px * scale as f64).ceil() as i32;

    let mut adv: Vec<u16> = Vec::with_capacity(set.len());
    let mut bm: Vec<Bitmap> = Vec::with_capacity(set.len());
    let (mut minl, mut maxr) = (0i32, 0i32);
    for e in &set {
        let base = e.base();
        let f = pick(&prim, fall.as_ref(), base)
            .with_context(|| format!("no glyph in any face for U+{base:04X}"))?;
        // Advance in design units, scaled to 1/64 logical px at --px.
        if !f.load_char(base, ADVANCE_FLAGS) {
            bail!("load failed U+{base:04X}");
        }
        let a64 = f.glyph_hori_advance() as f64 * px * 64.0 / f.units_per_em() as f64;
        adv.push(lround(a64) as u16);

        load_styled(f, base, bold).with_context(|| format!("render failed U+{base:04X}"))?;
        let mut b = f
            .render(ffi::FT_RENDER_MODE_LIGHT)
            .with_context(|| format!("render failed U+{base:04X}"))?;
        if let Entry::Composed { mark, .. } = *e {
            // The base's control box, before the mark replaces the slot.
            let (_, _, _, base_ymax) = f.glyph_cbox();
            if f.char_index(mark) == 0 {
                bail!("face lacks mark U+{mark:04X}");
            }
            load_styled(f, mark, bold).with_context(|| format!("load failed U+{mark:04X}"))?;
            let (mx0, my0, mx1, _my1) = f.glyph_cbox();
            // Marks are zero-advance overlays with ink left of the pen: put the
            // mark's ink centre on the base's advance-box centre.
            let dx = lround(a64 * scale as f64 / 2.0) - (mx0 + mx1) / 2;
            let gap = scale as FT_Pos * 64;
            let dy = if my0 < base_ymax + gap {
                base_ymax + gap - my0
            } else {
                0
            };
            f.translate(dx, dy);
            let mk = f
                .render(ffi::FT_RENDER_MODE_LIGHT)
                .with_context(|| format!("render failed U+{mark:04X}"))?;
            b = merge(b, mk);
        }
        // The line box is the face's own ascent/descent, grown to hold the
        // tallest and deepest glyph of the set (a cedilla, a ring).
        if b.top > asc {
            asc = b.top;
        }
        if b.h - b.top > desc {
            desc = b.h - b.top;
        }
        if b.left < minl {
            minl = b.left;
        }
        if b.left + b.w > maxr {
            maxr = b.left + b.w;
        }
        bm.push(b);
    }
    let ch = asc + desc;
    let margin = -minl + 1;
    let cw = margin + maxr + 1;
    if cw > 255 || ch > 255 || margin > 255 || asc > 255 {
        bail!("cell too large");
    }

    let mut out = Vec::with_capacity(8 + 2 * adv.len() + (cw * ch) as usize * bm.len());
    out.extend_from_slice(b"HUD3");
    out.extend_from_slice(&[cw as u8, ch as u8, margin as u8, asc as u8]);
    for a in &adv {
        out.extend_from_slice(&a.to_le_bytes());
    }
    for b in &bm {
        let mut cell = vec![0u8; (cw * ch) as usize];
        for y in 0..b.h {
            for x in 0..b.w {
                let ty = asc - b.top + y;
                let tx = margin + b.left + x;
                if !(0..ch).contains(&ty) || !(0..cw).contains(&tx) {
                    bail!("glyph ink outside its cell");
                }
                cell[(ty * cw + tx) as usize] = b.buf[(y * b.w + x) as usize];
            }
        }
        out.extend_from_slice(&cell);
    }
    std::fs::write(&args.out, &out).with_context(|| format!("cannot write {}", args.out.display()))?;
    println!(
        "{}: {} glyphs, cell {}x{} margin {} ascent {}",
        args.out.display(),
        set.len(),
        cw,
        ch,
        margin,
        asc
    );
    Ok(0)
}

fn pick<'a>(prim: &'a Face, fall: Option<&'a Face>, cp: u64) -> Option<&'a Face> {
    if prim.char_index(cp) != 0 {
        return Some(prim);
    }
    match fall {
        Some(f) if f.char_index(cp) != 0 => Some(f),
        _ => None,
    }
}

/// Load `cp` from `face` at its current size and style it.
fn load_styled(face: &Face, cp: u64, embolden: FT_Pos) -> Result<()> {
    if !face.load_char(cp, STYLED_FLAGS) {
        bail!("load failed");
    }
    if embolden > 0 {
        face.embolden_translate(embolden, -embolden / 2, 0);
    }
    Ok(())
}

/// Union of two bitmaps, coverage combined with max().
fn merge(a: Bitmap, m: Bitmap) -> Bitmap {
    let l = a.left.min(m.left);
    let t = a.top.max(m.top);
    let r = (a.left + a.w).max(m.left + m.w);
    let bt = (a.top - a.h).min(m.top - m.h);
    let (w, h) = (r - l, t - bt);
    let mut buf = vec![0u8; (w * h) as usize];
    for src in [&a, &m] {
        for y in 0..src.h {
            for x in 0..src.w {
                let v = src.buf[(y * src.w + x) as usize];
                let idx = ((t - src.top + y) * w + (src.left - l + x)) as usize;
                if v > buf[idx] {
                    buf[idx] = v;
                }
            }
        }
    }
    Bitmap {
        left: l,
        top: t,
        w,
        h,
        buf,
    }
}

fn parse_args(argv: &[String]) -> Result<Args> {
    let mut font = None;
    let mut fallback = None;
    let mut charset = None;
    let mut out = None;
    let mut px = 0.0;
    let mut scale = 1;
    let mut embolden = 0.0;
    let mut it = argv.iter();
    while let Some(k) = it.next() {
        let v = it.next().map(String::as_str).unwrap_or("");
        match k.as_str() {
            "--font" => font = Some(PathBuf::from(v)),
            "--fallback" => fallback = Some(PathBuf::from(v)),
            "--charset" => charset = Some(PathBuf::from(v)),
            "--out" => out = Some(PathBuf::from(v)),
            "--px" => px = v.parse().unwrap_or(0.0),
            "--scale" => scale = v.parse().unwrap_or(0),
            "--embolden" => embolden = v.parse().unwrap_or(0.0),
            other => bail!("unknown option {other}"),
        }
    }
    match (font, charset, out) {
        (Some(font), Some(charset), Some(out)) if px > 0.0 && scale >= 1 => Ok(Args {
            font,
            fallback,
            charset,
            out,
            px,
            scale,
            embolden,
        }),
        _ => bail!(
            "usage: ec-assetgen hud-atlas --font F --px N --scale S --charset C --out O \
             [--fallback G] [--embolden PX]"
        ),
    }
}

/// The charset file: one entry per line, `#` comments. See charset.txt.
fn parse_charset(path: &Path) -> Result<Vec<Entry>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let s = line.trim_start_matches([' ', '\t']);
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let (a, rest) = hex_prefix(s).with_context(|| format!("bad charset line: {line}"))?;
        if let Some(rest) = rest.strip_prefix('=') {
            let (b, rest) = hex_prefix(rest).with_context(|| format!("bad charset line: {line}"))?;
            let m = rest
                .strip_prefix('+')
                .and_then(hex_prefix)
                .with_context(|| format!("bad charset line: {line}"))?
                .0;
            out.push(Entry::Composed { base: b, mark: m });
        } else if let Some(rest) = rest.strip_prefix('-') {
            let (b, _) = hex_prefix(rest).with_context(|| format!("bad charset line: {line}"))?;
            for c in a..=b {
                out.push(Entry::Plain(c));
            }
        } else {
            out.push(Entry::Plain(a));
        }
    }
    Ok(out)
}

/// Leading hex number of `s` and the remainder, as `sscanf("%lx")`.
fn hex_prefix(s: &str) -> Option<(u64, &str)> {
    let n = s.bytes().take_while(|b| b.is_ascii_hexdigit()).count();
    if n == 0 {
        return None;
    }
    let v = u64::from_str_radix(&s[..n], 16).ok()?;
    Some((v, &s[n..]))
}
