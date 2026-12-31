// SPDX-License-Identifier: AGPL-3.0-only
//! The Wallpaper page's blocks (`wallpaper.rs` says what they change).
//!
//! Hero: the displays as a canvas at their real place and size, each tile
//! saying whether it has its own picture; "All displays" sits above it, and a
//! display that is off or unplugged is a chip beneath. Beneath the hero is
//! one card for the target picked: "All displays" (the global picture, sizing
//! and colour) or one display's own. With exactly one connected display the
//! global card is that display's.
//!
//! Accent ledger: the one live yellow is the picked display's "Own picture"
//! state, which is the page's answer to "does this display differ?". The
//! choices are white (`pick_pill`), and the canvas tiles are clearer glass.

use iced::alignment::{Horizontal, Vertical};
use iced::widget::image::Handle;
use iced::widget::{column, container, image, row, text, Column, Row, Space};
use iced::{Alignment, Color, ContentFit, Element, Length, Theme};

use ec_abyss_config::schema::WALLPAPER_MODES;
use ec_ui::theme;
use ec_ui::tokens::{canvas, color, font, icon as tokens_icon, radius, size, space, thumb};
use ec_ui::widget::arrangement_geometry::Rect;
use ec_ui::widget::{
    arrangement, arrangement_tile, color_picker, elide, fold, glass_inset, glass_panel as panel, hairline,
    micro_label, pick_pill, pill_group, row_caption, swatch_button, value as mono, Tile,
};

use super::{
    effective_path, file_name, output_of, scale_warning, Face, Msg, Pane, ALL, COLOR, DEFAULT_MODE, MODE,
};
use crate::app::{App, Message};
use crate::output::Output;

/// Connector names read in full up to this many characters, then elided.
const NAME_CHARS: usize = 16;
/// A glyph of the tile's mono name is about this wide, as a fraction of its size.
const MONO_ADVANCE: f32 = 0.62;
/// The longest a file name shows before it is cut.
const FILE_CHARS: usize = 30;

/// `2 displays` and `1 with its own picture`, for the header chip.
pub fn status(app: &App) -> (String, String) {
    // Connected displays only: an unplugged override is counted in the measure.
    let shown = app.wall.listed.iter().filter(|l| l.connected).count();
    let state = match shown {
        0 => "no displays".to_owned(),
        1 => "1 display".to_owned(),
        n => format!("{n} displays"),
    };
    let own = app.wall.entries.len();
    let measure = match own {
        0 => "one picture for all".to_owned(),
        1 => "1 with its own picture".to_owned(),
        n => format!("{n} with their own pictures"),
    };
    (state, measure)
}

fn msg(m: Msg) -> Message {
    Message::Wall(m)
}

fn caption<'a>(s: impl Into<String>) -> Element<'a, Message, Theme> {
    text(s.into())
        .font(font::UI)
        .size(size::BODY_SMALL)
        .style(theme::text_tertiary)
        .into()
}

/// How many characters of a connector name fit on its canvas tile, from the
/// tile's real size: the window's width, less the rail and the page's insets,
/// is the canvas; the canvas fits the layout the way the arrangement widget
/// does (`fit_layout`); the tile's name gets what its padding, ordinal, icon
/// and gaps leave. An estimate, taken a little short so a glyph is never cut;
/// the tile clips without wrapping, so a name over budget gets an ellipsis.
/// With no width yet (the first frame), a generous 16.
fn name_budget(app: &App, rects: &[Rect], rect: Rect) -> usize {
    let win = app.win_w.get();
    if win <= 0.0 {
        return 16;
    }
    let narrow = win < ec_ui::tokens::art::NARROW_W;
    let rail = if narrow {
        0.0
    } else if win < ec_ui::tokens::breakpoint::COMPACT {
        space::SIDEBAR_W_COMPACT
    } else {
        space::SIDEBAR_W
    };
    // The content column's insets (compact below the compact breakpoint), then
    // the card's padding, each side.
    let pane_x = if win < ec_ui::tokens::breakpoint::COMPACT {
        space::PANE_X_COMPACT
    } else {
        space::PANE_X
    };
    let canvas_w = win - rail - 2.0 * (pane_x + space::CARD);
    let vp = ec_ui::widget::arrangement_geometry::fit_layout(
        rects,
        f64::from(canvas_w.max(1.0)),
        f64::from(canvas::ARRANGE_H),
        f64::from(canvas::ARRANGE_PAD),
        canvas::ARRANGE_SLACK,
    );
    let tile_w = (rect.w as f64 * vp.scale) as f32;
    let used = 2.0 * canvas::ARRANGE_TILE_PAD
        + size::MICRO * MONO_ADVANCE
        + tokens_icon::OUTPUT_TILE
        + 2.0 * space::CHIP_ORDINAL_GAP
        + size::MONO * MONO_ADVANCE;
    (((tile_w - used) / (size::MONO * MONO_ADVANCE)).floor().max(1.0)) as usize
}

