// SPDX-License-Identifier: AGPL-3.0-only
//! `trusted-sans`: pre-rasterise Onest for the trusted prompts (format TSN1).
//!
//! Port of the C `gen_sans` generator. Onest, proportional, three weights
//! (Regular, Medium, SemiBold), scales 1 to 3, printable ASCII. Output:
//! `sans-{1,2,3}x.bin` and `sans-metrics.txt` with the measured advances.
//! Integer advances, so layout is the same sum of whole pixels at every scale.
//!
//! File format `TSN1`: magic `TSN1`, then weights (3), glyph count (95), padx,
//! cell height, baseline row and scale, one byte each. Then 3 * 95 advance
//! bytes (1x px, weight-major), then the cells, weight-major then glyph: each
//! `(adv + 2 * padx) * s` wide and `16 * s` tall, one coverage byte per pixel.

use crate::ft::{Face, Library};
use anyhow::{bail, Context, Result};
use freetype::freetype_sys as ffi;
use std::fmt::Write as _;
use std::path::Path;

const PADX: i32 = 2;
const CELL_H: i32 = 16;
const BASE: i32 = 12;
const NG: usize = 95;
const PX: u32 = 13;
const FACES: [&str; 3] = ["Onest-Regular.ttf", "Onest-Medium.ttf", "Onest-SemiBold.ttf"];
const WN: [&str; 3] = ["Regular", "Medium", "SemiBold"];

/// Round half away from zero, as C `lround`.
fn lround(x: f64) -> i64 {
    x.round() as i64
}

/// `ec-assetgen trusted-sans <fontdir> <outdir>`. Returns the exit code: 3
/// when a glyph ink pixel fell outside its cell.
pub fn run(argv: &[String]) -> Result<i32> {
    let [fontdir, outdir] = argv else {
        bail!("usage: ec-assetgen trusted-sans <fontdir> <outdir>");
    };
    let outdir = Path::new(outdir);
    let lib = Library::new()?;
    let mut faces = Vec::with_capacity(3);
    for f in FACES {
        let path = Path::new(fontdir).join(f);
        faces.push(Face::open(&lib, &path).with_context(|| format!("no {}", path.display()))?);
    }

    let mut adv = [[0i32; NG]; 3];
    let mut metrics = String::new();
    writeln!(
        metrics,
        "# Onest, {PX} px at 1x, unhinted. adv1 = round(advance) in logical px."
    )?;
    writeln!(
        metrics,
        "# cell = (adv1 + 2*{PADX})*s wide, {CELL_H}*s tall, baseline row {BASE}*s."
    )?;
    for (w, face) in faces.iter().enumerate() {
        face.set_pixel_sizes(PX);
        let sm = face.size_metrics();
        writeln!(
            metrics,
            "# {} line metrics 1x: ascender {:.2} descender {:.2} height {:.2}",
            WN[w],
            sm.ascender as f64 / 64.0,
            sm.descender as f64 / 64.0,
            sm.height as f64 / 64.0
        )?;
        for (g, slot) in adv[w].iter_mut().enumerate() {
            if !face.load_char(0x20 + g as u64, ffi::FT_LOAD_NO_HINTING | ffi::FT_LOAD_NO_BITMAP) {
                bail!("load failed {:#x}", 0x20 + g);
            }
            let a = lround(face.glyph_linear_advance() as f64 / 65536.0);
            if !(0..=40).contains(&a) {
                bail!("advance out of range for {} U+{:04X}", WN[w], 0x20 + g);
            }
            *slot = a as i32;
        }
    }
    writeln!(metrics, "\nglyph  Regular Medium SemiBold")?;
    for (g, ((a0, a1), a2)) in adv[0].iter().zip(&adv[1]).zip(&adv[2]).enumerate() {
        let c = (0x20 + g) as u8 as char;
        writeln!(metrics, "0x{:02X} '{}'  {} {} {}", 0x20 + g, c, a0, a1, a2)?;
    }
    std::fs::write(outdir.join("sans-metrics.txt"), metrics)?;

    let mut clipped = 0u32;
    for s in 1..=3i32 {
        let mut out = Vec::new();
        out.extend_from_slice(&[
            b'T',
            b'S',
            b'N',
            b'1',
            3,
            NG as u8,
            PADX as u8,
            CELL_H as u8,
            BASE as u8,
            s as u8,
        ]);
        for row in &adv {
            out.extend(row.iter().map(|&a| a as u8));
        }
        for (w, face) in faces.iter().enumerate() {
            face.set_pixel_sizes(PX * s as u32);
            for (g, &a) in adv[w].iter().enumerate() {
                let cw = (a + 2 * PADX) * s;
                let ch = CELL_H * s;
                let mut cell = vec![0u8; (cw * ch) as usize];
                if !face.load_char(
                    0x20 + g as u64,
                    ffi::FT_LOAD_NO_HINTING | ffi::FT_LOAD_NO_BITMAP | ffi::FT_LOAD_RENDER,
                ) {
                    bail!("load failed {:#x}", 0x20 + g);
                }
                let b = face.slot_bitmap();
                let ox = PADX * s + b.left;
                let oy = BASE * s - b.top;
                for r in 0..b.h {
                    for k in 0..b.w {
                        let v = b.buf[(r * b.w + k) as usize];
                        let (x, y) = (ox + k, oy + r);
                        if x < 0 || x >= cw || y < 0 || y >= ch {
                            if v != 0 {
                                clipped += 1;
                                eprintln!(
                                    "CLIP {} '{}' s{} at {},{}",
                                    WN[w],
                                    (0x20 + g) as u8 as char,
                                    s,
                                    x,
                                    y
                                );
                            }
                            continue;
                        }
                        cell[(y * cw + x) as usize] = v;
                    }
                }
                out.extend_from_slice(&cell);
            }
        }
        std::fs::write(outdir.join(format!("sans-{s}x.bin")), out)?;
    }
    eprintln!("clipped pixels: {clipped}");
    Ok(if clipped > 0 { 3 } else { 0 })
}
