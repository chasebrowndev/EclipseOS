// SPDX-License-Identifier: AGPL-3.0-only
//! The drawn icons as SVG, for the exported freedesktop icon theme.
//!
//! The geometry is not copied: [`svg`] walks the same [`ops`](super::paint::ops)
//! list the canvas painter walks, so a pane and the theme cannot drift.

use std::fmt::Write;

use super::paint::{ops, Op, Seg, Shape};
use super::Icon;
use crate::tokens::icon as tk;

/// The icon-theme contexts the export sorts icons into: the directory name
/// and the `Context=` value in `index.theme`.
pub const CONTEXTS: [(&str, &str); 7] = [
    ("actions", "Actions"),
    ("categories", "Categories"),
    ("devices", "Devices"),
    ("emblems", "Emblems"),
    ("mimetypes", "MimeTypes"),
    ("places", "Places"),
    ("status", "Status"),
];

/// The context directory (a key of [`CONTEXTS`]) an icon belongs in, by its
/// canonical name.
pub fn context(icon: Icon) -> &'static str {
    let n = icon.name();
    let starts = |ps: &[&str]| ps.iter().any(|p| n.starts_with(p));
    if starts(&["emblem-"]) {
        "emblems"
    } else if starts(&["folder", "user-home", "user-trash"]) && n != "folder-new" {
        "places"
    } else if n.ends_with("-x-generic") || starts(&["application-x-", "package-x-", "text-x-", "x-office-"]) {
        "mimetypes"
    } else if starts(&[
        "audio-speakers",
        "audio-headphones",
        "audio-headset",
        "audio-card",
    ]) || starts(&["video-display", "computer-", "input-", "phone", "drive-"])
    {
        "devices"
    } else if starts(&["preferences-system", "utilities-"]) && n != "preferences-system-notifications" {
        "categories"
    } else if starts(&[
        "audio-volume",
        "microphone",
        "network-",
        "dialog-",
        "weather-",
        "notifications",
        "preferences-system-notifications",
        "bluetooth",
        "power-profile",
        "software-update",
        "starred",
        "non-starred",
    ]) {
        "status"
    } else {
        "actions"
    }
}

/// A number with at most three decimals and no trailing zeros.
fn num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

fn segs_d(segs: &[Seg]) -> String {
    let mut d = String::new();
    for s in segs {
        if !d.is_empty() {
            d.push(' ');
        }
        let _ = match *s {
            Seg::Move(x, y) => write!(d, "M{} {}", num(x), num(y)),
            Seg::Line(x, y) => write!(d, "L{} {}", num(x), num(y)),
            Seg::Quad(a, b, x, y) => write!(d, "Q{} {} {} {}", num(a), num(b), num(x), num(y)),
            Seg::Cubic(a, b, c, e, x, y) => write!(
                d,
                "C{} {} {} {} {} {}",
                num(a),
                num(b),
                num(c),
                num(e),
                num(x),
                num(y)
            ),
            Seg::Close => write!(d, "Z"),
        };
    }
    d
}

fn element(op: &Op, ink: &str) -> String {
    let (paint, extra) = if op.fill {
        (format!("fill=\"{ink}\" stroke=\"none\""), "opacity")
    } else {
        (format!("fill=\"none\" stroke=\"{ink}\""), "stroke-opacity")
    };
    let ghost = if op.ghost {
        format!(" {extra}=\"{}\"", num(tk::GHOST))
    } else {
        String::new()
    };
    match &op.shape {
        Shape::Path(segs) => format!("<path d=\"{}\" {paint}{ghost}/>", segs_d(segs)),
        Shape::Rect { x, y, w, h, r } => format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" {paint}{ghost}/>",
            num(*x),
            num(*y),
            num(*w),
            num(*h),
            num(*r)
        ),
        Shape::Circle { cx, cy, r } => format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" {paint}{ghost}/>",
            num(*cx),
            num(*cy),
            num(*r)
        ),
        Shape::Arc {
            cx,
            cy,
            r,
            from,
            sweep,
        } => {
            let at = |deg: f32| {
                let a = deg.to_radians();
                (cx + r * a.cos(), cy + r * a.sin())
            };
            let (x0, y0) = at(*from);
            let (x1, y1) = at(from + sweep);
            let large = u8::from(sweep.abs() > 180.0);
            let dir = u8::from(*sweep > 0.0);
            format!(
                "<path d=\"M{} {} A{} {} 0 {large} {dir} {} {}\" {paint}{ghost}/>",
                num(x0),
                num(y0),
                num(*r),
                num(*r),
                num(x1),
                num(y1)
            )
        }
    }
}