/// The hero: the canvas, its "All displays" choice, and the chips.
pub fn hero(app: &App) -> Element<'_, Message, Theme> {
    let pane = &app.wall;
    // The target the card is about; with one display the global card is its.
    let sel = pane.card_target();
    let only = pane.single();

    // Only an output that is on has a place on the canvas; the rest are chips.
    let placed: Vec<(&Output, Rect)> = app
        .outputs
        .iter()
        .filter_map(|o| o.rect().map(|r| (o, r)))
        .collect();
    let rects: Vec<Rect> = placed.iter().map(|(_, r)| *r).collect();
    let names: Vec<String> = placed.iter().map(|(o, _)| o.name.clone()).collect();
    let tiles: Vec<Tile<'_, Message>> = placed
        .iter()
        .enumerate()
        .map(|(i, (o, rect))| Tile {
            id: i as u64,
            rect: *rect,
            content: arrangement_tile(
                i + 1,
                &elide(&o.name, name_budget(app, &rects, *rect)),
                &reading(app, &o.name),
                sel == Some(o.name.as_str()) || (sel.is_none() && only == Some(o.name.as_str())),
                true,
            ),
        })
        .collect();

    // With one display there is nothing to choose between: no "All displays".
    let mut head = row![micro_label("displays"), Space::new().width(Length::Fill)]
        .spacing(space::CONTROL_GAP)
        .align_y(Alignment::Center);
    if only.is_none() {
        // The header chip already counts the overrides; the head only picks.
        head = head.push(pick_pill(
            "All displays",
            sel.is_none(),
            Some(msg(Msg::Select(None))),
        ));
    }

    let mut body = Column::new().spacing(space::ROW_Y).push(head);
    if tiles.is_empty() {
        body = body.push(caption(
            "No display is on. Pick one below to set its picture for when it is.",
        ));
    } else {
        body = body.push(glass_inset(
            arrangement(tiles).on_select(move |i| msg(Msg::Select(names.get(i as usize).cloned()))),
        ));
    }

    // Off and unplugged displays have no place on the canvas, but they keep
    // their pictures and can still be picked.
    // White pills, not the chip's gold: the one live yellow is "Own picture".
    let off: Vec<Element<'_, Message, Theme>> = pane
        .listed
        .iter()
        .filter(|l| !placed.iter().any(|(o, _)| o.name == l.name))
        .map(|l| {
            let why = if l.connected { "off" } else { "not connected" };
            let label = format!("{} \u{b7} {why}", elide(&l.name, NAME_CHARS));
            pick_pill(
                &label,
                sel == Some(l.name.as_str()),
                Some(msg(Msg::Select(Some(l.name.clone())))),
            )
        })
        .collect();
    if !off.is_empty() {
        body = body.push(pill_group(off));
    }

    panel(app.glass_radius, app.hairline_cards, body)
}

/// A tile's reading: whose picture it shows, and how it is sized.
fn reading(app: &App, name: &str) -> String {
    match app.wall.entry(name) {
        Some(e) => {
            let mode = e.mode.clone().unwrap_or_else(|| global_mode(app));
            format!("own \u{b7} {mode}")
        }
        None => "all displays".to_owned(),
    }
}

