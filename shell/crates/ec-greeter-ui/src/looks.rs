// SPDX-License-Identifier: AGPL-3.0-only
//! The glyphs of the icon-only looks: the three power actions and the sign-in
//! arrow. Drawn on a canvas in a unit box, as `gauge` draws its device icons,
//! so one drawing serves every size a look asks for.
//!
//! Ink comes from the palette only. The sleep glyph is the one filled shape (a
//! crescent); the rest are strokes with round caps. No glow, no gradient.
//!
//! Reuse: [`glyph`] is the widget; [`paint`] draws onto any canvas [`Frame`].

use std::f32::consts::{FRAC_PI_2, TAU};

use ec_theme::Rgba;
use iced::widget::canvas::{self, Canvas, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{mouse, Element, Length, Point, Rectangle, Renderer, Theme};

use crate::auth::Power;
use crate::tokens::{looks as lk, to_iced};

/// One glyph of the icon-only looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// A crescent: sleep.
    Sleep,
    /// A ring open at the top-right with an arrowhead: restart.
    Restart,
    /// The power symbol: an arc open at the top with a stem.
    Off,
    /// A right arrow: sign in.
    Arrow,
    /// A chevron pointing down: a closed menu.
    ChevronDown,
    /// A chevron pointing up: an open menu.
    ChevronUp,
}

impl Glyph {
    /// The glyph of a power action.
    pub fn of(action: Power) -> Glyph {
        match action {
            Power::Suspend => Glyph::Sleep,
            Power::Restart => Glyph::Restart,
            Power::PowerOff => Glyph::Off,
        }
    }
}

struct Face {
    glyph: Glyph,
    ink: Rgba,
}

impl<Msg> canvas::Program<Msg> for Face {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        paint(&mut frame, bounds.width.min(bounds.height), self.glyph, self.ink);
        vec![frame.into_geometry()]
    }
}

/// The glyph as a `side` px square widget.
pub fn glyph<'a, Msg: 'a>(glyph: Glyph, side: f32, ink: Rgba) -> Element<'a, Msg> {
    Canvas::new(Face { glyph, ink })
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
}

/// Draw `glyph` into the `side` px square at the frame's origin.
pub fn paint(frame: &mut Frame, side: f32, glyph: Glyph, ink: Rgba) {
    let at = |x: f32, y: f32| Point::new(x * side, y * side);
    let st = stroke(ink, side * lk::STROKE_FRAC);
    match glyph {
        Glyph::Off => {
            let c = at(0.5, 0.5);
            let r = 0.36 * side;
            frame.stroke(
                &arc(c, r, -FRAC_PI_2 + lk::POWER_GAP, TAU - 2.0 * lk::POWER_GAP),
                st,
            );
            frame.stroke(&Path::line(at(0.5, 0.12), at(0.5, 0.5)), st);
        }
        Glyph::Restart => {
            let c = at(0.5, 0.5);
            let r = 0.36 * side;
            let start = -FRAC_PI_2 + lk::RESTART_GAP;
            let sweep = TAU - 2.0 * lk::RESTART_GAP;
            frame.stroke(&arc(c, r, start, sweep), st);
            // The arrowhead sits at the far end, pointing along the sweep.
            let end = start + sweep;
            let tip = Point::new(c.x + r * end.cos(), c.y + r * end.sin());
            let (back_x, back_y) = (end.sin(), -end.cos());
            let head = lk::HEAD_FRAC * side;
            let (s45, c45) = (lk::HEAD_ANGLE.sin(), lk::HEAD_ANGLE.cos());
            let wing = |sign: f32| {
                let (x, y) = (back_x, back_y);
                let (rx, ry) = (x * c45 - sign * y * s45, sign * x * s45 + y * c45);
                Point::new(tip.x + head * rx, tip.y + head * ry)
            };
            frame.stroke(&Path::line(tip, wing(1.0)), st);
            frame.stroke(&Path::line(tip, wing(-1.0)), st);
        }
        Glyph::Sleep => {
            let crescent = crescent(at(0.5, 0.5), 0.38 * side, at(0.68, 0.36), 0.30 * side);
            frame.fill(&crescent, to_iced(ink));
        }
        Glyph::Arrow => {
            frame.stroke(&Path::line(at(0.22, 0.5), at(0.78, 0.5)), st);
            let head = Path::new(|b| {
                b.move_to(at(0.6, 0.32));
                b.line_to(at(0.78, 0.5));
                b.line_to(at(0.6, 0.68));
            });
            frame.stroke(&head, st);
        }
        Glyph::ChevronDown => frame.stroke(&chevron(side, false), st),
        Glyph::ChevronUp => frame.stroke(&chevron(side, true), st),
    }
}

