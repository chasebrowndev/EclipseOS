// SPDX-License-Identifier: AGPL-3.0-only
//! The structural pieces of a pane.
//!
//! These are constructors over iced's stock containers, not new widgets: the
//! spec's structure rules (one level of inset, a 214px sidebar, a header row
//! with its subtitle) are layout, and layout is what `container` and `column`
//! already do. Keeping them here rather than in each app is what stops the
//! third settings pane from inventing its own padding.

use iced::widget::text::Wrapping;
use iced::widget::{button, column, container, image, row, rule, stack, svg, text, Column, Row, Space};
use iced::{alignment::Horizontal, alignment::Vertical};
use iced::{Alignment, Color, ContentFit, Element, Length, Theme};

use crate::theme;
use crate::tokens::{
    breakpoint, canvas, color, day, drawer, font, group_list, menu, optical, radius, scrollbar, select, size,
    space, thumb, verb,
};
use crate::widget::{EasedCell, Fold};

/// A glass panel. The one container every block on a pane sits in.
///
/// `radius` is the caller's live-synced glass radius (`decoration.rounding`),
/// or [`radius::CARD`] before the first fetch answers — see
/// `ec_ui::ipc::fetch_config_radius`.
pub fn panel<'a, Message: 'a>(
    radius: f32,
    content: impl Into<Element<'a, Message, Theme>>,
) -> container::Container<'a, Message, Theme> {
    container(content)
        .padding(space::CARD)
        .style(theme::panel(radius))
        .width(Length::Fill)
}

/// [`panel`] with the Settings card style picked by `hairline`. `hairline` is
/// set when the compositor's blur is off or `blur` (not `glass`/`frost`): the
/// card is then only a faint fill and a hairline, with no glass to lift it.
/// A widget rather than a branch in each pane, so every Settings card switches
/// together off one value.
pub fn panel_at<'a, Message: 'a>(
    radius: f32,
    hairline: bool,
    content: impl Into<Element<'a, Message, Theme>>,
) -> container::Container<'a, Message, Theme> {
    container(content)
        .padding(space::CARD)
        .style(theme::card(radius, hairline))
        .width(Length::Fill)
}

/// One level of inset inside a panel — and the only level. There is no
/// `inset(inset(..))` guard in code, so this is the honour system the style
/// spec asks for.
pub fn inset<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
) -> container::Container<'a, Message, Theme> {
    container(content).style(theme::inset).width(Length::Fill)
}

/// [`panel_at`] as a compositor glass pane when glass is on, the plain card
/// otherwise. Returns an `Element` (the pane is a wrapper widget, so the
/// container's builder methods are not available: size the content instead).
pub fn glass_panel<'a, Message: 'a>(
    radius: f32,
    hairline: bool,
    content: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let card = panel_at(radius, hairline, content)
        .style(move |t: &Theme| theme::bare_container_if_glass(theme::card(radius, hairline)(t)));
    super::bar_widget::glass_card(card, theme::CellTone::Plain, radius)
}

/// [`inset`] as a compositor glass pane when glass is on. See [`glass_panel`].
pub fn glass_inset<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let card = inset(content).style(|t: &Theme| theme::bare_container_if_glass(theme::inset(t)));
    super::bar_widget::glass_card(card, theme::CellTone::Plain, radius::INSET)
}

/// A [`micro_label`]'s string: upper case, each letter followed by a thin
/// space. Tracking is not a `text` property in iced, so the spacing the spec
/// asks for is put into the string itself. Ugly, honest, and it renders right.
/// Public so a preview that draws the label by hand sets the same string.
pub fn tracked(label: &str) -> String {
    label
        .to_uppercase()
        .chars()
        .flat_map(|c| [c, '\u{2009}'])
        .collect()
}

/// A small uppercase mono section label.
pub fn micro_label<'a, Message: 'a>(label: &str) -> Element<'a, Message, Theme> {
    text(tracked(label))
        .font(font::DATA_MEDIUM)
        .size(size::MICRO)
        .style(theme::text_tertiary)
        .into()
}

/// A pane title with its one-line subtitle, and up to three controls at the
/// right. The subtitle is where a pane is allowed to say one thing in yellow.
///
/// When the title block and the controls do not both fit on one line, the
/// controls drop beneath the subtitle ([`fold`]) rather than squeezing it into
/// a wrapped column beside them or running off the edge of the window.
pub fn header<'a, Message: 'a>(
    title: &'a str,
    subtitle: impl Into<Element<'a, Message, Theme>>,
    controls: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let left = column![
        text(title)
            .font(font::UI_SEMIBOLD)
            .size(size::PANE_TITLE)
            .style(theme::text_primary),
        subtitle.into(),
    ]
    .spacing(space::TITLE_GAP);

    let right = Row::with_children(controls)
        .spacing(space::HEADER_GAP)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(space::HEADER_GAP);

    Fold::new(left, right, space::FOLD_X, space::ROW_Y).into()
}

/// A lead and a trail on one line when both fit at their natural width, and
/// the trail beneath the lead when they do not.
///
/// A widget and not a `row` because a row cannot change axis: given too
/// little room it squeezes, which wraps a label into two lines and pushes a
/// fixed-width control past the edge of its card. Nor is it iced's
/// `responsive`, which rebuilds its content per layout and so cannot take an
/// element the caller has already built — and every settings row is exactly
/// that. The decision is made on the widget's *own* width, so a row folds
/// because its card is narrow, whatever the window is doing.
pub fn fold<'a, Message: 'a>(
    lead: impl Into<Element<'a, Message, Theme>>,
    trail: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    Fold::new(lead, trail, space::FOLD_X, space::FOLD_Y).into()
}

/// Two equal columns of settings rows, stacked once a half could no longer
/// hold a numeric row folded under its label ([`space::CONTROL_COL_W`]).
///
/// A widget for the same reason as [`fold`]: a `row` of two fill columns
/// halves them however narrow the card gets, and past that point every
/// slider's typed entry is cut off at the column edge.
pub fn halves<'a, Message: 'a>(
    left: impl Into<Element<'a, Message, Theme>>,
    right: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    Fold::halves(left, right, space::BLOCK, space::BLOCK, space::CONTROL_COL_W).into()
}

/// How much room the window gives the frame around a pane.
///
/// Only the frame reads this — sidebar width, content padding. Rows do not:
/// they [`fold`] on their own width, which is the one that matters to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Density {
    /// The spec's frame: 214px sidebar, 26/30 content padding.
    Regular,
    /// A narrow window: a slimmer sidebar with no icon squares, tighter
    /// padding.
    Compact,
}

impl Density {
    /// The density for a window `width` logical pixels wide.
    pub fn for_width(width: f32) -> Self {
        if width < breakpoint::COMPACT {
            Density::Compact
        } else {
            Density::Regular
        }
    }
}

/// A subtitle line whose middle clause carries the accent.
pub fn subtitle<'a, Message: 'a>(before: &str, accented: &str, after: &str) -> Element<'a, Message, Theme> {
    row![
        text(before.to_string())
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_secondary),
        text(accented.to_string())
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_accent),
        text(after.to_string())
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_secondary),
    ]
    .into()
}

/// A hairline. One pixel, drawn between list rows and nowhere else.
pub fn hairline<'a, Message: 'a>() -> Element<'a, Message, Theme> {
    rule::horizontal(1).style(theme::hairline).into()
}

/// A flat quad of one colour, sized on both axes.
///
/// A widget and not a styled container because a one-sided edge is not
/// expressible as a container border in iced, so every marked edge in the
/// desktop — the sidebar's 3px nav bar, a choice row's left bar, a task
/// button's marker — has to be a sibling quad. Three inlined copies of
/// that trick is how they drift apart; this is the one copy.
pub fn edge_quad<'a, Message: 'a>(width: Length, height: Length, fill: Color) -> Element<'a, Message, Theme> {
    quad(width, height, fill, 0.0)
}

/// [`edge_quad`] with a corner radius — a chip ground, a disc, a ring.
///
/// The same widget and not a parameter default because a rounded quad is the
/// common case on glass: the style spec puts a radius on everything but the
/// screen's own edges, and a caller reaching for a square one should have to
/// say so.
pub fn quad<'a, Message: 'a>(
    width: Length,
    height: Length,
    fill: Color,
    radius: f32,
) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(width)
        .height(height)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(fill)),
            border: iced::border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

/// A ring: a circle drawn as a border with nothing inside it.
///
/// A widget because the desktop has exactly one — the launcher mark — and the
/// obvious alternative (a lit disc with an occluding quad of the surface
/// colour moved across it) is a lie on a translucent surface, where the
/// occluder would cut a hole through to the wallpaper.
pub fn ring<'a, Message: 'a>(diameter: f32, thickness: f32, stroke: Color) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(Length::Fixed(diameter))
        .height(Length::Fixed(diameter))
        .style(move |_t: &Theme| container::Style {
            border: iced::Border {
                color: stroke,
                width: thickness,
                radius: radius::PILL.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A [`ring`] that brightens under the pointer, filling whatever box it is
/// given and centred in it.
///
/// A widget, not a styled [`ring`], because the ring sits inside a button
/// and iced hands a button's hover status to the button's own style only —
/// its content never sees it. This one sees the cursor, so laid over the
/// button's whole box it knows the pointer is on the button and strokes
/// `hover` instead of `rest`. It captures nothing, so the press still lands
/// on the button.
///
/// It draws a bordered quad, not a canvas path: a quad's rounded border is
/// anti-aliased analytically in the quad shader, like every other rim in
/// the bar, whereas canvas geometry is tessellated and left to MSAA, which
/// reads as a stair-stepped ring at scale 1.
pub fn hover_ring<'a, Message: 'a>(
    diameter: f32,
    thickness: f32,
    rest: Color,
    hover: Color,
) -> Element<'a, Message, Theme> {
    Element::new(HoverRing {
        diameter,
        thickness,
        rest,
        hover,
    })
}

struct HoverRing {
    diameter: f32,
    thickness: f32,
    rest: Color,
    hover: Color,
}

impl<Message> iced::advanced::Widget<Message, Theme, iced::Renderer> for HoverRing {
    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut iced::advanced::widget::Tree,
        _renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        iced::advanced::layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn draw(
        &self,
        _tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        _viewport: &iced::Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let bounds = layout.bounds();
        let stroke = if cursor.is_over(bounds) {
            self.hover
        } else {
            self.rest
        };
        let disc = iced::Rectangle {
            x: bounds.x + (bounds.width - self.diameter) / 2.0,
            y: bounds.y + (bounds.height - self.diameter) / 2.0,
            width: self.diameter,
            height: self.diameter,
        };
        renderer.fill_quad(
            iced::advanced::renderer::Quad {
                bounds: disc,
                border: iced::Border {
                    color: stroke,
                    width: self.thickness,
                    radius: radius::PILL.into(),
                },
                ..iced::advanced::renderer::Quad::default()
            },
            Color::TRANSPARENT,
        );
    }
}

/// A hollow rounded rect: a frame with nothing inside it.
///
/// A widget for the same reason [`ring`] is one — on a translucent surface a
/// frame cannot be faked with a filled quad plus an occluder, because the
/// occluder would punch a hole through the glass to the wallpaper. It is the
/// rectangular sibling of [`ring`], and it is what every stand-in mark that
/// has to read as "a window" is drawn with.
pub fn outline<'a, Message: 'a>(
    width: f32,
    height: f32,
    thickness: f32,
    stroke: Color,
    radius: f32,
) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .style(move |_t: &Theme| container::Style {
            border: iced::Border {
                color: stroke,
                width: thickness,
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A disclosure chevron: the mark on a control that opens a drawer.
///
/// A widget and not an inlined shape because iced has no rotation and the
/// desktop ships no icon font, so the only way to draw one is a staircase of
/// quads — and a staircase open-coded in a `view` is four magic numbers that
/// will not match the next one.
///
/// It is an open **V**, apex at the bottom, and deliberately not a filled
/// triangle: a solid wedge at this size reads as a play button or a battery
/// mark, while two strokes meeting read as "there is more, below". The apex
/// points the way the drawer travels — down, out of a bar anchored to the top
/// of the screen.
///
/// `extent` is the mark's height; its width is twice that, the proportion a
/// chevron reads as rather than a caret.
pub fn chevron<'a, Message: 'a>(extent: f32, thickness: f32, stroke: Color) -> Element<'a, Message, Theme> {
    let steps = (extent / thickness).round().max(2.0) as usize;
    let t = thickness;
    let cell = |w: f32| edge_quad(Length::Fixed(w), Length::Fixed(t), stroke);
    let air = |w: f32| Element::from(Space::new().width(Length::Fixed(w)).height(Length::Fixed(t)));

    let mut col = Column::new();
    for step in 0..steps {
        let left = step as f32 * t;
        let line = if step + 1 == steps {
            // The apex: the two strokes have met and are one quad.
            Row::new().push(air(left)).push(cell(2.0 * t))
        } else {
            let middle = (2 * steps - 3 - 2 * step) as f32 * t;
            Row::new()
                .push(air(left))
                .push(cell(t))
                .push(air(middle))
                .push(cell(t))
        };
        col = col.push(line);
    }
    container(col)
        .width(Length::Fixed((2 * steps - 1) as f32 * t))
        .height(Length::Fixed(steps as f32 * t))
        .into()
}

/// A magnitude as a filled track: the mark for a row whose reading is a
/// proportion.
///
/// A widget because "percentage drawn as a bar" recurs the moment a second
/// drawer exists, and because the alternative in the tray drawer was to lead
/// a signal row with the battery gauge — a mark that means *battery*, on a
/// row that means nothing of the sort.
pub fn meter_bar<'a, Message: 'a>(width: f32, fraction: f32, fill: Color) -> Element<'a, Message, Theme> {
    let f = fraction.clamp(0.0, 1.0);
    let lit_w = (width * f).round();
    let row = Row::new()
        .push(quad(
            Length::Fixed(lit_w),
            Length::Fixed(drawer::METER_H),
            fill,
            drawer::RADIUS_METER,
        ))
        .push(quad(
            Length::Fixed(width - lit_w),
            Length::Fixed(drawer::METER_H),
            color::track(),
            drawer::RADIUS_METER,
        ));
    container(row)
        .width(Length::Fixed(width))
        .height(Length::Fixed(drawer::METER_H))
        .into()
}

/// The glass sheet a tray drawer is drawn on.
///
/// A widget because a drawer is a *reusable container* and not one applet's
/// popup: the bar's tray overflow is its first tenant and the clock's calendar
/// is meant to be its second, so the sheet, its padding, its radius and its
/// top-edge highlight are decided once here rather than re-derived per applet.
/// It is the same lit glass as a context menu with a different interior rhythm
/// — a menu is verbs on a mark rail, a drawer is readings on a label/value
/// rail — which is what keeps the two from reading as the same popup.
pub fn drawer_sheet<'a, Message: 'a>(
    radius: f32,
    heading: &str,
    rows: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    drawer_frame(radius, drawer_sheet_head(heading), rows)
}

/// The plain heading strip of a [`drawer_sheet`], for a caller that assembles
/// the sheet through [`drawer_frame`] itself. [`drawer::HEAD_H`] tall.
pub fn drawer_sheet_head<'a, Message: 'a>(heading: &str) -> Element<'a, Message, Theme> {
    container(micro_label(heading))
        .height(Length::Fixed(drawer::HEAD_H))
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X])
        .into()
}

/// A drawer's content with no ground of its own: head, then rows, padded.
///
/// A widget because a radio drawer now lives *inside* the bar's sheet (the
/// bar surface grows and the panel reveals out of the pill, like the start
/// menu), so the material under it is the bar's shaped sheet and a second
/// ground here would paint the glass twice. What this owns is the rhythm the
/// rows hang off, decided once.
pub fn drawer_body<'a, Message: 'a>(
    head: Element<'a, Message, Theme>,
    rows: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let mut col = Column::new().push(head);
    for r in rows {
        col = col.push(r);
    }
    container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(drawer::PAD)
        .into()
}

/// [`drawer_body`] on a ground of its own, for a drawer that is still a
/// popup (the tray overflow). The ground is the context-menu surface and not
/// the bar's translucent glass: a popup is not given the compositor's layer
/// material, so a translucent tint on it is a tint on the desktop.
pub fn drawer_frame<'a, Message: 'a>(
    radius: f32,
    head: Element<'a, Message, Theme>,
    rows: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let mut col = Column::new().push(head);
    for r in rows {
        col = col.push(r);
    }
    lit(
        container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(drawer::PAD)
            .style(theme::menu_surface(radius)),
        radius,
        color::highlight(),
    )
}

/// One row of a drawer: a mark, a label, and a mono reading at the right.
///
/// A widget rather than a [`list_row`] because a drawer row is a fixed
/// [`drawer::ROW_H`] tall — the popup's pixel height is fixed at creation, so
/// the row that draws it and the arithmetic that sized it have to agree on one
/// number, exactly the reason [`menu_separator`] exists.
pub fn drawer_row<'a, Message: 'a>(
    mark: Element<'a, Message, Theme>,
    label: &str,
    reading: &str,
    accented: bool,
) -> Element<'a, Message, Theme> {
    let tint = if accented {
        color::accent_text()
    } else {
        color::text_secondary()
    };
    container(
        row![
            container(mark)
                .width(Length::Fixed(drawer::MARK))
                .height(Length::Fixed(drawer::MARK))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(color::text()),
            Space::new().width(Length::Fill),
            text(reading.to_string())
                .font(font::DATA)
                .size(size::MONO)
                .color(tint),
        ]
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::ROW_H))
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X])
    .into()
}

/// A radio drawer's heading: its label at the left and the radio's on/off
/// [`crate::widget::Toggle`] at the right.
///
/// A widget because the head is the drawer's one control and both radio
/// drawers (wi-fi, bluetooth) must put it in the same place at the same
/// height — [`drawer::HEAD_SWITCH_H`], which the sheet's size arithmetic
/// also reads. The toggle's lit track is the drawer's one yellow. `busy` is
/// a [`spinner`] phase, shown after the label while the radio is scanning:
/// the list below stays live, so the head is where the work is admitted to.
pub fn drawer_switch_head<'a, Message: 'a>(
    heading: &str,
    busy: Option<f32>,
    toggle: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let mut r = row![micro_label(heading)]
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center);
    if let Some(phase) = busy {
        r = r.push(spinner(phase, color::text_tertiary()));
    }
    container(
        r.push(Space::new().width(Length::Fill))
            .push(toggle.into())
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::HEAD_SWITCH_H))
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X])
    .into()
}

/// A ring with an arc travelling round it: work in flight.
///
/// A widget because a scan and a join are the two things in a radio drawer
/// that take time, and both must say so the same way. `phase` is in
/// revolutions (any float; the fraction is the angle), so the caller owns
/// the clock and the draw stays a pure function of it. Quiet on purpose: a
/// ring in the ink ramp, never the accent, no glow.
pub fn spinner<'a, Message: 'a>(phase: f32, tint: Color) -> Element<'a, Message, Theme> {
    iced::widget::canvas(Spinner { phase, tint })
        .width(Length::Fixed(drawer::SPIN))
        .height(Length::Fixed(drawer::SPIN))
        .into()
}

struct Spinner {
    phase: f32,
    tint: Color,
}

impl<Message> iced::widget::canvas::Program<Message> for Spinner {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        use iced::widget::canvas::{self, path::Arc, Path, Stroke};
        use iced::Radians;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let c = iced::Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let r = (bounds.width.min(bounds.height) - drawer::SPIN_W) / 2.0;
        frame.stroke(
            &Path::circle(c, r),
            Stroke::default()
                .with_color(Color {
                    a: self.tint.a * drawer::SPIN_TRACK,
                    ..self.tint
                })
                .with_width(drawer::SPIN_W),
        );
        let start = self.phase.fract() * std::f32::consts::TAU;
        let arc = Path::new(|b| {
            b.arc(Arc {
                center: c,
                radius: r,
                start_angle: Radians(start),
                end_angle: Radians(start + drawer::SPIN_SWEEP),
            });
        });
        frame.stroke(
            &arc,
            Stroke::default()
                .with_color(self.tint)
                .with_width(drawer::SPIN_W)
                .with_line_cap(canvas::LineCap::Round),
        );
        vec![frame.into_geometry()]
    }
}

/// A progress ring: how far one job has come, drawn as a determinate arc from
/// the top, clockwise, or, when the amount of work is unknown (`None`), a
/// partial arc travelling round at `phase` (revolutions, as [`spinner`]).
///
/// A widget because the bar's progress cell and its drawer's rows must show a
/// job the same way, and because a ring that fills is a magnitude this design
/// system draws in one place. Neutral ink, no glow: the caller passes the tint.
pub fn progress_ring<'a, Message: 'a>(
    fraction: Option<f32>,
    phase: f32,
    side: f32,
    tint: Color,
) -> Element<'a, Message, Theme> {
    iced::widget::canvas(ProgressRing {
        fraction,
        phase,
        tint,
    })
    .width(Length::Fixed(side))
    .height(Length::Fixed(side))
    .into()
}

struct ProgressRing {
    fraction: Option<f32>,
    phase: f32,
    tint: Color,
}

impl<Message> iced::widget::canvas::Program<Message> for ProgressRing {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        use iced::widget::canvas::{self, path::Arc, Path, Stroke};
        use iced::Radians;
        use std::f32::consts::{FRAC_PI_2, TAU};
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let c = iced::Point::new(bounds.width / 2.0, bounds.height / 2.0);
        let r = (bounds.width.min(bounds.height) - drawer::SPIN_W) / 2.0;
        frame.stroke(
            &Path::circle(c, r),
            Stroke::default()
                .with_color(self.tint.scale_alpha(drawer::SPIN_TRACK))
                .with_width(drawer::SPIN_W),
        );
        let (start, sweep) = match self.fraction {
            Some(f) => (-FRAC_PI_2, f.clamp(0.0, 1.0) * TAU),
            None => (self.phase.fract() * TAU, drawer::SPIN_SWEEP),
        };
        if sweep <= 0.0 {
            return vec![frame.into_geometry()];
        }
        let stroke = Stroke::default()
            .with_color(self.tint)
            .with_width(drawer::SPIN_W)
            .with_line_cap(canvas::LineCap::Round);
        if sweep >= TAU {
            frame.stroke(&Path::circle(c, r), stroke);
        } else {
            let arc = Path::new(|b| {
                b.arc(Arc {
                    center: c,
                    radius: r,
                    start_angle: Radians(start),
                    end_angle: Radians(start + sweep),
                });
            });
            frame.stroke(&arc, stroke);
        }
        vec![frame.into_geometry()]
    }
}

/// How many lines a drawer name may take before it is elided.
pub const DRAWER_NAME_LINES: usize = 2;
/// Average advance of the UI face as a fraction of its size.
///
/// iced has no measuring hook the view can call before layout, and the popup's
/// pixel height is fixed at creation, so how many lines a name wraps to is an
/// estimate made from the characters. It errs wide (a wider average advance
/// than the face's real ~0.5 em): a row an estimate makes a line too tall
/// leaves a little air, one made a line too short would clip.
const UI_EM: f32 = 0.56;
/// The semibold face of the hero's name runs a little wider.
const UI_SEMIBOLD_EM: f32 = 0.6;
/// The mono data face's advance as a fraction of its size.
const DATA_EM: f32 = 0.6;
/// iced's default line height, as a multiple of the text size.
const LINE_EM: f32 = 1.3;
/// The width a drawer's rows have: the panel less its padding on both sides.
const ROW_W: f32 = drawer::W - 2.0 * drawer::PAD;

/// What sits to the right of a drawer row's name, so the name can be given
/// all the rest of the row and no more.
#[derive(Clone, Copy, Debug)]
pub enum Trail {
    /// Nothing: the name runs to the row's padding.
    None,
    /// A [`drawer::MARK`]-sized mark (the lock).
    Mark,
    /// A mono figure of this many characters ([`drawer_figure`]).
    Figure(usize),
    /// A [`drawer_verb`] pill with a label of this many characters.
    Verb(usize),
    /// A pending row's mono note of this many characters, and its spinner.
    Pending(usize),
}

impl Trail {
    fn width(self) -> f32 {
        match self {
            Trail::None => 0.0,
            Trail::Mark => drawer::MARK + drawer::MARK_GAP,
            Trail::Figure(n) => n as f32 * size::MICRO * DATA_EM + drawer::MARK_GAP,
            Trail::Verb(n) => n as f32 * size::BODY_SMALL * UI_EM + 2.0 * verb::X + drawer::MARK_GAP,
            Trail::Pending(n) => n as f32 * size::MICRO * DATA_EM + drawer::SPIN + 2.0 * drawer::MARK_GAP,
        }
    }
}

/// A drawer row's name, fitted: the text to draw, how many lines it takes
/// and so how tall its row is.
///
/// A name is no longer cut at a fixed character count. It gets the whole
/// width the row has left once its mark and trailing cell are paid for, wraps
/// by words (and breaks an unbroken string), and is elided only past
/// [`DRAWER_NAME_LINES`]. The row's height follows the line count, and the
/// sheet that sizes the popup reads the same [`Fit::row_h`] / [`Fit::current_h`]
/// the row is drawn with, so the two cannot disagree.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    text: String,
    lines: usize,
    /// One line's height at the row's name size.
    pitch: f32,
}

impl Fit {
    /// A pickable or pending row's name, beside `trail`.
    pub fn choice(name: &str, trail: Trail) -> Self {
        let room = ROW_W - 2.0 * drawer::ROW_X - drawer::MARK - drawer::MARK_GAP - trail.width();
        Self::sized(name, room, size::BODY_SMALL, UI_EM)
    }

    /// The hero row's name, beside an action pill labelled `action`.
    pub fn current(name: &str, action: Option<&str>) -> Self {
        let pill = action.map_or(0.0, |a| {
            a.chars().count() as f32 * size::BODY_SMALL * UI_EM + 2.0 * verb::X
        });
        let room = ROW_W - 2.0 * drawer::ROW_X - drawer::MARK - drawer::MARK_GAP - pill;
        Self::sized(name, room, size::BODY, UI_SEMIBOLD_EM)
    }

    fn sized(name: &str, room: f32, size: f32, em: f32) -> Self {
        let per_line = ((room / (size * em)).floor() as usize).max(1);
        let (text, lines) = wrap(name, per_line, DRAWER_NAME_LINES);
        Self {
            text,
            lines,
            pitch: size * LINE_EM,
        }
    }

    /// The text to draw: the name, with an ellipsis if it ran past the cap.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// How many lines the name is expected to take.
    pub fn lines(&self) -> usize {
        self.lines
    }

    /// The height of a [`drawer_choice`] / [`drawer_pending`] row for this
    /// name: [`drawer::ROW_H`], and a line more for each line past the first.
    pub fn row_h(&self) -> f32 {
        drawer::ROW_H + (self.lines - 1) as f32 * self.pitch
    }

    /// The height of a [`drawer_current`] hero for this name.
    pub fn current_h(&self) -> f32 {
        drawer::CURRENT_H + (self.lines - 1) as f32 * self.pitch
    }
}

/// A name taken as it is: one line, whatever the caller already decided.
impl From<&str> for Fit {
    fn from(s: &str) -> Self {
        Self {
            text: s.to_owned(),
            lines: 1,
            pitch: size::BODY_SMALL * LINE_EM,
        }
    }
}

impl From<&String> for Fit {
    fn from(s: &String) -> Self {
        Self::from(s.as_str())
    }
}

impl From<&Fit> for Fit {
    fn from(f: &Fit) -> Self {
        f.clone()
    }
}

/// Greedy word wrap of `text` at `per_line` characters, breaking a word that
/// is longer than a line. Returns the text to draw (cut, with an ellipsis, if
/// it needs more than `max_lines`) and its line count.
fn wrap(text: &str, per_line: usize, max_lines: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0;
    while pos < n {
        if chars[pos] == ' ' && !spans.is_empty() {
            pos += 1;
            continue;
        }
        if n - pos <= per_line {
            spans.push((pos, n));
            break;
        }
        // The last space that still leaves the line within `per_line`.
        match (pos + 1..=pos + per_line).rev().find(|&i| chars[i] == ' ') {
            Some(i) => {
                spans.push((pos, i));
                pos = i + 1;
            }
            None => {
                spans.push((pos, pos + per_line));
                pos += per_line;
            }
        }
    }
    if spans.len() <= max_lines {
        return (text.to_owned(), spans.len().max(1));
    }
    let (start, end) = spans[max_lines - 1];
    let keep = end.min(start + per_line.saturating_sub(1));
    let mut out: String = chars[..keep].iter().collect();
    let trimmed = out.trim_end().len();
    out.truncate(trimmed);
    out.push('\u{2026}');
    (out, max_lines)
}