fn global_mode(app: &App) -> String {
    app.key(MODE)
        .and_then(|k| k.value.as_str())
        .unwrap_or(DEFAULT_MODE)
        .to_owned()
}

fn global_color(app: &App) -> Option<String> {
    app.key(COLOR)
        .and_then(|k| k.value.as_str().or_else(|| k.default.as_str()))
        .map(str::to_owned)
}

/// `[r, g, b, a]` as the colour it is.
fn iced_color(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], f32::from(c[3]) / 255.0)
}

/// The palette's ground, for a background the compositor reports as nothing.
fn ground() -> [u8; 4] {
    let c = color::base();
    let ch = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    [ch(c.r), ch(c.g), ch(c.b), 255]
}

/// `WxH`, and the orientation a rotated output reads as.
fn size_line(o: &Output) -> Option<String> {
    let (w, h) = o.logical_size()?;
    let turn = if h > w { "portrait" } else { "landscape" };
    Some(format!("{w}\u{d7}{h} \u{b7} {turn}"))
}

/// One label over its source, at the left of a settings row.
fn lead<'a>(label: &str, source: &str) -> Element<'a, Message, Theme> {
    column![
        text(label.to_owned())
            .font(font::UI)
            .size(size::BODY)
            .style(theme::text_secondary),
        caption(source.to_owned()),
    ]
    .spacing(space::LINE_GAP)
    .into()
}

/// A settings row: a label and its source at the left, the control at the right.
fn row_of<'a>(
    lead: Element<'a, Message, Theme>,
    value: Element<'a, Message, Theme>,
) -> Element<'a, Message, Theme> {
    container(fold(lead, value))
        .padding([space::ROW_Y, space::CARD])
        .width(Length::Fill)
        .into()
}

/// Which card is showing, and so where its writes go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// "All displays" with several connected: the global keys.
    All,
    /// One display's own override block.
    One,
    /// The only connected display: the global keys, and its override goes.
    Single,
}

