// SPDX-License-Identifier: AGPL-3.0-only
//! The strokes of every icon, on the 24-unit grid of [`tokens::icon`].
//!
//! Coordinates are grid units, x right and y down, the live area 2.5..21.5.
//! Angles are degrees, 0 at 3 o'clock and increasing clockwise on screen.
//!
//! Each icon is first *described* as a list of [`Op`]s in grid units by
//! [`ops`]. The canvas painter ([`paint`]) and the SVG writer
//! (`icons::svg`) both consume that one description, so the in-pane icons and
//! the exported icon theme cannot drift apart.

use std::f32::consts::PI;

use iced::widget::canvas::{path::Arc, Frame, LineCap, LineJoin, Path, Stroke};
use iced::{border, Color, Point, Radians, Size};

use super::Icon;
use crate::tokens::icon as tk;

/// One path segment, in grid units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// A shape, in grid units.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Path(Vec<Seg>),
    /// A rounded rectangle: top-left corner, size, corner radius.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
    },
    /// A circular arc from `from` degrees through `sweep` degrees (positive
    /// is clockwise on screen).
    Arc {
        cx: f32,
        cy: f32,
        r: f32,
        from: f32,
        sweep: f32,
    },
}

/// One drawing operation: a stroked (or, for dots and solid shapes, filled)
/// shape, drawn at [`tk::GHOST`] of the ink's alpha when `ghost` is set.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    pub shape: Shape,
    pub fill: bool,
    pub ghost: bool,
}

/// A path under construction.
#[derive(Default)]
struct PathB {
    segs: Vec<Seg>,
}

impl PathB {
    fn move_to(&mut self, p: (f32, f32)) {
        self.segs.push(Seg::Move(p.0, p.1));
    }

    fn line_to(&mut self, p: (f32, f32)) {
        self.segs.push(Seg::Line(p.0, p.1));
    }

    fn quad(&mut self, c: (f32, f32), p: (f32, f32)) {
        self.segs.push(Seg::Quad(c.0, c.1, p.0, p.1));
    }

    fn cubic(&mut self, c1: (f32, f32), c2: (f32, f32), p: (f32, f32)) {
        self.segs.push(Seg::Cubic(c1.0, c1.1, c2.0, c2.1, p.0, p.1));
    }

    fn close(&mut self) {
        self.segs.push(Seg::Close);
    }
}

/// The recorder every icon draws into.
struct Pen {
    ops: Vec<Op>,
    /// Draw the following parts at [`tk::GHOST`] of the ink's alpha.
    ghost: bool,
}

impl Pen {
    fn push(&mut self, shape: Shape, fill: bool) {
        self.ops.push(Op {
            shape,
            fill,
            ghost: self.ghost,
        });
    }

    fn stroke_segs(&mut self, segs: Vec<Seg>) {
        self.push(Shape::Path(segs), false);
    }

    /// An open polyline.
    fn line(&mut self, pts: &[(f32, f32)]) {
        let s = poly(pts, false, 0.0);
        self.stroke_segs(s);
    }

    /// A polygon, its corners rounded to `r` grid units.
    fn shape(&mut self, pts: &[(f32, f32)], r: f32) {
        let s = poly(pts, true, r);
        self.stroke_segs(s);
    }

    /// A solid polygon, its corners rounded to `r` grid units.
    fn solid(&mut self, pts: &[(f32, f32)], r: f32) {
        let s = poly(pts, true, r);
        self.push(Shape::Path(s), true);
    }

    /// An open polyline, its inner corners rounded to `r` grid units.
    fn bend(&mut self, pts: &[(f32, f32)], r: f32) {
        let s = poly(pts, false, r);
        self.stroke_segs(s);
    }

    /// A rounded box, stroked.
    fn boxed(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32) {
        let r = r.min(w / 2.0).min(h / 2.0);
        self.push(Shape::Rect { x, y, w, h, r }, false);
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32) {
        self.push(Shape::Circle { cx, cy, r }, false);
    }

    /// An arc from `from` degrees through `sweep` degrees (negative is
    /// counter-clockwise).
    fn arc(&mut self, cx: f32, cy: f32, r: f32, from: f32, sweep: f32) {
        self.push(
            Shape::Arc {
                cx,
                cy,
                r,
                from,
                sweep,
            },
            false,
        );
    }

    /// A solid dot of radius `r` grid units.
    fn dot(&mut self, cx: f32, cy: f32, r: f32) {
        self.push(Shape::Circle { cx, cy, r }, true);
    }

    /// A free path.
    fn path(&mut self, f: impl FnOnce(&mut PathB)) {
        let mut b = PathB::default();
        f(&mut b);
        self.stroke_segs(b.segs);
    }

    fn slash(&mut self) {
        self.line(&[(4.0, 3.5), (20.0, 20.5)]);
    }
}

/// A polyline or polygon as segments; corners rounded to `r` grid units.
fn poly(pts: &[(f32, f32)], close: bool, r: f32) -> Vec<Seg> {
    let n = pts.len();
    let mut b = PathB::default();
    if r <= 0.0 {
        for (i, &(x, y)) in pts.iter().enumerate() {
            if i == 0 {
                b.move_to((x, y));
            } else {
                b.line_to((x, y));
            }
        }
        if close {
            b.close();
        }
        return b.segs;
    }
    // Each corner is cut back along both edges and bridged with a
    // quadratic through the vertex; the cut never passes an edge's
    // midpoint, so short edges stay straight.
    let toward = |from: (f32, f32), to: (f32, f32), d: f32| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let len = (dx * dx + dy * dy).sqrt().max(f32::EPSILON);
        let t = d.min(len / 2.0) / len;
        (from.0 + dx * t, from.1 + dy * t)
    };
    for i in 0..n {
        let cur = pts[i];
        let corner = close || (i > 0 && i + 1 < n);
        if !corner {
            if i == 0 {
                b.move_to(cur);
            } else {
                b.line_to(cur);
            }
            continue;
        }
        let prev = pts[(i + n - 1) % n];
        let next = pts[(i + 1) % n];
        let a = toward(cur, prev, r);
        let c = toward(cur, next, r);
        if i == 0 {
            b.move_to(a);
        } else {
            b.line_to(a);
        }
        b.quad(cur, c);
    }
    if close {
        b.close();
    }
    b.segs
}

/// Where `deg` lands on a circle.
fn on(cx: f32, cy: f32, r: f32, deg: f32) -> (f32, f32) {
    let a = deg.to_radians();
    (cx + r * a.cos(), cy + r * a.sin())
}