/// The hero row of a radio drawer: the one network or device the radio is
/// on, two lines tall, with the verb that ends it at the right.
///
/// A widget because it is the drawer's hero and must not share a silhouette
/// with the rows under it: taller ([`drawer::CURRENT_H`]), a larger mark, a
/// semibold name over a mono state line, on the focused-chip glass (a clearer
/// white fill and a crisp rim — never a halo). Built from [`drawer_row`] it
/// would read as the first item of the list, which is the exact failure the
/// composition rules exist to stop.
pub fn drawer_current<'a, Message: Clone + 'a>(
    mark: Element<'a, Message, Theme>,
    name: impl Into<Fit>,
    state: &str,
    state_tint: Color,
    action: Option<(&str, Message)>,
) -> Element<'a, Message, Theme> {
    let name = name.into();
    let height = name.current_h();
    let lines = column![
        text(name.text)
            .font(font::UI_SEMIBOLD)
            .size(size::BODY)
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .color(color::text()),
        text(state.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .color(state_tint),
    ]
    .spacing(drawer::LINE_GAP)
    .width(Length::Fill);
    // The larger mark eats into its own gap, not the name's position: the
    // name stays on the list's gridline (`ROW_X + MARK + MARK_GAP`) so the
    // choices below hang off it.
    let mut r = row![
        container(mark)
            .width(Length::Fixed(drawer::CURRENT_MARK))
            .height(Length::Fixed(drawer::CURRENT_MARK))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        Space::new().width(Length::Fixed(
            drawer::MARK + drawer::MARK_GAP - drawer::CURRENT_MARK
        )),
        lines,
    ]
    .align_y(Alignment::Center);
    if let Some((label, msg)) = action {
        r = r.push(drawer_verb(label, msg));
    }
    // The lozenge is the slot inset, so the hero's ground never touches the
    // rows above and below it.
    container(
        EasedCell::new(
            container(r)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Alignment::Center)
                .padding([0.0, drawer::ROW_X]),
            drawer_hero_ground,
            theme::CellTone::Focused,
            drawer::RADIUS_HERO,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .inert(),
    )
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .padding([drawer::ROW_INSET, 0.0])
    .into()
}

/// One pickable row of a drawer: a mark, a name, an optional trailing mark,
/// and a ground that lifts under the pointer.
///
/// A widget rather than a [`drawer_row`] because this row is a *choice* — a
/// click on it does something — and a pickable row that does not answer the
/// pointer reads as a picture of one. It is the same fixed [`drawer::ROW_H`]
/// so the popup arithmetic still holds, and the name sits on the same
/// gridline as the hero row's so the list hangs off the hero.
pub fn drawer_choice<'a, Message: Clone + 'a>(
    mark: Element<'a, Message, Theme>,
    label: impl Into<Fit>,
    trailing: Option<Element<'a, Message, Theme>>,
    on_press: Option<Message>,
) -> Element<'a, Message, Theme> {
    let label = label.into();
    let height = label.row_h();
    let mut r = row![
        container(mark)
            .width(Length::Fixed(drawer::MARK))
            .height(Length::Fixed(drawer::MARK))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        text(label.text)
            .font(font::UI)
            .size(size::BODY_SMALL)
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill)
            .color(color::text()),
    ]
    .spacing(drawer::MARK_GAP)
    .align_y(Alignment::Center);
    if let Some(t) = trailing {
        r = r.push(t);
    }
    let face = container(r)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X]);
    let b = EasedCell::new(face, drawer_lift, theme::CellTone::Plain, drawer::RADIUS_ROW)
        .width(Length::Fill)
        .height(Length::Fill);
    slot_h(
        match on_press {
            Some(m) => b.on_press(m).into(),
            None => b.inert().into(),
        },
        height,
    )
}

/// An on/off row of a drawer: a mark, a label and a [`crate::widget::Toggle`]
/// at the right.
///
/// A widget and not a [`drawer_choice`] with a toggle in it because the
/// toggle is itself the control: nesting it in a pressable cell would
/// deliver the click twice. Same [`drawer::ROW_H`] slot and the same
/// mark rail, so a [`drawer_note`] under it hangs off the label.
pub fn drawer_switch_row<'a, Message: 'a>(
    mark: Element<'a, Message, Theme>,
    label: &str,
    toggle: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    slot(
        container(
            row![
                container(mark)
                    .width(Length::Fixed(drawer::MARK))
                    .height(Length::Fixed(drawer::MARK))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
                text(label.to_string())
                    .font(font::UI)
                    .size(size::BODY_SMALL)
                    .color(color::text()),
                Space::new().width(Length::Fill),
                toggle.into(),
            ]
            .spacing(drawer::MARK_GAP)
            .align_y(Alignment::Center),
        )
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X])
        .into(),
    )
}

fn slot<'a, Message: 'a>(body: Element<'a, Message, Theme>) -> Element<'a, Message, Theme> {
    slot_h(body, drawer::ROW_H)
}

/// A row's slot: `height` tall ([`drawer::ROW_H`] for a one-line row), with
/// the row's lozenge inset on the vertical so neighbours never touch. The
/// sheet's arithmetic reads the slot.
fn slot_h<'a, Message: 'a>(body: Element<'a, Message, Theme>, height: f32) -> Element<'a, Message, Theme> {
    container(body)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding([drawer::ROW_INSET, 0.0])
        .into()
}

/// A row for work in flight — "Connecting…": a mark, the name, and a
/// [`spinner`] where a lock would be.
///
/// A widget rather than a [`drawer_choice`] with no press because a row that
/// is merely inert looks disabled; this one is lit a step clearer than the
/// list (it is the one thing the human just asked for) and says why it does
/// not answer the pointer. `phase` is the spinner's, in revolutions.
pub fn drawer_pending<'a, Message: Clone + 'a>(
    mark: Element<'a, Message, Theme>,
    label: impl Into<Fit>,
    note: &str,
    phase: f32,
) -> Element<'a, Message, Theme> {
    let label = label.into();
    let height = label.row_h();
    slot_h(
        EasedCell::new(
            container(
                row![
                    container(mark)
                        .width(Length::Fixed(drawer::MARK))
                        .height(Length::Fixed(drawer::MARK))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                    text(label.text)
                        .font(font::UI)
                        .size(size::BODY_SMALL)
                        .wrapping(Wrapping::WordOrGlyph)
                        .width(Length::Fill)
                        .color(color::text()),
                    text(note.to_string())
                        .font(font::DATA)
                        .size(size::MICRO)
                        .color(color::text_tertiary()),
                    spinner(phase, color::text()),
                ]
                .spacing(drawer::MARK_GAP)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding([0.0, drawer::ROW_X]),
            drawer_rest_ground,
            theme::CellTone::Plain,
            drawer::RADIUS_ROW,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .inert()
        .into(),
        height,
    )
}

/// An inline failure under the list — "couldn't join", "wrong password".
///
/// A widget because the alternative was a toast: the human is looking at the
/// row they clicked, and the reason belongs there. One [`drawer::ROW_H`]
/// slot, the reason elided by the caller. Plain glass with danger ink: the
/// colour is the text's, never a fill, a rim or a glow.
pub fn drawer_error<'a, Message: Clone + 'a>(reason: &str) -> Element<'a, Message, Theme> {
    slot(
        EasedCell::new(
            container(
                text(reason.to_string())
                    .font(font::DATA)
                    .size(size::MICRO)
                    .color(color::danger()),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            .padding([0.0, drawer::ROW_X]),
            drawer_rest_ground,
            theme::CellTone::Plain,
            drawer::RADIUS_ROW,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .inert()
        .into(),
    )
}

/// The drawer's way out to the full pane: a quiet label and an arrow, on a
/// row that lifts under the pointer.
///
/// A widget because every drawer ends in one ("Network settings",
/// "Bluetooth settings") and they must read as the same exit — secondary
/// ink, never a mark, so it is not taken for one more item of the list.
pub fn drawer_link<'a, Message: Clone + 'a>(label: &str, on_press: Message) -> Element<'a, Message, Theme> {
    drawer_link_lit(label, on_press, false)
}

/// [`drawer_link`] that the keyboard may be on: `lit` takes the selected-row
/// glass, so a stop of the arrow keys is never invisible.
pub fn drawer_link_lit<'a, Message: Clone + 'a>(
    label: &str,
    on_press: Message,
    lit: bool,
) -> Element<'a, Message, Theme> {
    let face = container(
        row![
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(color::text_secondary()),
            Space::new().width(Length::Fill),
            text("\u{2192}")
                .font(font::DATA)
                .size(size::MONO)
                .color(color::text_tertiary()),
        ]
        .align_y(Alignment::Center),
    )
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X]);
    slot(
        EasedCell::new(
            face,
            move |t, s| if lit { drawer_lit(t, s) } else { drawer_quiet(t, s) },
            if lit {
                theme::CellTone::Focused
            } else {
                theme::CellTone::Latent
            },
            drawer::RADIUS_ROW,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .on_press(on_press)
        .into(),
    )
}

/// The fold row of a drawer's collapsible section: a label, a mono count and
/// an arrow that points the way the section will go.
///
/// A widget and not a styled container because it is the one row in a sheet
/// that changes the sheet's own height, so it must read as a control (the
/// quiet row's lozenge on hover, secondary ink at rest) and not as one more
/// item of the list above it.
pub fn drawer_fold<'a, Message: Clone + 'a>(
    label: &str,
    count: &str,
    open: bool,
    lit: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let face = container(
        row![
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(color::text_secondary()),
            Space::new().width(Length::Fill),
            text(count.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .color(color::text_tertiary()),
            text(if open { "\u{2191}" } else { "\u{2193}" })
                .font(font::DATA)
                .size(size::MONO)
                .color(color::text_tertiary()),
        ]
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center),
    )
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X]);
    slot(
        EasedCell::new(
            face,
            move |t, s| if lit { drawer_lit(t, s) } else { drawer_quiet(t, s) },
            if lit {
                theme::CellTone::Focused
            } else {
                theme::CellTone::Latent
            },
            drawer::RADIUS_ROW,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .on_press(on_press)
        .into(),
    )
}

/// A drawer note that does something: the mono note of [`drawer_note`] as a
/// quiet row, lit with the row lozenge under the pointer and ending in an
/// arrow.
///
/// A widget and not a [`drawer_note`] with a press because a note is read as
/// inert; this one ("+3 more in history") hands the human the rest of the
/// list, so it has to answer the pointer like [`drawer_fold`] does.
pub fn drawer_more<'a, Message: Clone + 'a>(
    note: &str,
    lit: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let face = container(
        row![
            text(note.to_string())
                .font(font::DATA)
                .size(size::MONO)
                .color(color::text_secondary()),
            Space::new().width(Length::Fill),
            text("\u{2193}")
                .font(font::DATA)
                .size(size::MONO)
                .color(color::text_tertiary()),
        ]
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center),
    )
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X]);
    slot(
        EasedCell::new(
            face,
            move |t, s| if lit { drawer_lit(t, s) } else { drawer_quiet(t, s) },
            if lit {
                theme::CellTone::Focused
            } else {
                theme::CellTone::Latent
            },
            drawer::RADIUS_ROW,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .on_press(on_press)
        .into(),
    )
}

/// A power row: a mark, a label and, at the right, an optional mono note
/// ("password", "not permitted").
///
/// A widget because a row the human can act on and a row the machine has
/// greyed out for its own reasons must read as the same row in two states. A
/// row with a press lifts under the pointer like [`drawer_choice`]; a row with
/// none keeps no ground and no hover, so it cannot be taken for a button, and
/// its label drops to the tertiary ink. The caller sets the mark's ink to match.
/// Availability is shown by this grey, never by the accent.
pub fn drawer_action<'a, Message: Clone + 'a>(
    mark: Element<'a, Message, Theme>,
    label: &str,
    note: Option<&str>,
    on_press: Option<Message>,
) -> Element<'a, Message, Theme> {
    let label_ink = if on_press.is_some() {
        color::text()
    } else {
        color::text_tertiary()
    };
    let mut r = row![
        container(mark)
            .width(Length::Fixed(drawer::MARK))
            .height(Length::Fixed(drawer::MARK))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        text(label.to_string())
            .font(font::UI)
            .size(size::BODY_SMALL)
            .color(label_ink),
        Space::new().width(Length::Fill),
    ]
    .spacing(drawer::MARK_GAP)
    .align_y(Alignment::Center);
    if let Some(note) = note {
        r = r.push(
            text(note.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .color(color::text_tertiary()),
        );
    }
    let face = container(r)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X]);
    let body: Element<'a, Message, Theme> = match on_press {
        Some(m) => EasedCell::new(face, drawer_lift, theme::CellTone::Plain, drawer::RADIUS_ROW)
            .width(Length::Fill)
            .height(Length::Fill)
            .on_press(m)
            .into(),
        None => face.into(),
    };
    slot(body)
}

/// A row that asks for a second answer before a thing is done: its label is
/// the action in full ("Confirm log out"), in danger ink when the action
/// cannot be taken back, and a Cancel pill at the right on the hero's glass.
///
/// A widget because every confirmation in a drawer must look the same and put
/// its way out in the same place. The confirm half is one press, the whole
/// label; Cancel is the pill. Neither is the accent.
pub fn drawer_confirm<'a, Message: Clone + 'a>(
    label: &str,
    danger: bool,
    on_confirm: Message,
    on_cancel: Message,
) -> Element<'a, Message, Theme> {
    let ink = if danger { color::danger() } else { color::text() };
    let confirm = EasedCell::new(
        container(
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(ink),
        )
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X]),
        drawer_lift,
        theme::CellTone::Plain,
        drawer::RADIUS_ROW,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .on_press(on_confirm);
    let cancel = EasedCell::new(
        text("Cancel")
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .color(color::text_secondary()),
        drawer_pill,
        theme::CellTone::Plain,
        radius::PILL,
    )
    .padding([space::ROW_Y / 2.0, drawer::ROW_X])
    .on_press(on_cancel);
    slot(
        row![confirm, cancel]
            .spacing(drawer::MARK_GAP)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    )
}

/// A confirmation whose label is too long to share a row with its Cancel
/// pill: the label takes the first [`drawer::ROW_H`] whole, and the Cancel sits
/// alone on the second. Two rows tall, so the caller passes `2.0 * ROW_H` to
/// `Sheet::block`.
///
/// A widget beside [`drawer_confirm`] because the update's Confirm names the
/// whole upgrade ("Confirm update all (37) & reboot") and must not wrap out of
/// its row. Same ground, danger ink and Cancel pill as the one-row form.
pub fn drawer_confirm_stacked<'a, Message: Clone + 'a>(
    label: &str,
    danger: bool,
    on_confirm: Message,
    on_cancel: Message,
) -> Element<'a, Message, Theme> {
    let ink = if danger { color::danger() } else { color::text() };
    let confirm = EasedCell::new(
        container(
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(ink)
                .wrapping(text::Wrapping::None),
        )
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X]),
        drawer_lift,
        theme::CellTone::Plain,
        drawer::RADIUS_ROW,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .on_press(on_confirm);
    let cancel = EasedCell::new(
        text("Cancel")
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .color(color::text_secondary()),
        drawer_pill,
        theme::CellTone::Plain,
        radius::PILL,
    )
    .padding([space::ROW_Y / 2.0, drawer::ROW_X])
    .on_press(on_cancel);
    column![
        slot(confirm.into()),
        slot(
            row![Space::new().width(Length::Fill), cancel]
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        ),
    ]
    .width(Length::Fill)
    .into()
}

/// A drawer's level row: a mute button wearing the device's glyph, a rail
/// and the percent.
///
/// A widget because [`volume_slider`](crate::widget::volume_slider) is the
/// bar's 64px tick-and-rail and a drawer needs one that fills its measure
/// with a knob a pointer can find. One [`drawer::ROW_H`] slot like every
/// row. `accent` makes the fill the drawer's one yellow; a muted level keeps
/// its position on tertiary ink.
pub fn drawer_level<'a, Message: Clone + 'a>(
    mark: Element<'a, Message, Theme>,
    on_mute: Message,
    value: f32,
    muted: bool,
    accent: bool,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message, Theme> {
    use iced::widget::slider;
    let v = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (fill, reading) = match (muted, accent) {
        (true, _) => (color::text_tertiary(), color::text_tertiary()),
        (false, true) => (color::accent(), color::accent_text()),
        (false, false) => (color::text_secondary(), color::text()),
    };
    let track = slider(0.0..=1.0_f32, v, on_change)
        .step(0.01_f32)
        .width(Length::Fill)
        .style(move |_t: &Theme, status: slider::Status| {
            let knob = match status {
                slider::Status::Active => fill,
                _ => color::text(),
            };
            slider::Style {
                rail: slider::Rail {
                    backgrounds: (
                        iced::Background::Color(fill),
                        iced::Background::Color(color::track()),
                    ),
                    width: drawer::LEVEL_RAIL,
                    border: iced::Border {
                        radius: (drawer::LEVEL_RAIL / 2.0).into(),
                        ..iced::Border::default()
                    },
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle {
                        radius: drawer::LEVEL_KNOB_R,
                    },
                    background: iced::Background::Color(knob),
                    border_color: Color::TRANSPARENT,
                    border_width: 0.0,
                },
            }
        });
    let shown = if muted {
        "mute".to_string()
    } else {
        format!("{}%", (v * 100.0).round() as u32)
    };
    // The mark is a button with the lozenge hover of a pickable row, sized
    // to its own square plus the row's inset so it is a fair target.
    let mute = EasedCell::new(
        container(mark)
            .width(Length::Fixed(drawer::MARK))
            .height(Length::Fixed(drawer::MARK))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        drawer_quiet,
        theme::CellTone::Latent,
        drawer::RADIUS_ROW,
    )
    .padding(space::ROW_Y / 2.0)
    .on_press(on_mute);
    slot(
        EasedCell::new(
            container(
                row![
                    mute,
                    track,
                    container(
                        text(shown)
                            .font(font::DATA)
                            .size(size::MICRO)
                            .color(reading)
                            .wrapping(text::Wrapping::None),
                    )
                    .width(Length::Fixed(drawer::LEVEL_READOUT_W))
                    .align_x(Alignment::End),
                ]
                .spacing(drawer::MARK_GAP)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Alignment::Center)
            // The button's own pad is part of the gridline, so the mark lands on
            // the list's mark column.
            .padding([0.0, drawer::ROW_X - space::ROW_Y / 2.0]),
            drawer_rest_ground,
            theme::CellTone::Plain,
            drawer::RADIUS_ROW,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .inert()
        .into(),
    )
}

/// A drawer row that says why the list is empty — "off", "searching…".
///
/// A widget because an empty drawer that shows nothing reads as broken, and
/// the note must take exactly one [`drawer::ROW_H`] so the popup that was
/// sized for it does not clip. Mono and tertiary: it is a state, not an item.
pub fn drawer_note<'a, Message: 'a>(note: &str) -> Element<'a, Message, Theme> {
    container(
        text(note.to_string())
            .font(font::DATA)
            .size(size::MONO)
            .color(color::text_tertiary()),
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::ROW_H))
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X + drawer::MARK + drawer::MARK_GAP])
    .into()
}

/// [`drawer_note`] flush with the row's own left edge, for a note that sits
/// under a full-width control (a segmented selector) rather than under rows
/// that lead with a mark. A fn and not a flag because the two never mix in one
/// drawer.
pub fn drawer_note_flush<'a, Message: 'a>(note: &str) -> Element<'a, Message, Theme> {
    container(
        text(note.to_string())
            .font(font::DATA)
            .size(size::MONO)
            .color(color::text_tertiary()),
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::ROW_H))
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X])
    .into()
}

/// [`drawer_sheet_head`] with a mono reading at its right ("3 new").
///
/// A widget and not a styled container because the notification drawer's head
/// is the only one that counts something, and the count must sit on the same
/// strip, in the same ink, as the readings of [`drawer_fold`] and
/// [`drawer_row`]. Empty `count` draws the bare head. [`drawer::HEAD_H`] tall.
pub fn drawer_sheet_head_count<'a, Message: 'a>(heading: &str, count: &str) -> Element<'a, Message, Theme> {
    container(
        row![
            micro_label(heading),
            Space::new().width(Length::Fill),
            text(count.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .color(color::text_tertiary()),
        ]
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(drawer::HEAD_H))
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X])
    .into()
}

/// What a [`drawer_entry`] says and does.
pub struct EntryRow<'a, Message> {
    /// The leading mark, [`drawer::MARK`] square.
    pub mark: Element<'a, Message, Theme>,
    /// One line, already cut to fit.
    pub summary: String,
    /// The trailing reading ("mail 4m"), already cut to fit.
    pub meta: String,
    /// Already seen: the summary drops a step of ink.
    pub read: bool,
    /// Revealed or keyboard-selected: the focused-chip glass.
    pub lit: bool,
    /// The pointer is on this row: the reading gives way to the dismiss cross.
    pub hot: bool,
    pub on_press: Message,
    pub on_dismiss: Message,
    /// The pointer entered / left the row.
    pub on_enter: Message,
    pub on_exit: Message,
}

/// One notification in a drawer's list: a mark, a one-line summary and a mono
/// reading, on the same lozenge as [`drawer_choice`], and a dismiss cross that
/// takes the reading's place under the pointer.
///
/// A widget because a notification row has two targets in one slot (the row
/// opens its detail, the cross removes it) and a state a choice has not: the
/// summary is full ink while unread and secondary once read, and a revealed
/// or keyboard-selected row takes the focused-chip glass. Selection is a
/// brighter fill and a crisp rim, never the accent. Fixed [`drawer::ROW_H`].
pub fn drawer_entry<'a, Message: Clone + 'a>(e: EntryRow<'a, Message>) -> Element<'a, Message, Theme> {
    let ink = if e.read {
        color::text_secondary()
    } else {
        color::text()
    };
    let tail: Element<'a, Message, Theme> = if e.hot {
        EasedCell::new(
            container(
                text("\u{d7}")
                    .font(font::DATA)
                    .size(size::BODY_SMALL)
                    .color(color::text_secondary()),
            )
            .center(Length::Fill),
            drawer_dismiss,
            theme::CellTone::Latent,
            drawer::RADIUS_ROW,
        )
        .width(Length::Fixed(drawer::DISMISS))
        .height(Length::Fixed(drawer::DISMISS))
        .on_press(e.on_dismiss)
        .into()
    } else {
        // The cross's slot is as tall as the cross, so the row's text does
        // not shift when it appears.
        container(
            text(e.meta)
                .font(font::DATA)
                .size(size::MICRO)
                .wrapping(text::Wrapping::None)
                .color(color::text_tertiary()),
        )
        .height(Length::Fixed(drawer::DISMISS))
        .align_y(Alignment::Center)
        .into()
    };
    let r = row![
        container(e.mark)
            .width(Length::Fixed(drawer::MARK))
            .height(Length::Fixed(drawer::MARK))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        container(
            text(e.summary)
                .font(font::UI)
                .size(size::BODY_SMALL)
                .wrapping(text::Wrapping::None)
                .color(ink),
        )
        .width(Length::Fill)
        .clip(true),
        tail,
    ]
    .spacing(drawer::MARK_GAP)
    .align_y(Alignment::Center);
    let face = container(r)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_X]);
    let lit = e.lit;
    let b = EasedCell::new(
        face,
        move |t: &Theme, status| {
            if lit {
                drawer_lit(t, status)
            } else {
                drawer_lift(t, status)
            }
        },
        if lit {
            theme::CellTone::Focused
        } else {
            theme::CellTone::Plain
        },
        drawer::RADIUS_ROW,
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .on_press(e.on_press);
    slot(
        iced::widget::mouse_area(b)
            .on_enter(e.on_enter)
            .on_exit(e.on_exit)
            .into(),
    )
}

/// What a window is doing, for the state chip on its row. One chip at most,
/// in this order of precedence: a window that wants the human is said before
/// one that is only playing, and so on down to plain focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    Attention,
    Playing,
    Minimized,
    Focused,
}

impl WindowState {
    /// The chip's words. Short enough that a chip's width is known before it
    /// is laid out ([`group_list::CHIP_CHAR_W`]).
    pub fn label(self) -> &'static str {
        match self {
            WindowState::Attention => "Attention",
            WindowState::Playing => "Playing",
            WindowState::Minimized => "Minimized",
            WindowState::Focused => "Focused",
        }
    }
}

/// The head of a window list: the application's mark, its name as the
/// drawers' small tracked label, and a count reading at the right
/// ("4 windows").
///
/// A widget and not a styled container because the drawer's height is
/// computed before it is drawn, and the one thing that draws the head must be
/// exactly [`group_list::HEAD_H`] tall whatever the name is. It is
/// [`drawer_sheet_head_count`] with the application's mark leading the label,
/// so a window list and a drawer open on the same strip. The caller elides the
/// name to the width it has.
pub fn group_head<'a, Message: 'a>(
    icon: Element<'a, Message, Theme>,
    name: &str,
    count: &str,
) -> Element<'a, Message, Theme> {
    container(
        row![
            container(icon)
                .width(Length::Fixed(group_list::HEAD_ICON))
                .height(Length::Fixed(group_list::HEAD_ICON))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            text(tracked(name))
                .font(font::DATA_MEDIUM)
                .size(size::MICRO)
                .color(color::text_tertiary())
                .wrapping(text::Wrapping::None),
            Space::new().width(Length::Fill),
            text(count.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .color(color::text_tertiary()),
        ]
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(group_list::HEAD_H))
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X])
    .into()
}

/// One window of a group, as a card: a header line (icon, title, and one
/// trailing slot that holds the state chip at rest and the close cross while
/// the card is hot) over a thumbnail slot.
///
/// A widget and not a styled container because a card has four targets in one
/// ground and the drawer's arithmetic reads its size: the press raises the
/// window, the middle press closes it, the right press asks for its menu, and
/// the cross closes it too. The ground is the drawers' own glass cell
/// ([`EasedCell`], a compositor pane), the same lozenge the power drawer's
/// rows are, so the cards and the rest of the bar are one material.
///
/// The slot is the caller's: the compositor draws the window's live thumbnail
/// *over* this widget, so whatever is in the slot is what shows for a window
/// the compositor did not draw (a placeholder), and the hover ground belongs to
/// the margin ([`group_list::CARD_PAD`]) and the header, never the slot.
/// Selection (the keyboard's card) is the brighter fill and a crisp rim; the
/// focused window rests on the focused-chip glass, and only its *title* takes
/// the accent, so a list has one yellow.
pub struct WindowCard<'a, Message> {
    /// The application's icon, [`group_list::CARD_ICON`] square.
    pub icon: Element<'a, Message, Theme>,
    /// The close cross's mark, drawn by the caller from the icon theme.
    pub cross: Element<'a, Message, Theme>,
    /// The title, already cut to fit.
    pub title: String,
    /// What the window is doing, as one small mark ([`group_list::BADGE`]
    /// square) at the header's end: the title keeps the rest of the line. The
    /// caller draws it from the icon theme ([`window_state_icon`] names it).
    pub badge: Option<Element<'a, Message, Theme>>,
    /// The focused window: its title is the list's one accent.
    pub focused: bool,
    /// Put away: the title and the slot's placeholder dim.
    pub minimized: bool,
    /// The keyboard's card.
    pub selected: bool,
    /// The pointer, or the keyboard, is on this card: the cross takes the
    /// state chip's place, and a card the pointer is not really over (a
    /// capture) still draws its hover.
    pub hot: bool,
    /// What fills the thumbnail slot under the compositor's drawing.
    pub slot: Element<'a, Message, Theme>,
    /// The card's width and its slot's, and the slot's height.
    pub width: f32,
    pub slot_w: f32,
    pub slot_h: f32,
    pub on_press: Message,
    pub on_middle: Message,
    pub on_right: Message,
    pub on_close: Message,
    pub on_enter: Message,
}

/// The freedesktop symbolic icon that stands for a window's state on its card,
/// and the ink it is drawn in. One small mark per state, so they stay apart
/// without a word: a speaker for a playing window, the minimize dash for one
/// put away (dim), a warning for one that wants the human. Focus has no mark:
/// the gold title and the focused glass already say it.
pub fn window_state_icon(state: WindowState) -> Option<(&'static str, Color)> {
    match state {
        WindowState::Attention => Some(("dialog-warning", color::text())),
        WindowState::Playing => Some(("audio-volume-high", color::text_secondary())),
        WindowState::Minimized => Some(("window-minimize", color::text_tertiary())),
        WindowState::Focused => None,
    }
}

/// A card's height for a slot `slot_h` tall.
pub fn window_card_height(slot_h: f32) -> f32 {
    2.0 * group_list::CARD_PAD + group_list::HEADER_H + group_list::HEADER_GAP + slot_h
}

/// One window card. See [`WindowCard`].
pub fn window_card<'a, Message: Clone + 'a>(c: WindowCard<'a, Message>) -> Element<'a, Message, Theme> {
    let title_color = if c.focused {
        color::accent_text()
    } else if c.minimized {
        color::text_tertiary()
    } else {
        color::text()
    };
    let title_face = if c.focused { font::UI_MEDIUM } else { font::UI };
    let trailing: Element<'a, Message, Theme> = if c.hot {
        EasedCell::new(
            container(c.cross).center(Length::Fill),
            drawer_dismiss,
            theme::CellTone::Latent,
            drawer::RADIUS_ROW,
        )
        .width(Length::Fixed(group_list::CLOSE))
        .height(Length::Fixed(group_list::CLOSE))
        .on_press(c.on_close)
        .into()
    } else if let Some(badge) = c.badge {
        container(badge)
            .width(Length::Fixed(group_list::BADGE))
            .height(Length::Fixed(group_list::BADGE))
            .center(Length::Fill)
            .into()
    } else {
        Space::new().into()
    };
    let header = Row::new()
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center)
        .height(Length::Fixed(group_list::HEADER_H))
        .push(
            container(c.icon)
                .width(Length::Fixed(group_list::CARD_ICON))
                .height(Length::Fixed(group_list::CARD_ICON)),
        )
        .push(
            container(
                text(c.title)
                    .font(title_face)
                    .size(size::BODY_SMALL)
                    .wrapping(text::Wrapping::None)
                    .color(title_color),
            )
            .width(Length::Fill)
            .clip(true),
        )
        .push(
            container(trailing)
                .width(Length::Fixed(group_list::CLOSE))
                .height(Length::Fixed(group_list::CLOSE))
                .align_x(Alignment::End)
                .align_y(Alignment::Center),
        );
    let slot = container(c.slot)
        .width(Length::Fixed(c.slot_w))
        .height(Length::Fixed(c.slot_h))
        .clip(true);
    let face = Column::new()
        .spacing(group_list::HEADER_GAP)
        .push(header)
        .push(slot);
    let (selected, focused, hot) = (c.selected, c.focused, c.hot);
    // A window put away is a ghost cell, as a minimized chip is: no fill, only
    // its faint rim, so the card reads as away before its title is read.
    let minimized = c.minimized;
    let tone = if selected || focused {
        theme::CellTone::Focused
    } else if minimized {
        theme::CellTone::Away
    } else {
        theme::CellTone::Plain
    };
    let cell = EasedCell::new(
        container(face).padding(group_list::CARD_PAD),
        move |_t: &Theme, status| card_ground(selected, focused, minimized, hot, status),
        tone,
        drawer::RADIUS_HERO,
    )
    .width(Length::Fixed(c.width))
    .height(Length::Fixed(window_card_height(c.slot_h)))
    .on_press(c.on_press);
    iced::widget::mouse_area(cell)
        .on_enter(c.on_enter)
        .on_middle_press(c.on_middle)
        .on_right_press(c.on_right)
        .into()
}

