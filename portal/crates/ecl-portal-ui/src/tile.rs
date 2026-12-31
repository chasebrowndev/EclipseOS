// SPDX-License-Identifier: AGPL-3.0-only
//! The selectable tile: a thumbnail well over its name.
//!
//! A widget and not a styled container for the reason `ec_ui`'s `chip` is: it
//! is an object you pick, with three looks that must not drift between the
//! source chooser and the screenshot-mode cards (rest, keyboard cursor,
//! selected), and its well takes an optional image handle so the daemon's
//! frames can replace the placeholder without any view changing. It lives in
//! this crate only because the portal is its sole user; it is built entirely
//! from `ec_ui` tokens and styles, and moves to `ec_ui::widget` if a second
//! crate wants it.
//!
//! Each tile is a compositor glass cell that eases on hover and press.
//! Glassy, not glowy: selected is a brighter fill and a crisp rim, and the
//! pane's one yellow lands on the name. No halo, no gradient.

use iced::widget::image::Handle;
use std::time::Duration;

use iced::widget::{button, column, container, image, row, text, Space};
use iced::{Alignment, Background, Border, Element, Length, Theme};

use ec_ui::theme::{self, CellTone};
use ec_ui::tokens::{color, font, radius, size, space};
use ec_ui::widget::EasedCell;

use crate::metrics;

/// What the placeholder in an empty well draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Screen,
    Window,
    /// A region within a screen.
    Area,
}

pub struct TileSpec {
    pub glyph: Glyph,
    pub title: String,
    /// Second caption line: a window's app id.
    pub caption: Option<String>,
    /// Mono line under the placeholder glyph (the resolution). Ignored once
    /// a thumbnail is present.
    pub well_note: Option<String>,
    /// Width over height of the thing the tile stands for (an output's
    /// resolution), so the placeholder screen is drawn in its proportions.
    pub aspect: Option<f32>,
    pub thumb: Option<Handle>,
    pub well_h: f32,
    /// Picked, or the one Enter takes.
    pub selected: bool,
    /// Mark the selection with a dot besides the colour (several may be).
    pub dot: bool,
}

/// A rounded outline of `w` x `h` with `inner` laid inside it.
fn outline<'a, M: 'a>(
    w: f32,
    h: f32,
    ink: iced::Color,
    inner: Element<'a, M, Theme>,
) -> Element<'a, M, Theme> {
    container(inner)
        .width(Length::Fixed(w))
        .height(Length::Fixed(h))
        .style(move |_t: &Theme| container::Style {
            border: Border {
                color: ink,
                width: metrics::GLYPH_STROKE,
                radius: radius::BADGE.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A faint body line inside the window glyph, `frac` of the row wide.
fn line<'a, M: 'a>(ink: iced::Color, frac: f32) -> Element<'a, M, Theme> {
    container(Space::new())
        .width(Length::FillPortion((frac * 10.0) as u16))
        .height(Length::Fixed(metrics::GLYPH_LINE_H))
        .style(move |_t: &Theme| container::Style {
            background: Some(Background::Color(iced::Color {
                a: ink.a * 0.6,
                ..ink
            })),
            border: iced::border::rounded(radius::PILL),
            ..container::Style::default()
        })
        .into()
}

fn bar<'a, M: 'a>(ink: iced::Color) -> Element<'a, M, Theme> {
    container(Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(metrics::GLYPH_BAR_H))
        .style(move |_t: &Theme| container::Style {
            background: Some(Background::Color(ink)),
            ..container::Style::default()
        })
        .into()
}

/// The placeholder glyph for a kind of source: no hand-drawn art, only
/// rounded rects, as the style spec asks.
pub fn glyph<'a, M: 'a>(
    kind: Glyph,
    ink: iced::Color,
    aspect: Option<f32>,
    k: f32,
) -> Element<'a, M, Theme> {
    match kind {
        Glyph::Screen => {
            // Drawn in the output's own proportions, so a wide panel and a
            // 16:10 one are told apart before the caption is read.
            let a = aspect
                .filter(|a| a.is_finite() && *a > 0.0)
                .unwrap_or(metrics::GLYPH_ASPECT)
                .clamp(metrics::GLYPH_ASPECT_MIN, metrics::GLYPH_ASPECT_MAX);
            outline(
                metrics::GLYPH_SCREEN_H * k * a,
                metrics::GLYPH_SCREEN_H * k,
                ink,
                Space::new().into(),
            )
        }
        Glyph::Window => outline(
            metrics::GLYPH_WINDOW_W * k,
            metrics::GLYPH_WINDOW_H * k,
            ink,
            column![
                bar(ink),
                container(
                    column![line(ink, 1.0), line(ink, 0.6), line(ink, 0.8)]
                        .spacing(metrics::GLYPH_LINE_GAP)
                )
                .padding(metrics::GLYPH_INSET),
            ]
            .into(),
        ),
        Glyph::Area => outline(
            metrics::GLYPH_SCREEN_H * k * metrics::GLYPH_ASPECT,
            metrics::GLYPH_SCREEN_H * k,
            ink,
            container(outline(
                metrics::GLYPH_SCREEN_H * k * metrics::GLYPH_ASPECT * metrics::GLYPH_REGION,
                metrics::GLYPH_SCREEN_H * k * metrics::GLYPH_REGION,
                ink,
                Space::new().into(),
            ))
            .padding(metrics::GLYPH_INSET)
            .into(),
        ),
    }
}