/// One stroked shape as polylines, in grid units (a closed shape repeats its
/// first point).
fn flatten(shape: &Shape) -> Vec<Vec<(f32, f32)>> {
    fn arc_pts(cx: f32, cy: f32, r: f32, from: f32, sweep: f32) -> Vec<(f32, f32)> {
        let n = (sweep.abs() / 6.0).ceil().max(1.0) as usize;
        (0..=n)
            .map(|i| {
                let a = (from + sweep * i as f32 / n as f32).to_radians();
                (cx + r * a.cos(), cy + r * a.sin())
            })
            .collect()
    }
    match shape {
        Shape::Path(segs) => {
            let mut subs: Vec<Vec<(f32, f32)>> = Vec::new();
            let mut cur: Vec<(f32, f32)> = Vec::new();
            let mut at = (0.0, 0.0);
            for s in segs {
                match *s {
                    Seg::Move(x, y) => {
                        if cur.len() > 1 {
                            subs.push(std::mem::take(&mut cur));
                        }
                        cur = vec![(x, y)];
                        at = (x, y);
                    }
                    Seg::Line(x, y) => {
                        cur.push((x, y));
                        at = (x, y);
                    }
                    Seg::Quad(cx, cy, x, y) => {
                        for i in 1..=8 {
                            let t = i as f32 / 8.0;
                            let u = 1.0 - t;
                            cur.push((
                                u * u * at.0 + 2.0 * u * t * cx + t * t * x,
                                u * u * at.1 + 2.0 * u * t * cy + t * t * y,
                            ));
                        }
                        at = (x, y);
                    }
                    Seg::Cubic(a, b, c, d, x, y) => {
                        for i in 1..=12 {
                            let t = i as f32 / 12.0;
                            let u = 1.0 - t;
                            cur.push((
                                u * u * u * at.0 + 3.0 * u * u * t * a + 3.0 * u * t * t * c + t * t * t * x,
                                u * u * u * at.1 + 3.0 * u * u * t * b + 3.0 * u * t * t * d + t * t * t * y,
                            ));
                        }
                        at = (x, y);
                    }
                    Seg::Close => {
                        if let Some(&first) = cur.first() {
                            cur.push(first);
                            at = first;
                        }
                    }
                }
            }
            if cur.len() > 1 {
                subs.push(cur);
            }
            subs
        }
        Shape::Rect { x, y, w, h, r } => {
            let (x, y, w, h, r) = (*x, *y, *w, *h, *r);
            let mut pts = Vec::new();
            for (cx, cy, from) in [
                (x + w - r, y + r, -90.0),
                (x + w - r, y + h - r, 0.0),
                (x + r, y + h - r, 90.0),
                (x + r, y + r, 180.0),
            ] {
                pts.extend(arc_pts(cx, cy, r, from, 90.0));
            }
            pts.push(pts[0]);
            vec![pts]
        }
        Shape::Arc {
            cx,
            cy,
            r,
            from,
            sweep,
        } => vec![arc_pts(*cx, *cy, *r, *from, *sweep)],
        // A ring is emitted directly by the caller.
        Shape::Circle { .. } => Vec::new(),
    }
}

/// A round-capped segment `a`..`b` of half-width `r`, as one closed subpath.
/// Every capsule winds the same way, so a nonzero fill of many is their union.
fn capsule(a: (f32, f32), b: (f32, f32), r: f32) -> String {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 {
        return format!(
            "M{} {} a{} {} 0 1 0 {} 0 a{} {} 0 1 0 {} 0Z",
            num(a.0 - r),
            num(a.1),
            num(r),
            num(r),
            num(2.0 * r),
            num(r),
            num(r),
            num(-2.0 * r)
        );
    }
    let (nx, ny) = (-dy / len * r, dx / len * r);
    let rr = num(r);
    format!(
        "M{} {} L{} {} A{rr} {rr} 0 0 0 {} {} L{} {} A{rr} {rr} 0 0 0 {} {}Z",
        num(a.0 + nx),
        num(a.1 + ny),
        num(b.0 + nx),
        num(b.1 + ny),
        num(b.0 - nx),
        num(b.1 - ny),
        num(a.0 - nx),
        num(a.1 - ny),
        num(a.0 + nx),
        num(a.1 + ny)
    )
}