/// A card's ground: the drawers' lozenge at rest, a step brighter with a
/// brighter hairline under the pointer; the focused window on the focused-chip
/// glass; the keyboard's card on the hovered focused glass with its crisp rim.
/// `hot` is the app's own record that the pointer is on the card (the fact that
/// shows the cross), so the ground and the cross always agree.
fn card_ground(
    selected: bool,
    focused: bool,
    minimized: bool,
    hot: bool,
    status: button::Status,
) -> button::Style {
    let status = match status {
        button::Status::Active if hot => button::Status::Hovered,
        other => other,
    };
    let (fill, rim) = match (selected, focused, status) {
        (_, _, button::Status::Pressed) => (color::cell_press(), color::cell_rim_hover()),
        (true, _, _) => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
        (false, true, button::Status::Hovered) => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
        (false, true, _) => (color::cell_focus(), color::cell_focus_rim()),
        (false, false, button::Status::Hovered) => (color::cell_hover(), color::cell_rim_hover()),
        (false, false, _) if minimized => (Color::TRANSPARENT, color::cell_rim_away()),
        (false, false, _) => (color::cell(), color::cell_rim()),
    };
    glass_button(fill, rim, drawer::RADIUS_HERO)
}

/// The lines of a notification's body, revealed under its row, on the name's
/// gridline and in the secondary ink. [`drawer_detail_height`] tall.
///
/// A widget because the sheet's arithmetic has to know the block's height
/// before it is drawn, and the one function that draws the lines is the one
/// that sizes them.
pub fn drawer_detail<'a, Message: 'a>(lines: Vec<String>) -> Element<'a, Message, Theme> {
    let height = drawer_detail_height(lines.len());
    let mut col = Column::new();
    for line in lines {
        col = col.push(
            container(
                text(line)
                    .font(font::UI)
                    .size(size::BODY_SMALL)
                    .wrapping(text::Wrapping::None)
                    .color(color::text_secondary()),
            )
            .height(Length::Fixed(drawer::DETAIL_LINE_H))
            .align_y(Alignment::Center),
        );
    }
    container(col)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding(iced::Padding {
            top: drawer::DETAIL_PAD / 2.0,
            right: drawer::ROW_X,
            bottom: drawer::DETAIL_PAD / 2.0,
            left: drawer::ROW_X + drawer::MARK + drawer::MARK_GAP,
        })
        .into()
}

/// The height [`drawer_detail`] takes for `lines` lines.
pub fn drawer_detail_height(lines: usize) -> f32 {
    lines as f32 * drawer::DETAIL_LINE_H + drawer::DETAIL_PAD
}

/// A row of verbs on the hero's pill glass ("Reply", "Archive"), on the name's
/// gridline. One [`drawer::ROW_H`] slot.
///
/// A widget so a drawer's verbs are always the hero's [`drawer_current`] pill,
/// whether they hang off the hero or off a revealed row.
pub fn drawer_pills<'a, Message: Clone + 'a>(verbs: Vec<(String, Message)>) -> Element<'a, Message, Theme> {
    let mut r = Row::new().spacing(drawer::MARK_GAP).align_y(Alignment::Center);
    for (label, msg) in verbs {
        r = r.push(
            EasedCell::new(
                text(label)
                    .font(font::UI_MEDIUM)
                    .size(size::BODY_SMALL)
                    .color(color::text_secondary()),
                drawer_pill,
                theme::CellTone::Plain,
                radius::PILL,
            )
            .padding([space::ROW_Y / 2.0, drawer::ROW_X])
            .on_press(msg),
        );
    }
    container(r)
        .width(Length::Fill)
        .height(Length::Fixed(drawer::ROW_H))
        .align_y(Alignment::Center)
        .padding(iced::Padding {
            top: 0.0,
            right: drawer::ROW_X,
            bottom: 0.0,
            left: drawer::ROW_X + drawer::MARK + drawer::MARK_GAP,
        })
        .into()
}

/// A charging bolt: a filled lightning glyph in `side` px, in the caller's ink.
///
/// A widget because the themed icon sets carry no bolt (the nearest is the
/// Thunderbolt port), and a hand-drawn path beats a placeholder quad. Neutral
/// ink, flat fill, no glow.
pub fn bolt<'a, Message: 'a>(side: f32, tint: Color) -> Element<'a, Message, Theme> {
    iced::widget::canvas(Bolt { tint })
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .into()
}

struct Bolt {
    tint: Color,
}

impl<Message> iced::widget::canvas::Program<Message> for Bolt {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        use iced::widget::canvas::{self, Path};
        // The unit-square outline of the bolt, scaled to the box.
        const POINTS: [(f32, f32); 6] = [
            (0.62, 0.0),
            (0.12, 0.58),
            (0.46, 0.58),
            (0.38, 1.0),
            (0.88, 0.38),
            (0.54, 0.38),
        ];
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let path = Path::new(|b| {
            for (i, (x, y)) in POINTS.iter().enumerate() {
                let p = iced::Point::new(x * bounds.width, y * bounds.height);
                if i == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
            b.close();
        });
        frame.fill(&path, self.tint);
        vec![frame.into_geometry()]
    }
}

/// A drawer's magnitude hero: one compact band, the reading at the left
/// (behind a [`bolt`] while `charging`) and
/// its one detail line ("1 h 20 m left"), right-aligned, at the right, on the
/// focused-chip glass. [`drawer::HEAD_SWITCH_H`] tall, so the number
/// carries the band and no space inside it is empty.
///
/// `tint` is the reading's ink: the pane's one live yellow only when the
/// reading is the live value, danger when it needs the human, the text ink
/// otherwise. A widget rather than a [`drawer_current`] because the reading is
/// a number, set at [`size::PANE_TITLE`] so it is still the thing you see
/// first.
pub fn drawer_magnitude<'a, Message: Clone + 'a>(
    number: &str,
    unit: &str,
    tint: Color,
    charging: bool,
    detail: &str,
) -> Element<'a, Message, Theme> {
    let reading = row![
        text(number.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::PANE_TITLE)
            .color(tint),
        container(
            text(unit.to_string())
                .font(font::DATA)
                .size(size::BODY_SMALL)
                .color(color::text_tertiary()),
        )
        // The smaller face has the shallower descent: lift it onto the
        // number's baseline.
        .padding(iced::Padding {
            bottom: drawer::LINE_GAP,
            ..iced::Padding::ZERO
        }),
    ]
    .spacing(drawer::MARK_GAP / 2.0)
    .align_y(Alignment::End);
    let lines = text(detail.to_string())
        .font(font::DATA)
        .size(size::BODY_SMALL)
        .color(color::text_secondary());
    let mut band = Row::new()
        .align_y(Alignment::Center)
        .spacing(drawer::MARK_GAP / 2.0);
    if charging {
        band = band.push(bolt(drawer::MARK, color::text()));
    }
    let band = band
        .push(reading)
        .push(Space::new().width(Length::Fill))
        .push(lines);
    container(
        EasedCell::new(
            container(band)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Alignment::Center)
                .padding([0.0, drawer::ROW_X]),
            drawer_hero_ground,
            theme::CellTone::Focused,
            drawer::RADIUS_HERO,
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .inert(),
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::HEAD_SWITCH_H))
    .padding([drawer::ROW_INSET, 0.0])
    .into()
}

/// A segmented choice in one glass lozenge: equal cells, one of them in force.
///
/// Each option is `(label, in force, on press)`. The one in force is the
/// focused chip's glass, a step clearer with the crisp white rim, and its
/// label is the full ink: selection is a brighter fill and a rim, never the
/// accent. A `None` press greys the option out and it does not answer the
/// pointer (a profile the machine does not offer).
///
/// A widget because every exclusive choice in a drawer must read as the same
/// control; a pill row built per drawer drifts in height and in what "chosen"
/// looks like.
pub fn segment_control<'a, Message: Clone + 'a>(
    options: Vec<(&str, bool, Option<Message>)>,
) -> Element<'a, Message, Theme> {
    let mut group = Row::new()
        .spacing(drawer::SEGMENT_GAP)
        .width(Length::Fill)
        .height(Length::Fill);
    for (label, selected, on_press) in options {
        let enabled = on_press.is_some();
        // A disabled segment is dim even when it is the current choice: the
        // fill still says "this is selected", and the ink says "not now".
        let ink = match (selected, enabled) {
            (true, true) => color::text(),
            (_, true) => color::text_secondary(),
            (_, false) => color::text_tertiary(),
        };
        let face = container(
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(ink),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
        let cell = EasedCell::new(
            face,
            move |_t: &Theme, status: button::Status| segment_style(selected, enabled, status),
            if selected {
                theme::CellTone::Focused
            } else {
                theme::CellTone::Latent
            },
            radius::PILL,
        )
        .width(Length::Fill)
        .height(Length::Fill);
        let cell: Element<'a, Message, Theme> = match on_press {
            Some(m) => cell.on_press(m).into(),
            None => cell.inert().into(),
        };
        group = group.push(cell);
    }
    EasedCell::new(
        container(group)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(drawer::SEGMENT_GAP),
        drawer_pill_ground,
        theme::CellTone::Plain,
        radius::PILL,
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::SEGMENT_H))
    .inert()
    .into()
}

/// A segment's ground: the one in force is the focused-chip glass; the others
/// lift on hover, and a greyed option never lifts.
fn segment_style(selected: bool, enabled: bool, status: button::Status) -> button::Style {
    let hovered = enabled && matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (fill, rim) = match (selected, enabled, status) {
        (true, _, _) if hovered => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
        (true, _, _) => (color::cell_focus(), color::cell_focus_rim()),
        (false, true, button::Status::Hovered) => (color::cell_hover(), color::cell_rim_hover()),
        (false, true, button::Status::Pressed) => (color::cell_press(), color::cell_rim_hover()),
        _ => (Color::TRANSPARENT, Color::TRANSPARENT),
    };
    glass_button(fill, rim, radius::PILL)
}

/// A drawer row's secondary figure, such as a device's battery: mono and
/// tertiary, so it reads as a reading and never competes with the name.
pub fn drawer_figure<'a, Message: 'a>(figure: &str) -> Element<'a, Message, Theme> {
    text(figure.to_string())
        .font(font::DATA)
        .size(size::MICRO)
        .color(color::text_tertiary())
        .into()
}

/// A drawer row's verb (Pair, Disconnect): a small glass pill, [`verb::H`]
/// tall so it sits inside the row's own rim with air around it, its label on
/// the pill's optical middle.
///
/// A widget because the hero and the pickable rows must draw the same button.
/// It takes the press itself, so it lights on its own inside a row that is
/// also pressable; the row sees a captured event and does not fire twice.
pub fn drawer_verb<'a, Message: Clone + 'a>(label: &str, on_press: Message) -> Element<'a, Message, Theme> {
    let face = container(
        text(label.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .color(color::text_secondary()),
    )
    .height(Length::Fixed(verb::H))
    .align_y(Alignment::Center)
    .padding(iced::Padding {
        top: 2.0 * optical::CAPS_DROP,
        right: verb::X,
        bottom: 0.0,
        left: verb::X,
    });
    EasedCell::new(face, drawer_pill, theme::CellTone::Plain, radius::PILL)
        .on_press(on_press)
        .into()
}

/// A quick action's tile: its mark, its label and, under the label, a mono
/// note when it needs one ("needs approval").
///
/// A pressable tile lifts under the pointer like a drawer's choice row. A tile
/// with no press keeps its rest glass and no hover, so it cannot read as
/// something a click will do, and its label drops to the secondary ink.
pub fn drawer_tile<'a, Message: Clone + 'a>(
    mark: Element<'a, Message, Theme>,
    label: &str,
    note: Option<&str>,
    on_press: Option<Message>,
) -> Element<'a, Message, Theme> {
    let enabled = on_press.is_some();
    let mut lines = Column::new().push(
        text(label.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .color(if enabled {
                color::text()
            } else {
                color::text_secondary()
            }),
    );
    if let Some(note) = note {
        lines = lines.push(
            text(note.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .color(color::text_tertiary()),
        );
    }
    let face = container(
        row![
            container(mark)
                .width(Length::Fixed(drawer::MARK))
                .height(Length::Fixed(drawer::MARK))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
            lines,
        ]
        .spacing(drawer::MARK_GAP)
        .align_y(Alignment::Center),
    )
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .padding([0.0, drawer::ROW_X]);
    let b = EasedCell::new(
        face,
        move |_t: &Theme, status: button::Status| tile_style(enabled, status),
        theme::CellTone::Plain,
        drawer::RADIUS_ROW,
    )
    .width(Length::Fill)
    .height(Length::Fixed(drawer::TILE_H));
    match on_press {
        Some(m) => b.on_press(m).into(),
        None => b.inert().into(),
    }
}

/// A tile's ground: a lift under the pointer when it answers the pointer,
/// the rest glass otherwise.
fn tile_style(enabled: bool, status: button::Status) -> button::Style {
    let (fill, rim) = match (enabled, status) {
        (true, button::Status::Hovered) => (color::cell_hover(), color::cell_rim_hover()),
        (true, button::Status::Pressed) => (color::cell_press(), color::cell_rim_hover()),
        _ => (color::cell(), color::cell_rim()),
    };
    glass_button(fill, rim, drawer::RADIUS_ROW)
}

/// The height [`tile_grid`] takes for `count` tiles, two to a row.
pub fn tile_grid_height(count: usize) -> f32 {
    let rows = count.div_ceil(2) as f32;
    rows * drawer::TILE_H + (rows - 1.0).max(0.0) * drawer::TILE_GAP
}

/// Tiles two to a row, [`drawer::TILE_GAP`] apart, sized the way
/// [`tile_grid_height`] says. An odd last tile keeps its half and leaves the
/// other empty, so every tile is the same width.
pub fn tile_grid<'a, Message: 'a>(tiles: Vec<Element<'a, Message, Theme>>) -> Element<'a, Message, Theme> {
    let mut col = Column::new().spacing(drawer::TILE_GAP).width(Length::Fill);
    let mut tiles = tiles.into_iter();
    while let Some(first) = tiles.next() {
        let second: Element<'a, Message, Theme> = match tiles.next() {
            Some(t) => t,
            None => Space::new().width(Length::Fill).into(),
        };
        col = col.push(
            row![
                container(first).width(Length::FillPortion(1)),
                container(second).width(Length::FillPortion(1)),
            ]
            .spacing(drawer::TILE_GAP),
        );
    }
    col.into()
}

/// A drawer row's ground at rest: the bar cell's own glass lozenge.
///
/// A look for an [`EasedCell`] lens, not a container: with compositor glass on
/// the pane draws this ground and the client paints nothing; without it this
/// is the painted fallback. The cell tokens and not [`color::lift()`]: they are
/// STYLE.md's figures brought back to linear light, which is how iced blends,
/// so a row reads as the same glass as the chips on the pill above it.
fn drawer_rest_ground(_t: &Theme, _s: button::Status) -> button::Style {
    glass_button(color::cell(), color::cell_rim(), drawer::RADIUS_ROW)
}

/// The hero's ground: the focused-chip glass — a step clearer fill and a
/// crisp white rim, neutral. No accent and no glow.
fn drawer_hero_ground(_t: &Theme, _s: button::Status) -> button::Style {
    glass_button(color::cell_focus(), color::cell_focus_rim(), drawer::RADIUS_HERO)
}

/// The segment group's ground: the rest glass on a pill.
fn drawer_pill_ground(_t: &Theme, _s: button::Status) -> button::Style {
    glass_button(color::cell(), color::cell_rim(), radius::PILL)
}

/// A pickable row: a glass lozenge at rest that lifts a step and takes a
/// brighter hairline under the pointer. Never the accent — a hover is not a
/// state.
fn drawer_lift(_t: &Theme, status: button::Status) -> button::Style {
    let (fill, rim) = match status {
        button::Status::Hovered => (color::cell_hover(), color::cell_rim_hover()),
        button::Status::Pressed => (color::cell_press(), color::cell_rim_hover()),
        _ => (color::cell(), color::cell_rim()),
    };
    glass_button(fill, rim, drawer::RADIUS_ROW)
}

/// A selected or revealed row: the focused-chip glass, a step clearer with a
/// crisp rim. Never the accent.
fn drawer_lit(_t: &Theme, status: button::Status) -> button::Style {
    let (fill, rim) = match status {
        button::Status::Hovered => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
        button::Status::Pressed => (color::cell_focus_press(), color::cell_focus_rim_hover()),
        _ => (color::cell_focus(), color::cell_focus_rim()),
    };
    glass_button(fill, rim, drawer::RADIUS_ROW)
}

/// A row's dismiss cross: bare until the pointer is on it.
fn drawer_dismiss(_t: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Hovered | button::Status::Pressed => {
            glass_button(color::cell_press(), color::cell_rim_hover(), drawer::RADIUS_ROW)
        }
        _ => glass_button(Color::TRANSPARENT, Color::TRANSPARENT, drawer::RADIUS_ROW),
    }
}

/// A quiet row (the way out): no ground at rest, the same lozenge on hover.
fn drawer_quiet(t: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Hovered | button::Status::Pressed => drawer_lift(t, status),
        _ => glass_button(Color::TRANSPARENT, Color::TRANSPARENT, drawer::RADIUS_ROW),
    }
}

/// A verb on the hero (Disconnect): a pill of glass on the hero's glass.
fn drawer_pill(_t: &Theme, status: button::Status) -> button::Style {
    let (fill, rim) = match status {
        button::Status::Hovered => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
        button::Status::Pressed => (color::cell_focus_press(), color::cell_focus_rim_hover()),
        _ => (color::cell(), color::cell_focus_rim()),
    };
    glass_button(fill, rim, radius::PILL)
}

/// The rule between a drawer's groups: [`menu_separator`]'s height with a
/// quieter line, inset to the rows' edge.
///
/// A widget because the sheet's arithmetic reads the height and the popup
/// separator's [`color::border()`] is too bright on the bar's glass.
pub fn drawer_rule<'a, Message: 'a>() -> Element<'a, Message, Theme> {
    container(edge_quad(
        Length::Fill,
        Length::Fixed(space::HAIRLINE),
        color::cell_rim_hover(),
    ))
    .height(Length::Fixed(menu::SEP_H))
    .align_y(iced::Alignment::Center)
    .padding([0.0, drawer::ROW_X])
    .into()
}

/// What a calendar day cell is, besides its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayCell {
    /// Belongs to the month on show; the grid's lead-in and tail are dimmed.
    pub in_month: bool,
    /// Is today. The grid's one yellow, on the numeral.
    pub today: bool,
    /// Is the day whose detail is open: the clearer glass and a crisp rim.
    pub selected: bool,
}

/// One day of a month grid: its number, up to three event dots, and a ground
/// that lifts under the pointer.
///
/// A widget because the grid is forty-two of them and each is a *button*
/// with three independent looks (today, selected, out of month) that must
/// compose — today's numeral is the drawer's one yellow whether or not it is
/// also the selected cell. Inline in a view that logic would be copied into
/// every grid. The cell is a fixed [`drawer::CAL_CELL_W`] by
/// [`drawer::CAL_CELL_H`] slot, and its marker is a square centred in it
/// (see `cal_mark`), so the sheet arithmetic can read the size. `dots`
/// are event colours, data from the provider; the row of dots keeps its
/// height when empty so a number never shifts when an event arrives.
pub fn cal_day<'a, Message: Clone + 'a>(
    number: u32,
    cell: DayCell,
    dots: &[Color],
    on_press: Message,
    ease: std::time::Duration,
) -> Element<'a, Message, Theme> {
    // Today sits on a resting glass cell and the selected day on a lit one,
    // the same glass a drawer row wears at rest and under the pointer.
    // STYLE.md: gold on the label only, so today is the accent text token, no
    // ring, no gold fill or glow.
    let ink = if cell.today {
        color::accent_text()
    } else if cell.in_month {
        color::text()
    } else {
        color::text_tertiary()
    };
    let numeral = text(number.to_string())
        .font(if cell.today { font::DATA_MEDIUM } else { font::DATA })
        .size(size::BODY_SMALL)
        .color(ink);
    let fade = if cell.in_month { 1.0 } else { 0.45 };
    let mut marks = Row::new().spacing(drawer::CAL_DOT_GAP).align_y(Alignment::Center);
    for c in dots.iter().take(3) {
        marks = marks.push(quad(
            Length::Fixed(drawer::CAL_DOT),
            Length::Fixed(drawer::CAL_DOT),
            c.scale_alpha(fade),
            radius::PILL,
        ));
    }
    // The numeral is centred on its own in the marker. The dots are a second
    // layer at its foot: stacking them under the numeral in one column centred
    // the pair, which lifted every digit by half the dots' row.
    let centred = container(numeral)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
    let feet = container(marks)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding {
            top: 0.0,
            right: 0.0,
            bottom: drawer::CAL_DOT_GAP,
            left: 0.0,
        })
        .align_x(Alignment::Center)
        .align_y(Alignment::End);
    let face = stack![centred, feet];
    let mark = cal_mark();
    let lens = EasedCell::new(
        face,
        cal_cell_style(cell.selected, cell.today),
        // Never `Focused`: a small square focused pane is drawn as a drop,
        // whose hard ring reads as an outline and not as the glass beside it.
        if cell.selected || cell.today {
            theme::CellTone::Plain
        } else {
            theme::CellTone::Latent
        },
        cal_mark_radius(),
    )
    .width(Length::Fixed(mark))
    .height(Length::Fixed(mark))
    .ease(ease)
    .lit(cell.selected)
    .on_press(on_press);
    // The hover eases in over what is there at rest, and stays quieter than
    // the selected day.
    let lens = if cell.selected {
        lens
    } else {
        lens.fade_pane(day::HOVER)
    };
    // Today is the accent label alone: no ring, no gold fill (STYLE.md).
    container(lens)
        .width(Length::Fixed(drawer::CAL_CELL_W))
        .height(Length::Fixed(drawer::CAL_CELL_H))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// The day marker's side: the cell's shorter side less its inset on both
/// edges. A true square (width == height), so the marker is the same in both
/// axes and every state (rest, hover, selected, today) is the same size and
/// never shifts the numeral. Derived from the cell tokens; there is no second
/// size.
fn cal_mark() -> f32 {
    drawer::CAL_CELL_W.min(drawer::CAL_CELL_H) - 2.0 * drawer::ROW_INSET
}

/// The marker's corner radius: the hero radius token, capped at half the side
/// so it can never exceed a circle. Tokens only, no literal.
fn cal_mark_radius() -> f32 {
    drawer::RADIUS_HERO.min(cal_mark() / 2.0)
}

/// A day cell's ground: nothing at rest (forty-two marks would be a grid of
/// boxes, not a month) except today's glass cell, the ink step under the
/// pointer, and the hero glass for the selected day. Never the accent: a selection is not a live value.
/// Every state is the marker's square, so hover does not change its shape.
fn cal_cell_style(selected: bool, today: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let r = cal_mark_radius();
        let (fill, rim) = if selected {
            match status {
                button::Status::Hovered => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
                button::Status::Pressed => (color::cell_focus_press(), color::cell_focus_rim_hover()),
                _ => (color::cell_focus(), color::cell_focus_rim()),
            }
        } else {
            match status {
                button::Status::Hovered => (color::cell_hover(), color::cell_rim_hover()),
                button::Status::Pressed => (color::cell_press(), color::cell_rim_hover()),
                _ if today => (color::cell(), color::cell_rim()),
                _ => (Color::TRANSPARENT, Color::TRANSPARENT),
            }
        };
        glass_button(fill, rim, r)
    }
}

/// The weekday initials over a month grid, with a gutter for the week column
/// when it is on.
///
/// A widget so its columns are the day cells' own width and cannot drift
/// from them. Mono, tertiary, uppercase: a label of the grid, not a value.
pub fn cal_weekdays<'a, Message: 'a>(initials: [&str; 7], week_gutter: bool) -> Element<'a, Message, Theme> {
    let mut r = Row::new().align_y(Alignment::Center);
    if week_gutter {
        r = r.push(Space::new().width(Length::Fixed(drawer::CAL_WEEK_W)));
    }
    for i in initials {
        r = r.push(
            container(
                text(i.to_string())
                    .font(font::DATA_MEDIUM)
                    .size(size::MICRO)
                    .style(theme::text_tertiary),
            )
            .width(Length::Fixed(drawer::CAL_CELL_W))
            .align_x(Alignment::Center),
        );
    }
    container(r)
        .height(Length::Fixed(drawer::CAL_WEEKDAY_H))
        .align_y(Alignment::Center)
        .into()
}

/// An ISO week number at the start of a grid row, in the week column.
///
/// Tertiary mono, not pressable: it names the row and does nothing.
pub fn cal_week_no<'a, Message: 'a>(week: &str) -> Element<'a, Message, Theme> {
    container(
        text(week.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_tertiary),
    )
    .width(Length::Fixed(drawer::CAL_WEEK_W))
    .height(Length::Fixed(drawer::CAL_CELL_H))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

/// The calendar's month strip: the month as the pane's one big reading, the
/// year beside it in mono, then an optional Today pill and the two chevrons.
///
/// A widget because the strip is a fixed [`drawer::CAL_HEAD_H`] whether or
/// not the pill shows, and the sheet's height reads that. `today` is `None`
/// when the view already is on the current month, so the pill is absent and
/// not a dead button.
pub fn cal_header<'a, Message: Clone + 'a>(
    month: &str,
    year: &str,
    today: Option<Message>,
    prev: Message,
    next: Message,
) -> Element<'a, Message, Theme> {
    let nav = |glyph: &str, m: Message| {
        EasedCell::new(
            container(
                text(glyph.to_string())
                    .font(font::UI_MEDIUM)
                    .size(size::BODY)
                    .color(color::text_secondary()),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
            drawer_quiet,
            theme::CellTone::Latent,
            drawer::RADIUS_ROW,
        )
        .width(Length::Fixed(drawer::CAL_NAV))
        .height(Length::Fixed(drawer::CAL_NAV))
        .on_press(m)
    };
    let mut r = row![
        text(month.to_string())
            .font(font::UI_SEMIBOLD)
            .size(size::PROMPT)
            .color(color::text()),
        text(year.to_string())
            .font(font::DATA)
            .size(size::MONO)
            .style(theme::text_tertiary),
        Space::new().width(Length::Fill),
    ]
    .spacing(drawer::MARK_GAP)
    .align_y(Alignment::Center);
    if let Some(m) = today {
        r = r.push(
            EasedCell::new(
                text("Today")
                    .font(font::UI_MEDIUM)
                    .size(size::BODY_SMALL)
                    .color(color::text_secondary()),
                cal_pill,
                theme::CellTone::Plain,
                radius::PILL,
            )
            .padding([space::ROW_Y / 2.0 - 1.0, drawer::ROW_X])
            .on_press(m),
        );
    }
    r = r.push(nav("\u{2039}", prev)).push(nav("\u{203a}", next));
    container(r)
        .width(Length::Fill)
        .height(Length::Fixed(drawer::CAL_HEAD_H))
        .align_y(Alignment::Center)
        .padding([0.0, drawer::ROW_INSET])
        .into()
}

/// The Today pill: a pill of the row glass, lifting under the pointer.
fn cal_pill(_t: &Theme, status: button::Status) -> button::Style {
    let (fill, rim) = match status {
        button::Status::Hovered => (color::cell_hover(), color::cell_rim_hover()),
        button::Status::Pressed => (color::cell_press(), color::cell_rim_hover()),
        _ => (color::cell(), color::cell_rim()),
    };
    glass_button(fill, rim, radius::PILL)
}

/// The vertical hairline between the calendar's two columns.
pub fn cal_divider<'a, Message: 'a>() -> Element<'a, Message, Theme> {
    edge_quad(
        Length::Fixed(space::HAIRLINE),
        Length::Fill,
        color::cell_rim_hover(),
    )
}