/// The card for the picked target: its picture, sizing and background. `name`
/// is `None` for "All displays". Every write it makes is `Msg::*(key, ..)`,
/// where the key is [`ALL`] or the connector; `wallpaper::write` decides what
/// that means (the global keys, or one override block).
///
/// Accent ledger: the one live yellow is a display's "Own picture" state.
pub fn card<'a>(app: &'a App, name: Option<&'a str>) -> Element<'a, Message, Theme> {
    let pane: &Pane = &app.wall;
    let single = pane.single();
    let (kind, shown_name) = match (name, single) {
        (Some(n), _) => (Kind::One, Some(n)),
        (None, Some(n)) => (Kind::Single, Some(n)),
        (None, None) => (Kind::All, None),
    };
    let key = name.unwrap_or(ALL);
    let out = shown_name.and_then(|n| output_of(app, n));
    // The block that overrides the global keys on this card, if any.
    let own = shown_name.and_then(|n| pane.entry(n));
    let g = super::globals(app);
    let gmode = global_mode(app);
    let src = |has_own: bool| match (kind, has_own) {
        (Kind::All, _) => "all displays",
        (Kind::One, true) => "this display",
        (Kind::One, false) => "from all displays",
        (Kind::Single, true) => "its own setting",
        (Kind::Single, false) => "this display",
    };

    let title = match shown_name {
        Some(n) => micro_label(&elide(n, 24)),
        None => micro_label("All displays"),
    };
    let state: Element<'_, Message, Theme> = match (kind, own) {
        (Kind::One, Some(_)) => text("Own picture")
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .style(theme::text_accent)
            .into(),
        (Kind::One, None) => caption("Follows all displays"),
        (Kind::All, _) => caption("Default for every display"),
        (Kind::Single, _) => caption("Your only display"),
    };
    let mut head = row![title, Space::new().width(Length::Fill), state]
        .spacing(space::CONTROL_GAP)
        .align_y(Alignment::Center);
    if kind == Kind::One && own.is_some() {
        head = head.push(pick_pill(
            "Use the same as all displays",
            false,
            Some(msg(Msg::Clear(key.to_owned()))),
        ));
    }

    let status_line = match (kind, out) {
        (Kind::All, _) => "Shown on every display that has no picture of its own.".to_owned(),
        (_, Some(o)) => {
            let off = if o.enabled { "" } else { " \u{b7} off" };
            format!("{}{off}", size_line(o).unwrap_or_else(|| "not on".to_owned()))
        }
        (_, None) => "Not connected. Its picture waits for the display.".to_owned(),
    };

    // The picture the card shows, and the warning when it is small.
    let picture = match shown_name {
        Some(n) => effective_path(app, n),
        None => g.path.clone(),
    };
    let picture_name = picture
        .as_deref()
        .map_or_else(|| "colour only".to_owned(), file_name);
    let picture_row = row_of(
        lead("Picture", src(own.is_some_and(|e| e.path.is_some()))),
        row![
            mono(&elide(&picture_name, FILE_CHARS)),
            pick_pill("Browse\u{2026}", false, Some(msg(Msg::Browse(key.to_owned())))),
        ]
        .spacing(space::PILL_GAP)
        .align_y(Alignment::Center)
        .into(),
    );
    let mode = own.and_then(|e| e.mode.clone()).unwrap_or_else(|| gmode.clone());
    let sizing = pill_group(
        WALLPAPER_MODES
            .iter()
            .map(|m| {
                pick_pill(
                    crate::schema::value_label(m),
                    mode == *m,
                    Some(msg(Msg::Mode(key.to_owned(), (*m).to_owned()))),
                )
            })
            .collect(),
    );
    let sizing_row = row_of(lead("Sizing", src(own.is_some_and(|e| e.mode.is_some()))), sizing);

    // The background: the colour held in the picker while it is dragged,
    // else this display's, else the global one.
    let shown = pane
        .drag
        .as_ref()
        .filter(|(n, _)| n == key)
        .map(|(_, c)| *c)
        .or_else(|| own.and_then(|e| e.color.as_deref()).and_then(crate::schema::rgba))
        .or_else(|| global_color(app).as_deref().and_then(crate::schema::rgba))
        .unwrap_or_else(ground);
    let open = pane.picker.as_deref() == Some(key);
    let colour_row = row_of(
        lead("Background", src(own.is_some_and(|e| e.color.is_some()))),
        row![
            swatch_button(iced_color(shown), open, msg(Msg::Picker(key.to_owned()))),
            // The reading is a hit target as well as the swatch.
            iced::widget::mouse_area(mono(&crate::schema::hex(shown, false)))
                .on_press(msg(Msg::Picker(key.to_owned())))
                .interaction(iced::mouse::Interaction::Pointer),
        ]
        .spacing(space::CONTROL_GAP)
        .align_y(Alignment::Center)
        .into(),
    );

    let mut col = Column::new()
        .spacing(space::ROW_Y)
        .push(head)
        .push(caption(status_line))
        .push(hairline())
        .push(picture_row);

    // A picture much smaller than the display it covers is called out, once,
    // under its row. Only "fill" covers by enlarging, so only fill is called out.
    if mode == "fill" {
        let note = picture
            .as_ref()
            .and_then(|p| pane.sizes.get(p).copied())
            .and_then(|pic| {
                let o = out?;
                let d = o.logical_size()?;
                scale_warning(pic, d).map(|s| (pic, s))
            });
        if let (Some(((w, h), s)), Some(n)) = (note, shown_name) {
            col = col.push(row_caption(&format!(
                "{w}\u{d7}{h} is enlarged {s:.1}\u{d7} to fill {n}, so it will look soft.",
            )));
        }
    }

    col = col
        .push(hairline())
        .push(sizing_row)
        .push(hairline())
        .push(colour_row);
    if open {
        // The picker outlives this borrow, so it takes its own copy of the key.
        let held = key.to_owned();
        col = col.push(
            container(color_picker(
                shown,
                false,
                move |c| msg(Msg::Drag(held.clone(), c)),
                msg(Msg::Release(key.to_owned())),
            ))
            .padding([space::ROW_Y, space::CARD]),
        );
    }
    match (kind, own) {
        (Kind::One, None) => {
            col = col.push(row_caption(
                "Change a setting to give this display its own picture. Until then it shows the all-displays one.",
            ));
        }
        (Kind::Single, Some(_)) => {
            col = col.push(row_caption(
                "This display had a setting of its own that hid the all-displays one. Changing anything here replaces it.",
            ));
        }
        (Kind::All, _) if !pane.entries.is_empty() => {
            let n = pane.entries.len();
            col = col.push(row_caption(&if n == 1 {
                "1 display keeps its own picture, so it will not change with this one.".to_owned()
            } else {
                format!("{n} displays keep their own pictures, so they will not change with these.")
            }));
        }
        _ => {}
    }

    panel(app.glass_radius, app.hairline_cards, col)
}

