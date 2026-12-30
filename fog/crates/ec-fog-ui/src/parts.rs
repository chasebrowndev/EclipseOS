// SPDX-License-Identifier: AGPL-3.0-only

//! Small parts every region of the window draws the same way: the icon
//! stand-ins, the hover wash on anything clickable, the drop target's
//! ground and the drag ghost. Kept here, not inlined at each call site in
//! `view.rs`, because each is a contract across regions: a crumb that
//! answered the pointer differently from a column label, or a place that
//! took a drop differently from a folder row, would not read as the same
//! kind of thing.

use ec_ui::icons::{self, Icon};
use iced::widget::{button, container, mouse_area, row, Space};
use iced::{alignment, Background, Border, Color, Element, Length, Padding};

use crate::app::Message;
use crate::theme::{color, look, size};

/// What an icon stand-in stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// A folder row: a landscape rect in the warm neutral.
    Folder,
    /// Any other row: a portrait outline.
    File,
    /// A sidebar place: a small square.
    Place,
}

/// A small rounded rect where an icon would be (STYLE.md: "small rounded
/// rects stand in for icons", "no hand-drawn SVG icons"). A part because
/// the list, the sidebar and the ghost must agree on it: an icon theme
/// (FOG §Visual design, "Icons") replaces it in one place.
pub fn glyph<'a>(g: Glyph) -> Element<'a, Message> {
    let (w, h, fill, edge) = match g {
        Glyph::Folder => (
            size::GLYPH_LONG,
            size::GLYPH_SHORT,
            color::glyph_folder(),
            Color::TRANSPARENT,
        ),
        Glyph::File => (
            size::GLYPH_SHORT,
            size::GLYPH_LONG,
            color::glyph_file(),
            color::glyph_edge(),
        ),
        Glyph::Place => (
            size::PLACE_GLYPH,
            size::PLACE_GLYPH,
            color::glyph_file(),
            color::glyph_edge(),
        ),
    };
    container(Space::new().width(w).height(h))
        .style(move |_| container::Style {
            background: Some(Background::Color(fill)),
            border: Border {
                color: edge,
                width: if edge.a > 0.0 { size::HAIRLINE } else { 0.0 },
                radius: size::GLYPH_R.into(),
            },
            ..Default::default()
        })
        .into()
}

/// Something clickable that is not a row: a crumb, a column label, a tray
/// or trash-bar action, a sheet's button. At rest it is its content; under
/// the pointer it takes the hover wash (the `hover` token), pressed a
/// step more. Never gold: the pointer is not state.
///
/// A part because iced's `button` brings its own filled look, and the
/// wash, its radius and its padding have to match the rows' own.
pub fn hover<'a>(
    content: impl Into<Element<'a, Message>>,
    on_press: Message,
    pad: impl Into<Padding>,
) -> button::Button<'a, Message> {
    let r = look().chip_radius;
    button(content)
        .padding(pad)
        .on_press(on_press)
        .style(move |_, status| {
            let fill = match status {
                button::Status::Hovered => color::hover(),
                button::Status::Pressed => color::mark(),
                _ => Color::TRANSPARENT,
            };
            button::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    radius: r.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
}

/// A drop target with the drag over it: a lifted fill with a secondary
/// white hairline (`ec-ui`'s `drop_well` when hot, Settings' taskbar
/// pane). Targets at rest draw as they are. Never yellow: a target is a
/// place, not the pane's live value.
pub fn drop_well() -> container::Style {
    container::Style {
        background: Some(Background::Color(color::mark())),
        border: Border {
            color: color::text_secondary(),
            width: size::HAIRLINE,
            radius: look().chip_radius.into(),
        },
        ..Default::default()
    }
}

/// The thing in hand: its glyph and what it is, on the opaque menu ground
/// with its hairline (`ec_ui::theme::menu_surface`), so it stays legible over
/// rows, places or the desktop showing through.
pub fn ghost<'a>(g: Glyph, what: String) -> Element<'a, Message> {
    let r = look().chip_radius;
    container(
        row![
            glyph(g),
            iced::widget::text(what)
                .size(size::TEXT)
                .color(color::text())
                .wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(size::GLYPH_GAP)
        .align_y(alignment::Vertical::Center),
    )
    .padding([0.0, size::PAD_X])
    .height(size::GHOST_H)
    .max_width(size::GHOST_MAX_W)
    .clip(true)
    .align_y(alignment::Vertical::Center)
    .style(ec_ui::theme::menu_surface(r))
    .width(Length::Shrink)
    .into()
}

/// Where a toolbar button's pointer is: at rest, under it, or held down on
/// it. Pressed is a step past hover; never gold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wash {
    Rest,
    Hover,
    Press,
}

/// The messages a toolbar button sends. Each is optional in the sense that
/// a disabled button takes none of them: see [`tool`].
#[derive(Debug, Clone)]
pub struct Pointer {
    pub enter: Message,
    pub exit: Message,
    pub down: Message,
    pub up: Message,
    pub right: Message,
}

/// A toolbar button: an icon in a `side` px square cell. It is a part, not a
/// styled `button`, because it reports press, release, right-press and the
/// pointer's travel: a click runs on release, a hold opens the list while
/// still down, and the hover wash has to follow the pointer.
///
/// Disabled (`pointer` is `None`): the icon is drawn tertiary and the cell
/// takes no wash, so it reads as off, not as a control that does nothing.
pub fn tool<'a>(
    icon: Icon,
    side: f32,
    enabled: bool,
    wash: Wash,
    pointer: Option<Pointer>,
) -> Element<'a, Message> {
    let r = look().inset_radius;
    let ink = if enabled {
        color::text()
    } else {
        color::text_tertiary()
    };
    let cell = container(icons::icon(icon, size::TOOL_ICON, ink))
        .width(side)
        .height(side)
        .center(side)
        .style(move |_| {
            let fill = match (enabled, wash) {
                (false, _) | (_, Wash::Rest) => Color::TRANSPARENT,
                (_, Wash::Hover) => color::hover(),
                (_, Wash::Press) => color::mark(),
            };
            container::Style {
                background: Some(Background::Color(fill)),
                border: Border {
                    radius: r.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        });
    match pointer {
        Some(p) => mouse_area(cell)
            .interaction(iced::mouse::Interaction::Pointer)
            .on_enter(p.enter)
            .on_exit(p.exit)
            .on_press(p.down)
            .on_release(p.up)
            .on_right_press(p.right)
            .into(),
        None => cell.into(),
    }
}