/// The arrowhead at the clockwise end of an arc: two strokes back from the
/// tip, a quarter turn apart.
fn head(p: &mut Pen, cx: f32, cy: f32, r: f32, end_deg: f32, len: f32) {
    let tip = on(cx, cy, r, end_deg);
    let a = end_deg.to_radians();
    // The clockwise tangent at the tip, and its reverse.
    let back = (a.sin(), -a.cos());
    let wing = |sign: f32| {
        let (s, c) = ((PI / 4.0).sin(), (PI / 4.0).cos());
        let (rx, ry) = (back.0 * c - sign * back.1 * s, sign * back.0 * s + back.1 * c);
        (tip.0 + len * rx, tip.1 + len * ry)
    };
    p.line(&[wing(1.0), tip, wing(-1.0)]);
}

/// Describe `icon` as drawing operations in grid units.
/// [`head`] for the counter-clockwise end of an arc.
fn head_ccw(p: &mut Pen, cx: f32, cy: f32, r: f32, end_deg: f32, len: f32) {
    let tip = on(cx, cy, r, end_deg);
    let a = end_deg.to_radians();
    // The counter-clockwise tangent at the tip, and its reverse.
    let back = (-a.sin(), a.cos());
    let wing = |sign: f32| {
        let (s, c) = ((PI / 4.0).sin(), (PI / 4.0).cos());
        let (rx, ry) = (back.0 * c - sign * back.1 * s, sign * back.0 * s + back.1 * c);
        (tip.0 + len * rx, tip.1 + len * ry)
    };
    p.line(&[wing(1.0), tip, wing(-1.0)]);
}

/// Describe `icon` as drawing operations in grid units.
pub fn ops(icon: Icon) -> Vec<Op> {
    let mut p = Pen {
        ops: Vec::new(),
        ghost: false,
    };
    draw(&mut p, icon);
    p.ops
}

fn path_of(segs: &[Seg], k: f32) -> Path {
    let at = |x: f32, y: f32| Point::new(x * k, y * k);
    Path::new(|b| {
        for s in segs {
            match *s {
                Seg::Move(x, y) => b.move_to(at(x, y)),
                Seg::Line(x, y) => b.line_to(at(x, y)),
                Seg::Quad(cx, cy, x, y) => b.quadratic_curve_to(at(cx, cy), at(x, y)),
                Seg::Cubic(a, b1, c, d, x, y) => b.bezier_curve_to(at(a, b1), at(c, d), at(x, y)),
                Seg::Close => b.close(),
            }
        }
    })
}

/// Paint `icon` into the `side` px square at the frame's origin, in `ink`.
pub fn paint(frame: &mut Frame, side: f32, icon: Icon, ink: Color) {
    let k = side / tk::GRID;
    let w = (tk::STROKE * k).max(tk::STROKE_MIN_PX);
    for op in ops(icon) {
        let color = if op.ghost { ink.scale_alpha(tk::GHOST) } else { ink };
        let path = match &op.shape {
            Shape::Path(segs) => path_of(segs, k),
            Shape::Rect { x, y, w, h, r } => Path::rounded_rectangle(
                Point::new(x * k, y * k),
                Size::new(w * k, h * k),
                border::Radius::from(r * k),
            ),
            Shape::Circle { cx, cy, r } => Path::circle(Point::new(cx * k, cy * k), r * k),
            Shape::Arc {
                cx,
                cy,
                r,
                from,
                sweep,
            } => Path::new(|b| {
                b.arc(Arc {
                    center: Point::new(cx * k, cy * k),
                    radius: r * k,
                    start_angle: Radians(from.to_radians()),
                    end_angle: Radians((from + sweep).to_radians()),
                });
            }),
        };
        if op.fill {
            frame.fill(&path, color);
        } else {
            frame.stroke(
                &path,
                Stroke::default()
                    .with_color(color)
                    .with_width(w)
                    .with_line_cap(LineCap::Round)
                    .with_line_join(LineJoin::Round),
            );
        }
    }
}