/// One tile. Pressing it sends `on_press`; hover lifts the fill and rim.
pub fn source_tile<'a, M: Clone + 'a>(
    spec: TileSpec,
    on_press: M,
    ease: Duration,
) -> Element<'a, M, Theme> {
    let TileSpec {
        glyph: kind,
        title,
        caption,
        well_note,
        aspect,
        thumb,
        well_h,
        selected,
        dot,
    } = spec;

    // The placeholder grows with its well, so a tall well is not a small icon in a big box.
    let k = (well_h / metrics::THUMB_H).clamp(0.9, 1.6);
    let ink = if selected {
        color::text_secondary()
    } else {
        color::text_tertiary()
    };

    let inside: Element<'a, M, Theme> = match thumb {
        Some(handle) => image(handle)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(iced::ContentFit::Cover)
            .into(),
        None => {
            let mut col = column![glyph(kind, ink, aspect, k)]
                .spacing(space::KEY_GAP)
                .align_x(Alignment::Center);
            if let Some(note) = well_note {
                col = col.push(
                    text(note)
                        .font(font::DATA)
                        .size(size::MICRO)
                        .style(theme::text_tertiary),
                );
            }
            container(col)
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into()
        }
    };

    let well = container(inside)
        .width(Length::Fill)
        .height(Length::Fixed(well_h))
        .clip(true)
        .style(|_t: &Theme| container::Style {
            background: Some(Background::Color(color::lift_soft())),
            border: Border {
                color: color::hairline(),
                width: space::HAIRLINE,
                radius: radius::CHIP.into(),
            },
            ..container::Style::default()
        });

    let mut heading = row![text(title)
        .font(font::UI_MEDIUM)
        .size(size::BODY_SMALL)
        .color(if selected {
            color::accent_text()
        } else {
            color::text()
        })
        .wrapping(text::Wrapping::None)]
    .spacing(space::KEY_GAP)
    .align_y(Alignment::Center);
    if dot && selected {
        heading = heading.push(
            container(Space::new())
                .width(Length::Fixed(metrics::DOT))
                .height(Length::Fixed(metrics::DOT))
                .style(|_t: &Theme| container::Style {
                    background: Some(Background::Color(color::text())),
                    border: iced::border::rounded(radius::PILL),
                    ..container::Style::default()
                }),
        );
    }

    let mut name = column![heading]
        .spacing(space::LINE_GAP)
        .align_x(Alignment::Center);
    if let Some(caption) = caption {
        name = name.push(
            text(caption)
                .font(font::DATA)
                .size(size::MICRO)
                .style(theme::text_tertiary)
                .wrapping(text::Wrapping::None),
        );
    }
    let body = column![well, name]
        .spacing(metrics::TILE_GAP)
        .width(Length::Fill)
        .align_x(Alignment::Center);

    let tone = if selected {
        CellTone::Focused
    } else {
        CellTone::Plain
    };
    EasedCell::new(
        body,
        move |t: &Theme, status: button::Status| {
            let mut s = if selected {
                theme::inset_cell_default(true)(t, status)
            } else {
                theme::glass_cell(CellTone::Plain, radius::INSET)(t, status)
            };
            s.border.radius = radius::INSET.into();
            s.text_color = color::text();
            s
        },
        tone,
        radius::INSET,
    )
    .padding(metrics::TILE_PAD)
    .width(Length::Fill)
    .on_press(on_press)
    .keep_rim(selected)
    .ease(ease)
    .into()
}