/// `icon` as a *symbolic* SVG: every stroke is turned into a filled outline
/// (a union of round-capped segments), because GTK recolours a symbolic icon
/// by overriding `fill` on `path`, `circle` and `rect`, and cannot recolour a
/// stroke on them. Same geometry as [`svg`], same ghost alpha.
pub fn svg_symbolic(icon: Icon) -> String {
    let g = num(tk::GRID);
    let half = tk::STROKE / 2.0;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{g}\" height=\"{g}\" viewBox=\"0 0 {g} {g}\">\n"
    );
    for op in ops(icon) {
        let alpha = if op.ghost {
            format!(" fill-opacity=\"{}\"", num(tk::GHOST))
        } else {
            String::new()
        };
        if op.fill {
            // Dots and solid shapes are already fills.
            out.push_str(
                &element(&op, "currentColor")
                    .replace("stroke=\"none\"", "")
                    .replace("opacity=", "fill-opacity="),
            );
            out.push('\n');
        } else if let Shape::Circle { cx, cy, r } = op.shape {
            let (ro, ri) = (r + half, (r - half).max(0.0));
            out.push_str(&format!(
                "<path fill=\"currentColor\" fill-rule=\"evenodd\"{alpha} d=\"M{} {} a{} {} 0 1 0 {} 0 a{} {} 0 1 0 {} 0Z M{} {} a{} {} 0 1 0 {} 0 a{} {} 0 1 0 {} 0Z\"/>\n",
                num(cx - ro), num(cy), num(ro), num(ro), num(2.0 * ro), num(ro), num(ro), num(-2.0 * ro),
                num(cx - ri), num(cy), num(ri), num(ri), num(2.0 * ri), num(ri), num(ri), num(-2.0 * ri),
            ));
        } else {
            let mut d = String::new();
            for sub in flatten(&op.shape) {
                for w in sub.windows(2) {
                    if !d.is_empty() {
                        d.push(' ');
                    }
                    d.push_str(&capsule(w[0], w[1], half));
                }
            }
            out.push_str(&format!("<path fill=\"currentColor\"{alpha} d=\"{d}\"/>\n"));
        }
    }
    out.push_str("</svg>\n");
    out
}

/// `icon` as a standalone SVG document on the 24-unit grid. `ink` is the
/// stroke and fill colour: `currentColor` for a symbolic icon, a hex colour
/// for a fixed one.
pub fn svg(icon: Icon, ink: &str) -> String {
    let g = num(tk::GRID);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{g}\" height=\"{g}\" viewBox=\"0 0 {g} {g}\">\n\
         <g stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n",
        num(tk::STROKE)
    );
    for op in ops(icon) {
        out.push_str(&element(&op, ink));
        out.push('\n');
    }
    out.push_str("</g>\n</svg>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_exports_well_formed_geometry() {
        for &i in Icon::ALL {
            let s = svg(i, "currentColor");
            assert!(s.contains("viewBox=\"0 0 24 24\""), "{i:?}");
            assert!(
                s.matches("<path").count() + s.matches("<rect").count() + s.matches("<circle").count() > 0
            );
            assert!(!s.contains("NaN") && !s.contains("inf"), "{i:?}");
            assert!(CONTEXTS.iter().any(|(d, _)| *d == context(i)), "{i:?}");
        }
    }

    #[test]
    fn a_ghosted_part_exports_at_the_ghost_alpha() {
        assert!(svg(Icon::WifiNone, "currentColor").contains("stroke-opacity=\"0.3\""));
        assert!(!svg(Icon::VolumeHigh, "currentColor").contains("opacity"));
    }

    #[test]
    fn a_symbolic_icon_has_no_strokes_for_gtk_to_miss() {
        for &i in Icon::ALL {
            let s = svg_symbolic(i);
            assert!(!s.contains("stroke"), "{i:?}");
            assert!(s.contains("fill=\"currentColor\""), "{i:?}");
            assert!(!s.contains("NaN"), "{i:?}");
        }
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(num(12.0), "12");
        assert_eq!(num(0.300_000_1), "0.3");
        assert_eq!(num(-0.0001), "0");
    }
}