/// A timed event in a day's detail: a colour bar, the start (and end) in
/// mono, the title, and the place when there is one.
///
/// A widget because it is a pressable row of variable height (a location adds
/// a line) in a scrolling list, which `drawer_choice`'s fixed
/// [`drawer::ROW_H`] slot cannot be. The colour bar is the calendar's own
/// colour, data and not accent. `times` is `(start, end)`, already formatted.
pub fn cal_event_row<'a, Message: Clone + 'a>(
    colour: Color,
    times: (&str, &str),
    title: &str,
    location: Option<&str>,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let mut lines = Column::new().spacing(drawer::LINE_GAP).push(
        text(title.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .color(color::text()),
    );
    if let Some(place) = location {
        lines = lines.push(
            text(place.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .style(theme::text_tertiary),
        );
    }
    let when = column![
        text(times.0.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::MICRO)
            .color(color::text_secondary()),
        text(times.1.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_tertiary),
    ]
    .spacing(drawer::LINE_GAP);
    let face = row![
        quad(
            Length::Fixed(drawer::CAL_BAR_W),
            Length::Fill,
            colour,
            radius::PILL
        ),
        container(when).width(Length::Fixed(drawer::CAL_TIME_W)),
        lines,
    ]
    .spacing(drawer::MARK_GAP - 3.0)
    .align_y(Alignment::Center);
    EasedCell::new(
        container(face)
            .width(Length::Fill)
            .padding([drawer::ROW_X - 2.0, drawer::ROW_X - 2.0]),
        drawer_lift,
        theme::CellTone::Plain,
        drawer::RADIUS_ROW,
    )
    .width(Length::Fill)
    .on_press(on_press)
    .into()
}

/// An all-day (or multi-day) event in a day's detail: a chip with the
/// calendar's dot and the title. Squarer than a row ([`radius::CHIP`]) so it
/// reads as a tag on the day, not an entry in the schedule beneath it.
pub fn cal_event_chip<'a, Message: Clone + 'a>(
    colour: Color,
    title: &str,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let face = row![
        quad(
            Length::Fixed(drawer::CAL_DOT * 2.0),
            Length::Fixed(drawer::CAL_DOT * 2.0),
            colour,
            radius::PILL
        ),
        text(title.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .color(color::text()),
    ]
    .spacing(drawer::MARK_GAP - 3.0)
    .align_y(Alignment::Center);
    EasedCell::new(
        container(face).padding([drawer::CAL_DOT, drawer::ROW_X - 2.0]),
        |t: &Theme, s| {
            let mut st = drawer_lift(t, s);
            st.border.radius = radius::CHIP.into();
            st
        },
        theme::CellTone::Plain,
        radius::CHIP,
    )
    .width(Length::Fill)
    .on_press(on_press)
    .into()
}

/// A calendar's quiet statement in the space a list would fill — "Nothing
/// scheduled", "No calendar connected". Mono, tertiary, wrapping, centred in
/// what is left: a state, not an item, and nothing to press.
///
/// A widget beside [`drawer_note`] because that is one fixed row with a mark
/// gutter and cannot wrap into a half-width column.
pub fn cal_note<'a, Message: 'a>(note: &str) -> Element<'a, Message, Theme> {
    container(
        text(note.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_tertiary)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .padding(drawer::ROW_X)
    .into()
}

fn glass_button(fill: Color, rim: Color, corner: f32) -> button::Style {
    button::Style {
        background: Some(iced::Background::Color(fill)),
        text_color: color::text(),
        border: iced::Border {
            color: rim,
            width: space::HAIRLINE,
            radius: corner.into(),
        },
        ..button::Style::default()
    }
}

/// An application-theme icon file (hicolor, a tray item's `IconThemePath`),
/// recoloured and squared off. The desktop's own glyphs are drawn instead
/// ([`crate::icons`]).
///
/// A widget because tinting is the whole point and it is easy to get wrong: a
/// symbolic SVG ships as black paths, so drawn as-is on a black menu it is
/// invisible. iced's `svg` can filter a whole tree to one colour, which is
/// exactly what "symbolic" means, and wrapping that here keeps every caller
/// from re-deriving the closure — and from ever drawing an un-tinted
/// application-coloured icon into a menu row.
///
/// The path comes from the caller's own icon-theme lookup; this widget does
/// no filesystem work and is safe to call from a `view`.
/// A named symbolic icon, with the placeholder that keeps a rail from
/// growing a hole when a host's icon theme is missing one.
///
/// A widget because *every* mark in this desktop is a themed icon that may
/// not be installed, and the fallback must be identical everywhere — the
/// alternative is each call site inventing its own consolation shape, which
/// is how a bar ends up with a hand-drawn glyph next to a real one.
pub fn mark<'a, Message: 'a>(
    icon: Option<std::path::PathBuf>,
    side: f32,
    tint: Color,
) -> Element<'a, Message, Theme> {
    match icon {
        Some(path) => glyph(path, side, tint),
        None => quad(
            Length::Fixed(side * menu::MARK_INNER / menu::MARK),
            Length::Fixed(side * menu::MARK_INNER / menu::MARK),
            tint,
            menu::RADIUS_MARK,
        ),
    }
}

pub fn glyph<'a, Message: 'a>(
    path: std::path::PathBuf,
    side: f32,
    tint: Color,
) -> Element<'a, Message, Theme> {
    // iced's svg colour filter replaces each pixel's RGB and keeps the art's
    // own alpha — the tint's alpha is dropped. The ink ramp (`TEXT_SECONDARY`,
    // `TEXT_TERTIARY`) *is* alpha, so without this every mark drew at full
    // white regardless of the ink it was given.
    svg(svg::Handle::from_path(path))
        .width(Length::Fixed(side))
        .height(Length::Fixed(side))
        .opacity(tint.a)
        .style(move |_t: &Theme, _s: svg::Status| svg::Style {
            color: Some(Color::from_rgb(tint.r, tint.g, tint.b)),
        })
        .into()
}

/// The gap-hairline-gap that divides a context menu into groups.
///
/// A widget and not a bare [`hairline`] because its *height* is load-bearing:
/// a popup surface is given its pixel size before layout runs, so the caller
/// computing that size and the caller drawing the rule have to agree on one
/// number. That number is `tokens::menu::SEP_H`, and this is the only thing
/// that draws it.
pub fn menu_separator<'a, Message: 'a>() -> Element<'a, Message, Theme> {
    container(edge_quad(
        Length::Fill,
        Length::Fixed(space::HAIRLINE),
        color::border(),
    ))
    .height(Length::Fixed(menu::SEP_H))
    .align_y(iced::Alignment::Center)
    .into()
}

/// Put the spec's inset top edge highlight on a glass surface.
///
/// A widget and not a style because iced's `Shadow` is outer-only: there is no
/// `inset 0 1px 0 rgba(255,255,255,.07-.2)`, and that one line is the whole
/// difference between "translucent fill" and "glass". So the highlight is a
/// sibling hairline laid over the top of the surface, inset horizontally by
/// the radius so it stops where the corner curve starts.
///
/// The overlay is inert — a `container` of `Space` never captures the pointer,
/// so buttons underneath keep their hover and press states — and the base
/// layer sets the stack's size, so wrapping a block does not change its
/// layout.
pub fn lit<'a, Message: 'a>(
    body: impl Into<Element<'a, Message, Theme>>,
    corner: f32,
    highlight: Color,
) -> Element<'a, Message, Theme> {
    let line = column![
        container(quad(
            Length::Fill,
            Length::Fixed(space::HAIRLINE),
            highlight,
            space::HAIRLINE,
        ))
        .padding([0.0, corner]),
        Space::new().height(Length::Fill),
    ];
    stack![body.into(), line].into()
}

/// A glass sheet that floats over live wallpaper rather than inside a window:
/// a toast card, the launcher, the control centre.
///
/// A widget because the sheet's ground, edge and light source are decided
/// together by one switch, `blur` ([`crate::ipc::fetch_blur`]). With the
/// compositor's material on, the sheet is only the light tint of
/// [`crate::theme::surface`]: abyss already draws the blur, the rim and the
/// shadow underneath, and a client-drawn [`lit`] line on top would be a
/// second, misplaced light source. With it off the sheet is opaque and
/// carries its own hairline and [`lit`] top edge, because nothing else will.
///
/// `radius` is the compositor's live `decoration.rounding`. The sheet fills
/// its layer surface edge to edge — the air around it is layer-shell margin,
/// never padding inside the surface, since abyss blurs the whole surface and
/// any clear band inside it shows as a blurred rim — so this is the same
/// corner abyss masks the blur to. It also feeds [`lit`]'s inset, so the two
/// cannot drift apart.
pub fn surface<'a, Message: 'a>(
    radius: f32,
    blur: bool,
    content: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let sheet = container(content)
        .padding(space::CARD)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |t: &Theme| {
            crate::theme::bare_container_if_glass(crate::theme::surface(radius, blur)(t))
        });
    if crate::glass::available() {
        // abyss draws no backdrop under an unshaped layer but its panes, so
        // the sheet is itself one (as the secret prompt's is): without it the
        // sheet is only its own translucent fill, over an unblurred wallpaper.
        super::bar_widget::glass_card(sheet, theme::CellTone::Plain, radius)
    } else if blur {
        sheet.into()
    } else {
        lit(sheet, radius, color::highlight())
    }
}

/// A dropdown in the inset's look: a quiet pill-shaped field showing the
/// current choice's label and a drawn chevron, opening a glass list below it
/// ([`theme::eclipse_pick_list`] for the field, [`select::MENU_FILL`] for the
/// list). `placeholder` shows while nothing is chosen.
///
/// A widget and not a styled `pick_list` at each call site, and not iced's own
/// menu: that draws each row as bare text under one flat highlight, at the
/// field's width, so it cannot give a row its rim, a list its section headings
/// or a list its own size. Every dropdown in every pane needs the same field,
/// padding and chevron, or the pane's pills and its fields stop agreeing.
///
/// Values with no separate name are labelled by their `ToString`; a caller
/// with human names uses [`dropdown_choices`].
pub fn dropdown<'a, T, L, V, Message>(
    options: L,
    selected: Option<V>,
    on_select: impl Fn(T) -> Message + 'a,
    placeholder: Option<&'a str>,
    width: Length,
) -> Element<'a, Message, Theme>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
    Message: 'a,
{
    let choices = options
        .borrow()
        .iter()
        .map(|t: &T| Choice::new(t.clone(), t.to_string()))
        .collect();
    dropdown_choices(
        choices,
        selected.map(|v| v.borrow().clone()),
        on_select,
        placeholder,
        width,
    )
}

/// One entry of a [`dropdown_choices`] list: the `value` the caller stores and
/// gets back unchanged, the human `label` the list and the closed field show,
/// and the `section` heading it sits under. A heading is drawn above each run
/// of entries that share one, and only when the list has more than one.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice<T> {
    pub value: T,
    pub label: String,
    pub section: Option<&'static str>,
}

impl<T> Choice<T> {
    /// A choice with no heading.
    pub fn new(value: T, label: impl Into<String>) -> Self {
        Self {
            value,
            label: label.into(),
            section: None,
        }
    }

    /// The same choice, listed under `heading`.
    pub fn under(mut self, heading: &'static str) -> Self {
        self.section = Some(heading);
        self
    }
}

/// [`dropdown`] over labelled [`Choice`]s: the field and the list show each
/// choice's `label`, and `selected` is matched by `value` alone. A `selected`
/// that no choice carries shows the placeholder, so a caller lists the current
/// value among the choices.
pub fn dropdown_choices<'a, T, Message>(
    choices: Vec<Choice<T>>,
    selected: Option<T>,
    on_select: impl Fn(T) -> Message + 'a,
    placeholder: Option<&'a str>,
    width: Length,
) -> Element<'a, Message, Theme>
where
    T: Clone + PartialEq + 'a,
    Message: 'a,
{
    Element::new(Select {
        choices,
        selected,
        on_select: Box::new(on_select),
        placeholder,
        width,
        chevron: chevron_turn(1.0, color::text_secondary()),
    })
}

/// What a [`Select`] keeps between frames: whether its list is open, the
/// choice under the pointer in it, and how far it is scrolled.
#[derive(Debug, Default)]
struct SelectState {
    open: bool,
    hovered: Option<usize>,
    scroll: f32,
}

impl SelectState {
    fn close(&mut self) {
        self.open = false;
        self.hovered = None;
    }
}

/// The field's padding, both sides together, and the chevron's slot.
fn select_chrome_w() -> f32 {
    2.0 * space::PILL_X + space::PICK_CHEVRON + space::PICK_CHEVRON_INSET
}

/// The closed field's height: one line of its label plus the pill's padding.
fn select_field_h() -> f32 {
    size::BODY * select::LINE + 2.0 * space::PILL_Y
}

/// The width of `content` on one line, at `size_px` in `font`.
fn select_text_w(content: &str, size_px: f32, font: iced::Font) -> f32 {
    use iced::advanced::text::Paragraph as _;
    type Para = <iced::Renderer as iced::advanced::text::Renderer>::Paragraph;
    Para::with_text(iced::advanced::text::Text {
        content,
        bounds: iced::Size::new(f32::INFINITY, f32::INFINITY),
        size: iced::Pixels(size_px),
        line_height: iced::advanced::text::LineHeight::default(),
        font,
        align_x: iced::advanced::text::Alignment::Default,
        align_y: Vertical::Top,
        shaping: iced::advanced::text::Shaping::default(),
        wrapping: iced::advanced::text::Wrapping::default(),
    })
    .min_width()
}

/// `label`, cut with an ellipsis so it fits `max_w` on one line.
fn select_fit(label: &str, size_px: f32, font: iced::Font, max_w: f32) -> String {
    if select_text_w(label, size_px, font) <= max_w {
        return label.to_owned();
    }
    let chars: Vec<char> = label.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let mut cand: String = chars[..mid].iter().collect();
        cand.push('…');
        if select_text_w(&cand, size_px, font) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut out: String = chars[..lo].iter().collect();
    out.push('…');
    out
}

/// One line of text, vertically centred in `bounds`, drawn at its top left.
fn select_text(
    renderer: &mut iced::Renderer,
    content: String,
    size_px: f32,
    font: iced::Font,
    bounds: iced::Rectangle,
    ink: Color,
    clip: iced::Rectangle,
) {
    use iced::advanced::text::Renderer as _;
    renderer.fill_text(
        iced::advanced::text::Text {
            content,
            bounds: bounds.size(),
            size: iced::Pixels(size_px),
            line_height: iced::advanced::text::LineHeight::default(),
            font,
            align_x: iced::advanced::text::Alignment::Default,
            align_y: Vertical::Center,
            shaping: iced::advanced::text::Shaping::default(),
            wrapping: iced::advanced::text::Wrapping::default(),
        },
        bounds.position(),
        ink,
        clip,
    );
}

/// A row of an open list, laid out: a section heading, or a choice by index.
#[derive(Clone, Copy)]
enum SelectRow {
    Head(&'static str),
    Item(usize),
}

/// The closed field and its list. Built by [`dropdown_choices`].
///
/// The field's label is the chosen choice's `label`, cut with an ellipsis if it
/// is wider than the field. The list sizes to its longest label and scrolls past
/// [`select::MAX_H`]. It is drawn as a glass sheet (`menu::RADIUS`, a
/// translucent menu ground, a crisp hairline rim and a soft drop); the row under
/// the pointer is a brighter fill with a crisp rim, and the current value is
/// the same glass a step clearer with its label in gold. Escape and a press
/// outside close it.
pub struct Select<'a, T, Message> {
    choices: Vec<Choice<T>>,
    selected: Option<T>,
    on_select: Box<dyn Fn(T) -> Message + 'a>,
    placeholder: Option<&'a str>,
    width: Length,
    chevron: Element<'a, Message, Theme>,
}

impl<T: PartialEq, Message> Select<'_, T, Message> {
    fn selected_index(&self) -> Option<usize> {
        let s = self.selected.as_ref()?;
        self.choices.iter().position(|c| c.value == *s)
    }
}

impl<'a, T, Message> iced::advanced::Widget<Message, Theme, iced::Renderer> for Select<'a, T, Message>
where
    T: Clone + PartialEq + 'a,
{
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<SelectState>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(SelectState::default())
    }

    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.chevron)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.chevron));
    }

    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(self.width, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        let h = select_field_h();
        let label_w = self
            .choices
            .iter()
            .map(|c| select_text_w(&c.label, size::BODY, font::UI))
            .fold(0.0_f32, f32::max);
        let size = limits.resolve(
            self.width,
            Length::Shrink,
            iced::Size::new(label_w + select_chrome_w(), h),
        );
        let chevron = self.chevron.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &iced::advanced::layout::Limits::new(iced::Size::ZERO, size),
        );
        let cs = chevron.size();
        let chevron = chevron.move_to(iced::Point::new(
            size.width - space::PICK_CHEVRON_INSET - cs.width,
            (size.height - cs.height) / 2.0,
        ));
        iced::advanced::layout::Node::with_children(size, vec![chevron])
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state = tree.state.downcast_ref::<SelectState>();
        let bounds = layout.bounds();
        let hot = cursor.is_over(bounds);
        let status = if state.open {
            iced::widget::pick_list::Status::Opened { is_hovered: hot }
        } else if hot {
            iced::widget::pick_list::Status::Hovered
        } else {
            iced::widget::pick_list::Status::Active
        };
        let look = theme::eclipse_pick_list(theme, status);
        renderer.fill_quad(
            iced::advanced::renderer::Quad {
                bounds,
                border: look.border,
                ..iced::advanced::renderer::Quad::default()
            },
            look.background,
        );
        let text_w = bounds.width - select_chrome_w();
        let at = iced::Rectangle {
            x: bounds.x + space::PILL_X,
            width: text_w,
            ..bounds
        };
        let chosen = self
            .selected_index()
            .map(|i| (self.choices[i].label.as_str(), look.text_color));
        let shown = match (chosen, self.placeholder) {
            (Some((label, ink)), _) => Some((select_fit(label, size::BODY, font::UI, text_w), ink)),
            (None, Some(p)) => Some((
                select_fit(p, size::BODY, font::UI, text_w),
                look.placeholder_color,
            )),
            (None, None) => None,
        };
        if let Some((content, ink)) = shown {
            select_text(renderer, content, size::BODY, font::UI, at, ink, bounds);
        }
        if let Some(chevron) = layout.children().next() {
            self.chevron.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                chevron,
                cursor,
                viewport,
            );
        }
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        _viewport: &iced::Rectangle,
    ) {
        let state = tree.state.downcast_mut::<SelectState>();
        match event {
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)) => {
                if state.open {
                    // The list did not take the press, so it landed on the field
                    // or outside both: close.
                    state.close();
                    shell.request_redraw();
                    shell.capture_event();
                } else if cursor.is_over(layout.bounds()) {
                    state.open = true;
                    state.hovered = self.selected_index();
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                ..
            }) if state.open => {
                state.close();
                shell.request_redraw();
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        _viewport: &iced::Rectangle,
        _renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            iced::mouse::Interaction::Pointer
        } else {
            iced::mouse::Interaction::None
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        _renderer: &iced::Renderer,
        _viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let state = tree.state.downcast_mut::<SelectState>();
        if !state.open {
            return None;
        }
        let b = layout.bounds();
        let current = self.selected_index();
        Some(iced::advanced::overlay::Element::new(Box::new(SelectList {
            state,
            choices: &self.choices,
            current,
            on_select: &*self.on_select,
            anchor: iced::Rectangle {
                x: b.x + translation.x,
                y: b.y + translation.y,
                ..b
            },
            rows: Vec::new(),
            content_h: 0.0,
            list: iced::Rectangle::default(),
        })))
    }
}

/// The open list of a [`Select`], an overlay drawn over the rest of the pane.
struct SelectList<'b, T, Message> {
    state: &'b mut SelectState,
    choices: &'b [Choice<T>],
    current: Option<usize>,
    on_select: &'b dyn Fn(T) -> Message,
    /// The field, in overlay space, which the list opens from.
    anchor: iced::Rectangle,
    /// Each row, its top and height, in the list's content (after the padding).
    rows: Vec<(SelectRow, f32, f32)>,
    content_h: f32,
    /// The list as laid out, in the same space as `anchor`.
    list: iced::Rectangle,
}

impl<T, Message> SelectList<'_, T, Message> {
    /// The choice under `p`, if `p` is on a choice row of the list.
    fn item_at(&self, p: iced::Point) -> Option<usize> {
        let local = p.y - self.list.y - menu::PAD + self.state.scroll;
        self.rows.iter().find_map(|&(row, top, h)| match row {
            SelectRow::Item(i) if local >= top && local < top + h => Some(i),
            _ => None,
        })
    }

    fn max_scroll(&self) -> f32 {
        let visible = self.list.height - 2.0 * menu::PAD;
        (self.content_h - visible).max(0.0)
    }
}

impl<T, Message> iced::advanced::overlay::Overlay<Message, Theme, iced::Renderer>
    for SelectList<'_, T, Message>
where
    T: Clone,
{
    fn layout(&mut self, _renderer: &iced::Renderer, bounds: iced::Size) -> iced::advanced::layout::Node {
        self.rows.clear();
        let first = self.choices.first().and_then(|c| c.section);
        let headed = self.choices.iter().any(|c| c.section != first);
        let mut top = 0.0;
        let mut width = self.anchor.width;
        let mut last = None;
        for (i, c) in self.choices.iter().enumerate() {
            if headed {
                if let Some(h) = c.section.filter(|h| Some(*h) != last) {
                    self.rows.push((SelectRow::Head(h), top, select::HEAD_H));
                    top += select::HEAD_H;
                }
                last = c.section;
            }
            self.rows.push((SelectRow::Item(i), top, select::ROW_H));
            top += select::ROW_H;
            let row_w = select_text_w(&c.label, size::BODY, font::UI) + 2.0 * menu::ROW_X;
            width = width.max(row_w + 2.0 * menu::PAD);
        }
        self.content_h = top;
        let list_h = top.min(select::MAX_H) + 2.0 * menu::PAD;

        let x = self.anchor.x.clamp(0.0, (bounds.width - width).max(0.0));
        let below = self.anchor.y + self.anchor.height + select::GAP;
        let above = self.anchor.y - select::GAP - list_h;
        let y = if below + list_h <= bounds.height || above < 0.0 {
            below
        } else {
            above
        };
        let y = y.clamp(0.0, (bounds.height - list_h).max(0.0));
        self.list = iced::Rectangle {
            x,
            y,
            width,
            height: list_h,
        };
        self.state.scroll = self.state.scroll.clamp(0.0, self.max_scroll());
        iced::advanced::layout::Node::new(iced::Size::new(width, list_h)).move_to(iced::Point::new(x, y))
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        _cursor: iced::mouse::Cursor,
    ) {
        use iced::advanced::Renderer as _;
        let b = layout.bounds();
        renderer.fill_quad(
            iced::advanced::renderer::Quad {
                bounds: b,
                border: iced::Border {
                    color: theme::inset_colors().1,
                    width: space::HAIRLINE,
                    radius: menu::RADIUS.into(),
                },
                shadow: iced::Shadow {
                    color: color::cell_shadow(),
                    offset: iced::Vector::new(0.0, space::MENU_DROP),
                    blur_radius: space::MENU_BLUR,
                },
                ..iced::advanced::renderer::Quad::default()
            },
            iced::Background::Color(color::menu_ground().scale_alpha(select::MENU_FILL)),
        );
        let inner = iced::Rectangle {
            x: b.x + menu::PAD,
            y: b.y + menu::PAD,
            width: b.width - 2.0 * menu::PAD,
            height: b.height - 2.0 * menu::PAD,
        };
        let scroll = self.state.scroll;
        renderer.with_layer(b, |renderer| {
            for &(row, top, h) in &self.rows {
                let r = iced::Rectangle {
                    x: inner.x,
                    y: inner.y + top - scroll,
                    width: inner.width,
                    height: h,
                };
                if r.y + r.height < inner.y || r.y > inner.y + inner.height {
                    continue;
                }
                match row {
                    SelectRow::Head(heading) => {
                        let at = iced::Rectangle {
                            x: r.x + menu::ROW_X,
                            width: r.width - 2.0 * menu::ROW_X,
                            ..r
                        };
                        select_text(
                            renderer,
                            heading.to_uppercase(),
                            size::MICRO,
                            font::DATA_MEDIUM,
                            at,
                            color::text_tertiary(),
                            b,
                        );
                    }
                    SelectRow::Item(i) => {
                        let current = self.current == Some(i);
                        let hot = self.state.hovered == Some(i);
                        if hot || current {
                            let fill = if hot {
                                color::highlight()
                            } else {
                                color::highlight_soft()
                            };
                            renderer.fill_quad(
                                iced::advanced::renderer::Quad {
                                    bounds: r,
                                    border: iced::Border {
                                        color: color::highlight_rim(),
                                        width: space::HAIRLINE,
                                        radius: menu::RADIUS_ROW.into(),
                                    },
                                    ..iced::advanced::renderer::Quad::default()
                                },
                                iced::Background::Color(fill),
                            );
                        }
                        let ink = if current {
                            color::accent_text()
                        } else {
                            color::text()
                        };
                        let text_w = r.width - 2.0 * menu::ROW_X;
                        let label = select_fit(&self.choices[i].label, size::BODY, font::UI, text_w);
                        let at = iced::Rectangle {
                            x: r.x + menu::ROW_X,
                            width: text_w,
                            ..r
                        };
                        select_text(renderer, label, size::BODY, font::UI, at, ink, b);
                    }
                }
            }
        });
    }

    fn update(
        &mut self,
        event: &iced::Event,
        _layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
    ) {
        match event {
            iced::Event::Mouse(iced::mouse::Event::CursorMoved { .. }) => {
                let hot = cursor.position_over(self.list).and_then(|p| self.item_at(p));
                if hot != self.state.hovered {
                    self.state.hovered = hot;
                    shell.request_redraw();
                }
            }
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)) => {
                if let Some(p) = cursor.position_over(self.list) {
                    if let Some(i) = self.item_at(p) {
                        self.state.close();
                        shell.publish((self.on_select)(self.choices[i].value.clone()));
                    }
                    shell.capture_event();
                }
            }
            iced::Event::Mouse(iced::mouse::Event::WheelScrolled {
                delta: iced::mouse::ScrollDelta::Lines { y, .. },
            }) if cursor.is_over(self.list) => {
                let max = self.max_scroll();
                self.state.scroll = (self.state.scroll - y * select::WHEEL).clamp(0.0, max);
                shell.request_redraw();
                shell.capture_event();
            }
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
                ..
            }) => {
                self.state.close();
                shell.request_redraw();
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        _renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        match cursor.position_over(self.list).and_then(|p| self.item_at(p)) {
            Some(_) => iced::mouse::Interaction::Pointer,
            None => iced::mouse::Interaction::None,
        }
    }
}

/// A battery gauge: a hard-edged cell with a fill proportional to charge, and
/// a nub on its right the way every battery pictogram has had since 1995.
///
/// A widget because the fill is a *magnitude* and magnitudes are this design
/// system's job — a caller that drew it inline would be reinventing
/// [`big_value`] at 10 pixels.
pub fn battery_gauge<'a, Message: 'a>(percent: u8, fill: Color) -> Element<'a, Message, Theme> {
    battery_gauge_faded(percent, fill, 1.0, false)
}

/// [`battery_gauge`] at `alpha` of its ink — frame and level together — for
/// a bar cell in motion. A gauge whose frame stayed at full ink while its
/// cell faded around it would be the last thing on screen.
///
/// `charging` draws a static lightning bolt centred over the whole cell, so
/// it reads on the filled part and on the empty track at every level. It is
/// not animated: a pure function of its arguments, like [`spinner`].
pub fn battery_gauge_faded<'a, Message: 'a>(
    percent: u8,
    fill: Color,
    alpha: f32,
    charging: bool,
) -> Element<'a, Message, Theme> {
    let a = alpha.clamp(0.0, 1.0);
    let (fill, track) = (fill.scale_alpha(a), color::track().scale_alpha(a));
    let inner = space::MARK_CELL_W - 2.0 * space::MARK_BORDER;
    let filled = inner * (percent.min(100) as f32 / 100.0);
    let body = edge_quad(Length::Fixed(filled), Length::Fill, fill);
    let level = row![body, Space::new().width(Length::Fill)];
    let level: Element<'a, Message, Theme> = if charging {
        stack![
            level,
            iced::widget::canvas(GaugeBolt {
                split: filled,
                on_fill: color::base().scale_alpha(a),
                on_track: color::text().scale_alpha(a),
            })
            .width(Length::Fixed(inner))
            .height(Length::Fixed(space::MARK - 2.0 * space::MARK_BORDER)),
        ]
        .into()
    } else {
        level.into()
    };
    let cell = container(level)
        .width(Length::Fixed(space::MARK_CELL_W))
        .height(Length::Fixed(space::MARK))
        .padding(space::MARK_BORDER)
        .style(move |_t: &Theme| container::Style {
            border: iced::Border {
                color: track,
                width: space::MARK_BORDER,
                radius: 0.0.into(),
            },
            ..container::Style::default()
        });
    row![
        cell,
        edge_quad(
            Length::Fixed(space::MARK_BORDER),
            Length::Fixed(space::MARK * 0.45),
            track,
        ),
    ]
    .align_y(Alignment::Center)
    .into()
}

/// The charging bolt over a battery gauge. A unit-square glyph in the same
/// spirit as `widget::art`: the bolt spans `u` 0.2..0.8 and `v` 0..1 of a box
/// [`BOLT_FILL`] of the cell's height, centred. It is split at `split` (the
/// fill's right edge): the part over the fill takes `on_fill`, the part over
/// the empty track takes `on_track`, so it reads at every level. Flat, no
/// halo.
struct GaugeBolt {
    split: f32,
    on_fill: Color,
    on_track: Color,
}