fn draw(p: &mut Pen, icon: Icon) {
    let r = tk::CORNER;
    match icon {
        // ---- sound
        Icon::VolumeMuted => {
            speaker(p);
            p.line(&[(15.5, 9.5), (20.5, 14.5)]);
            p.line(&[(20.5, 9.5), (15.5, 14.5)]);
        }
        Icon::VolumeLow => {
            speaker(p);
            waves(p, 1);
        }
        Icon::VolumeMedium => {
            speaker(p);
            waves(p, 2);
        }
        Icon::VolumeHigh => {
            speaker(p);
            waves(p, 3);
        }
        Icon::Mic | Icon::MicMuted => {
            p.boxed(9.0, 2.5, 6.0, 11.5, 3.0);
            p.arc(12.0, 11.0, 6.5, 0.0, 180.0);
            p.line(&[(12.0, 17.5), (12.0, 21.0)]);
            p.line(&[(8.5, 21.0), (15.5, 21.0)]);
            if icon == Icon::MicMuted {
                p.slash();
            }
        }
        Icon::Speakers => {
            p.boxed(5.5, 2.5, 13.0, 19.0, r);
            p.dot(12.0, 7.2, 1.2);
            p.circle(12.0, 14.5, 3.8);
        }
        Icon::Headphones => {
            headband(p, 12.0);
        }
        Icon::Headset => {
            headband(p, 10.0);
            p.path(|b| {
                b.move_to((5.5, 16.5));
                b.quad((5.5, 20.5), (10.0, 20.5));
            });
            p.dot(11.8, 20.5, 1.1);
        }
        Icon::Display => {
            p.boxed(3.0, 4.5, 18.0, 12.0, 2.0);
            p.line(&[(12.0, 16.5), (12.0, 20.0)]);
            p.line(&[(8.0, 20.5), (16.0, 20.5)]);
        }
        Icon::Laptop => {
            p.boxed(5.0, 4.5, 14.0, 10.5, 2.0);
            p.boxed(2.5, 17.2, 19.0, 2.6, 1.3);
        }
        Icon::AudioCard => {
            p.boxed(3.0, 6.0, 18.0, 12.0, r);
            for (x, a, b) in [
                (8.0, 10.5, 13.5),
                (11.0, 9.0, 15.0),
                (14.0, 10.0, 14.0),
                (17.0, 11.0, 13.0),
            ] {
                p.line(&[(x, a), (x, b)]);
            }
        }

        // ---- bluetooth and devices
        Icon::Bluetooth | Icon::BluetoothConnected | Icon::BluetoothOff => {
            p.line(&[
                (7.0, 7.5),
                (17.0, 16.5),
                (12.0, 21.0),
                (12.0, 3.0),
                (17.0, 7.5),
                (7.0, 16.5),
            ]);
            if icon == Icon::BluetoothConnected {
                p.dot(3.6, 12.0, 1.0);
                p.dot(20.4, 12.0, 1.0);
            }
            if icon == Icon::BluetoothOff {
                p.slash();
            }
        }
        Icon::Gamepad => {
            p.boxed(2.5, 6.5, 19.0, 11.0, 5.5);
            p.line(&[(6.0, 12.0), (10.0, 12.0)]);
            p.line(&[(8.0, 10.0), (8.0, 14.0)]);
            p.dot(15.2, 13.2, 1.0);
            p.dot(18.0, 10.8, 1.0);
        }
        Icon::Keyboard => {
            p.boxed(2.5, 5.5, 19.0, 13.0, r);
            for y in [9.3, 12.3] {
                for x in [6.2, 9.4, 12.6, 15.8] {
                    p.dot(x, y, 0.75);
                }
            }
            p.line(&[(8.0, 15.5), (16.0, 15.5)]);
        }
        Icon::Mouse => {
            p.boxed(6.5, 2.5, 11.0, 19.0, 5.5);
            p.line(&[(6.5, 10.0), (17.5, 10.0)]);
            p.line(&[(12.0, 2.5), (12.0, 10.0)]);
        }
        Icon::Phone => {
            p.boxed(6.5, 2.5, 11.0, 19.0, r);
            p.line(&[(10.5, 5.5), (13.5, 5.5)]);
            p.dot(12.0, 18.4, 0.8);
        }

        // ---- network
        Icon::WifiNone => wifi(p, 0, false),
        Icon::WifiWeak => wifi(p, 1, false),
        Icon::WifiOk => wifi(p, 2, false),
        Icon::WifiGood | Icon::WifiExcellent => wifi(p, 3, false),
        Icon::WifiOff => wifi(p, 0, true),
        Icon::Wired => {
            p.boxed(8.5, 3.5, 7.0, 5.0, 1.4);
            p.boxed(2.5, 15.5, 7.0, 5.0, 1.4);
            p.boxed(14.5, 15.5, 7.0, 5.0, 1.4);
            p.line(&[(12.0, 8.5), (12.0, 12.0)]);
            p.bend(&[(6.0, 15.5), (6.0, 12.0), (18.0, 12.0), (18.0, 15.5)], 1.5);
        }
        Icon::Lock => {
            p.boxed(4.5, 10.5, 15.0, 10.5, r);
            p.path(|b| {
                b.move_to((7.8, 10.5));
                b.line_to((7.8, 8.0));
                arc_to(b, (12.0, 8.0, 4.2), PI, PI);
                b.line_to((16.2, 10.5));
            });
            p.dot(12.0, 15.6, 1.2);
        }
        Icon::Key => {
            p.circle(7.0, 12.0, 3.8);
            p.line(&[(10.8, 12.0), (21.0, 12.0)]);
            p.line(&[(17.5, 12.0), (17.5, 15.5)]);
            p.line(&[(21.0, 12.0), (21.0, 14.5)]);
        }

        // ---- notifications and status
        Icon::Bell | Icon::BellOff => {
            p.path(|b| {
                b.move_to((4.5, 17.5));
                b.line_to((6.5, 15.5));
                b.line_to((6.5, 10.5));
                arc_to(b, (12.0, 10.5, 5.5), PI, PI);
                b.line_to((17.5, 15.5));
                b.line_to((19.5, 17.5));
                b.close();
            });
            p.arc(12.0, 17.5, 2.2, 0.0, 180.0);
            p.line(&[(12.0, 3.2), (12.0, 5.0)]);
            if icon == Icon::BellOff {
                p.slash();
            }
        }
        Icon::Moon => {
            // A circle of r 9 cut by a smaller one, as two curves.
            p.path(|b| {
                let s = on(12.0, 12.0, 9.0, 5.0);
                b.move_to((s.0, s.1));
                arc_to(b, (12.0, 12.0, 9.0), 5.0_f32.to_radians(), 260.0_f32.to_radians());
                b.quad((7.7, 16.3), (21.0, 12.8));
                b.close();
            });
        }
        Icon::Sun => {
            p.circle(12.0, 12.0, 4.2);
            for i in 0..8 {
                let d = i as f32 * 45.0;
                p.line(&[on(12.0, 12.0, 7.3, d), on(12.0, 12.0, 9.6, d)]);
            }
        }
        Icon::Cloud => cloud(p),
        Icon::Warning => {
            p.shape(&[(12.0, 3.5), (21.5, 20.0), (2.5, 20.0)], 1.6);
            p.line(&[(12.0, 9.5), (12.0, 14.0)]);
            p.dot(12.0, 17.0, 0.95);
        }
        Icon::Error => {
            p.circle(12.0, 12.0, 9.0);
            p.line(&[(8.8, 8.8), (15.2, 15.2)]);
            p.line(&[(15.2, 8.8), (8.8, 15.2)]);
        }
        Icon::Info => {
            p.circle(12.0, 12.0, 9.0);
            p.line(&[(12.0, 11.0), (12.0, 16.5)]);
            p.dot(12.0, 7.9, 0.95);
        }
        Icon::Question => {
            p.circle(12.0, 12.0, 9.0);
            p.path(|b| {
                b.move_to((9.4, 10.0));
                arc_to(b, (12.0, 10.0, 2.6), PI, PI + 0.75);
                b.quad((12.0, 12.6), (12.0, 13.8));
            });
            p.dot(12.0, 16.8, 0.95);
        }

        // ---- power
        Icon::Power => {
            p.arc(12.0, 12.0, 8.2, -50.0, 280.0);
            p.line(&[(12.0, 3.0), (12.0, 11.5)]);
        }
        Icon::LogOut => {
            p.bend(&[(10.0, 3.5), (5.5, 3.5), (5.5, 20.5), (10.0, 20.5)], 1.5);
            p.line(&[(9.5, 12.0), (20.5, 12.0)]);
            p.line(&[(16.5, 8.0), (20.5, 12.0), (16.5, 16.0)]);
        }
        Icon::Reboot => {
            p.arc(12.0, 12.0, 8.0, -60.0, 300.0);
            head(p, 12.0, 12.0, 8.0, 240.0, 3.6);
        }
        Icon::Sync => {
            p.arc(12.0, 12.0, 7.8, -160.0, 130.0);
            head(p, 12.0, 12.0, 7.8, -30.0, 3.4);
            p.arc(12.0, 12.0, 7.8, 20.0, 130.0);
            head(p, 12.0, 12.0, 7.8, 150.0, 3.4);
        }
        Icon::Update => {
            p.line(&[(12.0, 3.5), (12.0, 14.5)]);
            p.line(&[(7.5, 10.0), (12.0, 14.5), (16.5, 10.0)]);
            p.bend(&[(4.0, 15.5), (4.0, 20.0), (20.0, 20.0), (20.0, 15.5)], 1.5);
        }
        Icon::Gauge => {
            p.arc(12.0, 13.0, 8.8, 150.0, 240.0);
            p.line(&[(12.0, 13.0), (16.6, 8.4)]);
            p.dot(12.0, 13.0, 1.3);
        }

        // ---- window verbs
        Icon::Minimize => p.line(&[(5.0, 18.0), (19.0, 18.0)]),
        Icon::Restore => {
            p.boxed(4.5, 8.5, 11.0, 11.0, 2.0);
            p.bend(
                &[(8.5, 8.5), (8.5, 4.5), (19.5, 4.5), (19.5, 15.5), (15.5, 15.5)],
                2.0,
            );
        }
        Icon::Close => {
            p.line(&[(6.0, 6.0), (18.0, 18.0)]);
            p.line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::NewWindow => {
            p.boxed(3.0, 4.0, 18.0, 16.0, r);
            p.line(&[(3.0, 9.0), (21.0, 9.0)]);
            p.line(&[(12.0, 12.0), (12.0, 17.0)]);
            p.line(&[(9.5, 14.5), (14.5, 14.5)]);
        }
        Icon::Pin => {
            p.shape(
                &[
                    (9.0, 3.5),
                    (15.0, 3.5),
                    (14.2, 10.0),
                    (17.5, 13.5),
                    (6.5, 13.5),
                    (9.8, 10.0),
                ],
                1.2,
            );
            p.line(&[(12.0, 13.5), (12.0, 20.5)]);
        }
        Icon::Remove => p.line(&[(5.0, 12.0), (19.0, 12.0)]),
        Icon::AppGrid => {
            for (x, y) in [(4.0, 4.0), (13.5, 4.0), (4.0, 13.5), (13.5, 13.5)] {
                p.boxed(x, y, 6.5, 6.5, 1.8);
            }
        }

        // ---- desktop menu verbs
        Icon::Open => {
            p.bend(
                &[
                    (3.0, 19.5),
                    (3.0, 6.5),
                    (9.0, 6.5),
                    (11.0, 8.5),
                    (19.0, 8.5),
                    (19.0, 11.0),
                ],
                1.6,
            );
            p.shape(&[(3.0, 19.5), (5.6, 11.0), (22.0, 11.0), (19.4, 19.5)], 1.6);
        }
        Icon::Edit => {
            p.shape(
                &[(4.0, 20.0), (5.0, 15.5), (15.5, 5.0), (19.0, 8.5), (8.5, 19.0)],
                0.9,
            );
            p.line(&[(13.0, 7.5), (16.5, 11.0)]);
        }
        Icon::Copy => {
            p.boxed(9.0, 9.0, 11.5, 11.5, r);
            p.bend(
                &[(9.0, 15.0), (3.5, 15.0), (3.5, 3.5), (15.0, 3.5), (15.0, 9.0)],
                2.0,
            );
        }
        Icon::Trash => {
            p.line(&[(4.0, 6.5), (20.0, 6.5)]);
            p.bend(&[(9.5, 6.5), (9.5, 4.0), (14.5, 4.0), (14.5, 6.5)], 1.0);
            p.shape(&[(6.0, 6.5), (7.0, 20.0), (17.0, 20.0), (18.0, 6.5)], 1.4);
            p.line(&[(10.0, 10.0), (10.0, 16.0)]);
            p.line(&[(14.0, 10.0), (14.0, 16.0)]);
        }
        Icon::Check => p.bend(&[(4.5, 12.5), (9.5, 17.5), (19.5, 7.0)], 0.5),
        Icon::FolderNew => {
            folder(p);
            p.line(&[(12.0, 11.8), (12.0, 16.2)]);
            p.line(&[(9.8, 14.0), (14.2, 14.0)]);
        }
        Icon::DocumentNew => {
            page(p);
            p.line(&[(12.0, 12.3), (12.0, 17.3)]);
            p.line(&[(9.5, 14.8), (14.5, 14.8)]);
        }
        Icon::Terminal => {
            p.boxed(3.0, 4.5, 18.0, 15.0, r);
            p.bend(&[(7.0, 9.5), (10.5, 12.0), (7.0, 14.5)], 0.5);
            p.line(&[(12.5, 15.0), (17.0, 15.0)]);
        }
        Icon::Gear => {
            let mut pts = Vec::with_capacity(32);
            for i in 0..8 {
                let a = i as f32 * 45.0;
                pts.push(on(12.0, 12.0, 6.6, a - 13.0));
                pts.push(on(12.0, 12.0, 9.2, a - 8.0));
                pts.push(on(12.0, 12.0, 9.2, a + 8.0));
                pts.push(on(12.0, 12.0, 6.6, a + 13.0));
            }
            p.shape(&pts, 0.9);
            p.circle(12.0, 12.0, 2.8);
        }
        Icon::Sort => {
            p.line(&[(4.0, 6.5), (9.0, 6.5)]);
            p.line(&[(4.0, 12.0), (14.0, 12.0)]);
            p.line(&[(4.0, 17.5), (20.0, 17.5)]);
        }

        // A chain of two links, each a stroked bar at 45 degrees, end to end.
        Icon::Link => {
            bar(p, (8.6, 15.4), (4.9, 2.6), -45.0);
            bar(p, (15.4, 8.6), (4.9, 2.6), -45.0);
        }

        // ---- file types
        Icon::Folder => folder(p),
        Icon::File => page(p),
        Icon::FileText => {
            page(p);
            p.line(&[(9.0, 12.0), (15.0, 12.0)]);
            p.line(&[(9.0, 15.0), (15.0, 15.0)]);
            p.line(&[(9.0, 18.0), (12.5, 18.0)]);
        }
        Icon::FileImage => {
            p.boxed(3.0, 4.5, 18.0, 15.0, r);
            p.circle(8.5, 9.6, 1.7);
            p.bend(
                &[(3.5, 17.0), (9.0, 12.5), (13.0, 16.0), (15.5, 13.5), (20.5, 17.5)],
                1.2,
            );
        }
        Icon::FileAudio => {
            p.circle(9.8, 17.2, 2.9);
            p.line(&[(12.7, 17.2), (12.7, 4.5)]);
            p.path(|b| {
                b.move_to((12.7, 4.5));
                b.cubic((12.7, 8.5), (19.0, 7.5), (19.0, 12.5));
            });
        }
        Icon::FileVideo => {
            p.boxed(3.0, 5.0, 18.0, 14.0, r);
            p.shape(&[(10.0, 8.8), (15.8, 12.0), (10.0, 15.2)], 0.8);
        }
        Icon::FileArchive => {
            p.boxed(3.5, 3.5, 17.0, 5.0, 1.8);
            p.boxed(5.0, 8.5, 14.0, 12.0, 2.0);
            p.line(&[(10.0, 12.8), (14.0, 12.8)]);
        }
        Icon::Executable => {
            p.boxed(3.0, 4.0, 18.0, 16.0, r);
            p.line(&[(3.0, 8.8), (21.0, 8.8)]);
            p.dot(6.2, 6.4, 0.7);
            p.dot(8.7, 6.4, 0.7);
            p.boxed(6.5, 11.8, 5.5, 5.0, 1.0);
            p.line(&[(14.5, 12.5), (17.5, 12.5)]);
            p.line(&[(14.5, 16.0), (17.5, 16.0)]);
        }

        Icon::FileCode => {
            page(p);
            p.bend(&[(10.0, 10.5), (7.5, 13.0), (10.0, 15.5)], 0.5);
            p.bend(&[(14.0, 10.5), (16.5, 13.0), (14.0, 15.5)], 0.5);
        }
        Icon::FileSpreadsheet => {
            p.boxed(3.0, 4.5, 18.0, 15.0, r);
            p.line(&[(3.0, 9.5), (21.0, 9.5)]);
            p.line(&[(3.0, 14.5), (21.0, 14.5)]);
            p.line(&[(10.0, 4.5), (10.0, 19.5)]);
        }
        Icon::FilePresentation => {
            p.boxed(3.0, 3.5, 18.0, 12.5, r);
            p.line(&[(12.0, 16.0), (12.0, 20.5)]);
            p.line(&[(8.0, 20.5), (16.0, 20.5)]);
            p.line(&[(7.5, 12.0), (7.5, 10.0)]);
            p.line(&[(12.0, 12.0), (12.0, 7.5)]);
            p.line(&[(16.5, 12.0), (16.5, 9.0)]);
        }

        // ---- toolkit controls (the names GTK asks of an icon theme)
        Icon::PanUp => p.bend(&[(7.0, 14.5), (12.0, 9.5), (17.0, 14.5)], 0.5),
        Icon::PanDown => p.bend(&[(7.0, 9.5), (12.0, 14.5), (17.0, 9.5)], 0.5),
        Icon::PanStart => p.bend(&[(14.5, 7.0), (9.5, 12.0), (14.5, 17.0)], 0.5),
        Icon::PanEnd => p.bend(&[(9.5, 7.0), (14.5, 12.0), (9.5, 17.0)], 0.5),
        Icon::GoPrevious => p.bend(&[(15.0, 5.0), (8.0, 12.0), (15.0, 19.0)], 0.5),
        Icon::GoNext => p.bend(&[(9.0, 5.0), (16.0, 12.0), (9.0, 19.0)], 0.5),
        Icon::GoUp => p.bend(&[(5.0, 15.0), (12.0, 8.0), (19.0, 15.0)], 0.5),
        Icon::GoDown => p.bend(&[(5.0, 9.0), (12.0, 16.0), (19.0, 9.0)], 0.5),
        Icon::UserHome => {
            p.bend(&[(3.5, 11.5), (12.0, 3.8), (20.5, 11.5)], 0.8);
            p.bend(&[(6.0, 10.0), (6.0, 20.5), (18.0, 20.5), (18.0, 10.0)], 1.4);
            p.line(&[(10.0, 20.5), (10.0, 15.0), (14.0, 15.0), (14.0, 20.5)]);
        }
        Icon::OpenMenu => {
            p.line(&[(4.0, 6.5), (20.0, 6.5)]);
            p.line(&[(4.0, 12.0), (20.0, 12.0)]);
            p.line(&[(4.0, 17.5), (20.0, 17.5)]);
        }
        Icon::ViewMore => {
            for x in [5.5, 12.0, 18.5] {
                p.dot(x, 12.0, 1.6);
            }
        }
        Icon::ListAdd => {
            p.line(&[(12.0, 5.0), (12.0, 19.0)]);
            p.line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::EditFind | Icon::ZoomIn | Icon::ZoomOut => {
            p.circle(10.5, 10.5, 6.5);
            p.line(&[(15.3, 15.3), (20.5, 20.5)]);
            if icon != Icon::EditFind {
                p.line(&[(7.5, 10.5), (13.5, 10.5)]);
            }
            if icon == Icon::ZoomIn {
                p.line(&[(10.5, 7.5), (10.5, 13.5)]);
            }
        }
        Icon::EditClear => {
            p.shape(
                &[(2.5, 12.0), (8.5, 5.5), (21.0, 5.5), (21.0, 18.5), (8.5, 18.5)],
                1.6,
            );
            p.line(&[(12.5, 9.5), (17.5, 14.5)]);
            p.line(&[(17.5, 9.5), (12.5, 14.5)]);
        }
        Icon::EditCut => {
            p.circle(7.0, 17.5, 2.7);
            p.circle(17.0, 17.5, 2.7);
            p.line(&[(8.4, 15.2), (16.0, 3.8)]);
            p.line(&[(15.6, 15.2), (8.0, 3.8)]);
        }
        Icon::EditPaste => {
            p.boxed(5.0, 5.0, 14.0, 16.0, r);
            p.boxed(9.0, 3.0, 6.0, 4.0, 1.4);
            p.line(&[(8.5, 12.0), (15.5, 12.0)]);
            p.line(&[(8.5, 16.0), (13.5, 16.0)]);
        }
        Icon::EditUndo | Icon::EditRedo => {
            let m = |x: f32| if icon == Icon::EditRedo { 24.0 - x } else { x };
            p.line(&[(m(9.0), 5.5), (m(4.5), 10.0), (m(9.0), 14.5)]);
            p.path(|b| {
                b.move_to((m(4.5), 10.0));
                b.line_to((m(14.0), 10.0));
                b.cubic((m(17.5), 10.0), (m(19.5), 12.5), (m(19.5), 15.2));
                b.cubic((m(19.5), 18.0), (m(17.5), 20.5), (m(14.0), 20.5));
                b.line_to((m(8.0), 20.5));
            });
        }
        Icon::ProcessStop => {
            p.circle(12.0, 12.0, 9.0);
            p.boxed(8.5, 8.5, 7.0, 7.0, 1.2);
        }
        Icon::MediaPlay => p.shape(&[(8.0, 5.5), (19.0, 12.0), (8.0, 18.5)], 1.2),
        Icon::MediaPause => {
            p.line(&[(9.0, 5.5), (9.0, 18.5)]);
            p.line(&[(15.0, 5.5), (15.0, 18.5)]);
        }
        Icon::WindowMaximize => p.boxed(4.5, 4.5, 15.0, 15.0, 2.5),
        Icon::DocumentSave => {
            p.shape(
                &[(4.5, 4.5), (16.5, 4.5), (19.5, 7.5), (19.5, 19.5), (4.5, 19.5)],
                1.6,
            );
            p.bend(&[(8.0, 4.5), (8.0, 8.5), (15.0, 8.5), (15.0, 4.5)], 0.6);
            p.boxed(7.5, 13.0, 9.0, 6.5, 1.0);
        }
        Icon::ViewList => {
            for y in [7.0, 12.0, 17.0] {
                p.dot(5.0, y, 1.0);
                p.line(&[(9.0, y), (20.0, y)]);
            }
        }
        Icon::SortDesc => {
            p.line(&[(4.0, 6.5), (20.0, 6.5)]);
            p.line(&[(4.0, 12.0), (14.0, 12.0)]);
            p.line(&[(4.0, 17.5), (9.0, 17.5)]);
        }
        Icon::Starred | Icon::NonStarred => {
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let r = if i % 2 == 0 { 9.2 } else { 4.0 };
                pts.push(on(12.0, 12.8, r, -90.0 + i as f32 * 36.0));
            }
            if icon == Icon::Starred {
                p.solid(&pts, 0.8);
            } else {
                p.shape(&pts, 0.8);
            }
        }
        Icon::ViewReveal | Icon::ViewConceal => {
            p.path(|b| {
                b.move_to((2.5, 12.0));
                b.quad((12.0, 3.0), (21.5, 12.0));
                b.quad((12.0, 21.0), (2.5, 12.0));
                b.close();
            });
            p.circle(12.0, 12.0, 3.0);
            if icon == Icon::ViewConceal {
                p.slash();
            }
        }
        Icon::Recent => {
            p.circle(12.0, 12.0, 9.0);
            p.bend(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.2)], 0.6);
        }
        Icon::DriveHarddisk => {
            p.boxed(3.0, 7.5, 18.0, 9.0, 2.5);
            p.line(&[(6.5, 12.0), (11.0, 12.0)]);
            p.dot(17.5, 12.0, 0.95);
        }
        Icon::Fullscreen => {
            p.bend(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)], 0.6);
            p.bend(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)], 0.6);
            p.bend(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)], 0.6);
            p.bend(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)], 0.6);
        }
        Icon::Bookmark => p.shape(
            &[(7.0, 3.5), (17.0, 3.5), (17.0, 20.5), (12.0, 16.0), (7.0, 20.5)],
            1.0,
        ),

        // ---- the rest of the toolkit's names
        Icon::CapsLock => {
            p.shape(
                &[
                    (12.0, 3.5),
                    (20.0, 12.5),
                    (15.0, 12.5),
                    (15.0, 16.5),
                    (9.0, 16.5),
                    (9.0, 12.5),
                    (4.0, 12.5),
                ],
                0.8,
            );
            p.line(&[(9.0, 20.5), (15.0, 20.5)]);
        }
        Icon::Unlock => {
            p.boxed(4.5, 10.5, 15.0, 10.5, r);
            p.path(|b| {
                b.move_to((7.8, 10.5));
                b.line_to((7.8, 8.0));
                arc_to(b, (12.0, 8.0, 4.2), PI, PI);
            });
            p.dot(12.0, 15.6, 1.2);
        }
        Icon::SelectAll => {
            p.boxed(3.5, 3.5, 17.0, 17.0, r);
            p.boxed(8.0, 8.0, 8.0, 8.0, 1.0);
        }
        Icon::Eject => {
            p.shape(&[(12.0, 4.5), (20.0, 14.0), (4.0, 14.0)], 1.2);
            p.line(&[(5.0, 19.0), (19.0, 19.0)]);
        }
        Icon::PlaylistRepeat => {
            p.bend(&[(17.0, 6.5), (7.0, 6.5), (4.5, 9.0), (4.5, 11.0)], 1.5);
            p.line(&[(14.5, 4.0), (17.0, 6.5), (14.5, 9.0)]);
            p.bend(&[(7.0, 17.5), (17.0, 17.5), (19.5, 15.0), (19.5, 13.0)], 1.5);
            p.line(&[(9.5, 15.0), (7.0, 17.5), (9.5, 20.0)]);
        }
        Icon::Server => {
            p.boxed(4.0, 4.5, 16.0, 6.0, 1.8);
            p.boxed(4.0, 13.5, 16.0, 6.0, 1.8);
            p.dot(7.5, 7.5, 0.9);
            p.dot(7.5, 16.5, 0.9);
            p.line(&[(12.0, 7.5), (16.5, 7.5)]);
            p.line(&[(12.0, 16.5), (16.5, 16.5)]);
        }
        Icon::FindLocation => {
            p.path(|b| {
                b.move_to((12.0, 21.0));
                b.cubic((12.0, 21.0), (5.0, 14.5), (5.0, 9.5));
                b.cubic((5.0, 5.5), (8.0, 3.0), (12.0, 3.0));
                b.cubic((16.0, 3.0), (19.0, 5.5), (19.0, 9.5));
                b.cubic((19.0, 14.5), (12.0, 21.0), (12.0, 21.0));
                b.close();
            });
            p.circle(12.0, 9.5, 2.6);
        }
        Icon::SwitchOff | Icon::SwitchOn => {
            p.boxed(2.5, 6.5, 19.0, 11.0, 5.5);
            if icon == Icon::SwitchOn {
                p.dot(16.0, 12.0, 2.6);
            } else {
                p.circle(8.0, 12.0, 2.2);
            }
        }
        Icon::ExternalLink => {
            p.bend(
                &[(18.0, 13.0), (18.0, 19.0), (5.0, 19.0), (5.0, 6.0), (11.0, 6.0)],
                1.5,
            );
            p.line(&[(14.0, 3.5), (20.5, 3.5), (20.5, 10.0)]);
            p.line(&[(20.5, 3.5), (11.0, 13.0)]);
        }
        Icon::MailSend => {
            p.boxed(3.0, 6.0, 18.0, 12.0, 2.0);
            p.bend(&[(3.5, 7.0), (12.0, 13.5), (20.5, 7.0)], 0.6);
        }
        Icon::AvatarDefault => {
            p.circle(12.0, 8.5, 3.8);
            p.path(|b| {
                b.move_to((4.5, 20.5));
                b.cubic((4.5, 15.0), (8.0, 13.5), (12.0, 13.5));
                b.cubic((16.0, 13.5), (19.5, 15.0), (19.5, 20.5));
            });
        }
        Icon::TabOverflow => {
            p.boxed(3.5, 5.0, 17.0, 14.0, r);
            p.bend(&[(8.5, 10.5), (12.0, 14.0), (15.5, 10.5)], 0.5);
        }
        Icon::TabCounter => p.boxed(3.5, 5.0, 17.0, 14.0, r),
        Icon::TabMissing => {
            page(p);
            p.dot(12.0, 14.5, 1.0);
        }
        Icon::AdaptivePreview => {
            p.boxed(3.0, 5.0, 18.0, 14.0, 2.0);
            p.boxed(5.5, 8.0, 6.0, 8.0, 1.0);
        }
        Icon::FaceSmile => {
            p.circle(12.0, 12.0, 9.0);
            p.dot(9.0, 10.0, 1.0);
            p.dot(15.0, 10.0, 1.0);
            p.arc(12.0, 11.5, 4.5, 30.0, 120.0);
        }
        Icon::EmojiBody => {
            p.boxed(6.5, 11.0, 11.0, 9.5, 3.0);
            p.line(&[(9.5, 11.0), (9.5, 5.5)]);
            p.line(&[(12.0, 11.0), (12.0, 3.5)]);
            p.line(&[(14.5, 11.0), (14.5, 5.5)]);
            p.line(&[(6.5, 15.0), (3.8, 12.0)]);
        }
        Icon::EmojiNature => {
            p.path(|b| {
                b.move_to((5.0, 19.0));
                b.cubic((5.0, 10.0), (10.0, 4.0), (20.0, 4.0));
                b.cubic((20.0, 14.0), (14.0, 19.0), (5.0, 19.0));
                b.close();
            });
            p.line(&[(5.0, 19.0), (13.0, 11.0)]);
        }
        Icon::EmojiFood => {
            p.path(|b| {
                b.move_to((12.0, 8.5));
                b.cubic((10.0, 6.5), (5.0, 7.0), (5.0, 13.0));
                b.cubic((5.0, 17.5), (8.5, 21.0), (12.0, 19.5));
                b.cubic((15.5, 21.0), (19.0, 17.5), (19.0, 13.0));
                b.cubic((19.0, 7.0), (14.0, 6.5), (12.0, 8.5));
                b.close();
            });
            p.line(&[(12.0, 8.5), (12.5, 4.5)]);
            p.line(&[(12.5, 5.0), (16.0, 3.8)]);
        }
        Icon::EmojiTravel => {
            p.shape(
                &[
                    (3.5, 16.5),
                    (3.5, 12.0),
                    (6.0, 8.0),
                    (18.0, 8.0),
                    (20.5, 12.0),
                    (20.5, 16.5),
                ],
                1.6,
            );
            p.line(&[(3.5, 12.0), (20.5, 12.0)]);
            p.circle(7.5, 17.0, 1.7);
            p.circle(16.5, 17.0, 1.7);
        }
        Icon::EmojiActivities => {
            p.circle(12.0, 12.0, 9.0);
            p.line(&[(3.0, 12.0), (21.0, 12.0)]);
            p.line(&[(12.0, 3.0), (12.0, 21.0)]);
            p.path(|b| {
                b.move_to((5.5, 5.5));
                b.quad((10.0, 12.0), (5.5, 18.5));
            });
            p.path(|b| {
                b.move_to((18.5, 5.5));
                b.quad((14.0, 12.0), (18.5, 18.5));
            });
        }
        Icon::EmojiObjects => {
            p.path(|b| {
                b.move_to((9.0, 16.0));
                b.cubic((9.0, 14.0), (6.0, 12.5), (6.0, 9.5));
                b.cubic((6.0, 6.0), (8.5, 3.5), (12.0, 3.5));
                b.cubic((15.5, 3.5), (18.0, 6.0), (18.0, 9.5));
                b.cubic((18.0, 12.5), (15.0, 14.0), (15.0, 16.0));
                b.close();
            });
            p.line(&[(9.5, 19.0), (14.5, 19.0)]);
            p.line(&[(10.5, 21.5), (13.5, 21.5)]);
        }
        Icon::EmojiSymbols => {
            p.path(|b| {
                b.move_to((12.0, 20.0));
                b.cubic((6.0, 15.5), (3.0, 12.0), (3.0, 8.7));
                b.cubic((3.0, 5.7), (5.2, 4.0), (7.5, 4.0));
                b.cubic((9.5, 4.0), (11.2, 5.2), (12.0, 7.0));
                b.cubic((12.8, 5.2), (14.5, 4.0), (16.5, 4.0));
                b.cubic((18.8, 4.0), (21.0, 5.7), (21.0, 8.7));
                b.cubic((21.0, 12.0), (18.0, 15.5), (12.0, 20.0));
                b.close();
            });
        }
        Icon::EmojiFlags => {
            p.line(&[(5.0, 3.5), (5.0, 21.0)]);
            p.bend(
                &[(5.0, 4.5), (19.0, 4.5), (16.0, 8.5), (19.0, 12.5), (5.0, 12.5)],
                0.6,
            );
        }
        Icon::GesturePinch => {
            p.line(&[(4.0, 4.0), (10.0, 10.0)]);
            p.line(&[(6.5, 10.0), (10.0, 10.0), (10.0, 6.5)]);
            p.line(&[(20.0, 20.0), (14.0, 14.0)]);
            p.line(&[(17.5, 14.0), (14.0, 14.0), (14.0, 17.5)]);
        }
        Icon::GestureStretch => {
            p.line(&[(10.0, 10.0), (4.0, 4.0)]);
            p.line(&[(4.0, 7.5), (4.0, 4.0), (7.5, 4.0)]);
            p.line(&[(14.0, 14.0), (20.0, 20.0)]);
            p.line(&[(20.0, 16.5), (20.0, 20.0), (16.5, 20.0)]);
        }
        Icon::GestureRotateCw => {
            p.arc(12.0, 12.0, 7.0, -60.0, 240.0);
            head(p, 12.0, 12.0, 7.0, 180.0, 3.4);
        }
        Icon::GestureRotateAcw => {
            p.arc(12.0, 12.0, 7.0, -120.0, -240.0);
            head_ccw(p, 12.0, 12.0, 7.0, 0.0, 3.4);
        }
        Icon::GestureSwipeLeft => {
            p.dot(18.5, 12.0, 1.6);
            p.line(&[(14.0, 12.0), (5.0, 12.0)]);
            p.line(&[(8.5, 8.5), (5.0, 12.0), (8.5, 15.5)]);
        }
        Icon::GestureSwipeRight => {
            p.dot(5.5, 12.0, 1.6);
            p.line(&[(10.0, 12.0), (19.0, 12.0)]);
            p.line(&[(15.5, 8.5), (19.0, 12.0), (15.5, 15.5)]);
        }
        Icon::GestureTwoLeft => {
            p.dot(18.5, 9.0, 1.5);
            p.dot(18.5, 15.0, 1.5);
            p.line(&[(14.0, 12.0), (5.0, 12.0)]);
            p.line(&[(8.5, 8.5), (5.0, 12.0), (8.5, 15.5)]);
        }
        Icon::GestureTwoRight => {
            p.dot(5.5, 9.0, 1.5);
            p.dot(5.5, 15.0, 1.5);
            p.line(&[(10.0, 12.0), (19.0, 12.0)]);
            p.line(&[(15.5, 8.5), (19.0, 12.0), (15.5, 15.5)]);
        }
    }
}