/// How a sizing mode draws a picture in a frame: `fill` covers and crops,
/// `fit` letterboxes, `center` keeps its size (a thumbnail already smaller
/// than the frame stays put, a larger one is shrunk to fit).
fn content_fit(mode: &str) -> ContentFit {
    match mode {
        "fit" => ContentFit::Contain,
        "center" => ContentFit::ScaleDown,
        _ => ContentFit::Cover,
    }
}

/// The frame a lock tile is drawn in: the display's colour behind, the
/// picture inside it sized by the display's mode, at the display's aspect and
/// one height for every tile so they line up. A styled container with one
/// fill and one hairline from tokens, not a widget.
fn frame_tile<'a>(
    picture: Option<&Handle>,
    fill: Color,
    mode: &str,
    aspect: f32,
    note: Option<&str>,
) -> Element<'a, Message, Theme> {
    let inner: Element<'a, Message, Theme> = match (picture, note) {
        (Some(h), _) => image(h.clone())
            .content_fit(content_fit(mode))
            .width(Length::Fill)
            .height(Length::Fill)
            .border_radius(radius::INSET)
            .into(),
        (None, Some(n)) => container(
            text(n.to_owned())
                .font(font::UI)
                .size(size::BODY_SMALL)
                .style(theme::text_tertiary),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .into(),
        (None, None) => Space::new().into(),
    };
    container(inner)
        .width(Length::Fixed(thumb::H * aspect))
        .height(Length::Fixed(thumb::H))
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(fill)),
            border: iced::Border {
                color: color::border_strong(),
                width: space::HAIRLINE,
                radius: radius::INSET.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// A display's aspect for its frame: its own when it is on, else 16:9, kept
/// within a range so a very wide or tall one still wraps well.
fn aspect_of(app: &App, name: &str) -> f32 {
    output_of(app, name)
        .and_then(Output::logical_size)
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map_or(16.0 / 9.0, |(w, h)| (w as f32 / h as f32).clamp(0.6, 2.6))
}

/// A frame's colour: the resolved one, else the palette's ground.
fn fill_of(color: Option<&str>) -> Color {
    color
        .and_then(crate::schema::rgba)
        .map_or_else(|| iced_color(ground()), iced_color)
}

/// One display's face behind the lock: its resolved picture and colour in its
/// own frame, the connector under it, and its sizing when that differs from
/// all displays.
fn face_tile<'a>(app: &'a App, f: &'a Face) -> Element<'a, Message, Theme> {
    let pane = &app.wall;
    let fill = fill_of(f.color.as_deref());
    let aspect = aspect_of(app, &f.name);
    let held = f.path.as_deref().map(|p| pane.lock_thumbs.get(p).map(|(_, h)| h));
    let tile = match held {
        // Held and decoded.
        Some(Some(Some(h))) => frame_tile(Some(h), fill, &f.mode, aspect, None),
        // No picture, or it would not decode: the colour alone.
        None | Some(Some(None)) => frame_tile(None, fill, &f.mode, aspect, None),
        Some(None) => frame_tile(None, fill, &f.mode, aspect, Some("Reading\u{2026}")),
    };
    let label = if f.mode_differs {
        format!("{} \u{b7} {}", elide(&f.name, NAME_CHARS), f.mode)
    } else {
        elide(&f.name, NAME_CHARS)
    };
    column![tile, caption(label)].spacing(space::LINE_GAP).into()
}

/// The lock screen's picture, as its own card under the desktop picture. It
/// shows what the lock will draw: its own picture when it has one (one tile,
/// every display), else one tile per connected display, each that display's
/// own desktop picture, labelled with the connector and its sizing when that
/// differs. The tiles wrap, so any width holds. A small label says which it
/// is, "Same as desktop" or "Its own picture". No accent: the page's one live
/// yellow stays on the picked display's "Own picture"; "Same as desktop" is
/// disabled while the lock has none of its own.
pub fn lock_block(app: &App) -> Element<'_, Message, Theme> {
    let pane: &Pane = &app.wall;
    let state = match &pane.lock {
        None => "Same as desktop",
        Some(_) => "Its own picture",
    };
    let head = row![
        micro_label("Lock screen"),
        Space::new().width(Length::Fill),
        text(state)
            .font(font::UI_MEDIUM)
            .size(size::BODY_SMALL)
            .style(theme::text_secondary),
    ]
    .align_y(Alignment::Center);

    let tiles: Element<'_, Message, Theme> = match &pane.lock {
        Some(p) => {
            // The lock takes the desktop's sizing and colour; the frame is the
            // first display's, as the others' would only differ in aspect.
            let first = pane.faces.first();
            let fill = fill_of(first.and_then(|f| f.color.as_deref()));
            let mode = first.map_or(DEFAULT_MODE, |f| f.mode.as_str());
            let aspect = first.map_or(16.0 / 9.0, |f| aspect_of(app, &f.name));
            let picture = match pane.lock_thumbs.get(p).map(|(_, h)| h) {
                Some(Some(h)) => frame_tile(Some(h), fill, mode, aspect, None),
                Some(None) => frame_tile(None, fill, mode, aspect, Some("No preview")),
                None => frame_tile(None, fill, mode, aspect, Some("Reading\u{2026}")),
            };
            column![picture, caption(elide(&file_name(p), FILE_CHARS))]
                .spacing(space::LINE_GAP)
                .into()
        }
        None if pane.faces.is_empty() => caption("No display is on."),
        None => Row::with_children(pane.faces.iter().map(|f| face_tile(app, f)))
            .spacing(space::CARD)
            .align_y(Alignment::Start)
            .wrap()
            .vertical_spacing(space::ROW_Y)
            .into(),
    };

    let choices = row![
        pick_pill("Choose\u{2026}", false, Some(msg(Msg::LockBrowse))),
        pick_pill(
            "Same as desktop",
            false,
            pane.lock.is_some().then(|| msg(Msg::LockClear)),
        ),
    ]
    .spacing(space::PILL_GAP)
    .align_y(Alignment::Center)
    .wrap()
    .vertical_spacing(space::PILL_GAP);

    let hint = match &pane.lock {
        None => "The lock shows each display's desktop picture. Choose one to give every display the same lock picture.",
        Some(_) => "Shown only behind the lock, on every display. Its glass blurs it, as it does the desktop.",
    };
    panel(
        app.glass_radius,
        app.hairline_cards,
        column![head, tiles, choices, caption(hint)].spacing(space::ROW_Y),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_drops_the_directory() {
        assert_eq!(
            file_name("/usr/share/backgrounds/eclipseos/eclipse-dark.png"),
            "eclipse-dark.png"
        );
        assert_eq!(file_name("picture.png"), "picture.png");
    }

    #[test]
    fn the_fallback_ground_is_opaque() {
        assert_eq!(ground()[3], 255);
    }
}