/// The bolt's height as a share of the gauge's inner height.
const BOLT_FILL: f32 = 0.9;

/// The bolt's outline in its unit box, clockwise from the top right.
const BOLT: [(f32, f32); 6] = [
    (0.70, 0.00),
    (0.20, 0.58),
    (0.48, 0.58),
    (0.30, 1.00),
    (0.80, 0.40),
    (0.52, 0.40),
];

/// Keep the part of `poly` on one side of the vertical line at `x`: left of
/// it when `left`, right of it otherwise (Sutherland-Hodgman, one edge).
fn clip_x(poly: &[iced::Point], x: f32, left: bool) -> Vec<iced::Point> {
    let inside = |p: &iced::Point| if left { p.x <= x } else { p.x >= x };
    let mut out = Vec::with_capacity(poly.len() + 2);
    for (i, &cur) in poly.iter().enumerate() {
        let prev = poly[(i + poly.len() - 1) % poly.len()];
        let (cin, pin) = (inside(&cur), inside(&prev));
        if cin != pin {
            let t = (x - prev.x) / (cur.x - prev.x);
            out.push(iced::Point::new(x, prev.y + t * (cur.y - prev.y)));
        }
        if cin {
            out.push(cur);
        }
    }
    out
}

impl<Message> iced::widget::canvas::Program<Message> for GaugeBolt {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        use iced::widget::canvas::{self, Path};
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let bh = h * BOLT_FILL;
        // The unit box is 0.6 wide and `bh` tall, so the bolt's width is
        // 0.6 * bh and its centre sits on the gauge's centre line.
        let points: Vec<iced::Point> = BOLT
            .iter()
            .map(|&(u, v)| iced::Point::new(w / 2.0 + (u - 0.5) * bh, (h - bh) / 2.0 + v * bh))
            .collect();
        for (part, ink) in [
            (clip_x(&points, self.split, true), self.on_fill),
            (clip_x(&points, self.split, false), self.on_track),
        ] {
            if part.len() < 3 {
                continue;
            }
            let path = Path::new(|b| {
                b.move_to(part[0]);
                for p in &part[1..] {
                    b.line_to(*p);
                }
                b.close();
            });
            frame.fill(&path, ink);
        }
        vec![frame.into_geometry()]
    }
}

/// A list row: label at the left, mono value at the right — or, when the row
/// is too narrow for both on one line, the value beneath the label ([`fold`]).
/// Either way the value stays inside the row.
pub fn list_row<'a, Message: 'a>(
    label: &str,
    value: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    list_row_at(label, value, false)
}

/// [`list_row`] whose label can step down to tertiary: how a setting that
/// does not apply right now reads on a translucent column, where
/// [`dimmed_at`] cannot repaint the ground (see there).
pub fn list_row_at<'a, Message: 'a>(
    label: &str,
    value: impl Into<Element<'a, Message, Theme>>,
    dim: bool,
) -> Element<'a, Message, Theme> {
    list_row_lead(label, value, dim, None)
}

/// [`list_row_at`] whose label holds a fixed `lead` width, so rows of one panel
/// fold under their labels at the same width whatever the labels say (a
/// "Dimming" row would otherwise stay beside its control a few pixels after a
/// "Temperature" row had stacked).
pub fn list_row_lead<'a, Message: 'a>(
    label: &str,
    value: impl Into<Element<'a, Message, Theme>>,
    dim: bool,
    lead: Option<f32>,
) -> Element<'a, Message, Theme> {
    let label = text(label.to_string())
        .font(font::UI)
        .size(size::BODY)
        .style(if dim {
            theme::text_tertiary
        } else {
            theme::text_secondary
        });
    let label: Element<'a, Message, Theme> = match lead {
        Some(w) => container(label).width(Length::Fixed(w)).into(),
        None => label.into(),
    };
    container(fold(label, value))
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .into()
}

/// A setting that does not apply right now, drawn at reduced strength and
/// still fully editable — never hidden. `dim == false` passes it through, so
/// a row keeps its place in the widget tree as it dims and undims.
///
/// A widget ([`crate::widget::Veil`]) and not a styled container, because the
/// dimming has to reach every control the row might hold, and iced styles
/// each control separately: there is no container property that fades what
/// is inside it.
pub fn dimmed<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    dim: bool,
) -> Element<'a, Message, Theme> {
    dimmed_at(content, dim, false)
}

/// [`dimmed`] on a column that may be translucent. With `blur` on, the
/// ground under a row is the compositor's backdrop, which no client can
/// repaint: any veil there ([`color::veil_glass()`] included) lands as a
/// darker inset box that dims the ground about as much as the text. So on
/// glass this paints nothing, and the caller dims what it can style — the
/// labels ([`list_row_at`]) and the run's caption. The tree is the same
/// either way.
pub fn dimmed_at<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    dim: bool,
    blur: bool,
) -> Element<'a, Message, Theme> {
    crate::widget::Veil::new(content, (dim && !blur).then(theme::veil), radius::INSET).into()
}

/// A caption over a run of rows inside one panel — "Frost" above the rows
/// that tune frost. Quieter than the panel's [`micro_label`] heading, and
/// inset like a [`list_row`]'s label so it reads as belonging to the rows.
pub fn row_caption<'a, Message: 'a>(caption: &str) -> Element<'a, Message, Theme> {
    container(
        text(caption.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .style(theme::text_tertiary),
    )
    .padding([0.0, space::CARD])
    .into()
}

/// A picture's thumbnail at the size [`crate::tokens::thumb`] gives, cropped to
/// fill it and rounded as an inset is. With no picture to show (none is set,
/// or it is not decoded yet) it is a glass inset that says `empty` instead, so
/// the tile keeps its place in the row.
///
/// A widget and not a styled container because the picture is an iced image,
/// whose corners are its own (`border_radius`), not a clip. The tile is fixed
/// in size on purpose: [`fold`] measures a lead at its natural width, so the
/// tile sits beside its trail when there is room and stacks above it when
/// there is not.
pub fn picture_tile<'a, Message: 'a>(
    picture: Option<image::Handle>,
    empty: &str,
) -> Element<'a, Message, Theme> {
    let inner: Element<'a, Message, Theme> = match picture {
        Some(handle) => image(handle)
            .content_fit(ContentFit::Cover)
            .width(Length::Fill)
            .height(Length::Fill)
            .border_radius(radius::INSET)
            .into(),
        None => glass_inset(
            container(
                text(empty.to_string())
                    .font(font::UI)
                    .size(size::BODY_SMALL)
                    .style(theme::text_tertiary),
            )
            .width(Length::Fill)
            .height(Length::Fixed(thumb::H))
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
        ),
    };
    container(inner)
        .width(Length::Fixed(thumb::W))
        .height(Length::Fixed(thumb::H))
        .into()
}

/// The colour a colour field holds, as a small disc beside the field.
/// Display only: the field is the editor. The hairline ring keeps a colour
/// that matches the panel, or a transparent one, from vanishing; the top-edge
/// highlight is the same light source every glass surface catches.
pub fn swatch<'a, Message: 'a>(fill: Color) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(Length::Fixed(space::SWATCH))
        .height(Length::Fixed(space::SWATCH))
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(fill)),
            border: iced::Border {
                color: color::border_strong(),
                width: space::HAIRLINE,
                radius: radius::PILL.into(),
            },
            shadow: iced::Shadow {
                color: color::highlight_soft(),
                offset: iced::Vector::new(0.0, -space::HAIRLINE),
                blur_radius: 0.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// A [`swatch`] that opens its colour's picker. A widget and not a bare
/// button because the rim is the state: none at rest, a hairline on hover, a
/// crisp brighter one while the picker is `open`. Glassy, not glowy — nothing
/// lights past the rim.
pub fn swatch_button<'a, Message: Clone + 'a>(
    fill: Color,
    open: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    button(swatch(fill))
        .padding(space::SWATCH_PAD)
        .on_press(on_press)
        .style(move |_t: &Theme, status| {
            let rim = if open {
                color::text_secondary()
            } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                color::border_strong()
            } else {
                Color::TRANSPARENT
            };
            button::Style {
                background: None,
                border: iced::Border {
                    color: rim,
                    width: space::HAIRLINE,
                    radius: radius::PILL.into(),
                },
                ..button::Style::default()
            }
        })
        .into()
}

/// The mono right-hand side of a list row — a path, a rate, a device id.
pub fn value<'a, Message: 'a>(v: &str) -> Element<'a, Message, Theme> {
    text(v.to_string())
        .font(font::DATA)
        .size(size::MONO)
        .style(theme::text_primary)
        .into()
}

/// An inset list panel: a mono header label, then hairline-separated rows.
pub fn inset_list<'a, Message: 'a>(
    heading: &str,
    rows: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let mut col = Column::new().push(container(micro_label(heading)).padding([space::ROW_Y, space::CARD]));
    // A hairline before every row, the heading included — the heading is a
    // row of the list, not a caption floating above it.
    for r in rows {
        col = col.push(hairline());
        col = col.push(r);
    }
    glass_inset(col)
}

/// A row that reports the pointer entering and leaving it, so the row's own
/// secondary control (a "More" pill) can show only while it is hovered. A
/// `mouse_area` and not a styled container: a container never hears the
/// pointer, and the row must.
pub fn hover_area<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    on_enter: Message,
    on_exit: Message,
) -> Element<'a, Message, Theme> {
    iced::widget::mouse_area(content)
        .on_enter(on_enter)
        .on_exit(on_exit)
        .into()
}

/// A pill button. `selected` is the accent state; a group of these is a
/// segmented choice, and only one of them may be selected.
pub fn pill<'a, Message: Clone + 'a>(
    label: &str,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    button(
        text(label.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL),
    )
    .padding([space::PILL_Y, space::PILL_X])
    .on_press(on_press)
    .style(theme::pill(selected))
    .into()
}

/// A pill for a choice whose selection is not the pane's yellow: the chosen
/// one is lifted white ([`theme::pick`]). A widget-level sibling of [`pill`]
/// for a pane that has two choice groups and one accent, which is every pane
/// that has two choice groups.
pub fn pick_pill<'a, Message: Clone + 'a>(
    label: &str,
    selected: bool,
    on_press: Option<Message>,
) -> Element<'a, Message, Theme> {
    let b = button(
        text(label.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL),
    )
    .padding([space::PILL_Y, space::PILL_X]);
    match on_press {
        Some(m) => b.on_press(m).style(theme::pick(selected)).into(),
        None => b.style(theme::pill_disabled).into(),
    }
}

/// A bar that fills its row to `fraction`, left to right, in `fill`, over the
/// standard track.
///
/// A widget because [`meter_bar`] takes an absolute pixel width, and a hero
/// that spans its panel has no such number; this one weights its two halves
/// out of [`crate::tokens::console::BAR_PARTS`] instead, so it is exact at any
/// width and never needs a measuring pass.
pub fn progress_bar<'a, Message: 'a>(fraction: f32, fill: Color) -> Element<'a, Message, Theme> {
    let parts = crate::tokens::console::BAR_PARTS;
    let lit = ((fraction.clamp(0.0, 1.0) * f32::from(parts)).round() as u16).min(parts);
    let h = Length::Fixed(crate::tokens::console::BAR_H);
    let r = drawer::RADIUS_METER;
    let mut row = Row::new().width(Length::Fill).height(h);
    if lit > 0 {
        row = row.push(quad(Length::FillPortion(lit), h, fill, r));
    }
    if lit < parts {
        row = row.push(quad(Length::FillPortion(parts - lit), h, color::track(), r));
    }
    row.into()
}

/// A segmented choice: pills in a row, one of them accented. The row wraps
/// onto a second line rather than running past its panel.
pub fn segmented<'a, T, Message>(
    options: &'a [(T, &'a str)],
    current: &T,
    on_select: impl Fn(&T) -> Message + 'a,
) -> Element<'a, Message, Theme>
where
    T: PartialEq,
    Message: Clone + 'a,
{
    pill_group(
        options
            .iter()
            .map(|(v, label)| pill(label, v == current, on_select(v)))
            .collect(),
    )
}

/// Pills side by side, wrapping onto further lines when the row runs out.
///
/// A widget so that every exclusive choice in the desktop wraps the same way
/// — `segmented` for a typed option list, a schema pane for its strings —
/// instead of one of them remembering `.wrap()` and the next one clipping
/// "Dwindle Classic" off the edge of a card.
pub fn pill_group<'a, Message: 'a>(pills: Vec<Element<'a, Message, Theme>>) -> Element<'a, Message, Theme> {
    Row::with_children(pills)
        .spacing(space::PILL_GAP)
        .wrap()
        .vertical_spacing(space::PILL_GAP)
        .into()
}

/// Wrap a control in its keyboard focus ring: while `on`, a brighter fill and
/// a crisp rim at `radius`, never a glow; off, nothing is drawn but the tree
/// keeps its shape, so focus moving never rebuilds the control inside.
///
/// A widget wrapper because iced 0.14's buttons have no focus of their own: the
/// app tracks which control the keys are on and says so here.
pub fn focus_ring<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    on: bool,
    radius: f32,
    width: Length,
) -> Element<'a, Message, Theme> {
    container(content)
        .width(width)
        .style(move |_t: &Theme| container::Style {
            background: on.then(|| iced::Background::Color(color::highlight_soft())),
            border: iced::Border {
                color: if on {
                    color::text_secondary()
                } else {
                    Color::TRANSPARENT
                },
                width: if on {
                    2.0 * space::HAIRLINE
                } else {
                    space::HAIRLINE
                },
                radius: radius.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A sidebar nav item. The 3px accent bar is a sibling quad, because a
/// container border cannot be applied to one edge only.
pub fn nav_item<'a, Message: Clone + 'a>(
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    nav_item_at(Density::Regular, label, active, on_press)
}

/// [`nav_item`] at a [`Density`]. Compact drops the icon square — it is a
/// placeholder, and in a narrow sidebar the label is what identifies a pane.
pub fn nav_item_at<'a, Message: Clone + 'a>(
    density: Density,
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    nav_item_with(density, None, label, active, on_press)
}

/// [`nav_item_at`] with a drawn icon (an [`art::tile`](super::art::tile)) in
/// place of the placeholder square. The icon stays in a compact sidebar: with
/// a real picture it is what identifies the row, not decoration.
pub fn nav_item_with<'a, Message: Clone + 'a>(
    density: Density,
    icon: Option<Element<'a, Message, Theme>>,
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let compact = density == Density::Compact;
    let bar = nav_bar(active);

    let name = text(label)
        .font(if active { font::UI_MEDIUM } else { font::UI })
        .size(size::BODY)
        .wrapping(text::Wrapping::None);
    let face: Element<'a, Message, Theme> = match (icon, compact) {
        (Some(icon), _) => row![icon, name]
            .spacing(space::NAV_GLYPH_GAP)
            .align_y(Alignment::Center)
            .into(),
        (None, true) => name.into(),
        (None, false) => row![nav_glyph(active), name]
            .spacing(space::NAV_GLYPH_GAP)
            .align_y(Alignment::Center)
            .into(),
    };
    let pad = if compact {
        [space::NAV_Y_COMPACT, space::NAV_X_COMPACT]
    } else {
        [space::NAV_Y, space::NAV_X]
    };

    row![
        bar,
        nav_ground(
            button(face)
                .padding(pad)
                .width(Length::Fill)
                .on_press(on_press)
                .style(nav_style(active)),
            active,
        ),
    ]
    .spacing(space::NAV_BAR_GAP)
    .align_y(Alignment::Center)
    .into()
}

/// A sidebar row's ground as a compositor pane when glass is on: the current
/// row a step clearer ([`theme::CellTone::Focused`]), every other row latent
/// (nothing until the pointer lifts it). Pair with [`nav_style`] or
/// [`nav_page_style`], which go bare under glass.
fn nav_ground<'a, Message: 'a>(
    row_button: impl Into<Element<'a, Message, Theme>>,
    active: bool,
) -> Element<'a, Message, Theme> {
    let tone = if active {
        theme::CellTone::Focused
    } else {
        theme::CellTone::Latent
    };
    super::bar_widget::glass_ground(row_button, tone, radius::INSET)
}

/// [`theme::nav`] without its ground when the compositor draws it.
fn nav_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |t, status| theme::bare_if_glass(theme::nav(active)(t, status))
}

/// A nav item's 3px selected bar: [`color::accent()`] when `active`, and the
/// same room left empty when not, so a row does not shift as it is picked.
fn nav_bar<'a, Message: 'a>(active: bool) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(space::BAR_W)
        .height(space::NAV_BAR_H)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(if active {
                color::accent()
            } else {
                Color::TRANSPARENT
            })),
            border: iced::border::rounded(radius::BAR),
            ..container::Style::default()
        })
        .into()
}

/// The placeholder icon square the spec calls for: a small rounded rect,
/// not an icon. Icons are a later problem and a worse one.
fn nav_glyph<'a, Message: 'a>(active: bool) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(space::NAV_GLYPH)
        .height(space::NAV_GLYPH)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(color::highlight_soft())),
            border: iced::Border {
                color: if active {
                    color::accent_border()
                } else {
                    color::border()
                },
                width: space::HAIRLINE,
                radius: radius::GLYPH.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A sidebar section that expands in place to list its sub-pages: a
/// [`nav_item_at`]-shaped head with an open/closed chevron at its far end,
/// and under it the `pages` (built with [`nav_page_at`]) in a well.
///
/// A widget and not a column in the app, because the head, the well and the
/// chevron have to agree on whether the section is open.
///
/// `open` is where the section is going and decides the layout at once: the
/// well takes its full height the moment a section opens and none the moment
/// it folds, so every row's hit target is where it will be drawn and a click
/// during the motion lands where it is aimed. `reveal` (0 to 1, animated by
/// the caller toward `open`) only uncovers the opening well top-down
/// ([`Reveal`]); it never moves a row. The tree is the same open or folded,
/// so the head's button keeps its press across the change.
///
/// `current` is whether the shown page is one of this section's. The head
/// takes the accent bar only while the section is folded over it — open, the
/// selected sub-page carries the one yellow, never both. A section with no
/// `pages` is a plain [`nav_item_at`].
pub fn nav_section_at<'a, Message: Clone + 'a>(
    density: Density,
    label: &'a str,
    current: bool,
    open: bool,
    reveal: f32,
    on_press: Message,
    pages: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    nav_section_with(
        density, None, label, current, open, reveal, false, on_press, pages,
    )
}

/// [`nav_section_at`] with a drawn icon in place of the placeholder square,
/// and the keyboard ring (`focused`) drawn round the head alone, not its pages.
#[allow(clippy::too_many_arguments)]
pub fn nav_section_with<'a, Message: Clone + 'a>(
    density: Density,
    icon: Option<Element<'a, Message, Theme>>,
    label: &'a str,
    current: bool,
    open: bool,
    reveal: f32,
    focused: bool,
    on_press: Message,
    pages: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    if pages.is_empty() {
        return focus_ring(
            nav_item_with(density, icon, label, current, on_press),
            focused,
            radius::INSET,
            Length::Fill,
        );
    }
    let compact = density == Density::Compact;
    let lit = current && !open;

    let name = text(label)
        .font(if current { font::UI_MEDIUM } else { font::UI })
        .size(size::BODY)
        .wrapping(text::Wrapping::None);
    // The chevron's slot is square and the size of the open one, so the
    // turn from ▸ to ▾ never moves the label.
    let s = space::NAV_CHEVRON;
    let t = space::NAV_CHEVRON_STROKE;
    let slot = 2.0 * s - t;
    let mark = if open {
        chevron(s, t, color::text_tertiary())
    } else {
        chevron_right(s, t, color::text_tertiary())
    };
    let mark = container(mark)
        .width(slot)
        .height(slot)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
    let mut face = Row::new()
        .spacing(space::NAV_GLYPH_GAP)
        .align_y(Alignment::Center);
    match icon {
        Some(icon) => face = face.push(icon),
        None if !compact => face = face.push(nav_glyph(lit)),
        None => {}
    }
    let face = face.push(name).push(Space::new().width(Length::Fill)).push(mark);
    let pad = if compact {
        [space::NAV_Y_COMPACT, space::NAV_X_COMPACT]
    } else {
        [space::NAV_Y, space::NAV_X]
    };
    let head = row![
        nav_bar(lit),
        nav_ground(
            button(face)
                .padding(pad)
                .width(Length::Fill)
                .on_press(on_press)
                .style(nav_style(lit)),
            lit,
        ),
    ]
    .spacing(space::NAV_BAR_GAP)
    .align_y(Alignment::Center);
    let head = focus_ring(head, focused, radius::INSET, Length::Fill);

    let mut list = Column::new()
        .spacing(space::NAV_SUB_GAP)
        .padding(iced::Padding::ZERO.top(space::NAV_SUB_GAP));
    for page in pages {
        list = list.push(page);
    }
    // Folded, the well is there with no height, so the tree keeps its shape.
    // `max_height`, not `height(Fixed(0.0))`: a column drops a `Fixed(0)`
    // child from the tree altogether.
    //
    // Open, the well does not clip: a clipping container narrows the
    // viewport its children are drawn with, and the compositor panes under
    // the rows (`nav_ground`) read the scroll offset off that viewport
    // (`glass::scrolled`). `Reveal` does the cutting while it opens.
    let well = container(list).width(Length::Fill);
    let well = if open {
        well
    } else {
        well.clip(true).max_height(0.0)
    };
    let reveal = if open { reveal.clamp(0.0, 1.0) } else { 0.0 };
    column![head, Reveal::new(well, reveal)].into()
}

/// Content laid out whole and drawn only down to `fraction` of its height:
/// a top-down wipe whose layout never moves.
///
/// A widget and not a clipped container, because a container that clips
/// also lays its content out in the clipped height — the rows below it ride
/// the animation, and a click aimed at one lands on whatever has moved under
/// the pointer by the time the button is released. Here layout is final from
/// the first frame and only drawing animates. Input outside the uncovered
/// part sees no cursor, so nothing undrawn can be hovered or clicked.
pub struct Reveal<'a, Message> {
    content: Element<'a, Message, Theme>,
    fraction: f32,
}

impl<'a, Message> Reveal<'a, Message> {
    pub fn new(content: impl Into<Element<'a, Message, Theme>>, fraction: f32) -> Self {
        Self {
            content: content.into(),
            fraction: fraction.clamp(0.0, 1.0),
        }
    }

    /// The uncovered part of `bounds`.
    fn shown(&self, bounds: iced::Rectangle) -> iced::Rectangle {
        iced::Rectangle {
            height: bounds.height * self.fraction,
            ..bounds
        }
    }

    /// The cursor as the content may see it: absent over the covered part.
    fn cursor(&self, bounds: iced::Rectangle, cursor: iced::mouse::Cursor) -> iced::mouse::Cursor {
        match cursor.position() {
            Some(p) if bounds.contains(p) && !self.shown(bounds).contains(p) => {
                iced::mouse::Cursor::Unavailable
            }
            _ => cursor,
        }
    }
}