/// The speaker cone, shared by the four volume rungs.
fn speaker(p: &mut Pen) {
    p.shape(
        &[
            (3.5, 9.5),
            (7.0, 9.5),
            (11.5, 5.5),
            (11.5, 18.5),
            (7.0, 14.5),
            (3.5, 14.5),
        ],
        0.8,
    );
}

/// `n` sound waves leaving the speaker.
fn waves(p: &mut Pen, n: usize) {
    for r in [3.8_f32, 6.8, 9.8].into_iter().take(n) {
        p.arc(11.5, 12.0, r, -42.0, 84.0);
    }
}

/// A band over two ear cups, its centre line at `cy`.
fn headband(p: &mut Pen, cy: f32) {
    p.arc(12.0, cy, 8.5, 180.0, 180.0);
    p.boxed(3.5, cy, 4.0, 7.5, 1.8);
    p.boxed(16.5, cy, 4.0, 7.5, 1.8);
}

/// A signal cone: a dot and two rungs. The five named strengths map onto
/// `lit` 0..=3 parts (dot, inner rung, outer rung); the rest is ghosted.
/// `off` is the offline state: the empty cone and a slash.
fn wifi(p: &mut Pen, lit: usize, off: bool) {
    let (cx, cy) = (12.0, 18.6);
    p.ghost = lit < 1;
    p.dot(cx, cy, tk::DOT);
    for (i, r) in [6.5_f32, 12.0].into_iter().enumerate() {
        p.ghost = i + 1 >= lit;
        p.arc(cx, cy, r, -135.0, 90.0);
    }
    p.ghost = false;
    if off {
        p.slash();
    }
}