/// A chevron across the middle of the box, its point down or up.
fn chevron(side: f32, up: bool) -> Path {
    let (tip, arm) = if up { (0.36, 0.64) } else { (0.64, 0.36) };
    Path::new(|b| {
        b.move_to(Point::new(0.2 * side, arm * side));
        b.line_to(Point::new(0.5 * side, tip * side));
        b.line_to(Point::new(0.8 * side, arm * side));
    })
}

fn stroke(c: Rgba, width: f32) -> Stroke<'static> {
    Stroke {
        style: canvas::Style::Solid(to_iced(c)),
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

/// A polyline along a circle from `from` for `sweep` radians (negative sweeps
/// the other way).
fn arc(c: Point, r: f32, from: f32, sweep: f32) -> Path {
    Path::new(|b| {
        for i in 0..=lk::ARC_STEPS {
            let t = from + sweep * (i as f32 / lk::ARC_STEPS as f32);
            let p = Point::new(c.x + r * t.cos(), c.y + r * t.sin());
            if i == 0 {
                b.move_to(p);
            } else {
                b.line_to(p);
            }
        }
    })
}

/// The crescent left when the circle (`c`, `r`) has the circle (`c2`, `r2`)
/// cut out of it. Sampled: the outer boundary where it is outside the cut,
/// then the cut's boundary back where it is inside the outer circle. The two
/// runs are joined in whichever direction makes the ends meet.
fn crescent(c: Point, r: f32, c2: Point, r2: f32) -> Path {
    let n = lk::CRESCENT_STEPS;
    let at = |center: Point, rad: f32, i: usize| {
        let t = TAU * (i as f32 / n as f32);
        Point::new(center.x + rad * t.cos(), center.y + rad * t.sin())
    };
    let dist = |a: Point, b: Point| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
    let outer: Vec<Point> = (0..n)
        .map(|i| at(c, r, i))
        .filter(|p| dist(*p, c2) > r2)
        .collect();
    let inner: Vec<Point> = (0..n)
        .map(|i| at(c2, r2, i))
        .filter(|p| dist(*p, c) < r)
        .collect();
    let (Some(&o_first), Some(&o_last), Some(&i_first), Some(&i_last)) =
        (outer.first(), outer.last(), inner.first(), inner.last())
    else {
        return Path::new(|_| {});
    };
    let gap = |a: Point, b: Point| dist(a, b);
    let forward = gap(o_last, i_first) + gap(i_last, o_first);
    let reverse = gap(o_last, i_last) + gap(i_first, o_first);
    let mut pts = outer;
    if forward <= reverse {
        pts.extend(inner);
    } else {
        pts.extend(inner.into_iter().rev());
    }
    Path::new(|b| {
        for (i, p) in pts.iter().enumerate() {
            if i == 0 {
                b.move_to(*p);
            } else {
                b.line_to(*p);
            }
        }
        b.close();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_power_action_has_a_glyph() {
        assert_eq!(Glyph::of(Power::Suspend), Glyph::Sleep);
        assert_eq!(Glyph::of(Power::Restart), Glyph::Restart);
        assert_eq!(Glyph::of(Power::PowerOff), Glyph::Off);
    }
}