impl<Message> iced::advanced::Widget<Message, Theme, iced::Renderer> for Reveal<'_, Message> {
    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        iced::advanced::layout::Node::with_children(child.size(), vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().expect("a reveal has one child"),
            renderer,
            operation,
        );
    }

    fn update(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        event: &iced::Event,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced::advanced::Clipboard,
        shell: &mut iced::advanced::Shell<'_, Message>,
        viewport: &iced::Rectangle,
    ) {
        let cursor = self.cursor(layout.bounds(), cursor);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().expect("a reveal has one child"),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced::mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().expect("a reveal has one child"),
            self.cursor(layout.bounds(), cursor),
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        cursor: iced::mouse::Cursor,
        viewport: &iced::Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let shown = self.shown(layout.bounds());
        if shown.height <= 0.0 {
            return;
        }
        let child = layout.children().next().expect("a reveal has one child");
        let cursor = self.cursor(layout.bounds(), cursor);
        if self.fraction >= 1.0 {
            self.content
                .as_widget()
                .draw(&tree.children[0], renderer, theme, style, child, cursor, viewport);
            return;
        }
        renderer.with_layer(shown, |renderer| {
            self.content
                .as_widget()
                .draw(&tree.children[0], renderer, theme, style, child, cursor, viewport);
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced::advanced::widget::Tree,
        layout: iced::advanced::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced::Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().expect("a reveal has one child"),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Reveal<'a, Message>> for Element<'a, Message, Theme> {
    fn from(reveal: Reveal<'a, Message>) -> Self {
        Element::new(reveal)
    }
}

/// One sub-page under an expanded [`nav_section_at`]: shorter than a
/// section row, its label indented under the section's, and no icon square.
///
/// A widget because its selected state is the sidebar's glassy one — the
/// row a step brighter, a crisp one-pixel rim, the 3px accent bar beside it
/// — and that has to be the same in every app with a two-level sidebar.
pub fn nav_page_at<'a, Message: Clone + 'a>(
    density: Density,
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    // A compact sidebar has no placeholder square, so nothing to indent past.
    let glyph = match density {
        Density::Regular => space::NAV_GLYPH,
        Density::Compact => 0.0,
    };
    nav_page_with(density, glyph, label, active, on_press)
}

/// [`nav_page_at`] under a section whose icon is `glyph` px wide, so the
/// sub-page's label still sits under the section's.
pub fn nav_page_with<'a, Message: Clone + 'a>(
    density: Density,
    glyph: f32,
    label: &'a str,
    active: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let indent = match density {
        Density::Regular => space::NAV_X + glyph + space::NAV_GLYPH_GAP,
        Density::Compact => space::NAV_X_COMPACT + glyph + space::NAV_GLYPH_GAP,
    };
    let name = text(label)
        .font(if active { font::UI_MEDIUM } else { font::UI })
        .size(size::BODY_SMALL)
        .wrapping(text::Wrapping::None);
    let face = container(name).height(Length::Fill).align_y(Alignment::Center);
    row![
        nav_bar(active),
        nav_ground(
            button(face)
                .padding(iced::Padding::ZERO.left(indent).right(space::NAV_X))
                .width(Length::Fill)
                .height(space::NAV_SUB_H)
                .on_press(on_press)
                .style(nav_page_style(active)),
            active,
        ),
    ]
    .spacing(space::NAV_BAR_GAP)
    .align_y(Alignment::Center)
    .into()
}

/// [`nav_page_at`]'s button: selected is a brighter fill and a crisp rim,
/// hovered a softer lift. Never a glow.
fn nav_page_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fill = match (active, hovered) {
            (true, _) => color::highlight_soft(),
            (false, true) => color::lift_soft(),
            (false, false) => Color::TRANSPARENT,
        };
        theme::bare_if_glass(button::Style {
            background: Some(iced::Background::Color(fill)),
            text_color: if active || hovered {
                color::text()
            } else {
                color::text_secondary()
            },
            border: iced::Border {
                color: if active {
                    color::border()
                } else {
                    Color::TRANSPARENT
                },
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..button::Style::default()
        })
    }
}

/// [`chevron`] turned a quarter to point right (▸): a section that is
/// folded. Drawn the same way — a staircase of quads, one per row — so the
/// two read as one mark turning.
fn chevron_right<'a, Message: 'a>(extent: f32, thickness: f32, stroke: Color) -> Element<'a, Message, Theme> {
    let steps = (extent / thickness).round().max(2.0) as usize;
    let t = thickness;
    let mut col = Column::new();
    for r in 0..(2 * steps - 1) {
        let at = r.min(2 * steps - 2 - r) as f32 * t;
        col = col.push(
            Row::new()
                .push(Space::new().width(Length::Fixed(at)).height(Length::Fixed(t)))
                .push(edge_quad(Length::Fixed(t), Length::Fixed(t), stroke)),
        );
    }
    container(col)
        .width(Length::Fixed(steps as f32 * t))
        .height(Length::Fixed((2 * steps - 1) as f32 * t))
        .into()
}

/// The 214px left column: nav items above, a mono status block at the foot.
pub fn sidebar<'a, Message: 'a>(
    items: Vec<Element<'a, Message, Theme>>,
    footer: Vec<(&'a str, String)>,
) -> Element<'a, Message, Theme> {
    sidebar_at(Density::Regular, false, items, footer)
}

/// The widget id of the sidebar's scrolling nav, for apps that scroll the
/// active entry into view.
pub const SIDEBAR_NAV: &str = "ec-sidebar-nav";

/// [`sidebar`] at a [`Density`]: [`space::SIDEBAR_W`] regular,
/// [`space::SIDEBAR_W_COMPACT`] compact. Build its items with
/// [`nav_item_at`] at the same density. `blur` is whether the compositor's
/// material is behind the window ([`crate::theme::sidebar`]).
pub fn sidebar_at<'a, Message: 'a>(
    density: Density,
    blur: bool,
    items: Vec<Element<'a, Message, Theme>>,
    footer: Vec<(&'a str, String)>,
) -> Element<'a, Message, Theme> {
    sidebar_with(density, blur, None, items, footer)
}

/// [`sidebar_at`] with a `pinned` element (a search field) held above the
/// scrolling nav, so a tall tree scrolls under it and never takes it away.
pub fn sidebar_with<'a, Message: 'a>(
    density: Density,
    blur: bool,
    pinned: Option<Element<'a, Message, Theme>>,
    items: Vec<Element<'a, Message, Theme>>,
    footer: Vec<(&'a str, String)>,
) -> Element<'a, Message, Theme> {
    let (width, pad_x) = match density {
        Density::Regular => (space::SIDEBAR_W, space::SIDEBAR_X),
        Density::Compact => (space::SIDEBAR_W_COMPACT, space::SIDEBAR_X_COMPACT),
    };
    let mut nav = Column::new().spacing(2);
    for item in items {
        nav = nav.push(item);
    }

    let mut foot = Column::new().spacing(4);
    for (k, v) in footer {
        foot = foot.push(
            row![
                text(k)
                    .font(font::DATA)
                    .size(size::MICRO)
                    .style(theme::text_tertiary),
                Space::new().width(Length::Fill),
                text(v)
                    .font(font::DATA)
                    .size(size::MICRO)
                    .style(theme::text_secondary),
            ]
            .align_y(Alignment::Center),
        );
    }

    // The nav scrolls when the tree is taller than the window; the footer
    // stays put under it. A thin rail like the content column's.
    let nav =
        iced::widget::scrollable(container(nav).padding(iced::Padding::ZERO.right(scrollbar::CONTENT_GAP)))
            .id(SIDEBAR_NAV)
            .direction(iced::widget::scrollable::Direction::Vertical(
                iced::widget::scrollable::Scrollbar::new()
                    .width(space::SCROLLBAR_W)
                    .scroller_width(space::SCROLLBAR_W)
                    .margin(3),
            ))
            .style(theme::eclipse_scrollable)
            .width(Length::Fill)
            .height(Length::Fill);
    // The rows are compositor panes under glass: they follow the scroll.
    let nav = crate::glass::scroll_region(nav);
    // The pinned element sits flush on the nav; the foot is a block away.
    let mut top = Column::new().width(Length::Fill).height(Length::Fill);
    if let Some(pinned) = pinned {
        top = top.push(pinned);
    }
    let rail = container(
        column![top.push(nav), foot]
            .spacing(space::BLOCK)
            .width(Length::Fill),
    )
    .width(width)
    .height(Length::Fill)
    .padding([space::PANE_Y, pad_x])
    .style(theme::window_pane(blur));
    // The one line between the rail and the content: both are the same
    // window material ([`theme::window_pane`]), so the edge is a hairline,
    // not a slab meeting a slab.
    let seam = container(rule::vertical(space::HAIRLINE).style(theme::hairline))
        .width(space::HAIRLINE)
        .height(Length::Fill)
        .style(theme::window_pane(blur));
    row![rail, seam].height(Length::Fill).into()
}

/// The content column to the right of the sidebar: 26/30 padding, 18 between
/// blocks.
pub fn content<'a, Message: 'a>(blocks: Vec<Element<'a, Message, Theme>>) -> Element<'a, Message, Theme> {
    content_at(Density::Regular, blocks)
}

/// [`content`] at a [`Density`]. The column fills a narrow window and stops
/// at [`space::CONTENT_MAX`] in a wide one, held against the sidebar with the
/// pane's own padding: centred, a 2560px window opened a gap of several
/// hundred pixels between the nav and the pane it selects.
pub fn content_at<'a, Message: 'a>(
    density: Density,
    blocks: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let col = Column::with_children(blocks)
        .spacing(space::BLOCK)
        .width(Length::Fill)
        .max_width(space::CONTENT_MAX);
    let pad = match density {
        Density::Regular => [space::PANE_Y, space::PANE_X],
        Density::Compact => [space::PANE_Y_COMPACT, space::PANE_X_COMPACT],
    };
    container(col)
        .padding(pad)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// A big number with a mono unit beside it — the one live value on a pane.
pub fn big_value<'a, Message: 'a>(number: &str, unit: &str, accented: bool) -> Element<'a, Message, Theme> {
    row![
        text(number.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::BIG_NUMBER)
            .style(if accented {
                theme::text_accent
            } else {
                theme::text_primary
            }),
        text(unit.to_string())
            .font(font::DATA)
            .size(size::BODY_SMALL)
            .style(theme::text_tertiary),
    ]
    .spacing(5)
    .align_y(Alignment::End)
    .into()
}

/// The two-line mono status chip every reference pane carries at the far
/// right of its header: line one is the state, line two is the measurement.
///
/// A widget and not a styled column because the pairing is the rule — a pane
/// that shows only the state, or only the number, is the thing this exists to
/// stop. It is deliberately colourless: the chip reports, it does not mark
/// state, so it never spends the pane's yellow.
// A chip never wraps: it sits beside a subtitle that is free to, and a
// state split over two lines reads as two states.
pub fn status_chip<'a, Message: 'a>(state: &str, measure: &str) -> Element<'a, Message, Theme> {
    container(
        column![
            text(state.to_string())
                .font(font::DATA_MEDIUM)
                .size(size::MICRO)
                .style(theme::text_secondary)
                .wrapping(text::Wrapping::None),
            text(measure.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .style(theme::text_tertiary)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(3)
        .align_x(Alignment::End),
    )
    .into()
}

/// The prompt band: one live line of input at hero scale, a mono marker at
/// its left, and an optional reading at its right.
///
/// A widget because it is a *hero shape*, not a styled text field — the band
/// is the block a launcher-shaped pane looks at, and the whole point is that
/// it does not share a silhouette with the list under it. The field inside it
/// should use [`crate::theme::prompt_input`]; the band is already the box.
pub fn prompt_band<'a, Message: 'a>(
    marker: &str,
    field: impl Into<Element<'a, Message, Theme>>,
    trailing: Option<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let mut r = row![
        text(marker.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::PROMPT)
            .style(theme::text_tertiary),
        container(field.into()).width(Length::Fill),
    ]
    .spacing(space::CARD * 0.75)
    .align_y(Alignment::Center);
    if let Some(t) = trailing {
        r = r.push(t);
    }

    container(r)
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .style(|_t: &Theme| container::Style {
            background: Some(iced::Background::Color(color::glass_strong())),
            border: iced::Border {
                color: color::border_strong(),
                width: 1.0,
                radius: radius::INSET.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A glass cell's look, at rest, as a container ground rather than a button's.
///
/// [`theme::glass_cell`] is a button style because nearly every glass cell is
/// pressed; the few that are not (a prompt, a keycap) still have to be the
/// same material, so they take the same style at `Active` rather than a
/// hand-copied fill, rim and drop that would drift from it.
fn glass_ground(tone: theme::CellTone, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |t: &Theme| {
        let cell = theme::glass_cell(tone, radius)(t, button::Status::Active);
        container::Style {
            background: cell.background,
            border: cell.border,
            shadow: cell.shadow,
            ..container::Style::default()
        }
    }
}

/// The prompt cell: [`prompt_band`]'s hero — one live line of input at hero
/// scale, a mono marker at its left, an optional reading at its right — cut
/// from the glass-cell material ([`theme::glass_cell`]) instead of a stroked
/// band.
///
/// A widget for the reason [`prompt_band`] is one (it is a hero shape, not a
/// styled field), and separate from it because the two grounds belong to two
/// kinds of surface. The band's strong frame holds an edge on an opaque pane;
/// on a floating glass sheet a stroke used as structure fights the
/// compositor's own rim, so here the depth is the cell's faint fill, its
/// inside hairline and its soft drop — the same lozenge as a taskbar chip, at
/// the sheet's inset radius. The field inside should use
/// [`crate::theme::prompt_input`]; the cell is already the box.
pub fn prompt_cell<'a, Message: 'a>(
    marker: &str,
    field: impl Into<Element<'a, Message, Theme>>,
    trailing: Option<Element<'a, Message, Theme>>,
) -> container::Container<'a, Message, Theme> {
    let mut r = row![
        text(marker.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::PROMPT)
            .style(theme::text_tertiary),
        container(field.into()).width(Length::Fill),
    ]
    .spacing(space::CARD * 0.75)
    .align_y(Alignment::Center);
    if let Some(t) = trailing {
        r = r.push(t);
    }

    container(r)
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .align_y(Alignment::Center)
        .style(glass_ground(theme::CellTone::Plain, radius::INSET))
}

/// What a [`secret_field`]'s ground says about the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldState {
    /// Keys land here: the focused cell, a brighter fill and a crisp rim.
    Taking,
    /// The last try was refused and keys still land here: the focused fill
    /// with a [`crate::tokens::lock::FAIL_RIM`] danger rim. An edge, never a
    /// glow.
    Refused,
    /// Nothing typed now reaches the field (it is being checked, or done):
    /// the resting cell.
    Resting,
}

/// A password field that holds no text: [`prompt_cell`]'s shape, with a
/// ground that follows [`FieldState`].
///
/// A widget, not a styled [`prompt_cell`], because the field is focus made
/// visible without a `text_input` (a locker reads keys itself, so no widget
/// ever holds the secret) — and "brighter fill plus crisp rim" for focus,
/// danger rim for refusal, has to be one rule, not one per app.
/// `body` is what the field shows: a [`dot_run`], a placeholder, a reading.
pub fn secret_field<'a, Message: 'a>(
    state: FieldState,
    marker: &str,
    body: impl Into<Element<'a, Message, Theme>>,
    trailing: Option<Element<'a, Message, Theme>>,
) -> container::Container<'a, Message, Theme> {
    let ground = move |t: &Theme| match state {
        FieldState::Resting => glass_ground(theme::CellTone::Plain, radius::INSET)(t),
        FieldState::Taking => glass_ground(theme::CellTone::Focused, radius::INSET)(t),
        FieldState::Refused => {
            let mut s = glass_ground(theme::CellTone::Focused, radius::INSET)(t);
            s.border.color = color::danger().scale_alpha(crate::tokens::lock::FAIL_RIM);
            s
        }
    };
    prompt_cell(marker, body, trailing).style(ground)
}

/// [`secret_field`] in the [`theme::inset`] material, as a compositor glass
/// pane of the inset's tone when abyss draws one. The client-drawn inset when
/// glass is off.
pub fn secret_field_pane<'a, Message: 'a>(
    state: FieldState,
    marker: &str,
    body: impl Into<Element<'a, Message, Theme>>,
    trailing: Option<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    // The inset's material, as the sheet's details are: focus is the rim
    // alone, one step crisper; a refusal is the danger rim.
    let field = secret_field(state, marker, body, trailing).style(move |t: &Theme| {
        let mut s = theme::inset_field(state != FieldState::Resting)(t);
        if state == FieldState::Refused {
            s.border.color = color::danger().scale_alpha(crate::tokens::lock::FAIL_RIM);
        }
        if crate::glass::available() {
            // The pane is the ground; the client keeps only a rim that says
            // something (focus, refusal).
            s.background = None;
            if state == FieldState::Resting {
                s.border.color = Color::TRANSPARENT;
            }
        }
        s
    });
    crate::widget::glass_card(field, theme::CellTone::Plain, radius::INSET)
}

/// A secret's length as a run of discs, then a still caret: the only thing a
/// password field may show.
///
/// A widget, not `"•".repeat(n)`, because a bullet glyph's weight and advance
/// belong to the font and its run to text shaping, while these are quads,
/// anti-aliased like every other mark, at a size the field is drawn for. The
/// run saturates at [`crate::tokens::lock::DOTS_MAX`] so a long password never
/// reflows the field; past that the count is not shown. `count == 0` is the
/// caret alone. `ink` is the caller's: the live yellow while typing.
pub fn dot_run<'a, Message: 'a>(count: usize, ink: Color) -> Element<'a, Message, Theme> {
    use crate::tokens::lock;
    let mut r = Row::new().spacing(lock::DOT_GAP).align_y(Alignment::Center);
    for _ in 0..count.min(lock::DOTS_MAX) {
        r = r.push(quad(
            Length::Fixed(lock::DOT),
            Length::Fixed(lock::DOT),
            ink,
            radius::PILL,
        ));
    }
    r.push(edge_quad(
        Length::Fixed(lock::CARET_W),
        Length::Fixed(lock::CARET_H),
        ink,
    ))
    .into()
}

/// A password field that shows one `*` per typed character, with its own
/// caret and selection ([`crate::widget::Starred`]).
///
/// A widget, not a styled `text_input`, because iced's secure mode hardcodes
/// `•` and inks its caret in the value colour; see the module for how the stars
/// keep step with the input's cursor and scroll. The widget sets the input's
/// font, size, padding and style; the caller sets its id, placeholder, value
/// and handlers. `count` is the value's character count, `live` whether keys
/// reach the field now (no caret while not).
pub fn starred_input<'a, Message: Clone + 'a>(
    input: iced::widget::TextInput<'a, Message, Theme>,
    count: usize,
    live: bool,
) -> Element<'a, Message, Theme> {
    crate::widget::Starred::new(input, count, live).into()
}

/// An account's mark: its initial in a glass disc.
///
/// A widget because the desktop loads no account pictures — an initial is
/// what stands in, and wherever an account is named (the lock screen, an
/// accounts list) it should be the same disc. Never accented: a name is not
/// state.
pub fn avatar<'a, Message: 'a>(name: &str, side: f32) -> Element<'a, Message, Theme> {
    let initial: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    container(
        text(initial)
            .font(font::UI_MEDIUM)
            .size(size::PROMPT)
            .style(theme::text_secondary),
    )
    .center(Length::Fixed(side))
    .style(glass_ground(theme::CellTone::Plain, radius::PILL))
    .into()
}

/// A drawn glyph in a glass disc: the mark at the head of a sheet that asks
/// for something (a lock over a password prompt).
///
/// A widget for [`avatar`]'s reason — it is the same disc, and wherever a
/// sheet is headed by a mark it should be that disc, not a per-app circle —
/// with a drawn system icon ([`crate::icons::icon`]) where the avatar has an
/// initial. Never accented: the mark says what kind of sheet this is, not what
/// is true now.
pub fn glyph_disc<'a, Message: 'a>(
    icon: crate::icons::Icon,
    side: f32,
    glyph_side: f32,
) -> Element<'a, Message, Theme> {
    // Compositor glass when abyss draws it; the client's cell otherwise.
    crate::widget::glass_card(
        container(crate::icons::icon(icon, glyph_side, color::text_secondary()))
            .center(Length::Fixed(side))
            .style(|t| theme::bare_container_if_glass(glass_ground(theme::CellTone::Plain, radius::PILL)(t))),
        theme::CellTone::Plain,
        radius::PILL,
    )
}

/// Where a request came from, as one capsule: a mark and a line —
/// "✓ From your zsh pane", or, when it could not be checked, "Not from …".
///
/// A widget and not a [`chip`] or a [`badge`]: a chip is picked and a badge
/// classifies an object, while this states a provenance and is never pressed.
/// Fully round so it reads as a seal beside the sheet's square-ish cells.
/// `warn` is the unchecked case: the inset cell with a gold label and rim, no gold fill — then it is
/// the sheet's one yellow, and the caller must not light a pill as well. The
/// checked case is the plain glass cell with an `ok` mark.
pub fn provenance_chip<'a, Message: Clone + 'a>(
    mark: &str,
    label: &str,
    warn: bool,
    ease: std::time::Duration,
) -> Element<'a, Message, Theme> {
    let mut r = Row::new()
        .spacing(space::CHIP_ORDINAL_GAP)
        .align_y(Alignment::Center);
    if !mark.is_empty() {
        r = r.push(
            text(mark.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .color(if warn { color::accent_text() } else { color::ok() }),
        );
    }
    // The label takes the cell's eased ink.
    r = r.push(
        text(label.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .wrapping(text::Wrapping::None),
    );
    // Never pressed, but it answers the pointer like every glass cell; the
    // gold of the warning is the client's (the compositor draws no colour).
    crate::widget::EasedCell::new(
        r,
        move |t: &Theme, status| {
            if warn {
                let mut s = theme::inset_cell_default(true)(t, status);
                s.border.radius = radius::PILL.into();
                s
            } else {
                let mut s = theme::glass_cell(theme::CellTone::Plain, radius::PILL)(t, status);
                s.text_color = if matches!(status, button::Status::Active) {
                    color::text_secondary()
                } else {
                    color::text()
                };
                s
            }
        },
        if warn {
            theme::CellTone::Focused
        } else {
            theme::CellTone::Plain
        },
        radius::PILL,
    )
    .padding([space::CHIP_Y, space::CHIP_X])
    .ease(ease)
    .keep_fill(warn)
    .into()
}

/// A quiet text button that opens or closes a run of detail: "Details ›".
///
/// A widget because a disclosure is neither a pill (it commits nothing) nor a
/// link to elsewhere: it is text at rest and the latent glass cell under the
/// pointer — a fill and a crisp rim, nothing lit past its edge — and its
/// chevron turns a quarter, right to down, as it opens. `turn` is how far
/// open it is (`0.0..=1.0`, the caller's eased value); `ease` how long the
/// hover takes. Every sheet that folds detail away should fold it the same
/// way.
pub fn disclosure<'a, Message: Clone + 'a>(
    label: &str,
    turn: f32,
    on_press: Message,
    ease: std::time::Duration,
) -> Element<'a, Message, Theme> {
    crate::widget::EasedCell::new(
        row![
            text(label.to_string())
                .font(font::UI_MEDIUM)
                .size(size::BODY_SMALL)
                .wrapping(text::Wrapping::None),
            chevron_turn(turn, color::text_secondary()),
        ]
        .spacing(space::LINE_GAP)
        .align_y(Alignment::Center),
        |t: &Theme, status| {
            let mut s = theme::glass_cell(theme::CellTone::Latent, radius::PILL)(t, status);
            s.text_color = if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                color::text()
            } else {
                color::text_secondary()
            };
            s
        },
        theme::CellTone::Latent,
        radius::PILL,
    )
    .padding([space::CHIP_Y, space::CHIP_X])
    .on_press(on_press)
    .ease(ease)
    .into()
}

/// A drawn chevron `turn` of the way from right (folded) to down (open).
///
/// A widget and not [`chevron`] / [`chevron_right`]: those are staircases of
/// quads that can only point one way, and a disclosure's arrow turns through
/// the angles between.
pub fn chevron_turn<'a, Message: 'a>(turn: f32, ink: Color) -> Element<'a, Message, Theme> {
    use crate::tokens::secret::{CHEVRON_SLOT, CHEVRON_STROKE};
    iced::widget::canvas(crate::widget::Turn {
        turn,
        side: CHEVRON_SLOT,
        stroke: CHEVRON_STROKE,
        ink,
    })
    .width(Length::Fixed(CHEVRON_SLOT))
    .height(Length::Fixed(CHEVRON_SLOT))
    .into()
}

/// A sheet's committing or dismissing pill as a compositor glass pane, its
/// hover and pressed tones easing over `ease`. Cut from the inset material
/// ([`theme::inset_cell`]), the same quiet box as the sheet's field and
/// details; `lit` (the default action) adds a gold label and gold-tinted rim,
/// kept over the pane. `on_press` `None` is disabled: the label dims.
///
/// A sibling of [`pill`] rather than a change to it: `pill` sits in scrolled
/// settings pages that place no panes, while a floating sheet's pills are its
/// glass. `lit` is the pane's yellow — a gold label and rim the client keeps
/// over the pane, since the compositor draws no colour. Falls back to [`pill`]'s look
/// when glass is off.
pub fn sheet_pill<'a, Message: Clone + 'a>(
    label: &str,
    lit: bool,
    on_press: Option<Message>,
    ease: std::time::Duration,
) -> Element<'a, Message, Theme> {
    let enabled = on_press.is_some();
    let mut cell = crate::widget::EasedCell::new(
        text(label.to_string())
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL),
        move |t: &Theme, st| {
            if lit {
                theme::inset_cell_default(enabled)(t, st)
            } else {
                theme::inset_cell(t, st)
            }
        },
        theme::CellTone::Plain,
        radius::PILL,
    )
    .padding([space::PILL_Y, space::PILL_X])
    .ease(ease)
    .keep_rim(lit);
    if let Some(m) = on_press {
        cell = cell.on_press(m);
    }
    cell.into()
}

/// Machine text (a command line) that wraps between its words, and inside a
/// word only when the word alone is longer than the line.
///
/// A widget because text shaping breaks at any break opportunity — after a
/// hyphen, inside `deploy@build-01.lan` — while a command reads in whole
/// tokens. Each token is its own run in a wrapping row; a token wider than
/// the line wraps inside itself.
pub fn mono_words<'a, Message: 'a>(
    line: &str,
    ink: fn(&Theme) -> text::Style,
    align: Alignment,
) -> Element<'a, Message, Theme> {
    let words: Vec<&str> = line.split(' ').filter(|w| !w.is_empty()).collect();
    let last = words.len().saturating_sub(1);
    let mut r = Row::new();
    for (i, w) in words.into_iter().enumerate() {
        // The space rides on the word before it, so a line never starts
        // with one.
        let w = if i < last { format!("{w} ") } else { w.to_owned() };
        r = r.push(
            text(w)
                .font(font::DATA)
                .size(size::MONO)
                .style(ink)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    // Centred under a sheet's title, left in a label / value list.
    r.width(Length::Fill).wrap().align_x(align).into()
}

/// A key and what it does: `esc close`, with the key in a small glass cap.
///
/// A widget because a hint line is a sentence of alternating keys and verbs,
/// and a key typed as plain text (`enter run`) reads as two words of prose.
/// The cap is the glass cell at keycap scale — never accented: a hint is
/// furniture and must not spend a pane's yellow.
pub fn key_hint<'a, Message: 'a>(key: &str, verb: &str) -> Element<'a, Message, Theme> {
    let cap = container(
        text(key.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::MICRO)
            .style(theme::text_secondary)
            .wrapping(text::Wrapping::None),
    )
    .padding([space::BADGE_Y, space::BADGE_X])
    .style(|t: &Theme| {
        theme::bare_container_if_glass(glass_ground(theme::CellTone::Plain, radius::KEYCAP)(t))
    });
    row![
        super::bar_widget::glass_card(cap, theme::CellTone::Plain, radius::KEYCAP),
        text(verb.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_tertiary)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(space::KEY_GAP)
    .align_y(Alignment::Center)
    .into()
}

/// A hint line: [`key_hint`]s in order, [`space::HINT_GAP`] apart.
///
/// A widget so the launcher and the bar's start menu space their hint
/// lines the same way, and so `ui.show-key-hints` has one shape to hide.
pub fn key_hints<'a, Message: 'a>(hints: &[(&str, &str)]) -> Element<'a, Message, Theme> {
    hints
        .iter()
        .fold(
            Row::new().spacing(space::HINT_GAP).align_y(Alignment::Center),
            |line, &(key, verb)| line.push(key_hint(key, verb)),
        )
        .into()
}

/// One object on a spatial canvas: a mono name, with its position in an
/// ordered lane as a tertiary ordinal before it.
///
/// A widget and not a [`pill`] because a pill is a verb and this is a noun —
/// on a canvas the two sit side by side (the chips, and the pills that move
/// them), and they must not be mistaken for each other. Squarer corners and a
/// mono face are what keep them apart. `selected` is the canvas's one yellow.
pub fn chip<'a, Message: Clone + 'a>(
    ordinal: Option<usize>,
    label: &str,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let mut r = Row::new()
        .spacing(space::CHIP_ORDINAL_GAP)
        .align_y(Alignment::Center);
    if let Some(n) = ordinal {
        r = r.push(
            text(n.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .style(if selected {
                    theme::text_accent
                } else {
                    theme::text_tertiary
                }),
        );
    }
    r = r.push(text(label.to_string()).font(font::DATA_MEDIUM).size(size::MONO));
    button(r)
        .padding([space::CHIP_Y, space::CHIP_X])
        .on_press(on_press)
        .style(theme::chip(selected))
        .into()
}

/// One region of a spatial canvas: a caption and a count over the chips that
/// live there, wrapping, on the inset ground.
///
/// A widget because a canvas is a hero shape (COMPOSITION.md) and there was
/// no primitive for one. The lane keeps its height when it empties, so the
/// canvas does not jump under the pointer when the last chip leaves.
pub fn lane<'a, Message: 'a>(
    label: &str,
    measure: &str,
    chips: Vec<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    let head = row![
        micro_label(label),
        Space::new().width(Length::Fill),
        text(measure.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_tertiary),
    ]
    .align_y(Alignment::Center);

    let body: Element<'a, Message, Theme> = if chips.is_empty() {
        text("empty")
            .font(font::DATA)
            .size(size::MONO)
            .style(theme::text_tertiary)
            .into()
    } else {
        Row::with_children(chips)
            .spacing(space::CHIP_GAP)
            .wrap()
            .vertical_spacing(space::CHIP_GAP)
            .into()
    };

    let body = row![Space::new().height(space::CHIP_H), body].align_y(Alignment::Center);
    inset(column![head, body].spacing(space::ROW_Y))
        .padding([space::ROW_Y, space::CARD])
        .height(Length::Shrink)
        .into()
}

/// A row of a list that can be the current choice: a 3px accent bar at the
/// left edge and a tinted ground when it is.
///
/// A widget and not a styled container for the same reason [`nav_item`] is
/// one — a one-sided border is not expressible as a container border, so the
/// bar has to be a sibling quad, and every list in the desktop that has a
/// current row should draw it identically.
pub fn choice_row<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    selected: bool,
) -> Element<'a, Message, Theme> {
    let bar = container(Space::new())
        .width(space::BAR_W)
        .height(Length::Fill)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(if selected {
                color::accent()
            } else {
                Color::TRANSPARENT
            })),
            ..container::Style::default()
        });

    let body = container(row![bar, content.into()].align_y(Alignment::Center)).width(Length::Fill);

    if selected {
        body.style(|_t: &Theme| container::Style {
            background: Some(iced::Background::Color(color::highlight_soft())),
            ..container::Style::default()
        })
        .into()
    } else {
        body.into()
    }
}

/// A draggable number that can also be typed: a slider and the entry box that
/// shows its reading.
///
/// A widget and not two styled children because the pairing is the rule — the
/// readout beside a slider is the only place the exact value is legible, and
/// a readout you cannot type into is a control with a resolution limit set by
/// how wide the track happens to be. Every draggable number in the desktop is
/// built from this, so the commit contract (Enter applies, a draft that does
/// not parse is refused and reverts) is written once.
///
/// The caller owns formatting and clamping: it passes the text to show and
/// receives the text typed. This widget decides nothing about the value.
pub struct NumericSlider<'a, Message> {
    range: std::ops::RangeInclusive<f64>,
    value: f64,
    step: f64,
    shown: String,
    invalid: bool,
    on_slide: Box<dyn Fn(f64) -> Message + 'a>,
    on_release: Option<Message>,
    on_type: Box<dyn Fn(String) -> Message + 'a>,
    on_commit: Option<Message>,
    /// `None`: no unit slot. `Some("")`: the slot, reserved and empty.
    unit: Option<&'a str>,
    idle: bool,
    field_id: Option<iced::widget::Id>,
}

impl<'a, Message: Clone + 'a> NumericSlider<'a, Message> {
    pub fn new(
        range: std::ops::RangeInclusive<f64>,
        value: f64,
        shown: impl Into<String>,
        on_slide: impl Fn(f64) -> Message + 'a,
        on_type: impl Fn(String) -> Message + 'a,
    ) -> Self {
        Self {
            range,
            value,
            step: 1.0,
            shown: shown.into(),
            invalid: false,
            on_slide: Box::new(on_slide),
            on_release: None,
            on_type: Box::new(on_type),
            on_commit: None,
            unit: None,
            idle: false,
            field_id: None,
        }
    }

    /// The typed entry's widget id, so a key handler can hand it the caret.
    pub fn field_id(mut self, id: iced::widget::Id) -> Self {
        self.field_id = Some(id);
        self
    }

    /// The setting does not apply right now (its master switch is off): the
    /// track is drawn neutral instead of gold. Still editable.
    pub fn idle(mut self, idle: bool) -> Self {
        self.idle = idle;
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    /// The write happens here, not on every pixel of the drag.
    pub fn on_release(mut self, message: Message) -> Self {
        self.on_release = Some(message);
        self
    }

    pub fn on_commit(mut self, message: Message) -> Self {
        self.on_commit = Some(message);
        self
    }

    /// A draft that does not parse. It keeps no commit path at all, rather
    /// than a commit that fails after the fact.
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// The unit the reading is in ("px"), set after the entry in tertiary
    /// ink so the number stays the thing read. Outside the entry, so typing
    /// never has to step around it. Calling this at all reserves the slot —
    /// `None` leaves it empty — so a panel mixing lengths and ratios keeps
    /// its entries in one column.
    pub fn unit(mut self, unit: Option<&'a str>) -> Self {
        self.unit = Some(unit.unwrap_or_default());
        self
    }
}

impl<'a, Message: Clone + 'a> From<NumericSlider<'a, Message>> for Element<'a, Message, Theme> {
    fn from(n: NumericSlider<'a, Message>) -> Self {
        let span = n.range.end() - n.range.start();
        let frac = if span > 0.0 {
            ((n.value - n.range.start()) / span) as f32
        } else {
            0.0
        };
        let mut track = iced::widget::slider(n.range, n.value, n.on_slide)
            .step(n.step)
            .width(Length::Fixed(space::SLIDER_W));
        track = if n.idle {
            track.style(theme::eclipse_slider_idle())
        } else {
            track.style(theme::eclipse_slider(frac))
        };
        if let Some(release) = n.on_release {
            track = track.on_release(release);
        }

        let mut entry = iced::widget::text_input("", &n.shown)
            .on_input(n.on_type)
            .font(font::DATA)
            .size(size::MONO)
            .padding(space::ROW_Y / 2.0)
            .align_x(Alignment::End)
            .width(Length::Fixed(space::NUMBER_W))
            .style(if n.invalid {
                theme::eclipse_input_invalid
            } else {
                theme::eclipse_input
            });
        if let Some(id) = n.field_id {
            entry = entry.id(id);
        }
        if let (false, Some(commit)) = (n.invalid, n.on_commit) {
            entry = entry.on_submit(commit);
        }

        // A fixed track, not a filling one: a `Shrink` row compresses its
        // main axis, so a fill child would get no width at all. [`fold`]
        // stacks the pair under its label when the row is too narrow.
        // A wrapping row: in a card too narrow for all three the entry (and
        // its unit) drops under the track at full width, never squeezed to a
        // sliver.
        // The entry and its unit travel together.
        let mut reading = row![entry].spacing(space::CONTROL_GAP).align_y(Alignment::Center);
        if let Some(unit) = n.unit {
            reading = reading.push(
                iced::widget::text(unit)
                    .font(font::DATA)
                    .size(size::MONO)
                    .style(theme::text_tertiary)
                    .width(Length::Fixed(space::UNIT_W)),
            );
        }
        let pair = row![track, reading]
            .spacing(space::CONTROL_GAP)
            .align_y(Alignment::Center);
        let pair = pair.wrap().vertical_spacing(space::CONTROL_GAP);
        pair.into()
    }
}