/// A cloud as three arcs over a flat base.
fn cloud(p: &mut Pen) {
    let (ca, cb, cc) = ((7.0, 15.5, 3.5), (11.8, 11.2, 4.6), (17.2, 15.0, 4.0));
    let (ab, bc) = (meet(ca, cb), meet(cb, cc));
    let ang = |cx: f32, cy: f32, q: (f32, f32)| (q.1 - cy).atan2(q.0 - cx);
    let up = |from: f32, to: f32| if to < from { to + 2.0 * PI } else { to };
    p.path(|b| {
        let s0 = PI / 2.0;
        let e0 = up(s0, ang(ca.0, ca.1, ab));
        b.move_to((ca.0, ca.1 + ca.2));
        arc_to(b, ca, s0, e0 - s0);
        let s1 = ang(cb.0, cb.1, ab);
        let e1 = up(s1, ang(cb.0, cb.1, bc));
        arc_to(b, cb, s1, e1 - s1);
        let s2 = ang(cc.0, cc.1, bc);
        let e2 = up(s2, PI / 2.0);
        arc_to(b, cc, s2, e2 - s2);
        b.close();
    });
}

/// The upper intersection of two circles `(x, y, r)`.
fn meet(a: (f32, f32, f32), b: (f32, f32, f32)) -> (f32, f32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let d = (dx * dx + dy * dy).sqrt();
    let x = (a.2 * a.2 - b.2 * b.2 + d * d) / (2.0 * d);
    let h = (a.2 * a.2 - x * x).max(0.0).sqrt();
    let (ux, uy) = (dx / d, dy / d);
    let (px, py) = (a.0 + ux * x, a.1 + uy * x);
    let p1 = (px - uy * h, py + ux * h);
    let p2 = (px + uy * h, py - ux * h);
    if p1.1 < p2.1 {
        p1
    } else {
        p2
    }
}