// ------------------------------------------------------- the bar, in a pane
//
// ADR 0065. A settings pane that shows the bar has to *draw* the bar, from the
// same metrics the bar uses, without being the bar: no services, no layer
// shell, and no dependency on the taskbar crate. These are the pieces that
// exist only in that picture, or only in the pane around it.

/// The bar's sheet, drawn inside a pane: the pill ground, its hairline and its
/// lit top edge, [`crate::tokens::bar::PILL_H`] tall.
///
/// A widget for the reason [`surface`] is one: the sheet is three things at
/// once, and a pane that assembled two of them would draw a bar that is not
/// quite the bar. `content` is laid out inside the sheet's edge padding; a
/// preview that positions its cells itself passes a `stack` of [`placed`]
/// layers.
pub fn bar_sheet<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    width: Length,
) -> Element<'a, Message, Theme> {
    use crate::tokens::bar;
    lit(
        container(content)
            .padding([0.0, bar::EDGE])
            .width(width)
            .height(Length::Fixed(bar::PILL_H))
            .align_y(Alignment::Center)
            .clip(true)
            // Always the blur-off ground: this sheet is a picture inside an
            // opaque pane, with no compositor material behind it.
            .style(theme::bar_ground(bar::RADIUS_SHEET, false)),
        bar::RADIUS_SHEET,
        color::highlight_soft(),
    )
}

/// A bar cell that is a picture of one: a window chip or the launcher, drawn
/// still, at `width`, with its content clipped rather than squashed.
///
/// A widget and not a styled container because a preview animates the width
/// through every value between two rungs of the chip ladder, and the content
/// must be clipped at the cell's edge the whole way; a container that let its
/// content decide its width would snap from rung to rung instead. The ground
/// is the bar's own cell at rest ([`theme::bar_cell`]): the neutral glass
/// lozenge, or the focused window's gold fill when `accent` is set, for a
/// pane whose single live value is on the bar.
pub fn bar_cell_frame<'a, Message: 'a>(
    content: impl Into<Element<'a, Message, Theme>>,
    width: f32,
    accent: bool,
) -> Element<'a, Message, Theme> {
    use crate::tokens::bar;
    let width = width.max(0.0);
    container(content)
        .width(Length::Fixed(width))
        .height(Length::Fixed(bar::TASK_H))
        .padding([0.0, bar::CELL_X.min(width / 2.0)])
        .align_y(Alignment::Center)
        .clip(true)
        .style(move |t: &Theme| {
            let cell = theme::bar_cell(accent)(t, iced::widget::button::Status::Active);
            container::Style {
                background: cell.background,
                border: cell.border,
                shadow: cell.shadow,
                ..container::Style::default()
            }
        })
        .into()
}

/// `content` at `x` pixels from the left of a layer, centred on the layer's
/// height.
///
/// A widget because iced has no absolute positioning, and a picture of the bar
/// needs it: cells slide to new places as the order changes, and a `Row`
/// would jump them there. A `stack` of these, one per cell, is a canvas whose
/// every `x` can be an animated value.
pub fn placed<'a, Message: 'a>(
    x: f32,
    content: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    row![Space::new().width(Length::Fixed(x.max(0.0))), content.into()]
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .into()
}

/// The pin: a square head on a short stem, the mark of a widget that never
/// compresses.
///
/// A widget because it is a glyph the desktop has no icon for, drawn from
/// quads the way [`chevron`] is, and it has to be the same glyph on a lane
/// tile and on the sheet row that sets it.
pub fn pin<'a, Message: 'a>(ink: Color) -> Element<'a, Message, Theme> {
    use crate::tokens::canvas;
    container(
        column![
            edge_quad(
                Length::Fixed(canvas::PIN_HEAD),
                Length::Fixed(canvas::PIN_HEAD),
                ink
            ),
            edge_quad(
                Length::Fixed(canvas::PIN_STEM_W),
                Length::Fixed(canvas::PIN_STEM_H),
                ink
            ),
        ]
        .align_x(Alignment::Center),
    )
    .width(Length::Fixed(canvas::PIN_W))
    .align_x(Alignment::Center)
    .into()
}

/// One widget in an ordered lane: a grip to drag it by, its name, and a
/// [`pin`] when it never compresses. Pressing the name selects it.
///
/// A widget and not a [`chip`] because it is two gestures in one object (the
/// grip drags, the body selects) and because it has to read as the thing it
/// stands for: the bar's own cell, hairline and radius, so the lane under a
/// bar preview is visibly the same objects in the same order. `selected` is
/// the lane's one yellow. `width` is the caller's, so a lane of many widgets
/// stays one row.
pub fn widget_tile<'a, Message: Clone + 'a>(
    grip: impl Into<Element<'a, Message, Theme>>,
    label: &str,
    width: f32,
    pinned: bool,
    selected: bool,
    on_select: Message,
) -> Element<'a, Message, Theme> {
    use crate::tokens::{bar, canvas};
    let room = width - bar::GRIP_W - canvas::PIN_W - 2.0 * bar::WIDGET_X;
    let chars = (room / canvas::MONO_CHAR_W).floor().max(1.0) as usize;
    let ink = if selected {
        color::accent_text()
    } else {
        color::text()
    };
    let mark: Element<'a, Message, Theme> = if pinned {
        pin(if selected {
            color::accent_text()
        } else {
            color::text_secondary()
        })
    } else {
        Space::new().width(Length::Fixed(canvas::PIN_W)).into()
    };
    let body = button(
        row![
            text(crate::widget::elide(label, chars))
                .font(font::DATA_MEDIUM)
                .size(size::MONO)
                .color(ink)
                .wrapping(text::Wrapping::None),
            Space::new().width(Length::Fill),
            mark,
        ]
        .height(Length::Fill)
        .align_y(Alignment::Center),
    )
    .padding([0.0, bar::WIDGET_X])
    .width(Length::Fill)
    .height(Length::Fill)
    .on_press(on_select)
    .style(move |_t: &Theme, status: button::Status| button::Style {
        background: match status {
            button::Status::Hovered => Some(iced::Background::Color(color::lift_soft())),
            button::Status::Pressed => Some(iced::Background::Color(color::lift())),
            _ => None,
        },
        text_color: ink,
        border: iced::border::rounded(bar::RADIUS_CELL),
        ..button::Style::default()
    });
    container(
        row![grip.into(), body]
            .height(Length::Fill)
            .align_y(Alignment::Center),
    )
    .width(Length::Fixed(width))
    .height(Length::Fixed(canvas::TILE_H))
    .style(move |_t: &Theme| container::Style {
        background: selected.then_some(iced::Background::Color(color::lift_soft())),
        border: iced::Border {
            color: if selected {
                color::accent_border()
            } else {
                color::border()
            },
            width: crate::tokens::bar::HAIRLINE,
            radius: crate::tokens::bar::RADIUS_CELL.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// A hairline rail with one bar cell on it at `position` (0 left, 1 right):
/// the demo a motion setting moves, so a curve can be seen and not just named.
///
/// A widget because the cell's travel is the whole point and has to be exact
/// (it never leaves the rail at either end, whatever its width), and because
/// the motion section reads as a different silhouette from the lists around
/// it only if this is drawn the same way every time.
pub fn glide_track<'a, Message: 'a>(position: f32, label: &str) -> Element<'a, Message, Theme> {
    use crate::tokens::canvas;
    let travel = canvas::GLIDE_W - canvas::GLIDE_CHIP_W;
    let rail = container(edge_quad(
        Length::Fill,
        Length::Fixed(canvas::GLIDE_RAIL),
        color::track(),
    ))
    .height(Length::Fill)
    .align_y(Alignment::Center);
    let cell = bar_cell_frame(
        container(
            text(label.to_string())
                .font(font::DATA_MEDIUM)
                .size(size::MICRO)
                .style(theme::text_secondary)
                .wrapping(text::Wrapping::None),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
        canvas::GLIDE_CHIP_W,
        false,
    );
    container(stack![rail, placed(travel * position.clamp(0.0, 1.0), cell)])
        .width(Length::Fixed(canvas::GLIDE_W))
        .height(Length::Fixed(canvas::TILE_H))
        .into()
}

/// One frame of a [`motion_stage`]: where the window mark is and how it looks.
///
/// `x`/`y` place the mark's centre across the stage, `0.0` holding a
/// full-size mark against the left (top) edge and `1.0` against the right
/// (bottom). A `y` outside that range carries the mark over the top or bottom
/// edge, where the stage clips it. The scales shrink the mark about that centre; `alpha` fades it;
/// `lit` (`0..=1`) raises it from a resting window to the focused one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageFrame {
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub alpha: f32,
    pub lit: f32,
}

impl StageFrame {
    /// A window at rest in the middle of its stage.
    pub const REST: StageFrame = StageFrame {
        x: 0.5,
        y: 0.5,
        scale_x: 1.0,
        scale_y: 1.0,
        alpha: 1.0,
        lit: 0.0,
    };
}

/// A tiny clipped stage with one window mark on it, posed by a [`StageFrame`].
///
/// A widget and not a styled container because it is a picture of the
/// compositor's own motion — a window popping in, gliding, closing — and iced
/// has neither transforms nor absolute positioning, so scale and travel have
/// to be faked with sized quads behind spacers. Every animation preview in
/// the desktop has to fake them the same way, or a "pop" on one card and a
/// "pop" on the next would not be the same pop. The stage is an inset, so it
/// reads as a window onto something, not as a control.
pub fn motion_stage<'a, Message: 'a>(
    stage: (f32, f32),
    window: (f32, f32),
    frame: StageFrame,
) -> Element<'a, Message, Theme> {
    use crate::tokens::canvas;
    let (sw, sh) = stage;
    let (ww, wh) = window;
    let w = (ww * frame.scale_x.max(0.0)).min(sw);
    let h = (wh * frame.scale_y.max(0.0)).min(sh);
    let left = ((sw - ww) * frame.x + (ww - w) / 2.0).clamp(0.0, (sw - w).max(0.0));
    let at = (sh - wh) * frame.y + (wh - h) / 2.0;
    // Inside 0..=1 the mark is held on the stage; past it, it is leaving.
    let at = if (0.0..=1.0).contains(&frame.y) {
        at.clamp(0.0, (sh - h).max(0.0))
    } else {
        at
    };
    let top = at.max(0.0);
    let seen = ((at + h).min(sh) - top).max(0.0);
    // What of the title bar is still on the stage.
    let bar = (h * canvas::STAGE_TITLE - (top - at)).clamp(0.0, seen);
    // A mark wholly off the stage must not leave its rim on the edge.
    let alpha = if seen > 0.0 {
        frame.alpha.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let lit = frame.lit.clamp(0.0, 1.0);
    let mix = |a: Color, b: Color| Color {
        r: a.r + (b.r - a.r) * lit,
        g: a.g + (b.g - a.g) * lit,
        b: a.b + (b.b - a.b) * lit,
        a: (a.a + (b.a - a.a) * lit) * alpha,
    };
    let fill = mix(color::lift_soft(), color::lift());
    let rim = mix(color::border(), color::highlight_rim());
    let title = mix(color::highlight_soft(), color::highlight());
    let mark = container(column![
        quad(Length::Fill, Length::Fixed(bar), title, 0.0),
        Space::new().height(Length::Fill),
    ])
    .width(Length::Fixed(w))
    .height(Length::Fixed(seen))
    .clip(true)
    .style(move |_t: &Theme| container::Style {
        background: Some(iced::Background::Color(fill)),
        border: iced::Border {
            color: rim,
            width: space::HAIRLINE,
            radius: radius::BADGE.into(),
        },
        ..container::Style::default()
    });
    container(column![
        Space::new().height(Length::Fixed(top)),
        row![Space::new().width(Length::Fixed(left)), mark],
    ])
    .width(Length::Fixed(sw))
    .height(Length::Fixed(sh))
    .clip(true)
    .style(theme::inset)
    .into()
}

/// One argument of a command, as a chip with a remove mark.
///
/// A widget because an argv editor's whole promise is that each chip is
/// exactly one argument, passed as-is with no shell in between; a text field
/// with spaces in it would be quietly re-split. It is a [`chip`]'s ground so
/// arguments read as objects, and the remove mark is inside it so the object
/// and its verb cannot drift apart. Past [`canvas::ARG_MAX_CHARS`](crate::tokens::canvas::ARG_MAX_CHARS)
/// characters the text ends in an ellipsis; the argument itself is untouched.
pub fn arg_chip<'a, Message: Clone + 'a>(arg: &str, on_remove: Message) -> Element<'a, Message, Theme> {
    use crate::tokens::canvas;
    // An empty argument is legal and invisible; show it as the quotes it is.
    // A long one is cut short: the chip is a handle on the argument, not its
    // full text, and one URL must not run the row off the panel.
    let shown = if arg.is_empty() {
        "\"\"".to_owned()
    } else {
        super::bar_widget::elide(arg, canvas::ARG_MAX_CHARS)
    };
    button(
        row![
            text(shown)
                .font(font::DATA_MEDIUM)
                .size(size::MONO)
                .wrapping(text::Wrapping::None),
            text("\u{d7}")
                .font(font::DATA)
                .size(size::MONO)
                .style(theme::text_tertiary),
        ]
        .spacing(canvas::ARG_GAP)
        .align_y(Alignment::Center),
    )
    .padding([space::CHIP_Y, space::CHIP_X])
    .on_press(on_remove)
    .style(theme::chip(false))
    .into()
}

/// A config error with its position: `file:line:col`, the message, the
/// offending line, and a caret under the span it names.
///
/// A widget because the compositor already says *where* (a line, a column and
/// a span length) and a pane that flattened that into a sentence would throw
/// the most useful part away. The caret is the rule under the span's own glyphs,
/// so it lines up under the snippet it annotates in a proportional face. Danger ink, never the accent: a refusal is not state.
pub fn config_error<'a, Message: 'a>(
    position: &str,
    message: &str,
    snippet: &str,
    col: usize,
    span: usize,
) -> Element<'a, Message, Theme> {
    use crate::tokens::canvas;
    let mut body = Column::new().spacing(space::PILL_GAP).push(
        row![
            text(position.to_string())
                .font(font::DATA_MEDIUM)
                .size(size::MONO)
                .style(theme::text_danger)
                .wrapping(text::Wrapping::None),
            text(message.to_string())
                .font(font::UI)
                .size(size::BODY_SMALL)
                .style(theme::text_secondary),
        ]
        .spacing(space::CONTROL_GAP)
        .align_y(Alignment::Center),
    );
    if !snippet.is_empty() {
        // The face is proportional, so the span is cut out of the line by
        // character index rather than placed by a computed cell offset: the
        // caret is the rule under that cut, wherever its glyphs land.
        let chars: Vec<char> = snippet.chars().collect();
        let start = col.saturating_sub(1).min(chars.len());
        let end = (start + span.max(1)).min(chars.len());
        let piece = |s: &[char]| -> String { s.iter().collect() };
        let run = |s: String, danger: bool| {
            let t = text(s)
                .font(if danger { font::DATA_MEDIUM } else { font::DATA })
                .size(size::MONO)
                .wrapping(text::Wrapping::None);
            if danger {
                t.style(theme::text_danger)
            } else {
                t.style(theme::text_primary)
            }
        };
        body = body.push(
            row![
                run(piece(&chars[..start]), false),
                column![
                    run(piece(&chars[start..end]), true),
                    edge_quad(Length::Fill, Length::Fixed(canvas::CARET_H), color::danger()),
                ]
                .spacing(space::HAIRLINE),
                run(piece(&chars[end..]), false),
            ]
            .align_y(Alignment::Start),
        );
    }
    container(
        row![
            edge_quad(Length::Fixed(space::BAR_W), Length::Fill, color::danger()),
            container(body).padding([space::ROW_Y / 2.0, space::CARD]),
        ]
        .height(Length::Shrink),
    )
    .width(Length::Fill)
    .style(|_t: &Theme| container::Style {
        background: Some(iced::Background::Color(color::danger_fill())),
        ..container::Style::default()
    })
    .into()
}

/// A small outlined mono label that says what an object *is* — "Premade".
///
/// A widget and not a [`chip`] because a chip is pickable and this is not: it
/// classifies, it does not select or act. Nearly square ([`radius::BADGE`])
/// and hairline-bordered so it cannot be mistaken for a pill or a chip beside
/// it, and never the accent — a class is not a state.
pub fn badge<'a, Message: 'a>(label: &str) -> Element<'a, Message, Theme> {
    container(
        text(label.to_string())
            .font(font::DATA_MEDIUM)
            .size(size::MICRO)
            .style(theme::text_secondary)
            .wrapping(text::Wrapping::None),
    )
    .padding([space::BADGE_Y, space::BADGE_X])
    .style(|_t: &Theme| container::Style {
        border: iced::Border {
            color: color::border_strong(),
            width: space::HAIRLINE,
            radius: radius::BADGE.into(),
        },
        ..container::Style::default()
    })
    .into()
}

/// One subject of a status grid: the subject, its state, and a measure.
///
/// A widget because a status grid is a hero shape (COMPOSITION.md) with no
/// primitive until now, and because the three-line cell is the rule — a
/// subject with no state, or a state with no measure, is the half-reading the
/// shape exists to stop. `lit` puts the state in the accent: it is the grid's
/// one yellow, and marks what is currently true, never a heading.
pub fn status_cell<'a, Message: 'a>(
    subject: &str,
    state: &str,
    measure: &str,
    lit: bool,
) -> Element<'a, Message, Theme> {
    inset(
        column![
            text(subject.to_string())
                .font(font::DATA_MEDIUM)
                .size(size::MONO)
                .style(theme::text_primary)
                .wrapping(text::Wrapping::None),
            text(state.to_string())
                .font(font::UI_MEDIUM)
                .size(size::CARD_TITLE)
                .style(if lit {
                    theme::text_accent
                } else {
                    theme::text_secondary
                }),
            text(measure.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .style(theme::text_tertiary),
        ]
        .spacing(space::LINE_GAP),
    )
    .padding([space::ROW_Y, space::CARD])
    .into()
}

/// Cells in rows of `cols`, every cell the same width.
///
/// A widget so that a short last row keeps the grid's column widths (the gap
/// is filled with empty room, not stretched cells) — the thing a hand-rolled
/// `Row` of `Column`s gets wrong the first time a grid has an odd count.
pub fn status_grid<'a, Message: 'a>(
    cells: Vec<Element<'a, Message, Theme>>,
    cols: usize,
) -> Element<'a, Message, Theme> {
    let cols = cols.max(1);
    let mut grid = Column::new().spacing(space::GRID_GAP);
    let mut cells = cells.into_iter().peekable();
    while cells.peek().is_some() {
        let mut r = Row::new().spacing(space::GRID_GAP);
        for _ in 0..cols {
            r = r.push(match cells.next() {
                Some(c) => container(c).width(Length::FillPortion(1)),
                None => container(Space::new()).width(Length::FillPortion(1)),
            });
        }
        grid = grid.push(r);
    }
    grid.into()
}

/// One bind in the keybind sheet: what it does at the left, its chord as
/// keycaps at the right, and a ground that answers the pointer.
///
/// A widget because a chord row is the one list row that is a key sequence:
/// the keycaps and their `+` joins must read the same in every pane that
/// shows a chord. `tag` is a mono reading between label and chord (empty for
/// none). The row is a button so it has a hover and press state; `on_press`
/// is what a press sends, and a row that does nothing sends a no-op.
pub fn chord_row<'a, Message: Clone + 'a>(
    label: &str,
    keys: &[String],
    tag: &str,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let mut chord = Row::new().spacing(space::KEY_GAP).align_y(Alignment::Center);
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            chord = chord.push(
                text("+")
                    .font(font::DATA)
                    .size(size::MICRO)
                    .style(theme::text_tertiary),
            );
        }
        chord = chord.push(badge(key));
    }
    let face = row![
        text(label.to_string())
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_primary)
            .wrapping(text::Wrapping::None),
        Space::new().width(Length::Fill),
        text(tag.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_tertiary),
        chord,
    ]
    .spacing(space::BLOCK)
    .align_y(Alignment::Center);
    button(
        container(face)
            .padding([space::ROW_Y, space::CARD])
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(0)
    .style(|_t: &Theme, status: button::Status| {
        let (fill, rim) = match status {
            button::Status::Hovered => (color::cell_hover(), color::cell_rim_hover()),
            button::Status::Pressed => (color::cell_press(), color::cell_rim_hover()),
            _ => (Color::TRANSPARENT, Color::TRANSPARENT),
        };
        button::Style {
            background: Some(iced::Background::Color(fill)),
            border: iced::Border {
                color: rim,
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            text_color: color::text(),
            ..button::Style::default()
        }
    })
    .on_press(on_press)
    .into()
}

/// A note with a hard coloured edge: a headline, and a paragraph under it.
///
/// A widget and not a styled column because the edge is a sibling quad (see
/// [`edge_quad`]) and because the same notes recur: a caution before a
/// command runs as the owner, a notice that part of a pane is switched off.
/// `edge` is [`color::danger()`] for a caution and [`color::neutral()`] for a
/// notice — never the accent, which marks state and not warnings.
pub fn edge_note<'a, Message: 'a>(headline: &str, body: &str, edge: Color) -> Element<'a, Message, Theme> {
    container(
        row![
            edge_quad(Length::Fixed(space::BAR_W), Length::Fill, edge),
            container(
                column![
                    text(headline.to_string())
                        .font(font::UI_MEDIUM)
                        .size(size::BODY)
                        .style(theme::text_primary),
                    text(body.to_string())
                        .font(font::UI)
                        .size(size::BODY_SMALL)
                        .style(theme::text_secondary),
                ]
                .spacing(space::LINE_GAP),
            )
            .padding([space::ROW_Y, space::CARD]),
        ]
        .height(Length::Shrink),
    )
    .width(Length::Fill)
    .into()
}

/// Where a [`shaped_sheet`] hangs: the edge its pill sits on, which is the
/// bar's edge. The panel grows away from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetEdge {
    Top,
    Bottom,
}

/// The outline of a pill with a panel growing out of its left end: the bar
/// with its start menu open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SheetShape {
    /// The pill's height; the panel is everything past it.
    pub pill_h: f32,
    /// The panel's left edge, from the sheet's left edge. `0` is the start
    /// menu's panel flush with the pill's end; a drawer hangs under its cell
    /// and so has a fillet on both sides.
    pub panel_x: f32,
    /// The panel's width.
    pub panel_w: f32,
    /// The glass radius, clamped per corner to what each box has room for.
    pub radius: f32,
    /// The size of the curve that joins the pill's free edge to the panel's
    /// side, where the two meet in a concave corner.
    pub fillet: f32,
    pub edge: SheetEdge,
}