/// A rounded bar centred on `c`, `half` = (half length, half width) in grid
/// units, turned `deg` degrees clockwise. Its corners are as round as its
/// width allows, so a short bar reads as a capsule.
fn bar(p: &mut Pen, c: (f32, f32), half: (f32, f32), deg: f32) {
    let (s, k) = deg.to_radians().sin_cos();
    let at = |x: f32, y: f32| (c.0 + x * k - y * s, c.1 + x * s + y * k);
    let (hl, hw) = half;
    p.shape(&[at(-hl, -hw), at(hl, -hw), at(hl, hw), at(-hl, hw)], hw * 0.9);
}

/// A folder: a tab at the left and a body.
fn folder(p: &mut Pen) {
    p.shape(
        &[
            (2.5, 19.0),
            (2.5, 5.5),
            (9.0, 5.5),
            (11.5, 8.5),
            (21.5, 8.5),
            (21.5, 19.0),
        ],
        tk::CORNER,
    );
}

/// A page with its top-right corner folded.
fn page(p: &mut Pen) {
    p.shape(
        &[(5.5, 3.5), (14.0, 3.5), (18.5, 8.0), (18.5, 20.5), (5.5, 20.5)],
        1.8,
    );
    p.bend(&[(14.0, 3.5), (14.0, 8.0), (18.5, 8.0)], 1.0);
}

/// A circular arc appended to an open path: a line to its start, then cubic
/// segments of at most a quarter turn. (An [`Shape::Arc`] starts a new
/// sub-path, which cannot make a bell or a padlock.)
fn arc_to(b: &mut PathB, (cx, cy, r): (f32, f32, f32), from: f32, sweep: f32) {
    let on = |a: f32| (cx + r * a.cos(), cy + r * a.sin());
    b.line_to(on(from));
    let n = (sweep.abs() / (PI / 2.0)).ceil().max(1.0) as usize;
    let step = sweep / n as f32;
    let kappa = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..n {
        let (a0, a1) = (from + i as f32 * step, from + (i + 1) as f32 * step);
        let (p0, p1) = (on(a0), on(a1));
        let c1 = (p0.0 - kappa * r * a0.sin(), p0.1 + kappa * r * a0.cos());
        let c2 = (p1.0 + kappa * r * a1.sin(), p1.1 - kappa * r * a1.cos());
        b.cubic(c1, c2, p1);
    }
}