/// The ground of a bar whose pill has grown a panel: one sheet in the shape
/// of their union, with a curved fillet where the panel leaves the pill.
///
/// A widget and not a styled container because a container is one rounded
/// box, and this ground is not a box: two boxes of glass laid under one
/// another would paint their overlap twice as dark, and the concave corner
/// between them would be a hard right angle where the compositor's mask
/// (abyss: `render/blur.rs`, a smooth union of the input region's boxes)
/// rounds it. So the outline is traced as a single path — the pill's four
/// corners, the fillet as a quadratic curve (which lands on the mask's
/// smooth-min contour for two perpendicular edges), the panel's two far
/// corners — and filled once, in the bar's own tint. With blur off it is the
/// darker fallback ground with the hairline traced along the same outline.
pub fn shaped_sheet<'a, Message: 'a>(shape: SheetShape, blur: bool) -> Element<'a, Message, Theme> {
    iced::widget::canvas(ShapedSheet {
        shape,
        blur,
        height: None,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// [`shaped_sheet`] traced `height` tall from the bar's edge inside a canvas
/// that always fills its parent. It is a widget parameter and not a wrapper
/// container of that height because a canvas whose own bounds change every
/// frame (a panel sliding shut on a surface that is held at full height) left
/// the frames' old rims on the surface; with fixed bounds the same shape is
/// redrawn in place and nothing is left behind.
pub fn shaped_sheet_held<'a, Message: 'a>(
    shape: SheetShape,
    blur: bool,
    height: f32,
) -> Element<'a, Message, Theme> {
    iced::widget::canvas(ShapedSheet {
        shape,
        blur,
        height: Some(height),
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

struct ShapedSheet {
    shape: SheetShape,
    blur: bool,
    /// The sheet's height from the bar's edge, when it is less than the
    /// canvas's own.
    height: Option<f32>,
}

impl<Message> iced::widget::canvas::Program<Message> for ShapedSheet {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        use iced::widget::canvas;
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let h = self.height.map_or(bounds.height, |h| h.min(bounds.height));
        let path = sheet_outline(self.shape, bounds.width, h);
        // A bottom bar's sheet grows up from the canvas's bottom edge.
        let dy = held_offset(self.shape.edge, bounds.height, h);
        frame.translate(iced::Vector::new(0.0, dy));
        let fill = if self.blur {
            color::bar_tint()
        } else {
            color::glass_deep_backed()
        };
        if sheet_fill_needed(crate::surface::is_light(), crate::glass::available(), self.blur) {
            if self.blur {
                // The closed bar's tint is a container with a transparent
                // hairline border, and a container paints its ground inside
                // its border: the outermost hairline of the rim is never
                // tinted. The sheet's tint is inset the same, so the rim looks
                // the same with a drawer out as without one.
                let inset = space::HAIRLINE;
                let shape = SheetShape {
                    panel_w: (self.shape.panel_w - 2.0 * inset).max(0.0),
                    radius: (self.shape.radius - inset).max(0.0),
                    pill_h: self.shape.pill_h - 2.0 * inset,
                    ..self.shape
                };
                let inner = sheet_outline(shape, bounds.width - 2.0 * inset, h - 2.0 * inset);
                frame.with_save(|frame| {
                    frame.translate(iced::Vector::new(inset, inset));
                    frame.fill(&inner, fill);
                });
            } else {
                frame.fill(&path, fill);
            }
        }
        if !self.blur {
            frame.stroke(
                &path,
                canvas::Stroke::default()
                    .with_color(color::hairline())
                    .with_width(space::HAIRLINE),
            );
        }
        vec![frame.into_geometry()]
    }
}

/// How far down a sheet `h` tall sits inside a canvas `box_h` tall: nothing
/// on a top bar, which grows down from the canvas's top, and the whole slack
/// on a bottom bar, which grows up from its bottom.
pub fn held_offset(edge: SheetEdge, box_h: f32, h: f32) -> f32 {
    match edge {
        SheetEdge::Top => 0.0,
        SheetEdge::Bottom => (box_h - h).max(0.0),
    }
}

/// Whether [`shaped_sheet`] paints its tint. The answer never depends on a
/// panel being open: the closed bar paints the same tint (`bar_pane_ground`), so
/// a decision that flipped when a drawer began to open made the whole strip
/// jump on the first animation frame. Light with the compositor's glass paints
/// none (its pane carries the frost; a client tint whitened the pill into a
/// slab); dark, and every fallback, paints the bar's tint.
pub fn sheet_fill_needed(light: bool, glass: bool, blur: bool) -> bool {
    !(glass && blur && light)
}

/// How close the panel's far edge may sit to the pill's end and still count
/// as flush with it (sub-pixel layout rounding).
const FLUSH_EPS: f32 = 0.5;

/// [`shaped_sheet`]'s outline in a `w`×`h` box. With no room below the pill
/// it is the pill alone.
pub fn sheet_outline(shape: SheetShape, w: f32, h: f32) -> iced::widget::canvas::Path {
    use iced::Point;
    let SheetShape {
        pill_h,
        panel_x,
        panel_w,
        radius,
        fillet,
        edge,
    } = shape;
    let pill_h = pill_h.min(h);
    let panel_x = panel_x.clamp(0.0, (w - panel_w.min(w)).max(0.0));
    let panel_w = panel_w.min(w - panel_x);
    let panel_r = panel_x + panel_w;
    // Mirrored for a bottom bar: the pill sits on the bottom edge and the
    // panel grows up from it. `arc_to` is tangent-based, so the same corner
    // sequence traces either way up.
    let at = |x: f32, y: f32| match edge {
        SheetEdge::Top => Point::new(x, y),
        SheetEdge::Bottom => Point::new(x, h - y),
    };
    let rp = radius.min(pill_h / 2.0).min(w / 2.0).max(0.0);
    let drop = h - pill_h;
    iced::widget::canvas::Path::new(|b| {
        if drop <= 0.0 {
            b.move_to(at(rp, 0.0));
            b.line_to(at(w - rp, 0.0));
            b.arc_to(at(w, 0.0), at(w, rp), rp);
            b.line_to(at(w, h - rp));
            b.arc_to(at(w, h), at(w - rp, h), rp);
            b.line_to(at(rp, h));
            b.arc_to(at(0.0, h), at(0.0, h - rp), rp);
            b.line_to(at(0.0, rp));
            b.arc_to(at(0.0, 0.0), at(rp, 0.0), rp);
            b.close();
            return;
        }
        // The panel's far corners have only the drop below the pill to turn
        // in while it is still opening; the fillet takes what they leave.
        let rb = radius.min(panel_w / 2.0).min(drop).max(0.0);
        let kf = fillet.min(drop - rb).min(w - panel_r - rp).max(0.0);
        // Flush with the pill's end, the panel's side is the pill's side: the
        // pill's corner is the panel's corner, so the edge runs straight down
        // from the pill's radius to the panel's. Arcing the pill's corner
        // there would double back to (w, pill_h) and leave a notch the blur
        // mask (a union, no notch) fills.
        let flush = panel_r >= w - FLUSH_EPS;
        if panel_x <= 0.5 {
            // The panel is the one box at the top-left corner, so its radius —
            // clamped to its own size, as the mask clamps it — is the corner's.
            let top_left = radius.min(panel_w / 2.0).min(h / 2.0).max(0.0);
            b.move_to(at(top_left, 0.0));
            b.line_to(at(w - rp, 0.0));
            b.arc_to(at(w, 0.0), at(w, rp), rp);
            b.line_to(at(w, pill_h - rp));
            if !flush {
                b.arc_to(at(w, pill_h), at(w - rp, pill_h), rp);
                b.line_to(at(panel_w + kf, pill_h));
                if kf > 0.0 {
                    b.quadratic_curve_to(at(panel_w, pill_h), at(panel_w, pill_h + kf));
                }
            }
            b.line_to(at(panel_w, h - rb));
            b.arc_to(at(panel_w, h), at(panel_w - rb, h), rb);
            b.line_to(at(rb, h));
            b.arc_to(at(0.0, h), at(0.0, h - rb), rb);
            b.line_to(at(0.0, top_left));
            b.arc_to(at(0.0, 0.0), at(top_left, 0.0), top_left);
        } else {
            let kl = fillet.min(drop - rb).min(panel_x - rp).max(0.0);
            b.move_to(at(rp, 0.0));
            b.line_to(at(w - rp, 0.0));
            b.arc_to(at(w, 0.0), at(w, rp), rp);
            b.line_to(at(w, pill_h - rp));
            if !flush {
                b.arc_to(at(w, pill_h), at(w - rp, pill_h), rp);
                b.line_to(at(panel_r + kf, pill_h));
                if kf > 0.0 {
                    b.quadratic_curve_to(at(panel_r, pill_h), at(panel_r, pill_h + kf));
                }
            }
            b.line_to(at(panel_r, h - rb));
            b.arc_to(at(panel_r, h), at(panel_r - rb, h), rb);
            b.line_to(at(panel_x + rb, h));
            b.arc_to(at(panel_x, h), at(panel_x, h - rb), rb);
            b.line_to(at(panel_x, pill_h + kl));
            if kl > 0.0 {
                b.quadratic_curve_to(at(panel_x, pill_h), at(panel_x - kl, pill_h));
            }
            b.line_to(at(rp, pill_h));
            b.arc_to(at(0.0, pill_h), at(0.0, pill_h - rp), rp);
            b.line_to(at(0.0, rp));
            b.arc_to(at(0.0, 0.0), at(rp, 0.0), rp);
        }
        b.close();
    })
}

/// What an arrangement-canvas tile is made of: a numbered mono name over a
/// reading, on a rounded glass rect that fills the tile's rectangle.
///
/// A widget (a styled container with a deliberate shape) because the canvas
/// lays each tile's content out at whatever size the layout gives it, and the
/// look of "an output on the desk" must be the same wherever one is drawn.
/// Selected is the bar's focused-chip glass — a brighter white fill and a
/// crisp white rim; never gold, never a glow. An output that is off draws
/// dimmed.  The tile clips rather than wraps when it is small.
pub fn arrangement_tile<'a, Message: 'a>(
    ordinal: usize,
    name: &str,
    reading: &str,
    selected: bool,
    on: bool,
) -> Element<'a, Message, Theme> {
    let ink = move |_t: &Theme| iced::widget::text::Style {
        color: Some(if on { color::text() } else { color::text_tertiary() }),
    };
    // The kind of display, by its connector: a laptop's own panel or a monitor.
    let mark = crate::icons::icon(
        crate::icons::Icon::for_output(name),
        crate::tokens::icon::OUTPUT_TILE,
        if on {
            color::text_secondary()
        } else {
            color::text_tertiary()
        },
    );
    let mut col = Column::new().spacing(space::LINE_GAP).push(
        row![
            text(ordinal.to_string())
                .font(font::DATA)
                .size(size::MICRO)
                .style(theme::text_tertiary),
            text(name.to_string())
                .font(font::DATA_MEDIUM)
                .size(size::MONO)
                .style(ink)
                .wrapping(text::Wrapping::None),
            Space::new().width(Length::Fill),
            mark,
        ]
        .spacing(space::CHIP_ORDINAL_GAP)
        .align_y(Alignment::Center),
    );
    col = col.push(
        text(reading.to_string())
            .font(font::DATA)
            .size(size::MICRO)
            .style(theme::text_secondary)
            .wrapping(text::Wrapping::None),
    );
    container(col)
        .padding(canvas::ARRANGE_TILE_PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(if selected {
                color::highlight()
            } else {
                color::glass()
            })),
            border: iced::Border {
                color: if selected {
                    color::highlight_rim()
                } else {
                    color::border()
                },
                width: canvas::ARRANGE_RIM,
                radius: radius::INSET.into(),
            },
            ..container::Style::default()
        })
        .into()
}

// --- The desktop's icons (`ec-desktop`) ------------------------------------

/// How a desktop icon's cell answers the pointer and the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellState {
    /// Nothing: the icon sits on the wallpaper with no ground at all.
    Rest,
    /// The pointer is over it, or it is the folder a drag would drop into.
    Hover,
    /// Part of the selection.
    Selected,
    /// Selected, with the pointer over it.
    SelectedHover,
}

/// One desktop icon: its art over its label in a cell of glass.
///
/// A widget and not a styled container because the cell is the one place the
/// bar's glass-cell material meets a wallpaper rather than a bar: selection
/// is the focused cell (a brighter fill and a crisp rim, white, never gold and
/// never a halo) and hover is the plain cell's lift, and both must be read
/// from the palette's cell tokens so a theme change moves them with the bar's.
/// The cell is a fixed `desktop::CELL_W x CELL_H` so the view can pin it to a
/// grid position without measuring it.
pub fn icon_cell<'a, Message: 'a>(
    art: Element<'a, Message, Theme>,
    label: Element<'a, Message, Theme>,
    state: CellState,
) -> Element<'a, Message, Theme> {
    use crate::tokens::desktop;
    // The painted cell sits `CELL_INSET` inside the grid cell, so two selected
    // neighbours read as two cells with air between, not one slab.
    let face = container(
        column![art, label]
            .spacing(desktop::ICON_GAP)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(desktop::CELL_PAD - desktop::CELL_INSET)
    .align_x(Alignment::Center)
    .style(move |_t: &Theme| {
        let (fill, rim) = match state {
            CellState::Rest => (Color::TRANSPARENT, Color::TRANSPARENT),
            CellState::Hover => (color::cell_hover(), color::cell_rim_hover()),
            CellState::Selected => (color::cell_focus(), color::cell_focus_rim()),
            CellState::SelectedHover => (color::cell_focus_hover(), color::cell_focus_rim_hover()),
        };
        container::Style {
            background: Some(iced::Background::Color(fill)),
            border: iced::Border {
                color: rim,
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..container::Style::default()
        }
    });
    container(face)
        .width(Length::Fixed(desktop::CELL_W))
        .height(Length::Fixed(desktop::CELL_H))
        .padding(desktop::CELL_INSET)
        .into()
}

/// The picture of a desktop icon: a launcher's own icon file if it named one
/// the theme has, else the drawn file-type icon ([`crate::icons`]).
///
/// A widget because every entry must come out the same size and ink wherever
/// an icon is drawn. `alpha` fades it (an icon left behind by a drag); `warn`
/// inks the drawn icon in the danger colour (a broken link).
pub fn icon_art<'a, Message: 'a>(
    file: Option<std::path::PathBuf>,
    drawn: crate::icons::Icon,
    alpha: f32,
    warn: bool,
) -> Element<'a, Message, Theme> {
    use crate::tokens::desktop;
    let side = Length::Fixed(desktop::ICON);
    match file {
        Some(path) if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg")) => {
            svg(svg::Handle::from_path(path))
                .width(side)
                .height(side)
                .opacity(alpha)
                .into()
        }
        Some(path) => iced::widget::image(path)
            .width(side)
            .height(side)
            .opacity(alpha)
            .into(),
        None => {
            let ink = if warn { color::danger() } else { color::text() };
            crate::icons::icon(drawn, desktop::ICON, ink.scale_alpha(alpha))
        }
    }
}

/// An icon's name under it: the caller has already cut it to
/// `desktop::LABEL_LINES` lines. Centred, in the UI face.
pub fn icon_label<'a, Message: 'a>(lines: &str, alpha: f32, warn: bool) -> Element<'a, Message, Theme> {
    let ink = if warn { color::danger() } else { color::text() };
    text(lines.to_owned())
        .size(size::BODY_SMALL)
        .font(font::UI_MEDIUM)
        .color(ink.scale_alpha(alpha))
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .wrapping(iced::widget::text::Wrapping::None)
        .into()
}

/// A rubber band: the pointer's drag rectangle over empty desktop.
///
/// A widget because it is neither a card (it has no content and must not
/// cast) nor a cell (it is not a control); it is the one translucent
/// rectangle whose size the pointer sets, drawn in the selected cell's own
/// fill and rim so what it covers and what it selects read as one thing.
pub fn rubber_band<'a, Message: 'a>(width: f32, height: f32) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(Length::Fixed(width.max(0.0)))
        .height(Length::Fixed(height.max(0.0)))
        .style(|_t: &Theme| container::Style {
            background: Some(iced::Background::Color(color::cell_focus())),
            border: iced::Border {
                color: color::cell_focus_rim_hover(),
                width: space::HAIRLINE,
                radius: radius::CHIP.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A floating glass sheet for the desktop's own small popovers: the context
/// menu, the launch prompt and the failure note.
///
/// A widget because all three are one material, the context menu's: opaque
/// (the desktop draws them on its own short-lived overlay surface, which the
/// compositor gives no blur to tint), with the lit top edge. `width` is a
/// token; the height is the content's.
pub fn desk_sheet<'a, Message: 'a>(
    width: f32,
    pad: f32,
    content: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    lit(
        container(content)
            .width(Length::Fixed(width))
            .padding(pad)
            .style(theme::menu_surface(menu::RADIUS)),
        menu::RADIUS,
        color::highlight(),
    )
}

/// One verb in the desktop's context menu: a mark, a label, and a ground
/// that answers the pointer. The same row as the bar's window menu; `danger`
/// inks it red.
///
/// A widget because the bar's own row is private to its view and the desktop
/// needs the same one; `tick` (when `Some`) puts a square tick box where the
/// mark goes, for the checked entry of a choice.
pub fn desk_menu_item<'a, Message: Clone + 'a>(
    label: &str,
    mark: Element<'a, Message, Theme>,
    danger: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let ink = if danger { color::danger() } else { color::text() };
    let face = container(
        row![
            mark,
            text(label.to_owned())
                .size(size::BODY_SMALL)
                .font(font::UI_MEDIUM)
                .color(ink),
        ]
        .spacing(menu::MARK_GAP)
        .align_y(Alignment::Center),
    )
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .padding([0.0, menu::ROW_X]);
    button(face)
        .width(Length::Fill)
        .height(Length::Fixed(menu::ROW_H))
        .padding(0)
        .style(move |_t: &Theme, status: button::Status| {
            let (hover, press) = if danger {
                (color::danger_fill(), color::danger())
            } else {
                (color::lift(), color::lift_strong())
            };
            button::Style {
                background: Some(iced::Background::Color(match status {
                    button::Status::Hovered => hover,
                    button::Status::Pressed => press,
                    _ => Color::TRANSPARENT,
                })),
                text_color: color::text(),
                border: iced::border::rounded(menu::RADIUS_ROW),
                ..button::Style::default()
            }
        })
        .on_press(on_press)
        .into()
}

/// The square that leads a menu row: a tick box, filled when `on`, a hairline
/// frame when not, in a `menu::MARK` slot so labels stay on one gridline.
///
/// A widget because "is this the current sort" is a state the menu must show
/// without spending the accent: it is the ink at full strength, not gold.
pub fn desk_menu_tick<'a, Message: 'a>(on: bool) -> Element<'a, Message, Theme> {
    use crate::tokens::desktop;
    let slot = Length::Fixed(menu::MARK);
    let tick = container(Space::new())
        .width(Length::Fixed(desktop::TICK))
        .height(Length::Fixed(desktop::TICK))
        .style(move |_t: &Theme| container::Style {
            background: on.then(|| iced::Background::Color(color::text())),
            border: iced::Border {
                color: if on { color::text() } else { color::border_strong() },
                width: space::HAIRLINE,
                radius: menu::RADIUS_TICK.into(),
            },
            ..container::Style::default()
        });
    container(tick)
        .width(slot)
        .height(slot)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// A small mono caption inside a menu ("SORT BY"): the heading of a run of
/// rows, `desktop::MENU_HEADING_H` tall so the menu's height can be summed
/// before layout.
pub fn desk_menu_heading<'a, Message: 'a>(label: &str) -> Element<'a, Message, Theme> {
    use crate::tokens::desktop;
    container(
        text(label.to_uppercase())
            .size(size::MICRO)
            .font(font::DATA)
            .color(color::text_tertiary()),
    )
    .height(Length::Fixed(desktop::MENU_HEADING_H))
    .align_y(Alignment::Center)
    .padding([0.0, menu::ROW_X])
    .into()
}

// ------------------------------------------------------ bar preview parts

/// An icon as it was found: a themed SVG, pixels, or nothing.
///
/// What a caller's icon lookup hands [`art_mark`]. The lookup is the
/// caller's (it does filesystem work, so it runs off the view); the drawing
/// of each outcome is this crate's, so a status icon in a settings pane and
/// the same icon on the bar can never fall back two different ways.
#[derive(Debug, Clone)]
pub enum Art {
    /// Recoloured to the ink, as [`glyph`] does.
    Svg(std::path::PathBuf),
    /// Drawn as given, at the ink's alpha: pixels already silhouetted by the
    /// caller, or a raster this process cannot recolour.
    Image(iced::widget::image::Handle),
    /// One of the drawn system icons ([`crate::icons`]): no file, no lookup.
    Drawn(crate::icons::Icon),
    /// Nothing found: [`mark`]'s placeholder, never a hole.
    None,
}

/// [`mark`] for an [`Art`]: the SVG in `tint`, the pixels at `tint`'s alpha,
/// or the placeholder.
///
/// A widget for [`mark`]'s reason — every icon may be missing and every
/// fallback must be the same shape — widened to the pixmaps a tray item can
/// carry instead of a theme name.
pub fn art_mark<'a, Message: 'a>(art: &Art, side: f32, tint: Color) -> Element<'a, Message, Theme> {
    match art {
        Art::Svg(path) => glyph(path.clone(), side, tint),
        Art::Drawn(icon) => crate::icons::icon(*icon, side, tint),
        Art::Image(handle) => iced::widget::image(handle.clone())
            .width(Length::Fixed(side))
            .height(Length::Fixed(side))
            .opacity(tint.a)
            .into(),
        Art::None => mark(None, side, tint),
    }
}

/// One pager tile in a bar preview: a workspace (or desktop) number on the
/// bar cell's glass at the tile's squircle corner.
///
/// A widget because it is the bar's own pager tile drawn still, and the
/// settings preview must not link the bar to get it: the tile's material is
/// [`theme::bar_cell`], one step clearer when `lit` (the current one). The
/// number is never gold here — a preview's one yellow belongs to the pane.
pub fn pager_tile<'a, Message: 'a>(
    index: usize,
    width: f32,
    height: f32,
    lit: bool,
) -> Element<'a, Message, Theme> {
    use crate::tokens::bar;
    let ink = if lit {
        color::text_secondary()
    } else {
        color::text_tertiary()
    };
    container(
        text(index.to_string())
            .size(size::MICRO)
            .font(if lit { font::DATA_MEDIUM } else { font::DATA })
            .color(ink),
    )
    .center_x(Length::Fixed(width))
    .center_y(Length::Fixed(height))
    .style(move |t: &Theme| {
        let cell = theme::bar_cell(lit)(t, button::Status::Active);
        container::Style {
            background: cell.background,
            border: iced::Border {
                radius: bar::RADIUS_TILE.into(),
                ..cell.border
            },
            ..container::Style::default()
        }
    })
    .into()
}

/// A widget waiting on a shelf: its live cell on a strip of bar ground,
/// with its name under it. Hovered, the strip lifts; `lit` (the one being
/// added by keyboard, or just landed back) draws it a step clearer with a
/// crisp rim, never gold.
///
/// A widget and not a styled container because a shelf tile is a picture of
/// the thing itself — the bar's cell at 1:1 on the bar's own ground — and a
/// shelf that drew its tiles any other way would be a list of names again.
/// `cell` is the caller's drawing of the widget (the same one the bar
/// preview uses), so what is picked up is exactly what lands.
pub fn shelf_tile<'a, Message: Clone + 'a>(
    cell: impl Into<Element<'a, Message, Theme>>,
    label: &str,
    lit: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    use crate::tokens::bar;
    let ground = container(cell)
        .padding([0.0, canvas::SHELF_PAD])
        .height(Length::Fixed(bar::PILL_H))
        .align_y(Alignment::Center)
        .style(theme::bar_ground(bar::RADIUS_SHEET, false));
    let name = text(label.to_owned())
        .font(font::UI)
        .size(size::MICRO)
        .wrapping(text::Wrapping::None);
    button(
        column![ground, name]
            .spacing(space::LINE_GAP)
            .align_x(Alignment::Center),
    )
    .padding(canvas::SHELF_PAD)
    .on_press(on_press)
    .style(move |_t: &Theme, status: button::Status| {
        let (fill, rim) = match (lit, status) {
            (_, button::Status::Pressed) => (color::lift(), color::highlight_rim()),
            (true, button::Status::Hovered) => (color::lift(), color::highlight_rim()),
            (true, _) => (color::lift_soft(), color::highlight_rim()),
            (false, button::Status::Hovered) => (color::lift_soft(), color::border()),
            (false, _) => (Color::TRANSPARENT, Color::TRANSPARENT),
        };
        button::Style {
            background: Some(iced::Background::Color(fill)),
            text_color: color::text_secondary(),
            border: iced::Border {
                color: rim,
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// A short-lived note floating over the bottom of a pane: what just
/// happened, and the one thing that takes it back.
///
/// A widget because it floats over whatever is under it — a list, a
/// picture, a field — and has to stay legible over all of it, on the menu
/// ground with a crisp rim; and because "Moved Clock · Undo" must look the
/// same wherever a pane offers an undo. Never yellow: the action is a pill.
pub fn toast<'a, Message: Clone + 'a>(
    note: &str,
    action: Option<(&str, Message)>,
    dismiss: Message,
) -> Element<'a, Message, Theme> {
    let mut r = Row::new()
        .push(
            text(note.to_owned())
                .font(font::UI)
                .size(size::BODY_SMALL)
                .color(color::text()),
        )
        .spacing(space::CONTROL_GAP)
        .align_y(Alignment::Center);
    if let Some((label, m)) = action {
        r = r.push(pill(label, false, m));
    }
    r = r.push(pill("Dismiss", false, dismiss));
    container(r)
        .padding([space::CHIP_Y, space::CARD])
        .max_width(canvas::TOAST_MAX_W)
        .style(|_t: &Theme| container::Style {
            background: Some(iced::Background::Color(color::menu_ground())),
            border: iced::Border {
                color: color::highlight_rim(),
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A [`chip`] that is also a picture: the object's own icon before its
/// name. For a canvas of things that have icons (tray apps), where a name
/// alone is not what the owner recognises on the bar.
///
/// A widget for [`chip`]'s reason, with the icon placed in the chip's own
/// padding so a lane of icon chips and a lane of plain ones share a height.
pub fn icon_chip<'a, Message: Clone + 'a>(
    icon: impl Into<Element<'a, Message, Theme>>,
    label: &str,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message, Theme> {
    let r = row![
        icon.into(),
        text(label.to_string()).font(font::DATA_MEDIUM).size(size::MONO)
    ]
    .spacing(space::CHIP_ORDINAL_GAP)
    .align_y(Alignment::Center);
    button(r)
        .padding([space::CHIP_Y, space::CHIP_X])
        .on_press(on_press)
        .style(theme::chip(selected))
        .into()
}

#[cfg(test)]
mod tests {
    /// A sheet held in a surface-sized canvas sits at the top of it on a top
    /// bar and at the bottom on a bottom bar, whatever height it is drawn at.
    #[test]
    fn a_held_sheet_hangs_from_its_own_edge() {
        assert_eq!(held_offset(SheetEdge::Top, 300.0, 120.0), 0.0);
        assert_eq!(held_offset(SheetEdge::Bottom, 300.0, 120.0), 180.0);
        assert_eq!(held_offset(SheetEdge::Bottom, 300.0, 300.0), 0.0);
        assert_eq!(held_offset(SheetEdge::Bottom, 100.0, 120.0), 0.0);
    }

    use super::*;

    /// The outline's vertices (each segment's end point), in path order.
    fn vertices(shape: SheetShape, w: f32, h: f32) -> Vec<(f32, f32)> {
        sheet_outline(shape, w, h)
            .raw()
            .iter()
            .map(|ev| {
                let p = ev.to();
                (p.x, p.y)
            })
            .collect()
    }

    fn at(pts: &[(f32, f32)], x: f32, y: f32) -> bool {
        pts.iter()
            .any(|&(px, py)| (px - x).abs() < 0.01 && (py - y).abs() < 0.01)
    }

    #[test]
    fn a_panel_flush_with_the_pill_end_has_no_notch_at_the_pill_corner() {
        let (w, h, pill_h, r) = (400.0, 120.0, 40.0, 12.0);
        let shape = SheetShape {
            pill_h,
            panel_x: 300.0,
            panel_w: 100.0,
            radius: r,
            fillet: r,
            edge: SheetEdge::Top,
        };
        let pts = vertices(shape, w, h);
        // The pill's corner would double back to (w, pill_h); the straight
        // edge runs from the pill's radius down to the panel's corner.
        assert!(!at(&pts, w, pill_h), "notch at the pill corner: {pts:?}");
        assert!(at(&pts, w, pill_h - r), "missing the pill's straight edge");
        assert!(at(&pts, w, h - r), "missing the panel's corner");
    }

    #[test]
    fn a_panel_short_of_the_pill_end_keeps_the_pill_corner_arc() {
        let (w, h, pill_h, r) = (400.0, 120.0, 40.0, 12.0);
        let shape = SheetShape {
            pill_h,
            panel_x: 200.0,
            panel_w: 100.0,
            radius: r,
            fillet: r,
            edge: SheetEdge::Top,
        };
        let pts = vertices(shape, w, h);
        // The arc ends on the pill's bottom edge, short of the bar's end.
        assert!(at(&pts, w - r, pill_h), "pill corner arc lost: {pts:?}");
    }

    /// A name that fits keeps its row; the cap of 14 characters is gone.
    #[test]
    fn a_name_that_fits_is_one_row() {
        let f = Fit::choice("HCPS Device Printer", Trail::Mark);
        assert_eq!(f.lines(), 1);
        assert_eq!(f.text(), "HCPS Device Printer");
        assert_eq!(f.row_h(), drawer::ROW_H);
    }

    /// A long name wraps to a second line, and the row grows by that line so
    /// the sheet's height sum and the drawn row agree.
    #[test]
    fn a_long_name_wraps_and_the_row_grows() {
        let f = Fit::choice("Eclipse Headquarters Guest Network", Trail::Mark);
        assert_eq!(f.lines(), 2);
        assert_eq!(f.text(), "Eclipse Headquarters Guest Network");
        assert_eq!(f.row_h(), drawer::ROW_H + size::BODY_SMALL * LINE_EM);
        let hero = Fit::current("Eclipse Headquarters Guest Network", Some("Disconnect"));
        assert_eq!(hero.lines(), 2);
        assert_eq!(hero.current_h(), drawer::CURRENT_H + size::BODY * LINE_EM);
    }

    /// Past two lines the name is elided, and never takes a third.
    #[test]
    fn a_name_past_two_lines_is_elided() {
        let name = "word ".repeat(40);
        let f = Fit::choice(&name, Trail::None);
        assert_eq!(f.lines(), DRAWER_NAME_LINES);
        assert!(f.text().ends_with('\u{2026}'));
        assert!(f.text().chars().count() < name.chars().count());
    }

    /// An unbroken string has no word boundary to wrap at; it breaks on the
    /// glyph instead of overflowing, and is elided past the cap.
    #[test]
    fn an_unbroken_name_breaks_on_the_glyph() {
        let (t, n) = wrap(&"x".repeat(30), 20, 2);
        assert_eq!((t.as_str(), n), ("x".repeat(30).as_str(), 2));
        let (t, n) = wrap(&"x".repeat(100), 20, 2);
        assert_eq!(n, 2);
        assert!(t.ends_with('\u{2026}') && t.chars().count() <= 40);
    }

    /// A trailing cell takes room from the name, not from the row.
    #[test]
    fn a_trailing_cell_narrows_the_name() {
        let name = "A reasonably long network name here";
        let bare = Fit::choice(name, Trail::None);
        let pending = Fit::choice(name, Trail::Pending(11));
        assert!(pending.lines() >= bare.lines());
    }

    #[test]
    fn the_sheet_tints_only_where_the_compositor_does_not_glass_it() {
        // Light glass with blur: the joined panes are the sheet, no frost under them.
        assert!(!sheet_fill_needed(true, true, true));
        // Dark keeps the bar's tint, as the closed bar does.
        assert!(sheet_fill_needed(false, true, true));
        // No glass panes (the compositor draws none): the sheet paints itself.
        assert!(sheet_fill_needed(true, false, true));
        assert!(sheet_fill_needed(false, false, true));
        // Blur off paints the darker fallback ground.
        assert!(sheet_fill_needed(true, true, false));
    }

    fn fill_of(st: &button::Style) -> Color {
        match st.background {
            Some(iced::Background::Color(c)) => c,
            _ => Color::TRANSPARENT,
        }
    }

    #[test]
    fn a_window_card_is_the_drawers_glass_lozenge_and_brightens_under_the_pointer() {
        use button::Status::{Active, Hovered, Pressed};
        let rest = card_ground(false, false, false, false, Active);
        assert_eq!(fill_of(&rest), color::cell(), "the power drawer's own rest glass");
        assert_eq!(rest.border.color, color::cell_rim());
        let hover = card_ground(false, false, false, false, Hovered);
        assert_eq!(fill_of(&hover), color::cell_hover());
        assert_eq!(hover.border.color, color::cell_rim_hover());
        assert_eq!(
            fill_of(&card_ground(false, false, false, false, Pressed)),
            color::cell_press()
        );
        // The app's `hot` is the same fact as the pointer: the ground agrees with the cross.
        assert_eq!(
            fill_of(&card_ground(false, false, false, true, Active)),
            color::cell_hover()
        );
    }

    #[test]
    fn the_focused_and_selected_cards_are_told_apart_and_neither_is_gold() {
        use button::Status::Active;
        let focused = card_ground(false, true, false, false, Active);
        assert_eq!(fill_of(&focused), color::cell_focus(), "a quiet resting lift");
        let selected = card_ground(true, false, false, false, Active);
        assert_eq!(fill_of(&selected), color::cell_focus_hover());
        assert_ne!(
            fill_of(&selected),
            fill_of(&focused),
            "the keyboard's card reads above the focused one"
        );
        assert_ne!(selected.border.color, color::accent_border());
        assert_ne!(focused.border.color, color::accent_border());
    }

    #[test]
    fn a_minimized_card_is_a_ghost_and_each_state_has_its_own_mark() {
        use button::Status::Active;
        let away = card_ground(false, false, true, false, Active);
        assert_eq!(fill_of(&away), Color::TRANSPARENT);
        assert_eq!(away.border.color, color::cell_rim_away());
        let marks: Vec<_> = [
            WindowState::Attention,
            WindowState::Playing,
            WindowState::Minimized,
        ]
        .into_iter()
        .map(|s| window_state_icon(s).expect("a mark").0)
        .collect();
        assert_eq!(marks.len(), 3);
        assert!(marks[0] != marks[1] && marks[1] != marks[2] && marks[0] != marks[2]);
        assert!(
            window_state_icon(WindowState::Focused).is_none(),
            "focus is the title's"
        );
    }

    #[test]
    fn a_cards_height_is_its_padding_header_and_slot() {
        let h = window_card_height(100.0);
        assert_eq!(
            h,
            2.0 * group_list::CARD_PAD + group_list::HEADER_H + group_list::HEADER_GAP + 100.0
        );
    }
}
