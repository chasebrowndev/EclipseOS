// SPDX-License-Identifier: AGPL-3.0-only
//! The bar's one row — a desktop taskbar, in Plasma's structure and the
//! Eclipse palette.
//!
//! Left to right, four zones with four different silhouettes, so that no two
//! neighbours read as the same block:
//!
//! 1. **launcher button** — one ring, the only circle on the row;
//! 2. **workspace pager** — a run of small square chips, all identical;
//! 3. **task chips** — the hero: wide icon-led glass cells, left-aligned and
//!    flowing right, the zone that gives way first;
//! 4. **widgets** (ADR 0065) — glass cells of the same family behind a grip,
//!    right-aligned and ending at the clock, the only two-line cell.
//!
//! Where every cell goes is [`crate::layout::solve`]'s answer; how far each
//! has got there is [`crate::motion::Bar`]'s. This file only draws the two.
//!
//! ## The accent ledger
//!
//! Yellow means **focus**. This replaces the earlier "yellow means up" rule,
//! by the owner's direction for the liquid-glass re-skin: with every on-screen
//! window gold, a busy workspace was a strip of yellow and the one window the
//! keyboard is actually talking to was not marked at all. A chip now wears
//! one of three states, and only the first is yellow:
//!
//! - **focused** — the plain lozenge a step clearer (`CELL_FOCUS` fill and
//!   rim, both white) with an `ACCENT_TEXT` label. One chip at most;
//! - **on screen** — neutral white: the plain glass lozenge every bar cell
//!   wears and a full-white label, lifted by the pointer like the rest;
//! - **minimized** — dimmed: no fill, only a ghost rim, label at
//!   `TEXT_TERTIARY` and icon at `color::DIM`, so a put-away window reads
//!   as the quiet placeholder it is.
//!   The chip is present either way — it is the only way back.
//!
//! The current workspace tile keeps its yellow: "which desktop am I on" is
//! the same kind of fact as "which window has focus", and the two never
//! compete for area — the tile is 24px, the focused chip is one cell.
//!
//! A chip spends its yellow on its label alone — not on a fill, which over
//! dark glass turns olive; not on a glow, which smears past the cell's edge;
//! not on an outline; and not on a 2px underline, which on a rounded chip
//! read as a sticker bolted to the bottom.
//!
//! The launcher mark is the third and last, and it is yellow only while it
//! reports something live. At rest it is a ring in secondary white, full
//! white under the pointer — a resting gold ring was decoration, a yellow
//! that said nothing was true. While Oracle-Eyes is working it opens into an
//! eye — a glass iris in a gold rim whose gold pupil wanders while it
//! watches and narrows to a point while it thinks — so the mark reports
//! that daemon's live state (ADR 0055). The gold is `annotations.accent`,
//! the colour the compositor draws Oracle-Eyes' own picks in. It stays one
//! small circle and never grows, so it does not compete for area with the
//! two above.
//!
//! The widgets keep the rule with one exception, which is the fourth: Now
//! Playing's visualizer is yellow while media plays and the widget is open —
//! the one live value on the right of the row. Every other widget glyph and
//! reading is white at 1.0 / 0.64 / 0.40 — a full-bar signal and an idle
//! bluetooth adapter included, which as tray cells once spent yellow (and
//! blue) on states that are true nearly all the time. A low battery or a
//! custom widget's `critical` state may go `DANGER`, which is the one alarm
//! and not an accent.
//!
//! The start menu (`bar.launcher-style "menu"`) is its own pane with its own
//! ledger: the selected result row is its one live yellow, the same focused
//! cell the launcher lights. The search field it grows out of is not lit,
//! and the mark keeps its ring. A terminal-only row stays grey when selected.
//!
//! ## Glass
//!
//! The bar is a floating capsule of liquid glass. With the compositor's blur
//! on, abyss draws the material under it — blur, vibrancy, a near-white rim
//! and a soft shadow — and the bar lays only the light tint of
//! `theme::bar_ground` on top: no border and no lit top line of its own, which
//! would be a second, misplaced edge over the compositor's rim. With blur off
//! it falls back to a darker ground, a hairline and the lit top edge
//! ([`App::blur`](crate::app::App::blur)).
//!
//! Every cell is a small glass lozenge concentric with the capsule — a faint
//! white fill, a hairline just inside its edge and a soft one-pixel drop
//! (`theme::bar_cell`) — inset `(PILL_H - TASK_H) / 2` from the capsule's
//! edge, so its radius is half its height (`bar::RADIUS_CELL`). The pointer
//! brightens fill and hairline together; a widget's grip appears only while
//! the pointer is on it, and lights the whole cell rather than a patch of
//! its own. The launcher mark is the row's only circle, and pager tiles
//! stay small squircles (`bar::RADIUS_TILE`).
//!
//! Every colour and size comes from `ec_ui::tokens` — a literal anywhere
//! in this file is a bug, because the tokens are the only transcription of
//! `docs/STYLE.md`.

use iced::widget::text::Wrapping;
use iced::widget::{
    button, canvas, container, image, mouse_area, row, scrollable, stack, svg, text, text_input, Column, Row,
    Space,
};
use iced::{Alignment, Color, Element, Length, Theme};

use ec_ui::theme::{self, CellTone};
use ec_ui::tokens::{bar, color, drawer, font, group_list, menu, pane, radius, size, space};
use ec_ui::widget::{self as parts, CardLink, ClipEdge, SheetEdge, SheetShape};

use crate::app::Message;
use crate::icons::Icon;
use crate::layout::{chip_detail, Detail};
use crate::model::{Snapshot, Window, Workspace};

/// A bar, the one popup over the bars, or a bar's eye.
///
/// `iced_layershell`'s daemon pattern draws every surface through one function,
/// so the id is the branch. Whatever the surface draws, its messages leave
/// wrapped in [`Message::On`] with that surface's id, so `update` knows which
/// bar a press, a hover or a grip came from.
pub fn view(app: &crate::app::App, id: iced::window::Id) -> Element<'_, Message, Theme> {
    let content = surface(app, id).map(move |m| Message::On(id, Box::new(m)));
    ec_ui::glass::root(id, content).into()
}

fn surface(app: &crate::app::App, id: iced::window::Id) -> Element<'_, Message, Theme> {
    if app.bars.values().any(|b| b.eye_surface == Some(id)) {
        return eye_view(&app.iris, app.eye_accent);
    }
    match app.popup.as_ref() {
        Some(popup) if popup.id == id => {
            return match &popup.kind {
                crate::app::Kind::Menu { handle, items } => context_menu(*handle, items, app.menu_radius),
                crate::app::Kind::Drawer { which, .. } => drawer_view(app, *which),
                crate::app::Kind::TrayMenu { id, entries } => tray_menu(id, entries, app.menu_radius),
            };
        }
        _ => {}
    }
    // A surface that is none of these is a bar being torn down, or one whose
    // first configure beat its entry into the map: draw nothing.
    let Some(bar) = app.bars.get(&id) else {
        return Space::new().into();
    };
    match bar.fold.target {
        // Hidden is *gone*, not thin: nothing is drawn, and the surface it
        // still owns claims no exclusive zone, so a fullscreen video has the
        // whole output.
        crate::app::FoldTarget::Hidden => return Space::new().into(),
        // Folded, or mid-slide back out: still the folded strip until there
        // is room for a cell. `pill` is the same test the surface geometry
        // uses, so the view and the surface cannot disagree about which one
        // is up.
        _ if !bar.fold.pill() => return far_edge(app, folded_row(app, bar)),
        _ => {}
    }
    far_edge(app, bar_row(app, bar))
}

/// A bottom bar's sheet on its surface's bottom edge. The surface is taller
/// than the sheet at rest (`app::surface_h`: it is sized once, for the sheet
/// and the largest panel together), and the part the sheet is not on is
/// transparent and, with the input region, not there. A top bar's surface is
/// the sheet, so there is nothing to place.
fn far_edge<'a>(app: &crate::app::App, sheet: Element<'a, Message, Theme>) -> Element<'a, Message, Theme> {
    if app.edge == crate::conn::BarPosition::Top {
        return sheet;
    }
    container(sheet)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(Alignment::End)
        .into()
}

/// The ground of a pill with a panel `extent` tall out of it. The surface is
/// taller than that while a panel animates (`app::top_surface_h` on a top
/// bar, `app::surface_h` on a bottom one), so the ground stands on the bar's
/// own edge at exactly that height and the rest stays transparent.
fn ground<'a>(app: &crate::app::App, shape: SheetShape, extent: f32) -> Element<'a, Message, Theme> {
    // One canvas that always fills the surface, tracing the sheet at its
    // current height: see `parts::shaped_sheet_held`.
    parts::shaped_sheet_held(shape, app.blur, bar::PILL_H + extent)
}

/// The bar shrunk to a thin capsule on an output nobody is looking at.
///
/// A folded bar is a *state*, not a smaller bar: at `fold_height` (2..=16 px)
/// there is no room for a cell, and a clock cut off at its waist reads as a
/// bug. So the strip keeps only what makes the bar the bar — the pill's
/// tinted glass, floating in the pill's own air — and drops every zone.
///
/// It is the pill seen edge-on, so it keeps the pill's shape: a capsule with
/// half-round ends, ringed by the dormant rim of [`theme::bar_folded`]. The
/// radius is clamped to half the strip's height here, the same clamp the
/// compositor's mask applies, so ring and blur share one outline at every
/// frame of the slide and the corners round off continuously as the pill
/// shrinks. What it no longer draws is a full-width hairline: a line one
/// pixel tall has no room to curve, so it ran square past the capsule's
/// ends and was the straight edge the eye saw.
///
/// Nothing on it is the accent: a folded bar is by construction the output
/// the pointer is not on, and the ledger's one live yellow belongs to a live
/// value, never to the dormant head.
///
/// The sheet is `Fill` and its ring is a border, so the two pixels at the
/// bottom of the setting's range are squeezed out of the glass and never out
/// of a fixed child: the strip cannot overflow its own surface at any height.
fn folded_row<'a>(app: &'a crate::app::App, bar: &'a crate::app::Bar) -> Element<'a, Message, Theme> {
    // The animated height, not the settled one: during a slide the strip
    // must fill exactly the surface the compositor just sized.
    let h = bar.fold.sheet_height() as f32;
    let radius = app.bar_radius.min(h / 2.0);
    // How far the slide has got from the pill to the strip, 0 at the pill's
    // height and 1 at the fold height. The rim and the light come in with
    // it, so the first frame after the cells go is still the pill's plain
    // glass, and the last frame before they return is too.
    let thin = app.bar.fold_height as f32;
    let folded = ((bar::PILL_H - h) / (bar::PILL_H - thin).max(1.0)).clamp(0.0, 1.0);

    // Lit along its top in both modes, unlike the pill: the compositor's rim
    // is the pill's light source, and at this height it does not read. The
    // line stops where the end curves begin, so the strip is a lens lit from
    // above over a ghost rim — depth, not a wireframe outline.
    let sheet = parts::lit(
        container(Space::new().width(Length::Fill).height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::bar_folded(radius, app.blur, folded)),
        radius,
        color::highlight_soft().scale_alpha(folded),
    );

    // The horizontal inset is the unfolded bar's layer-shell margin, so the
    // strip is the same sheet seen edge-on rather than a second, wider
    // object. The surface *is* the sheet.
    // Its glass pane too: the same reason as the pill's in `bar_row`.
    container(ec_ui::widget::glass_card(sheet, CellTone::Plain, radius))
        .width(Length::Fill)
        .height(Length::Fixed(h))
        .into()
}

fn bar_row<'a>(app: &'a crate::app::App, bar: &'a crate::app::Bar) -> Element<'a, Message, Theme> {
    let mut bar_row = Row::new()
        .push(eclipse_cell(bar, app.show_key_hints))
        .push(Space::new().width(Length::Fixed(bar::ZONE_GAP)))
        .push(pager(app, bar))
        .push(Space::new().width(Length::Fixed(bar::ZONE_GAP)))
        // The task strip is also the row's spacer: it takes exactly the space
        // the widgets leave, so they cannot be pushed off.
        .push(tasks(app, bar));

    // Each widget carries its own leading gap, scaled by its presence, so a
    // widget arriving or leaving opens and closes its gap with its glass —
    // the neighbours glide instead of stepping by a gap at either end.
    let cells: Vec<_> = (0..app.widget_cfg.order.len())
        .filter_map(|i| crate::widgets::cell(app, bar, i))
        .collect();
    if !cells.is_empty() {
        bar_row = bar_row.push(Space::new().width(Length::Fixed(bar::ZONE_GAP - bar::GAP)));
    }
    // Two neighbours both compressed to their grips close up to one rack of
    // handles; the gap follows the less-compressed of the pair, so it opens
    // continuously as either widget does.
    let mut before: Option<f32> = None;
    for cell in cells {
        let gap = crate::layout::widget_gap(before.unwrap_or(0.0), cell.closed);
        bar_row = bar_row
            .push(Space::new().width(Length::Fixed((gap * cell.presence).round())))
            .push(cell.element);
        before = Some(cell.closed);
    }
    let bar_row = bar_row
        .padding([0.0, bar::EDGE])
        .align_y(Alignment::Center)
        .height(Length::Fixed(bar::PILL_H));

    // A wide capsule floating in the strip it reserves, not a slab bounded
    // by two hard rules. Its edge is the compositor's rim when blur is on,
    // and the fallback hairline and lit top line when it is off (`glass`).
    //
    // The pill fills its surface edge to edge. The compositor blurs the whole
    // surface at `bar.rounding`, so the float gap around the pill is
    // layer-shell margin (`FoldState::geometry`) and never padding in here —
    // padding is how a blurred rim came to show outside the pill.
    if bar.menu.showing() {
        return start_sheet(app, bar, bar_row.into());
    }
    if bar.drawer.showing() {
        return drawer_sheet(app, bar, bar_row.into());
    }
    glass(
        app,
        // The capsule is one static pane under the cells. In glass mode the
        // compositor's panes replace the layer's whole-surface blur, so a
        // bar with no pane of its own is unblurred wherever no chip sits
        // (the empty task strip between the pinned apps and the widgets).
        ec_ui::widget::glass_card_linked(
            // The tint is the same canvas outline a drawer's sheet paints
            // (`shaped_sheet`, here the pill alone), not a container: a
            // container and a canvas path antialias the pill's edge a little
            // differently, which made the bar's rim read otherwise with a
            // drawer out. One primitive, so closed and open are the same pixels.
            stack![
                parts::shaped_sheet(
                    SheetShape {
                        pill_h: bar::PILL_H,
                        panel_x: 0.0,
                        panel_w: 0.0,
                        radius: app.bar_radius,
                        fillet: app.bar_radius,
                        edge: SheetEdge::Top,
                    },
                    app.blur,
                ),
                bar_row,
            ]
            .width(Length::Fill)
            .height(Length::Fixed(bar::PILL_H)),
            CellTone::Plain,
            app.bar_radius,
            pill_link(),
        ),
    )
}

/// The bar pill's pane link: drawn at [`pane::PILL_PANE_ALPHA`] (a full pane),
/// so the pill carries the same compositor rim, bend and drop as the cells on
/// it. The bar is one liquid capsule, with cells as drops inside it, not a
/// flat strip with edges only on its cells.
fn pill_link() -> CardLink {
    CardLink {
        alpha: Some(pane::PILL_PANE_ALPHA),
        ..CardLink::default()
    }
}

/// The bar's sheet with its light source: none of its own over the
/// compositor's material, the faint lit top line in the blur-off fallback.
fn glass<'a>(
    app: &crate::app::App,
    sheet: impl Into<Element<'a, Message, Theme>>,
) -> Element<'a, Message, Theme> {
    if app.blur {
        sheet.into()
    } else {
        parts::lit(sheet, app.bar_radius, color::highlight_soft())
    }
}

/// The launcher button's ground: the same glass lozenge every chip and
/// widget wears (`theme::bar_cell`), so the pointer lifts it the same way.
/// Never the accent — the mark itself is the yellow.
fn launcher_style(t: &Theme, status: button::Status) -> button::Style {
    theme::bare_if_glass(theme::bar_cell(false)(t, status))
}

// ---------------------------------------------------------------- launcher

/// The far-left button. The mark is an eclipse: a ring, the corona left
/// behind when the body has covered the disc. It is drawn rather than shipped
/// as a bitmap because the DE ships no icon font and a raster logo would not
/// follow the palette — and it is a *ring* rather than a lit disc with a dark
/// quad across it because on a translucent bar that occluder would punch a
/// hole through to the wallpaper. It is also the only circle on the row,
/// which is what stops it reading as a task button.
///
/// The bar always draws the plain ring here, whatever Oracle-Eyes is doing:
/// the live eye is [`eye_view`], on a surface of its own laid over this one,
/// so a capture that leaves that surface out shows this ring, unchanging.
/// That is also why the ring never turns gold itself: the gold of a live
/// eye belongs to the surface captures leave out (ADR 0056).
fn launcher_button() -> Element<'static, Message, Theme> {
    parts::glass_ground(
        button(launcher_mark())
            .width(Length::Fixed(bar::TASK_MIN))
            .height(Length::Fixed(bar::TASK_H))
            .padding(0)
            .style(launcher_style)
            .on_press(Message::Launch),
        false,
        bar::RADIUS_CELL,
    )
}

// -------------------------------------------------------------- start menu

/// The far-left cell: the launcher button, or — while the start menu is out
/// or on its way in — that same button widened into the search field.
fn eclipse_cell(bar: &crate::app::Bar, hints: bool) -> Element<'_, Message, Theme> {
    if bar.menu.showing() {
        search_cell(bar, hints)
    } else {
        launcher_button()
    }
}

/// The resting mark: [`parts::hover_ring`] over the whole button, so it
/// lifts to full white with the button's glass.
fn launcher_mark() -> Element<'static, Message, Theme> {
    parts::hover_ring(bar::EYE_DISC, bar::RING, color::text_secondary(), color::text())
}

/// The launcher button grown into the menu's search field.
///
/// The ring does not move: it keeps the button's own `TASK_MIN` box at the
/// cell's left, so the eye surface laid over it stays pixel for pixel on
/// it, and the field opens to its right as the cell widens (`eclipse_w`).
/// Still the same lozenge and still a button — a press on the ring (or on
/// the glass around the field) closes the menu again, the way the button
/// opened it; a press on the field is the field's.
///
/// With `ui.show-key-hints` off the panel has no footer, so how much of the
/// list is off the panel is read at the field's right instead, the way the
/// launcher's prompt reads its position.
fn search_cell(bar: &crate::app::Bar, hints: bool) -> Element<'_, Message, Theme> {
    let width = crate::layout::eclipse_w(bar.menu.reveal.value());
    let mark = container(launcher_mark())
        .width(Length::Fixed(bar::TASK_MIN))
        .height(Length::Fill);
    if let Some(starting) = &bar.menu.starting {
        return starting_cell(starting, mark.into(), width, bar.menu.strip_alpha());
    }
    let field = text_input("search applications", &bar.menu.query)
        .id(crate::menu::INPUT_ID)
        .on_input(Message::MenuQuery)
        // iced's `text_input` takes Enter itself, so the menu's Enter is
        // wired here rather than in the key subscription.
        .on_submit(Message::MenuActivate)
        .size(size::BODY)
        .font(font::UI)
        .padding(iced::Padding::ZERO)
        .width(Length::Fill)
        .style(theme::prompt_input);
    let tally = if hints {
        String::new()
    } else {
        start_tally(&bar.menu)
    };
    let reading: Element<'_, Message, Theme> = if tally.is_empty() {
        Space::new().into()
    } else {
        text(tally)
            .size(size::MONO)
            .font(font::DATA)
            .wrapping(Wrapping::None)
            .color(color::text_tertiary())
            .into()
    };
    let content = row![
        mark,
        field,
        reading,
        Space::new().width(Length::Fixed(bar::CELL_X))
    ]
    .align_y(Alignment::Center)
    .height(Length::Fill);

    parts::glass_ground(
        button(content)
            .width(Length::Fixed(width))
            .height(Length::Fixed(bar::TASK_H))
            .padding(0)
            .clip(true)
            .style(launcher_style)
            .on_press(Message::Launch),
        false,
        bar::RADIUS_CELL,
    )
}

/// The folded start menu: the search cell with the field replaced by
/// "Starting <name>…" — a quiet spinner, the word in secondary ink, the app's
/// name in the accent (the pane's one live value) and `esc` at the right. The
/// same strip `ec-launcher` shows, drawn here again (ADR 0052). Still a button:
/// a press on it closes the menu, as on the open one.
fn starting_cell<'a>(
    starting: &crate::menu::Starting,
    mark: Element<'a, Message, Theme>,
    width: f32,
    alpha: f32,
) -> Element<'a, Message, Theme> {
    let line = |s: String, font: iced::Font, tint: Color| {
        text(s)
            .size(size::BODY)
            .font(font)
            .wrapping(Wrapping::None)
            .color(tint)
    };
    let content = row![
        mark,
        parts::spinner(starting.wait.phase(), color::text_secondary().scale_alpha(alpha)),
        line(
            "Starting".to_owned(),
            font::UI,
            color::text_secondary().scale_alpha(alpha)
        ),
        line(
            format!("{}\u{2026}", parts::elide(&starting.name, bar::MENU_NAME_CHARS)),
            font::UI_MEDIUM,
            color::accent_text().scale_alpha(alpha),
        ),
        Space::new().width(Length::Fill),
        text("esc")
            .size(size::MONO)
            .font(font::DATA)
            .color(color::text_tertiary().scale_alpha(alpha)),
        Space::new().width(Length::Fixed(bar::CELL_X)),
    ]
    .spacing(space::CHIP_GAP)
    .align_y(Alignment::Center)
    .height(Length::Fill);
    parts::glass_ground(
        button(content)
            .width(Length::Fixed(width))
            .height(Length::Fixed(bar::TASK_H))
            .padding(0)
            .clip(true)
            .style(launcher_style)
            .on_press(Message::Launch),
        false,
        bar::RADIUS_CELL,
    )
}

/// The bar with its start menu out: one sheet in the shape of the pill and
/// the panel together, the pill's row on it and the panel's list beside it.
///
/// The ground is [`parts::shaped_sheet`], traced to the same union abyss
/// blurs under the input region `app::sync_region` sends — a pill, a panel
/// the search field's width plus the bar's edge on either side, and a
/// `bar.rounding` fillet in the concave corner where they meet — so the
/// tint and the glass share one outline. The panel is cut to however much
/// of it the surface holds, from the pill's side outward, so it rolls out
/// of the pill rather than dropping in from the far end.
fn start_sheet<'a>(
    app: &'a crate::app::App,
    on: &'a crate::app::Bar,
    pill_row: Element<'a, Message, Theme>,
) -> Element<'a, Message, Theme> {
    let top = app.edge == crate::conn::BarPosition::Top;
    // The same glass a drawer has: the pill and the panel are members of one
    // joined shape (ADR 0130), so the launcher is the bar's own material and
    // not a second, layer-level glass under it.
    let joined = ec_ui::glass::joins_available();
    let shape = SheetShape {
        pill_h: bar::PILL_H,
        panel_x: 0.0,
        panel_w: bar::PANEL_W,
        radius: app.bar_radius,
        fillet: if joined { pane::JOIN_FILLET } else { app.bar_radius },
        edge: if top { SheetEdge::Top } else { SheetEdge::Bottom },
    };
    let pill = container(pill_row)
        .width(Length::Fill)
        .height(Length::Fixed(bar::PILL_H));
    let hints = app.show_key_hints;
    // The rows arrive over the last of the slide and leave over the first of
    // the close (`motion::content_alpha` on the reveal), so the panel's glass
    // rolls out first and is furnished second.
    let rows = ec_ui::widget::Dissolve::new(
        start_panel(on, hints),
        on.menu.panel_alpha(),
        color::base(),
        color::sheet_tint(),
    )
    .radius(app.bar_radius);
    let panel = container(rows)
        .width(Length::Fixed(bar::PANEL_W))
        .height(Length::Fixed(on.menu.extent(hints) as f32))
        .align_y(if top { Alignment::Start } else { Alignment::End })
        .clip(true);
    let body = if top {
        Column::new().push(pill).push(panel)
    } else {
        Column::new().push(panel).push(pill)
    };
    // A top bar's surface is the sheet and the panel's extent, so the ground
    // fills it. A bottom bar's is taller (`app::surface_h`) and the sheet
    // stands on its bottom edge: the body is pinned there, and the ground is
    // as tall as the pill and the panel's extent.
    let ground = ground(app, shape, on.menu.extent(hints) as f32);
    let body = container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(if top { Alignment::Start } else { Alignment::End });
    if joined {
        let extent = on.menu.extent(hints) as f32;
        let (pill_layer, panel_layer) = drawer_glass(app, 0.0, bar::PANEL_W, extent, top, true);
        return stack![ground, pill_layer, panel_layer, body]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    stack![ground, body]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// The panel at full size: a column of results the search field's width,
/// under it and flush with it, and a footer of key hints — or, with
/// `ui.show-key-hints` off, no footer and a panel that ends at the rows
/// (`bar::panel_h`). The refusal the footer would carry is then drawn on the
/// row that refused.
///
/// The results are `ec-launcher`'s rows, drawn here again rather than
/// imported (ADR 0052): the same glass cells, the same name, note and
/// identifier, the same scroll that keeps the selection on screen. The
/// selected row is the panel's one yellow.
fn start_panel(on: &crate::app::Bar, hints: bool) -> Element<'_, Message, Theme> {
    let m = &on.menu;
    let offset = m.scroll();
    let mut rows = Column::new().spacing(bar::MENU_ROW_GAP);
    for (slot, &i) in m.matched.iter().enumerate().skip(offset).take(m.rows) {
        let selected = slot == m.selected;
        // A launch selects its row before it runs, and an arrow clears the
        // refusal, so the selected row is the one it is about.
        let refusal = m.problem.as_deref().filter(|_| selected && !hints);
        rows = rows.push(start_row(&m.entries[i], slot, selected, refusal));
    }
    if m.matched.is_empty() {
        let why = if m.entries.is_empty() {
            "no applications installed"
        } else {
            "nothing matches"
        };
        rows = rows.push(
            container(
                text(why)
                    .size(size::BODY)
                    .font(font::UI)
                    .color(color::text_tertiary()),
            )
            .height(Length::Fixed(bar::MENU_ROW_H))
            .padding([0.0, space::CARD])
            .align_y(Alignment::Center),
        );
    }
    let mut panel = Column::new().push(container(rows).height(Length::Fixed(bar::menu_list_h(m.rows))));
    if hints {
        panel = panel
            .push(Space::new().height(Length::Fixed(bar::EDGE)))
            .push(start_footer(m));
    }
    panel
        .padding(bar::EDGE)
        .width(Length::Fixed(bar::PANEL_W))
        .height(Length::Fixed(m.full(hints)))
        .into()
}

/// One result: `ec-launcher`'s row look at the bar's row height.
/// `index` is into the matches, not a slot on screen, so a click runs the
/// row it lands on. `refusal`, when this row's launch was refused and there
/// is no footer to say so, takes the note's place in the warning colour.
fn start_row(
    entry: &ec_services::apps::Entry,
    index: usize,
    selected: bool,
    refusal: Option<&str>,
) -> Element<'static, Message, Theme> {
    // A terminal-only entry is listed and greyed, and the greying wins over
    // the selection: a selected row that cannot launch must not read as one
    // that can.
    let live = selected && !entry.terminal;
    let name = text(parts::elide(&entry.name, bar::MENU_NAME_CHARS))
        .size(size::BODY)
        .font(if selected { font::UI_MEDIUM } else { font::UI })
        .wrapping(Wrapping::None)
        .color(if entry.terminal {
            color::text_tertiary()
        } else if live {
            color::accent_text()
        } else {
            color::text()
        });
    // The name is already beside it, so the refusal drops its own
    // `cannot start NAME:` lead and keeps only the reason.
    let refusal = refusal.map(|r| {
        r.strip_prefix(&format!("cannot start {}: ", entry.name))
            .unwrap_or(r)
            .to_owned()
    });
    let note = if let Some(refusal) = refusal.as_ref() {
        refusal.clone()
    } else if entry.terminal {
        "needs a terminal".to_owned()
    } else {
        entry.comment.clone().unwrap_or_default()
    };
    // A note ends in an ellipsis; a refusal is never cut. It is the one line
    // the human must read whole (`… (os error 2)`), so it wraps within the
    // row's height instead, with the name giving it the room below.
    let note = if refusal.is_some() {
        note
    } else {
        parts::elide(&note, bar::MENU_NOTE_CHARS)
    };
    let note = text(note)
        .size(size::BODY_SMALL)
        .font(if refusal.is_some() { font::DATA } else { font::UI })
        .wrapping(if refusal.is_some() {
            Wrapping::WordOrGlyph
        } else {
            Wrapping::None
        })
        .color(if refusal.is_some() {
            color::danger()
        } else if entry.terminal {
            color::text_tertiary()
        } else {
            color::text_secondary()
        });
    // The fixed name column lines every note up at one x; a refusal gives
    // that up, so the name keeps only what it needs (never more than the
    // column) and the reason takes the rest of the row.
    // Without the column the name's own end is the only edge, so the reason
    // keeps a real gap from it rather than reading on as one string.
    let name = if refusal.is_some() {
        container(container(name).max_width(bar::MENU_NAME_W).clip(true))
            .padding(iced::Padding::ZERO.right(space::CARD - bar::GAP))
    } else {
        container(name).width(Length::Fixed(bar::MENU_NAME_W)).clip(true)
    };
    let line = row![name, container(note).width(Length::Fill).clip(true)]
        .spacing(bar::GAP)
        .align_y(Alignment::Center);
    let tone = if live {
        CellTone::Focused
    } else if selected {
        CellTone::Plain
    } else {
        CellTone::Latent
    };
    let cell = button(container(line).height(Length::Fill).align_y(Alignment::Center))
        .width(Length::Fill)
        .height(Length::Fixed(bar::MENU_ROW_H))
        .padding([0.0, space::CARD])
        .style(move |t, st| theme::bare_if_glass(theme::glass_cell(tone, radius::INSET)(t, st)))
        .on_press(Message::MenuLaunch(index));
    parts::glass_ground(cell, tone, radius::INSET)
}

/// A refusal, verbatim, or the keys; how much of the list is off the panel
/// at the right. Only the keys are capped.
fn start_footer(m: &crate::menu::Menu) -> Element<'_, Message, Theme> {
    let left: Element<'_, Message, Theme> = match m.problem.as_ref() {
        Some(problem) => text(problem.clone())
            .size(size::BODY_SMALL)
            .font(font::DATA)
            .wrapping(Wrapping::None)
            .color(color::danger())
            .into(),
        None => parts::key_hints(&[("\u{2191}\u{2193}", "select"), ("enter", "run"), ("esc", "close")]),
    };
    let tally = start_tally(m);
    container(
        row![
            container(left).width(Length::Fill).clip(true),
            text(tally)
                .size(size::MONO)
                .font(font::DATA)
                .color(color::text_tertiary()),
        ]
        .spacing(bar::GAP)
        .align_y(Alignment::Center),
    )
    .height(Length::Fixed(bar::MENU_FOOTER_H))
    .padding([0.0, space::CARD])
    .align_y(Alignment::Center)
    .into()
}

/// How much of the list is off the panel: `3+` above, `+12` below, empty
/// when it all fits.
fn start_tally(m: &crate::menu::Menu) -> String {
    let above = m.scroll();
    let below = m.matched.len().saturating_sub(above + m.rows);
    match (above, below) {
        (0, 0) => String::new(),
        (0, below) => format!("+{below}"),
        (above, 0) => format!("{above}+"),
        (above, below) => format!("{above}+ \u{00b7} +{below}"),
    }
}

/// Oracle-Eyes' status (ADR 0055), on the eye's own surface over the
/// launcher mark. While the daemon watches, the ring becomes a glass iris in
/// a gold rim with a gold pupil that darts about; while it thinks, the pupil
/// narrows to a point. In debug the gold is [`color::danger()`].
///
/// The surface is the launcher button's box and the disc is centred in it
/// exactly as the ring is centred in the button, so the rim covers the ring
/// edge for edge — a hair past it ([`bar::EYE_BLEED`]), so the ring's own
/// antialiased edge does not fringe the eye. The pupil never reaches the rim
/// (`EYE_PUPIL + EYE_WANDER`). The whole eye fades in and out with
/// [`Iris::alpha`](crate::eye::Iris::alpha).
fn eye_view(iris: &crate::eye::Iris, accent: Color) -> Element<'static, Message, Theme> {
    let ink = if iris.debug { color::danger() } else { accent };
    let mark = canvas(EyeMark {
        pupil: iris.pupil,
        offset: iris.offset,
        ink: ink.scale_alpha(iris.alpha),
        iris: color::eye_iris().scale_alpha(iris.alpha),
    })
    .width(Length::Fill)
    .height(Length::Fill);
    // The surface is sized to the button (`eye_placement`) and the canvas
    // fills it, so the frame's centre is the button's — where the ring is.
    container(mark).center(Length::Fill).into()
}

/// The eye, one frame of it: a glass disc, a rim and a pupil.
struct EyeMark {
    pupil: f32,
    offset: (f32, f32),
    ink: Color,
    iris: Color,
}

impl canvas::Program<Message> for EyeMark {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let centre = frame.center();
        let edge = crate::eye::outer() + bar::EYE_BLEED;
        // Bled on both sides: the eye's surface and the bar's ring need not
        // share a pixel grid, so the ring's inner fringe shows through the
        // translucent iris unless the rim reaches past it too.
        let inner = crate::eye::outer() - bar::EYE_RIM - bar::EYE_BLEED;
        // The glass inside the rim, then the rim as its own band, so the two
        // never overlap and double the alpha at the seam.
        frame.fill(&canvas::Path::circle(centre, inner), self.iris);
        let rim = canvas::Path::new(|b| {
            b.circle(centre, edge);
            b.circle(centre, inner);
        });
        frame.fill(
            &rim,
            canvas::Fill {
                style: canvas::Style::Solid(self.ink),
                rule: canvas::fill::Rule::EvenOdd,
            },
        );
        if self.pupil > 0.0 {
            let pupil = iced::Point::new(centre.x + self.offset.0, centre.y + self.offset.1);
            frame.fill(&canvas::Path::circle(pupil, self.pupil), self.ink);
        }
        vec![frame.into_geometry()]
    }
}

// ------------------------------------------------------------------ pager

/// One tile per workspace, in wire order. Plasma's pager: the current desktop
/// is accented, an occupied one is a glass lozenge in primary ink, and an
/// empty one is recessed (no fill, dim ink). No tile has an outline: the
/// pointer lifts the glass under it, as it does under every bar cell.
///
/// The current desktop is the bar's *second* yellow, by explicit direction:
/// "which desktop am I on" is live state of the same kind as "which window
/// has focus", and marking one and not the other reads as an oversight. The
/// two never compete for area — the tile is 24px, the chip is a strip — and
/// nothing else on the row is allowed to join them.
fn pager<'a>(app: &'a crate::app::App, on: &crate::app::Bar) -> Element<'a, Message, Theme> {
    if let (Some(g), Some(desktops)) = (grid(app), app.grid.as_ref()) {
        return grid_pager(g, desktops, on);
    }
    let mut r = Row::new().spacing(bar::GAP).align_y(Alignment::Center);
    for ws in live_workspaces(&app.snapshot, on.output_id) {
        r = r.push(tile(ws));
    }
    r.into()
}

/// The desktop grid the pager draws under `de`: `None` elsewhere, and when the
/// compositor did not answer `get_desktop_grid`, in which case the pager is
/// the workspace row it has always been.
pub(crate) fn grid(app: &crate::app::App) -> Option<crate::pager::Grid> {
    if app.mode != crate::model::Mode::De {
        return None;
    }
    app.grid.as_ref().map(crate::pager::Grid::of)
}

/// The pager as the desktop grid (`mode "de"`, COMP-05 §7.1): the desktops
/// this bar needs, not all of them. Those are the active one of this bar's
/// output and every desktop with windows on it ([`grid_shown`]), laid out at the
/// grid's own tile size and wrapped at its `columns`. A quiet session is a
/// short row; a busy one fills the grid. A click switches to a desktop; the
/// wheel over the grid steps through all of them, empty ones included.
///
/// Same ledger as the row it replaces: the active desktop is the pager's
/// yellow, nothing else here is. Occupied desktops are the brighter ink.
fn grid_pager<'a>(
    g: crate::pager::Grid,
    desktops: &ec_ipc::DesktopGrid,
    on: &crate::app::Bar,
) -> Element<'a, Message, Theme> {
    let out = grid_output(desktops, on);
    let active = out.map(|o| o.active);
    let drawn = grid_shown(g, desktops, on);
    let (tile_w, tile_h) = g.tile(drawn.len());
    let (gap_x, gap_y) = g.gap(drawn.len());
    let mut col = Column::new().spacing(gap_y);
    for line in drawn.chunks(g.columns) {
        let mut row = Row::new().spacing(gap_x);
        for &index in line {
            row = row.push(tile_sized(
                index,
                desktop_windows(out, index) > 0,
                active == Some(index),
                tile_w,
                tile_h,
            ));
        }
        col = col.push(row);
    }
    mouse_area(container(col).align_y(Alignment::Center))
        .on_scroll(Message::PagerScroll)
        .into()
}

/// The output whose desktops this bar draws: its own, or the first one when
/// the bar was started without `--output` (a single-monitor dev run).
fn grid_output<'a>(
    desktops: &'a ec_ipc::DesktopGrid,
    on: &crate::app::Bar,
) -> Option<&'a ec_ipc::OutputDesktops> {
    desktops
        .outputs
        .iter()
        .find(|o| on.output_id != 0 && o.output == on.output_id)
        .or_else(|| desktops.outputs.first())
}

/// The windows on `index` on the output `out`, `0` when it reports none.
fn desktop_windows(out: Option<&ec_ipc::OutputDesktops>, index: usize) -> usize {
    out.and_then(|o| o.desktops.iter().find(|d| d.index == index))
        .map_or(0, |d| d.windows)
}

/// The desktops the grid draws on this bar, in number order: the active one of
/// this output and every desktop with windows on it. What [`grid_pager`] lays
/// out and [`strip_left`] reserves room for, so the two cannot disagree.
pub(crate) fn grid_shown(
    g: crate::pager::Grid,
    desktops: &ec_ipc::DesktopGrid,
    on: &crate::app::Bar,
) -> Vec<usize> {
    let out = grid_output(desktops, on);
    crate::pager::shown(g.count(), out.map(|o| o.active), |i| desktop_windows(out, i) > 0)
}

/// The workspaces worth drawing: the ones with something on them, plus the
/// one the human is standing on even when it is empty.
///
/// Ten tiles of which seven are permanently dim is a ruler, not a pager — it
/// says nothing and costs the task strip a quarter of its room. A workspace
/// whose windows are all minimized still counts: the windows are still there,
/// which is why `snapshot.windows` is consulted and not only the wire's own
/// count, whose meaning is the compositor's business and may not include
/// them.
pub fn live_workspaces(snapshot: &Snapshot, output: u64) -> impl Iterator<Item = &Workspace> {
    snapshot
        .workspaces
        .iter()
        .filter(move |ws| output == 0 || ws.output == output)
        .filter(move |ws| {
            ws.active || ws.windows > 0 || windows_on(snapshot, output).any(|w| w.workspace == Some(ws.index))
        })
}

/// The windows this bar is allowed to speak for.
///
/// One `hyperion` runs per monitor and the compositor's lists are the whole
/// desktop's, so every live list on the row is filtered here first. `output ==
/// 0` is the bar that was started without `--output` — a single-output dev run
/// — and filters nothing, because on one monitor "every window" and "my
/// windows" are the same set.
fn windows_on(snapshot: &Snapshot, output: u64) -> impl Iterator<Item = &Window> {
    snapshot
        .windows
        .iter()
        .filter(move |w| output == 0 || w.output == Some(output))
}

/// The workspace the human is standing on *on this output*.
///
/// Workspace indices are 1-based per output, so the unfiltered `find` used to
/// be able to answer with another monitor's row — and then this bar's task
/// strip drew that monitor's windows.
fn active_workspace(snapshot: &Snapshot, output: u64) -> Option<usize> {
    snapshot
        .workspaces
        .iter()
        .filter(|w| output == 0 || w.output == output)
        .find(|w| w.active)
        .map(|w| w.index)
}

fn tile(ws: &Workspace) -> Element<'_, Message, Theme> {
    tile_sized(ws.index, ws.windows > 0, ws.active, bar::PAGER_W, bar::PAGER_H)
}

/// One pager tile, `width` × `height`: the workspace row's, and the desktop
/// grid's (which is shorter when it has several rows).
///
/// Three looks, so an occupied desktop and an empty one never read alike:
/// - **active** — the `Focused` lozenge with the accent label (the one yellow);
/// - **occupied** — a `Plain` glass lozenge with primary ink;
/// - **empty** — `Latent`: no fill and no rim at rest, dim tertiary ink. The
///   pointer lifts it into the plain lozenge and brightens the label.
fn tile_sized<'a>(
    index: usize,
    occupied: bool,
    ws_active: bool,
    width: f32,
    height: f32,
) -> Element<'a, Message, Theme> {
    let tone = if ws_active {
        CellTone::Focused
    } else if occupied {
        CellTone::Plain
    } else {
        CellTone::Latent
    };
    let (rest, lit) = if ws_active {
        (color::accent_text(), color::accent_text())
    } else if occupied {
        (color::text(), color::text())
    } else {
        (color::text_tertiary(), color::text_secondary())
    };
    let face = if ws_active { font::DATA_MEDIUM } else { font::DATA };
    // No explicit colour on the label: the button hands its style's text
    // colour down to the content, so the ink follows the pointer.
    let label = text(index.to_string()).size(size::MICRO).font(face);

    let cell = button(container(label).center(Length::Fill))
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .padding(0)
        .style(move |t: &Theme, status: button::Status| {
            // The bar cell's glass lozenge and lifts, on the tile's smaller
            // squircle corner.
            let mut style = theme::glass_cell(tone, bar::RADIUS_TILE)(t, status);
            style.text_color = match status {
                button::Status::Hovered | button::Status::Pressed => lit,
                _ => rest,
            };
            theme::bare_if_glass(style)
        })
        .on_press(Message::Switch(index));
    parts::glass_ground(cell, tone, bar::RADIUS_TILE)
}

// ------------------------------------------------------------------- tasks

/// The windows the strip speaks for, in strip order: this output's, on the
/// workspace the human is standing on. What [`crate::layout::solve`] is
/// given as its chips, and what [`crate::motion::Bar`] retargets against.
///
/// Empty under `wm` (ADR 0062) — the bar is a workspace indicator there, and
/// every consumer of the strip (the solver, the chip animation, popup
/// anchoring) sees the same answer because they all come through here.
pub(crate) fn strip_windows<'a>(app: &'a crate::app::App, on: &crate::app::Bar) -> Vec<&'a Window> {
    strip_groups(app, on).into_iter().map(|g| g.rep).collect()
}

/// The strip as groups: what each chip stands for.
///
/// Under `wm` and `hybrid` every chip is one window — exactly the strip as it
/// has always been. Under `de` the windows of one application share a chip
/// (see [`crate::group`]), and a pinned app (ADR 0074) merges with its group.
/// An idle pinned chip has no members.
pub(crate) fn strip_groups<'a>(
    app: &'a crate::app::App,
    on: &crate::app::Bar,
) -> Vec<crate::group::Group<'a>> {
    use crate::group::Group;
    if !app.mode.shows_chips() {
        return Vec::new();
    }
    let snapshot = &app.snapshot;
    let active = active_workspace(snapshot, on.output_id);
    let windows: Vec<&Window> = windows_on(snapshot, on.output_id)
        .filter(|w| active.is_none() || w.workspace == active)
        .collect();
    let grouped: Vec<Group<'a>> = if app.mode == crate::model::Mode::De {
        crate::group::group(windows)
    } else {
        windows
            .into_iter()
            .map(|w| Group {
                rep: w,
                members: vec![w],
            })
            .collect()
    };
    let reps: Vec<&'a Window> = grouped.iter().map(|g| g.rep).collect();
    // Pinned apps lead, merged with their windows (ADR 0074).
    crate::pins::order(&app.pins, reps, &app.starting_pin_ids())
        .into_iter()
        .map(|rep| {
            grouped
                .iter()
                .find(|g| g.rep.handle == rep.handle)
                .cloned()
                .unwrap_or(Group {
                    rep,
                    members: Vec::new(),
                })
        })
        .collect()
}

/// What the chip drawn for `w` stands for. Elsewhere than `de` that is the one
/// window, with the bar's own answer to "is it focused".
#[cfg(test)]
pub(crate) fn tally(app: &crate::app::App, on: &crate::app::Bar, w: &Window) -> crate::group::Tally {
    if app.mode != crate::model::Mode::De || crate::pins::is_idle(w) {
        return crate::group::Tally::solo(w, focused(app, w));
    }
    tally_in(app, &strip_groups(app, on), w)
}

/// [`tally`] against groups the caller already built, so a pass over every
/// chip builds the groups once and not once per chip.
fn tally_in(app: &crate::app::App, groups: &[crate::group::Group<'_>], w: &Window) -> crate::group::Tally {
    if app.mode != crate::model::Mode::De || crate::pins::is_idle(w) {
        return crate::group::Tally::solo(w, focused(app, w));
    }
    groups.iter().find(|g| g.rep.handle == w.handle).map_or_else(
        || crate::group::Tally::solo(w, focused(app, w)),
        |g| g.tally(|m| focused(app, m)),
    )
}

/// The group a chip's representative stands for, as list rows. Empty when the
/// group is gone or is one window.
pub(crate) fn group_rows(app: &crate::app::App, on: &crate::app::Bar, key: &str) -> Vec<crate::group::Row> {
    strip_groups(app, on)
        .iter()
        .find(|g| crate::group::key_of(g.rep).as_deref() == Some(key) && g.members.len() > 1)
        .map(|g| crate::group::rows(g, |m| focused(app, m)))
        .unwrap_or_default()
}

/// The workspace the strip is drawing; a change lands the chips at once
/// rather than animating one desktop's windows into another's.
pub(crate) fn strip_workspace(app: &crate::app::App, on: &crate::app::Bar) -> Option<usize> {
    active_workspace(&app.snapshot, on.output_id)
}

/// The windows on the focused workspace — the bar's hero zone.
///
/// Click brings a window forward, sends the focused one away and brings a
/// minimized one back; middle-click closes, right-click is the menu.
/// Under `hybrid` windows are *not* grouped by `app_id`: grouping means a popup
/// list for the group, which means a second surface and a second focus path.
/// Under `de` they are (see [`crate::group`]): a group of one acts as above, a
/// group of several opens a list of its windows, and right-click is the
/// compositor's own window menu.
///
/// Every chip is drawn at the width its animation has reached, including
/// the ghosts of windows that just closed, and each carries its own trailing
/// gap scaled by its presence, so a chip arriving or leaving pushes its
/// neighbours along smoothly. The strip clips: mid-flight, a growing chip
/// and a shrinking one may briefly sum past the room, and that overlap must
/// fall under the widgets' edge rather than over it.
fn tasks<'a>(app: &'a crate::app::App, on: &'a crate::app::Bar) -> Element<'a, Message, Theme> {
    let mut r = Row::new().align_y(Alignment::Center);
    let groups = strip_groups(app, on);
    for chip in &on.motion.chips {
        let visible = chip.visible();
        if visible <= 0.0 && chip.presence.value() <= 0.0 {
            continue;
        }
        let room = chip.room();
        r = r
            .push(task_chip(
                chip,
                app.icons.for_window(&chip.window),
                visible,
                tally_in(app, &groups, &chip.window),
                app.mode == crate::model::Mode::De,
                app.spin_phase(),
            ))
            .push(Space::new().width(Length::Fixed((bar::GAP * room).round())));
    }
    if on.layout.hidden > 0 {
        r = r.push(overflow_cell(on.layout.hidden));
    }
    container(r)
        .width(Length::Fill)
        .align_x(Alignment::Start)
        .clip(true)
        .into()
}

/// Where the task strip's first chip begins, in surface-local pixels: the
/// solver's `lead`.
pub(crate) fn strip_left(app: &crate::app::App, on: &crate::app::Bar) -> f32 {
    let pager = match (grid(app), app.grid.as_ref()) {
        (Some(g), Some(desktops)) => g.size_shown(grid_shown(g, desktops, on).len()).0,
        _ => {
            let count = live_workspaces(&app.snapshot, on.output_id).count() as f32;
            (count * bar::PAGER_W + (count - 1.0).max(0.0) * bar::GAP).max(0.0)
        }
    };
    // Where the eclipse cell is going, not where it is: the solver shares out
    // the room the open (or closed) menu leaves, once, and the row carries
    // the chips along while the cell grows.
    let eclipse = crate::layout::eclipse_w(on.menu.reveal.target());
    bar::EDGE + eclipse + bar::ZONE_GAP + pager + bar::ZONE_GAP
}

/// The horizontal span of the chip a window is drawn as: `(left, right)`,
/// from the solver's targets — where the chip is going, which is where a
/// popup should hang.
///
/// `None` when the window is not on the strip at all — it is on another
/// workspace, or it fell past the end into the `+N` cell — in which case there
/// is no cell to hang a popup under and the caller falls back to the pointer.
pub fn chip_span(app: &crate::app::App, on: &crate::app::Bar, handle: u64) -> Option<(f32, f32)> {
    let index = strip_windows(app, on).iter().position(|w| w.handle == handle)?;
    let c = on.layout.chips.get(index)?;
    Some((c.x, c.x + c.width))
}

/// The horizontal span of a widget's glass, `(left, right)`; `None` when it
/// is not on the bar.
pub fn widget_span(
    app: &crate::app::App,
    on: &crate::app::Bar,
    id: &crate::widgets::WidgetId,
) -> Option<(f32, f32)> {
    let i = app.widget_cfg.order.iter().position(|w| w == id)?;
    let w = on.layout.widgets.get(i)?;
    (w.width > 0.0).then_some((w.x, w.x + w.width))
}

/// The span a drawer hangs from: the network or bluetooth widget, or the
/// tray's disclosure arrow at the right end of its core.
pub fn drawer_span(
    app: &crate::app::App,
    on: &crate::app::Bar,
    drawer: crate::app::Drawer,
) -> Option<(f32, f32)> {
    use crate::widgets::WidgetId;
    match drawer {
        crate::app::Drawer::Network => widget_span(app, on, &WidgetId::Network),
        crate::app::Drawer::Bluetooth => widget_span(app, on, &WidgetId::Bluetooth),
        crate::app::Drawer::Audio => widget_span(app, on, &WidgetId::Volume),
        crate::app::Drawer::Calendar => widget_span(app, on, &WidgetId::Clock),
        crate::app::Drawer::Battery => widget_span(app, on, &WidgetId::Battery),
        crate::app::Drawer::QuickActions => widget_span(app, on, &WidgetId::QuickActions),
        crate::app::Drawer::Progress => widget_span(app, on, &WidgetId::Progress),
        crate::app::Drawer::Power => widget_span(app, on, &WidgetId::Power),
        crate::app::Drawer::History => widget_span(app, on, &WidgetId::History),
        // A group's panel hangs from its chip, which `open_group` measured.
        crate::app::Drawer::Group => None,
        crate::app::Drawer::Overflow => {
            let (_, right) = widget_span(app, on, &WidgetId::Tray)?;
            let right = right - bar::WIDGET_X;
            Some((right - crate::widgets::tray::ARROW_FROM_RIGHT, right))
        }
    }
}

/// The span a tray item's menu hangs from: its own mark when it is pinned on
/// the bar, else the disclosure arrow its overflow drawer hung from. The
/// pointer is no answer here: it is only tracked over the bar, so a right
/// click in the drawer would read wherever it last crossed the bar.
pub fn tray_item_span(app: &crate::app::App, on: &crate::app::Bar, address: &str) -> Option<(f32, f32)> {
    let (pinned, _) = crate::widgets::tray::split(&app.radios.tray, &app.tray);
    let Some(k) = pinned
        .iter()
        .position(|&i| app.radios.tray.get(i).is_some_and(|t| t.address == address))
    else {
        return drawer_span(app, on, crate::app::Drawer::Overflow);
    };
    let (_, right) = widget_span(app, on, &crate::widgets::WidgetId::Tray)?;
    let pitch = bar::TRAY_MARK_W + bar::TRAY_GAP;
    let core_left = right - bar::WIDGET_X - bar::ARROW_W - pinned.len() as f32 * pitch;
    let left = core_left + k as f32 * pitch;
    Some((left, left + bar::TRAY_MARK_W))
}

/// The tail of a strip that ran out of room: `+3`, in the neutral ink.
///
/// It is not a chip — no icon, no accent, no press — because it stands for
/// windows rather than being one. Dropping the surplus silently was never an
/// option: a taskbar that hides windows without saying so is a taskbar that
/// loses them.
fn overflow_cell(hidden: usize) -> Element<'static, Message, Theme> {
    container(
        text(format!("+{hidden}"))
            .size(size::MICRO)
            .font(font::DATA)
            .color(color::text_tertiary()),
    )
    .width(Length::Fixed(bar::OVERFLOW_W))
    .height(Length::Fixed(bar::TASK_H))
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

/// One window chip: a glass cell (`theme::bar_cell`, the ground every widget
/// shares) `visible` wide over a face laid out once at the chip's target
/// width, so an animating chip uncovers or covers its label and never
/// re-wraps it.
/// Whether `w` holds focus: `get_focused` when it answered, else the
/// window's own flag.
pub(crate) fn focused(app: &crate::app::App, w: &crate::model::Window) -> bool {
    app.snapshot.focused.map_or(w.focused, |f| f == w.handle)
}

fn task_chip(
    chip: &crate::motion::Chip,
    icon: Icon,
    visible: f32,
    tally: crate::group::Tally,
    de: bool,
    spin: f32,
) -> Element<'_, Message, Theme> {
    let w = &chip.window;
    // A pinned app that was just started: its chip says so, and spins.
    let spin = crate::pins::is_starting(&chip.window).then_some(spin);
    let width = chip.content;
    // Focused, on screen, or put away — see the accent ledger. Only the
    // focused chip is gold; a minimized one is dimmed (`chip_face`). A group
    // is focused when any of its windows is, and away when all of them are.
    let up = !tally.minimized;
    let focused = tally.focused;
    let accent = focused && up;
    let count = chip.count.max(1);
    // Ink leads the glass: an arriving chip's face shows once there is room
    // to read it, a closing one's is gone before the edge reaches a glyph.
    let presence = chip.ink();
    let ink = parts::lead(presence);
    let swap = chip.swap.value().clamp(0.0, 1.0);
    let natural = width.max(visible).max(chip.prev.unwrap_or(0.0));
    let body: Element<'_, Message, Theme> = match chip.prev {
        // A rung change in flight: the old face fades through to the new.
        // Each takes its ink through `lead`, so the two are never both
        // legible at once — two labels on one gridline read as one garbled
        // word — and the crossover is a brief quiet, not a double exposure.
        Some(prev) if swap < 1.0 => iced::widget::stack![
            chip_face(
                w,
                icon.clone(),
                prev,
                visible,
                (accent, tally.minimized, count),
                ink * parts::lead(1.0 - swap),
                spin,
            ),
            chip_face(
                w,
                icon,
                width,
                visible,
                (accent, tally.minimized, count),
                ink * parts::lead(swap),
                spin,
            ),
        ]
        .into(),
        _ => chip_face(
            w,
            icon,
            width,
            visible,
            (accent, tally.minimized, count),
            ink,
            spin,
        ),
    };
    let body = container(body)
        .width(Length::Fixed(natural))
        .height(Length::Fixed(bar::TASK_H));
    let width = natural;
    let press = button(body)
        .width(Length::Fixed(width))
        .height(Length::Fixed(bar::TASK_H))
        .padding(0)
        .style(crate::widgets::bare);
    // A closing chip is a ghost: drawn, not pressable.
    let face: Element<'_, Message, Theme> = if chip.gone {
        press.into()
    } else {
        // The chip is a toggle: click the focused window to send it away,
        // click one that is away to bring it back. A window that is up but
        // behind another is brought forward first — sending away the window
        // you reached for is the one answer that is never wanted. `button`
        // swallows only the left press, so the middle-click close and the
        // right-click menu still reach the `mouse_area` around it.
        if crate::pins::is_idle(w) {
            // A pinned app with no window: click starts it, and there is
            // nothing to close, so no middle click.
            // A finger has no right button: a long press opens the same menu.
            parts::long_press(
                mouse_area(press.on_press(Message::LaunchPin(w.app_id.clone())))
                    .on_right_press(Message::Menu(w.handle)),
                Message::Menu(w.handle),
            )
            .into()
        } else {
            let click = match crate::group::click(de, &tally, w.handle) {
                crate::group::Click::Open(h) => Message::GroupOpen(h),
                crate::group::Click::Focus(h) => Message::Focus(h),
                crate::group::Click::Toggle(h) => Message::ToggleMinimize(h),
            };
            let area = mouse_area(press.on_press(click))
                .on_middle_press(Message::CloseChip(w.handle))
                .on_right_press(Message::Menu(w.handle));
            let area = if de && count == 1 {
                area.on_enter(Message::ChipHover(Some(w.handle)))
                    .on_exit(Message::ChipHover(None))
            } else {
                area
            };
            parts::long_press(area, Message::Menu(w.handle)).into()
        }
    };
    let tone = if accent {
        theme::CellTone::Focused
    } else if tally.minimized {
        theme::CellTone::Away
    } else {
        theme::CellTone::Plain
    };
    parts::glass_cell_faded(face, width, visible, tone, ClipEdge::Left, presence)
}

/// One face of a window chip, laid out at the content width `width` and drawn
/// at `alpha` of its ink.
///
/// A labelled face is laid out once at its content width and read from a
/// left gridline, so the moving edge uncovers or covers it and never
/// re-wraps it. An iconic face has no text to reflow, so it centres in the
/// width on screen (`visible`) and glides with the edge instead of jumping to
/// the centre of where the chip is going.
fn chip_face(
    w: &Window,
    icon: Icon,
    width: f32,
    visible: f32,
    (accent, minimized, count): (bool, bool, usize),
    alpha: f32,
    spin: Option<f32>,
) -> Element<'_, Message, Theme> {
    // Gold for focus, white for on screen, dimmed for put away. A chip whose
    // app is starting is the one live thing on the strip, so it wears the
    // accent on its words, as the start menu's strip does.
    // A group that holds the focused window keeps the focused glass and its
    // weight, but its words stay white: the group list's focused title is the
    // one gold on screen while it is open, and two yellows read as two states.
    let (tint, face, icon_alpha) = if spin.is_some() || (accent && count <= 1) {
        (color::accent_text(), font::UI_MEDIUM, alpha)
    } else if accent {
        (color::text(), font::UI_MEDIUM, alpha)
    } else if crate::pins::is_idle(w) {
        // A pinned app with no window is not put away, it is waiting: the app's
        // own colours at full strength, the label a step quieter. The ghost
        // rim of the Away cell already says it is idle; a 40% icon read as
        // washed out, most of all on light glass.
        (color::text_secondary(), font::UI, alpha)
    } else if minimized {
        (color::text_tertiary(), font::UI, alpha * color::DIM)
    } else {
        (color::text(), font::UI, alpha)
    };
    // The rung is this chip's own business: the width it got buys a rung,
    // and the words this window wants to say decide whether it can use it.
    // A group has no one title: it says the application and how many.
    let group_text = (count > 1).then(|| crate::group::chip_text(w, count));
    let detail = match group_text.as_deref() {
        Some(t) => chip_detail(t, t, width),
        // A pin with no window is a mark, never words, even while its chip is
        // still closing from "Starting…": the title would otherwise show for a
        // moment on the way down.
        None if crate::pins::is_idle(w) && spin.is_none() => Detail::Icon,
        None => chip_detail(w.label(), w.name(), width),
    };
    let mut face_row = Row::new().spacing(bar::GAP + bar::GAP).align_y(Alignment::Center);
    if detail != Detail::Bare {
        face_row = face_row.push(icon_view(icon, icon_alpha));
    }
    // The second rung says the application, the first says the document: three
    // terminals condense to three `kitty`s rather than three copies of the
    // same truncated path. Neither is ever cut — `rung` already promised that
    // whichever of the two is chosen fits whole.
    let label: Option<std::borrow::Cow<'_, str>> = match (detail, group_text) {
        (Detail::Full | Detail::Name, Some(t)) => Some(t.into()),
        (Detail::Full, None) => Some(w.label().into()),
        (Detail::Name, None) => Some(w.name().into()),
        (Detail::Icon | Detail::Bare, _) => None,
    };
    let labelled = label.is_some();
    if let Some(label) = label {
        if let Some(phase) = spin {
            face_row = face_row.push(parts::spinner(phase, color::text_secondary().scale_alpha(alpha)));
        }
        face_row = face_row.push(
            text(label)
                .size(size::BODY_SMALL)
                .color(tint.scale_alpha(alpha))
                .font(face)
                // `whole_width` is an estimate: a label a hair wider than it
                // runs under the glass's clip rather than folding in two.
                .wrapping(iced::widget::text::Wrapping::None),
        );
    }
    // A group squeezed to its icon still says how many, beside it.
    if count > 1 && detail == Detail::Icon {
        face_row = face_row.push(
            text(count.to_string())
                .size(size::MICRO)
                .font(font::DATA)
                .color(color::text_secondary().scale_alpha(alpha)),
        );
    }
    // Labelled chips are read from a left gridline; iconic ones are marks and
    // centre, which is what keeps a row of them from looking like a row of
    // chips that lost their words.
    let (align, pad, laid) = if labelled {
        (Alignment::Start, bar::CELL_X, width)
    } else {
        (Alignment::Center, 0.0, visible)
    };
    container(face_row)
        .width(Length::Fixed(laid))
        .height(Length::Fixed(bar::TASK_H))
        .align_x(align)
        .align_y(Alignment::Center)
        .padding([0.0, pad])
        .into()
}

// -------------------------------------------------------------- context menu

/// The menu's width. Fixed, because a popup's size is given to the compositor
/// when the surface is created and cannot be negotiated from the layout pass.
pub const MENU_W: u32 = menu::W as u32;

/// The popup size that fits `items`. `app::open_menu` asks for this and the
/// view must agree with it exactly, or the menu clips its own last line.
///
/// It takes the items and not a count because the separator above `Close` is
/// height too: a menu whose destructive row is fenced off is nine pixels
/// taller than one whose rows are all alike, and only the items know which
/// this is.
pub fn menu_height(items: &[crate::app::Item]) -> u32 {
    let rows = items.len() as f32 * menu::ROW_H;
    let rules = separators(items) as f32 * menu::SEP_H;
    (rows + rules + 2.0 * menu::PAD).ceil() as u32
}

/// How many separators [`context_menu`] will draw. One, above `Close`, unless
/// `Close` is the only thing on the menu and has nothing to be fenced from.
fn separators(items: &[crate::app::Item]) -> usize {
    let close = items.iter().position(|i| matches!(i, crate::app::Item::Close));
    usize::from(matches!(close, Some(at) if at > 0))
}

/// The right-click menu: one verb per line, each led by a mark, and the
/// destructive one fenced off below a hairline.
///
/// Everything on it is a thing that can be done to *this* window, and the
/// wording is the action and not the state — "Minimize" sends it away,
/// "Unminimize" brings it back, so the line says what the click will do.
///
/// ## Shape
///
/// A menu is not a pane and has no hero; what it has instead is a **mark
/// rail** — every row leads with a 13px stand-in mark on one left-hand
/// gridline, so the list is scanned down the marks and not read word by word.
/// That rail plus the hairline above `Close` are the whole of its structure,
/// and they are what keep six identical rows from being six identical rows:
/// the verbs are a lit group, the separator is air, and `Close` is alone and
/// in `DANGER` beneath it.
///
/// ## The accent ledger
///
/// **Nothing here is yellow.** On the bar, yellow means focus (the
/// module's accent ledger); a menu shows no window's state, only offers to change
/// it, so spending the accent on a hover or a heading would be decoration —
/// exactly what the style spec forbids. The pointer is answered with a white
/// lift, `Close` with a red one, and that is all the colour the menu owns.
fn context_menu(handle: u64, items: &[crate::app::Item], radius: f32) -> Element<'static, Message, Theme> {
    let mut rows = Column::new();
    for item in items {
        if matches!(item, crate::app::Item::Close) && separators(items) > 0 {
            rows = rows.push(parts::menu_separator());
        }
        rows = rows.push(menu_row(*item, handle));
    }
    // The same lit glass as any other floating surface: the menu is a sheet
    // over the wallpaper, so it gets the top edge highlight that tells the eye
    // it is lying on the blur rather than cut out of it.
    parts::lit(
        container(rows)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(menu::PAD)
            .style(theme::menu_surface(radius)),
        radius,
        color::highlight(),
    )
}

/// One verb: mark, label, and a ground that answers the pointer.
///
/// The hover is the point of the rework — a menu row that does not light up
/// under the pointer reads as a picture of a menu. It is a full-bleed rounded
/// ground rather than a border, because a border appearing and disappearing
/// under the pointer makes the text jump.
fn menu_row(item: crate::app::Item, handle: u64) -> Element<'static, Message, Theme> {
    use crate::app::Item;
    let (label, message) = match item {
        Item::Close => ("Close", Message::Close(handle)),
        Item::Minimize => ("Minimize", Message::ToggleMinimize(handle)),
        Item::Unminimize => ("Unminimize", Message::ToggleMinimize(handle)),
        Item::Mute => ("Mute", Message::Mute(handle, true)),
        Item::Unmute => ("Unmute", Message::Mute(handle, false)),
        Item::NewInstance => ("Open in new window", Message::NewInstance(handle)),
        Item::Pin => ("Pin to taskbar", Message::Pin(handle)),
        Item::Unpin => ("Unpin", Message::Unpin(handle)),
    };
    let destructive = matches!(item, Item::Close);
    let tint = if destructive {
        color::danger()
    } else {
        color::text()
    };

    let face = container(
        row![
            menu_mark(item),
            text(label)
                .size(size::BODY_SMALL)
                .color(tint)
                .font(font::UI_MEDIUM),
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
        .style(menu_row_style(destructive))
        .on_press(message)
        .into()
}

/// A menu row's ground. Borderless at rest — the rows are one group inside the
/// menu's own edge and do not each need an outline — and a flat lift under the
/// pointer, in red on the row that destroys something.
fn menu_row_style(destructive: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t: &Theme, status: button::Status| {
        let (hover, press) = if destructive {
            (color::danger_fill(), color::danger())
        } else {
            (color::lift(), color::lift_strong())
        };
        let background = match status {
            button::Status::Hovered => hover,
            button::Status::Pressed => press,
            _ => Color::TRANSPARENT,
        };
        button::Style {
            background: Some(iced::Background::Color(background)),
            text_color: color::text(),
            border: iced::border::rounded(menu::RADIUS_ROW),
            ..button::Style::default()
        }
    }
}

/// The mark that leads a menu row.
///
/// **Real icons, not stand-in rects.** Each verb is named by its freedesktop
/// action name (`window-minimize`, `audio-volume-muted`, …) and drawn from the
/// system icon theme's *symbolic* set, tinted to the menu's ink by
/// [`parts::glyph`] — the same source the bar already uses for application
/// icons, so the menu and the chips it belongs to are drawn from one place.
/// A host missing one of these standard names gets the placeholder square
/// rather than a hole in the rail.
///
/// The lookup is a filesystem walk, but a cached one (`freedesktop_icons`
/// keeps its own cache) over six fixed names, and a context menu is built at
/// most once per right-click.
fn menu_mark(item: crate::app::Item) -> Element<'static, Message, Theme> {
    use crate::app::Item;
    // Tertiary ink: a verb's mark is a quiet hint beside its label, which is
    // the one that carries the weight. Close alone is red, matching its label.
    let (name, tint) = match item {
        Item::Minimize => ("window-minimize", color::text_tertiary()),
        Item::Unminimize => ("window-restore", color::text_tertiary()),
        Item::Mute => ("audio-volume-muted", color::text_tertiary()),
        Item::Unmute => ("audio-volume-high", color::text_tertiary()),
        Item::NewInstance => ("window-new", color::text_tertiary()),
        Item::Pin => ("view-pin", color::text_tertiary()),
        Item::Unpin => ("list-remove", color::text_tertiary()),
        Item::Close => ("window-close", color::danger()),
    };
    let cell = Length::Fixed(menu::MARK);
    container(parts::mark(crate::icons::symbolic(name), menu::MARK, tint))
        .width(cell)
        .height(cell)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// The icon square. A miss draws the placeholder rather than a hole, and a
/// `secret` window is handed [`Icon::Placeholder`] by `Icons::for_window`
/// before it ever gets here.
fn icon_view(icon: Icon, alpha: f32) -> Element<'static, Message, Theme> {
    icon_view_sized(icon, size::ICON, alpha)
}

/// [`icon_view`] at `side` px square: a group's list sets its icons by density.
fn icon_view_sized(icon: Icon, side: f32, alpha: f32) -> Element<'static, Message, Theme> {
    let square = Length::Fixed(side);
    match icon {
        Icon::Svg(path) => svg(svg::Handle::from_path(path))
            .width(square)
            .height(square)
            .opacity(alpha)
            .into(),
        Icon::Raster(handle) => image(handle).width(square).height(square).opacity(alpha).into(),
        // A rounded square on the reference panes' 6px-on-18px placeholder
        // scale, so a missing icon still reads as a member of this row.
        Icon::Placeholder => container(Space::new())
            .width(square)
            .height(square)
            .style(move |_t: &Theme| container::Style {
                background: Some(iced::Background::Color(color::control_off().scale_alpha(alpha))),
                border: iced::Border {
                    color: color::border().scale_alpha(alpha),
                    width: bar::HAIRLINE,
                    radius: bar::RADIUS_ICON.into(),
                },
                ..container::Style::default()
            })
            .into(),
    }
}

/// Cut a label to `max` characters, on a character boundary, with an
/// ellipsis. Never logs, never allocates more than the result.
pub(crate) fn elide(label: &str, max: usize) -> String {
    if label.chars().count() <= max {
        return label.to_owned();
    }
    let mut out: String = label.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

// ----------------------------------------------------------------- drawers

/// A drawer's width. Fixed for the same reason the menu's is: a popup's pixel
/// size is handed to the compositor when the surface is created and cannot be
/// renegotiated from the layout pass.
pub const DRAWER_W: u32 = drawer::W as u32;

/// A scroll region's widget id and the message that reports its offset.
pub(crate) type ScrollBy = (&'static str, fn(f32) -> Message);

/// A drawer under construction: its head, its rows, and the height they add
/// up to, kept together so the arithmetic that sizes the popup and the column
/// that fills it are one computation and cannot disagree.
pub(crate) struct Sheet {
    head: Element<'static, Message, Theme>,
    rows: Vec<Element<'static, Message, Theme>>,
    height: f32,
}

impl Sheet {
    pub(crate) fn new(head: Element<'static, Message, Theme>, head_h: f32) -> Self {
        Self {
            head,
            rows: Vec::new(),
            height: head_h + 2.0 * drawer::PAD,
        }
    }

    pub(crate) fn row(&mut self, row: Element<'static, Message, Theme>) {
        self.rows.push(row);
        self.height += drawer::ROW_H;
    }

    pub(crate) fn current(&mut self, row: Element<'static, Message, Theme>) {
        self.rows.push(row);
        self.height += drawer::CURRENT_H;
    }

    /// A section's label strip, [`drawer::HEAD_H`] tall, mid-sheet.
    pub(crate) fn section(&mut self, label: &str) {
        self.rows.push(parts::drawer_sheet_head(label));
        self.height += drawer::HEAD_H;
    }

    /// A free-form block of `height` pixels, for a drawer whose body is a
    /// layout and not a list of rows (the calendar's two columns).
    pub(crate) fn block(&mut self, body: Element<'static, Message, Theme>, height: f32) {
        self.rows.push(body);
        self.height += height;
    }

    pub(crate) fn rule(&mut self) {
        self.rows.push(parts::drawer_rule());
        self.height += menu::SEP_H;
    }

    /// Rows only, no head and no padding: a run of rows to be added to a
    /// sheet with [`Sheet::append`] or [`Sheet::scrolled`].
    pub(crate) fn run() -> Self {
        Self {
            head: iced::widget::Space::new().into(),
            rows: Vec::new(),
            height: 0.0,
        }
    }

    /// The rows of `run`, in place.
    pub(crate) fn append(&mut self, run: Sheet) {
        self.rows.extend(run.rows);
        self.height += run.height;
    }

    /// The rows of `run` in a scrolling region no taller than `cap`: a drawer
    /// whose list can outgrow the surface it is held in stays inside it, and
    /// the rest is a scroll away. A run that fits is added in place. With
    /// `by`, the region has that widget id (so it can be scrolled from
    /// outside) and reports where it was scrolled to.
    pub(crate) fn scrolled(&mut self, run: Sheet, cap: f32, by: Option<ScrollBy>) {
        if run.height <= cap {
            if by.is_some() {
                // The lane the scrollbar would take stays, so rows keep their
                // width whether or not the run overflows.
                let mut col = Column::new();
                for r in run.rows {
                    col = col.push(r);
                }
                self.rows.push(
                    container(col)
                        .padding(iced::Padding::ZERO.right(drawer::PAD))
                        .into(),
                );
                self.height += run.height;
            } else {
                self.append(run);
            }
            return;
        }
        let cap = cap.max(drawer::ROW_H);
        let mut col = Column::new();
        for r in run.rows {
            col = col.push(r);
        }
        let mut region =
            iced::widget::scrollable(container(col).padding(iced::Padding::ZERO.right(drawer::PAD)))
                .direction(iced::widget::scrollable::Direction::Vertical(
                    iced::widget::scrollable::Scrollbar::new()
                        .width(drawer::METER_H)
                        .scroller_width(drawer::METER_H),
                ))
                .style(ec_ui::theme::eclipse_scrollable)
                .width(Length::Fill)
                .height(Length::Fixed(cap));
        if let Some((id, on_scroll)) = by {
            region = region.id(id).on_scroll(move |v| on_scroll(v.absolute_offset().y));
        }
        self.rows.push(region.into());
        self.height += cap;
    }

    /// Whether `run` would be a scrolling region in `cap`.
    pub(crate) fn overflows(run: &Sheet, cap: f32) -> bool {
        run.height > cap
    }

    /// The height so far.
    pub(crate) fn used(&self) -> f32 {
        self.height
    }
}

/// The popup height `which` needs right now. `app::open_drawer` sizes the
/// surface from this and `app::reflow` reopens it when it changes; both read
/// the same [`Sheet`] the view draws.
pub fn drawer_height(app: &crate::app::App, which: crate::app::Drawer) -> u32 {
    // The group's cards are sized when it opens, from state that does not
    // need the bar (this is asked while the bar is lifted out of the map, as
    // the frame clock steps its slide).
    if which == crate::app::Drawer::Group {
        return app
            .group
            .as_ref()
            .map_or((group_list::HEAD_H + 2.0 * drawer::PAD) as u32, |g| g.geom.height);
    }
    sheet(app, which).height.ceil() as u32
}

fn sheet(app: &crate::app::App, which: crate::app::Drawer) -> Sheet {
    match which {
        crate::app::Drawer::Network => crate::widgets::network::sheet(app),
        crate::app::Drawer::Bluetooth => crate::widgets::bluetooth::sheet(app),
        crate::app::Drawer::Overflow => crate::widgets::tray::sheet(app),
        crate::app::Drawer::Audio => crate::widgets::volume::sheet(app),
        crate::app::Drawer::Calendar => crate::widgets::clock::sheet(app),
        crate::app::Drawer::Battery => crate::widgets::battery::sheet(app),
        crate::app::Drawer::QuickActions => crate::widgets::quick_actions::sheet(app),
        crate::app::Drawer::Progress => crate::widgets::progress::sheet(app),
        crate::app::Drawer::Power => crate::widgets::power::sheet(app),
        crate::app::Drawer::History => crate::widgets::history::sheet(app),
        crate::app::Drawer::Group => group_sheet(app),
    }
}

/// The bar with a radio drawer out: the start menu's mechanism with the panel
/// hung under its own cell instead of the bar's left end.
///
/// One sheet in the shape of the pill and the panel together
/// ([`parts::shaped_sheet`] with `panel_x` at the cell's anchor, a fillet on
/// both sides), the pill's row on it and the panel cut to however much of it
/// the surface holds. It rolls out from the pill's edge — down from a top
/// bar, up from a bottom bar — so the drawer reads as the bar's own pill
/// growing, not a popup beside it. The ground is the bar's tint, so there is
/// one material; the rows lay light lozenges on it.
fn drawer_sheet<'a>(
    app: &'a crate::app::App,
    on: &'a crate::app::Bar,
    pill_row: Element<'a, Message, Theme>,
) -> Element<'a, Message, Theme> {
    let top = app.edge == crate::conn::BarPosition::Top;
    let which = match on.drawer.which() {
        Some(crate::drawer::DrawerKind::Bluetooth) => crate::app::Drawer::Bluetooth,
        Some(crate::drawer::DrawerKind::Audio) => crate::app::Drawer::Audio,
        Some(crate::drawer::DrawerKind::Calendar) => crate::app::Drawer::Calendar,
        Some(crate::drawer::DrawerKind::Battery) => crate::app::Drawer::Battery,
        Some(crate::drawer::DrawerKind::QuickActions) => crate::app::Drawer::QuickActions,
        Some(crate::drawer::DrawerKind::Progress) => crate::app::Drawer::Progress,
        Some(crate::drawer::DrawerKind::Power) => crate::app::Drawer::Power,
        Some(crate::drawer::DrawerKind::History) => crate::app::Drawer::History,
        Some(crate::drawer::DrawerKind::Group) => crate::app::Drawer::Group,
        _ => crate::app::Drawer::Network,
    };
    let anchor = on.drawer.anchor_x();
    let Sheet { head, rows, height } = sheet(app, which);
    let extent = on.drawer.extent(height.ceil() as u32) as f32;
    // A compositor that joins panes (ADR 0130) draws the pill and the panel as
    // one glass shape, so the client paints no sheet of its own over it, only
    // the tint on the same outline. Without joins the panes would draw apart,
    // so the old client-painted sheet, with its own fillet, stays.
    let joined = ec_ui::glass::joins_available();
    let shape = SheetShape {
        pill_h: bar::PILL_H,
        panel_x: anchor,
        panel_w: on.drawer.width(),
        radius: app.bar_radius,
        fillet: if joined { pane::JOIN_FILLET } else { app.bar_radius },
        edge: if top { SheetEdge::Top } else { SheetEdge::Bottom },
    };
    // Both halves keep the compositor pane that the bar's own pill has at
    // rest (`bar_row`), so the glass under the sheet is the same with a drawer
    // out as without one. Without the pill's pane the compositor has nothing
    // under the tint and the whole bar reads lighter (ADR 0081: panes replace
    // the layer's whole-surface blur). The drawer's panel gets one too, so the
    // sheet is one material, not glass on the pill and a bare tint on the
    // drawer.
    let pill = container(pill_row)
        .width(Length::Fill)
        .height(Length::Fixed(bar::PILL_H));
    let pill = card_pane(joined, pill, app.bar_radius);
    // The panel's body is always laid out at full height and cut by the
    // container, so the rows never reflow while the sheet opens: they are
    // uncovered, from the pill's side outward.
    // The rows come in over the last of the slide and go over the first of
    // the close (`motion::content_alpha`), a function of the reveal alone.
    let rows = ec_ui::widget::Dissolve::new(
        parts::drawer_body(head, rows),
        on.drawer.content_alpha(),
        color::base(),
        color::sheet_tint(),
    )
    .radius(app.bar_radius);
    let body = container(rows)
        .width(Length::Fixed(on.drawer.width()))
        .height(Length::Fixed(height));
    let panel = container(body)
        .width(Length::Fixed(on.drawer.width()))
        .height(Length::Fixed(extent))
        .align_y(if top { Alignment::Start } else { Alignment::End })
        .clip(true);
    let panel = card_pane(joined, panel, app.bar_radius);
    let panel = Row::new()
        .push(Space::new().width(Length::Fixed(anchor)))
        .push(panel);
    let col = if top {
        Column::new().push(pill).push(panel)
    } else {
        Column::new().push(panel).push(pill)
    };
    let col = container(col)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_y(if top { Alignment::Start } else { Alignment::End });
    let ground = ground(app, shape, extent);
    if joined {
        let (pill_layer, panel_layer) = drawer_glass(
            app,
            anchor,
            on.drawer.width(),
            extent,
            top,
            // A panel flush with either end of the pill shares that end's
            // corner with it (the clamp puts a calendar at the pill's right
            // end), so it is tucked like the launcher's: the two corner arcs
            // coincide, where a radius-deep tuck leaves a notch between them.
            anchor <= SIDE_FLUSH_EPS || anchor + on.drawer.width() >= on.width - SIDE_FLUSH_EPS,
        );
        return stack![ground, pill_layer, panel_layer, col]
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }
    stack![ground, col]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// How far under the pill's top edge the launcher's panel begins, logical px
/// (see `drawer_glass`). Past `(PILL_H - TASK_H) / 2 = 3`, so the pill's cells
/// are not inside the panel.
const LAUNCHER_TUCK_GAP: f32 = 5.0;

/// How near a drawer's side must be to the pill's end to count as flush with
/// it, logical px (`panel_left` rounds to whole px).
const SIDE_FLUSH_EPS: f32 = 0.5;

/// A drawer half's own compositor pane, or the bare content when the glass is
/// the joined shape's (ADR 0130). With joins the pill and the panel are drawn
/// once, as members of one shape (`drawer_glass`); a second, plain pane over
/// each was a second glass with its own bend, smoke and rim covering the
/// joined one, which is why the drawer read as a flat box with a rim of its
/// own and the join showed two concentric edges. Without joins the half keeps
/// the pane the bar's pill has at rest.
fn card_pane<'a>(
    joined: bool,
    content: impl Into<Element<'a, Message, Theme>>,
    radius: f32,
) -> Element<'a, Message, Theme> {
    if joined {
        content.into()
    } else {
        ec_ui::widget::glass_card(content, CellTone::Plain, radius)
    }
}

/// The glass of a drawer hung off the bar, as two panes the compositor joins
/// into one shape (ADR 0130): the bar's pill, published by its pane index, and
/// the panel, which joins to it with a concave fillet.
///
/// The panel's pane begins `tuck` px above the pill's free edge (below it on a
/// bottom bar), so the two boxes overlap by `tuck`, the panel's corner radius:
/// its own rounded top corners sit inside the pill and never show a notch
/// under it. The layers are stacked in the order they are drawn, the pill
/// first, because the join reads the pill's index from the frame.
fn drawer_glass<'a>(
    app: &crate::app::App,
    panel_x: f32,
    panel_w: f32,
    extent: f32,
    top: bool,
    flush: bool,
) -> (Element<'a, Message, Theme>, Element<'a, Message, Theme>) {
    let joint = ec_ui::glass::Joint::default();
    let pill = ec_ui::widget::glass_card_linked(
        Space::new()
            .width(Length::Fill)
            .height(Length::Fixed(bar::PILL_H)),
        CellTone::Plain,
        app.bar_radius,
        CardLink {
            publish: Some(joint.clone()),
            ..pill_link()
        },
    );
    // The launcher's panel is tucked up to `LAUNCHER_TUCK_GAP` px under the
    // pill's top edge, so its top-left corner (the pill's own radius, at the
    // pill's own x) lies on the pill's upper-left quarter-arc to within a
    // fraction of a pixel (the arcs differ by under half a physical px at the
    // gap). The union is then that arc and the panel's straight left side from
    // the pill's centre line down: no notch where the pill's lower arc turns
    // away from a corner that began lower, and no extra member to seam. The gap
    // is the least that keeps the panel's top below the pill's cells (they sit
    // `(PILL_H - TASK_H) / 2` px under it): a cell the panel contains would
    // become the panel's cell, not the pill's, and change its look. It also
    // keeps the pill, not the panel, the nearer member along the top, so the
    // pill keeps its own rim there.
    let tuck = if flush {
        bar::PILL_H - LAUNCHER_TUCK_GAP
    } else {
        app.bar_radius.min(bar::PILL_H)
    };
    let panel = ec_ui::widget::glass_card_linked(
        Space::new()
            .width(Length::Fixed(panel_w))
            .height(Length::Fixed(tuck + extent)),
        CellTone::Plain,
        app.bar_radius,
        CardLink {
            join: Some((joint, pane::JOIN_FILLET)),
            ..CardLink::default()
        },
    );
    let beside = Row::new()
        .push(Space::new().width(Length::Fixed(panel_x)))
        .push(panel);
    let rest = Space::new().height(Length::Fixed(bar::PILL_H - tuck));
    let (pill_at, panel_at) = if top {
        (
            container(pill).width(Length::Fill).height(Length::Fill),
            container(Column::new().push(rest).push(beside))
                .width(Length::Fill)
                .height(Length::Fill),
        )
    } else {
        (
            container(pill)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Alignment::End),
            container(Column::new().push(beside).push(rest))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(Alignment::End),
        )
    };
    (pill_at.into(), panel_at.into())
}

/// A tray drawer.
///
/// ## Shape
///
/// Not a menu and not a pane. The two radio drawers share one anatomy, top to
/// bottom, and no two neighbours in it share a silhouette:
///
/// 1. **Switch head** — the micro label and the radio's toggle, on a strip
///    taller than a row.
/// 2. **Hero** — what the radio is on *now*, two lines tall with a larger
///    mark and its own Disconnect, so it cannot be read as the first item of
///    the list under it.
/// 3. **Choices** — a flat list of names, one line each, nothing on them but
///    a lock where joining needs a secret. No strength, band or rate: those
///    are Settings → Network's, and a list that ranks itself by signal is a
///    list that reorders under the pointer.
/// 4. **The way out** — a quiet link to the full pane, behind a hairline.
///
/// The overflow drawer is the plain heading over a mark rail of whatever the
/// tray did not pin, each with its reading at the right.
///
/// ## The accent ledger
///
/// - **Wi-fi, bluetooth:** the one yellow is the switch's lit track — the
///   radio being on is the drawer's live state. Whatever it is connected to
///   is [`color::connected()`] blue, and never the accent. The drawers draw
///   their own glyphs through `widgets::network::glyph` rather than the bar's
///   `network_mark` and `bluetooth_mark`, which are the white ink ramp: on
///   the bar a link is a state, not a live value, and the widgets' one
///   yellow belongs to the visualizer.
/// - **Overflow:** no yellow at all. It is a shelf of other applets' doors;
///   the state behind each one is that applet's drawer's to colour.
fn drawer_view(app: &crate::app::App, which: crate::app::Drawer) -> Element<'static, Message, Theme> {
    let Sheet { head, rows, .. } = sheet(app, which);
    parts::drawer_frame(app.menu_radius, head, rows)
}

/// The name a group's head gives its application: the last component of the
/// app id, capitalised (`org.eclipseos.apotheosis` reads `Apotheosis`). The
/// desktop entry's own name would be better, but reading it is file I/O the
/// bar does not do on a click.
pub(crate) fn app_name(app_id: &str) -> String {
    let last = app_id.rsplit('.').next().unwrap_or(app_id).trim();
    let mut chars = last.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Window".to_owned(),
    }
}

/// The head's count reading.
fn count_text(n: usize) -> String {
    format!("{n} windows")
}

/// One window of a group's cards: the row the list's behaviour is decided on,
/// and what the card shows beyond it.
pub(crate) struct GroupItem {
    pub row: crate::group::Row,
    pub icon: Icon,
    pub state: Option<ec_ui::widget::WindowState>,
}

/// A group as its drawer shows it: the head's application and its windows.
pub(crate) struct GroupList {
    /// The head's name, from [`app_name`] of the representative's app id.
    pub name: String,
    pub icon: Icon,
    pub items: Vec<GroupItem>,
}

/// A window state's mark on its card: the state's symbolic icon, in its ink.
/// A theme missing the icon gets the placeholder square, which keeps the slot.
fn state_badge(state: ec_ui::widget::WindowState) -> Option<Element<'static, Message, Theme>> {
    let (name, ink) = parts::window_state_icon(state)?;
    Some(parts::mark(crate::icons::symbolic(name), group_list::BADGE, ink))
}

/// How many characters of a title a card's header holds, for `card_w`.
pub(crate) fn title_chars(card_w: f32) -> usize {
    let room = card_w
        - 2.0 * group_list::CARD_PAD
        - group_list::CARD_ICON
        - 2.0 * drawer::MARK_GAP
        - group_list::CLOSE;
    (room / group_list::CHAR_W).floor().max(4.0) as usize
}

/// The group of `key` on `bar`'s strip, as its drawer shows it. `None` when the
/// group is gone or is one window.
pub(crate) fn list_of(app: &crate::app::App, bar: &crate::app::Bar, key: &str) -> Option<GroupList> {
    let group = strip_groups(app, bar)
        .into_iter()
        .find(|g| crate::group::key_of(g.rep).as_deref() == Some(key) && g.members.len() > 1)?;
    let rows = crate::group::rows(&group, |m| focused(app, m));
    let items = rows
        .into_iter()
        .zip(group.members.iter())
        .map(|(row, w)| {
            let playing = !app.streams.is_empty()
                && w.pid
                    .is_some_and(|pid| !crate::audio::streams_for(&app.streams, pid).is_empty());
            let state = if app.urgent.contains(&w.handle) {
                Some(ec_ui::widget::WindowState::Attention)
            } else if playing {
                Some(ec_ui::widget::WindowState::Playing)
            } else if row.minimized {
                Some(ec_ui::widget::WindowState::Minimized)
            } else if row.focused {
                Some(ec_ui::widget::WindowState::Focused)
            } else {
                None
            };
            GroupItem {
                icon: app.icons.for_window(w),
                state,
                row,
            }
        })
        .collect();
    Some(GroupList {
        name: app_name(&group.rep.app_id),
        icon: app.icons.for_window(group.rep),
        items,
    })
}

/// The room a group drawer may take on `bar`, logical px: the surface's width,
/// and the output's height less a bar's worth at each end.
pub(crate) fn group_room(bar: &crate::app::Bar, output_h: Option<f32>) -> (f32, f32) {
    (bar.width, output_h.map_or(900.0, |h| h - 2.0 * bar::HEIGHT))
}

/// A debug-only preview (`HYPERION_PREVIEW_THUMBS`): fill every slot with a flat
/// colour stand-in for the compositor's thumbnail, so a layout capture reads as
/// what the cards look like with their live thumbnails drawn. Release builds
/// never have it.
fn thumb_standin() -> bool {
    cfg!(debug_assertions) && std::env::var_os("HYPERION_PREVIEW_THUMBS").is_some()
}

/// `HYPERION_PREVIEW_UNDRAWN=<card>` (debug only, with the stand-ins): that
/// card is one the compositor did not draw, so its placeholder shows.
fn preview_undrawn(i: usize) -> bool {
    cfg!(debug_assertions)
        && std::env::var("HYPERION_PREVIEW_UNDRAWN")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            == Some(i)
}

/// A thumbnail slot's filler for window `i`: a quiet glass slot with the
/// application's icon (a window the compositor did not draw: protected, or no
/// compositor at all), or in the preview a flat colour for each window.
fn slot_filler(icon: Icon, i: usize, alpha: f32) -> Element<'static, Message, Theme> {
    if thumb_standin() && !preview_undrawn(i) {
        let tints = [
            color::connected(),
            color::ok(),
            color::accent(),
            color::danger(),
            color::neutral(),
        ];
        let tint = tints[i % tints.len()].scale_alpha(0.55 * alpha);
        return container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_t: &Theme| container::Style {
                background: Some(iced::Background::Color(tint)),
                border: iced::border::rounded(group_list::THUMB_RADIUS),
                ..container::Style::default()
            })
            .into();
    }
    container(icon_view_sized(icon, group_list::PLACEHOLDER_ICON, alpha))
        .center(Length::Fill)
        .style(move |_t: &Theme| container::Style {
            background: Some(iced::Background::Color(color::cell())),
            border: iced::Border {
                color: color::cell_rim(),
                width: ec_ui::tokens::space::HAIRLINE,
                radius: group_list::THUMB_RADIUS.into(),
            },
            ..container::Style::default()
        })
        .into()
}

/// The scrolling region's widget id, so the keyboard can scroll it.
pub(crate) const GROUP_LIST: &str = "eclipse-group-list";

/// The group drawer's sheet (`mode "de"`): the head, and under it the windows
/// as glass cards, each a header line over a 16:10 slot the compositor draws
/// the live thumbnail in.
///
/// ## Shape
///
/// A drawer, so the glass is the compositor's: the bar's pill and this panel
/// are one joined shape (see [`drawer_sheet`]), and each card is a glass cell of
/// the family the power drawer's rows are. Three silhouettes, no two alike: the
/// head strip (a small tracked label and a count), the cards (rounded glass
/// with a header and a picture), and inside each the picture's own 16:10
/// rectangle, which is the compositor's. One to four windows are one row;
/// more wrap to a grid of three columns that scrolls past two rows, with the
/// next row peeking under the edge.
///
/// The thumbnails are drawn *over* the cards by the compositor and are
/// input-transparent, so a card's hover ground lives in its padding and its
/// header; a window the compositor did not draw (protected) shows the
/// application's icon on a quiet glass slot instead.
///
/// ## The accent ledger
///
/// The focused window's *title* is the drawer's one yellow, as the focused
/// chip's label is on the strip. The focused card's glass is the focused-chip
/// glass and no chip, icon or cross is accented.
pub(crate) fn group_sheet(app: &crate::app::App) -> Sheet {
    let empty = || Sheet::new(Space::new().into(), group_list::HEAD_H);
    let Some(open) = app.group.as_ref() else {
        return empty();
    };
    let Some(list) = app
        .bars
        .get(&open.owner)
        .and_then(|bar| list_of(app, bar, &open.key))
    else {
        return empty();
    };
    let g = open.geom;
    let n = list.items.len();
    let chars = title_chars(g.card_w);
    let count = count_text(n);
    let name_room = g.width
        - 2.0 * drawer::ROW_X
        - group_list::HEAD_ICON
        - 2.0 * drawer::MARK_GAP
        - count.chars().count() as f32 * group_list::HEAD_CHAR_W;
    let name_chars = (name_room / group_list::HEAD_CHAR_W).floor().max(4.0) as usize;
    let head = parts::group_head(
        icon_view_sized(list.icon.clone(), group_list::HEAD_ICON, 1.0),
        &elide(&list.name, name_chars),
        &count,
    );

    let mut grid = Column::new().spacing(group_list::CARD_GAP);
    for (r, chunk) in list.items.chunks(g.cols).enumerate() {
        let mut line = Row::new().spacing(group_list::CARD_GAP);
        for (c, item) in chunk.iter().enumerate() {
            let i = r * g.cols + c;
            let h = item.row.handle;
            let msgs = row_messages(&item.row, i);
            let alpha = if item.row.minimized { color::DIM } else { 1.0 };
            let undrawn = open.drawn.as_ref().is_none_or(|d| !d.contains(&h));
            let slot: Element<'static, Message, Theme> = if undrawn || thumb_standin() {
                slot_filler(item.icon.clone(), i, alpha)
            } else {
                Space::new().into()
            };
            line = line.push(parts::window_card(parts::WindowCard {
                icon: icon_view_sized(item.icon.clone(), group_list::CARD_ICON, alpha),
                cross: parts::mark(
                    crate::icons::symbolic("window-close"),
                    group_list::CROSS,
                    color::text_secondary(),
                ),
                title: elide(&item.row.title, chars),
                badge: item.state.and_then(state_badge),
                focused: item.row.focused,
                minimized: item.row.minimized,
                selected: open.highlight == Some(h),
                hot: open.hot == Some(h) || open.highlight == Some(h),
                slot,
                width: g.card_w,
                slot_w: g.slot_w,
                slot_h: g.slot_h,
                on_press: msgs.press,
                on_middle: msgs.middle,
                on_right: msgs.right,
                on_close: msgs.close,
                on_enter: msgs.enter,
            }));
        }
        grid = grid.push(line);
    }
    // A rail only where there is something to scroll: a grid that fits is a
    // plain column, so no scroller can show on cards that do not move.
    let region: Element<'static, Message, Theme> = if g.scrolls {
        // `scroll_region` places the cards' glass panes by the scroll offset and
        // cuts them to the viewport; without it they stay where they were laid out.
        ec_ui::glass::scroll_region(
            scrollable(container(grid).padding(iced::Padding {
                right: g.rail(),
                ..iced::Padding::ZERO
            }))
            .id(iced::widget::Id::new(GROUP_LIST))
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(drawer::METER_H)
                    .scroller_width(drawer::METER_H),
            ))
            .style(ec_ui::theme::eclipse_scrollable)
            .on_scroll(|v| Message::GroupScroll(v.absolute_offset().y))
            .width(Length::Fill)
            .height(Length::Fixed(g.view_h)),
        )
    } else {
        container(grid)
            .width(Length::Fill)
            .height(Length::Fixed(g.view_h))
            .into()
    };
    // Leaving the grid, as a whole, clears the hover; moving between its cards
    // is not leaving, because a card's own enter says which one is under it.
    let region = mouse_area(region).on_exit(Message::GroupRowHover(None));
    let mut s = Sheet::new(head, group_list::HEAD_H);
    s.block(region.into(), g.view_h);
    s
}

/// What each of a window row's targets sends. One function so the wiring (a
/// middle press closes, the cross closes, a right press asks for the menu) is
/// the same for the view and for the tests that pin it.
pub(crate) struct RowMessages {
    pub press: Message,
    pub middle: Message,
    pub right: Message,
    pub close: Message,
    pub enter: Message,
}

/// The messages of `row`, the `index`th of its list.
pub(crate) fn row_messages(row: &crate::group::Row, index: usize) -> RowMessages {
    let h = row.handle;
    RowMessages {
        press: press(row),
        middle: Message::GroupClose(h),
        right: Message::GroupMenu(h, index),
        close: Message::GroupClose(h),
        enter: Message::GroupRowHover(Some(h)),
    }
}

/// What a row's press does: the same as a chip's click on its window. A focused
/// window's press changes nothing and closes the list, as a chip's does.
pub(crate) fn press(row: &crate::group::Row) -> Message {
    use crate::group::Activate;
    match crate::group::activation(row) {
        Activate::Focus(h) => Message::Focus(h),
        Activate::Restore(h) => Message::ToggleMinimize(h),
        Activate::Nothing => Message::Dismiss,
    }
}

/// A tray item's own menu: its entries, in its order, on the context menu's
/// glass. The same rows and the same zero-yellow ledger as [`context_menu`]
/// — it is a menu, and a second menu style on one bar would be two.
fn tray_menu(id: &str, entries: &[crate::radio::MenuEntry], radius: f32) -> Element<'static, Message, Theme> {
    use ec_services::tray::MenuKind;
    // One checkable entry gives every item row the mark column, so the labels
    // stay on one gridline whether or not a given row is ticked.
    let marks = entries.iter().any(|e| e.checked.is_some());
    let mut rows = Column::new();
    for e in entries {
        rows = rows.push(match e.kind {
            MenuKind::Separator => parts::menu_separator(),
            // A submenu's title: the drawers' micro heading, never a button,
            // so it cannot lift under the pointer and look pressable.
            MenuKind::Header => container(parts::micro_label(&e.label))
                .height(Length::Fixed(menu::ROW_H))
                .align_y(Alignment::Center)
                .padding([0.0, menu::ROW_X])
                .into(),
            MenuKind::Item => tray_menu_row(id, e, marks),
        });
    }
    parts::lit(
        container(rows)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(menu::PAD)
            .style(theme::menu_surface(radius)),
        radius,
        color::highlight(),
    )
}

/// One pressable line of a tray menu, with its tick column when the menu has
/// one. Zero yellow: an on checkbox is state, not the one live value.
fn tray_menu_row(id: &str, e: &crate::radio::MenuEntry, marks: bool) -> Element<'static, Message, Theme> {
    let ink = if e.enabled {
        color::text()
    } else {
        color::text_tertiary()
    };
    let mut line = Row::new().spacing(menu::MARK_GAP).align_y(Alignment::Center);
    if marks {
        line = line.push(tick(e.checked, ink));
    }
    line = line.push(
        text(e.label.clone())
            .size(size::BODY_SMALL)
            .font(font::UI_MEDIUM)
            .color(ink),
    );
    let face = container(line)
        .height(Length::Fill)
        .align_y(Alignment::Center)
        .padding([0.0, menu::ROW_X]);
    let b = button(face)
        .width(Length::Fill)
        .height(Length::Fixed(menu::ROW_H))
        .padding(0)
        .style(menu_row_style(false));
    if e.enabled {
        b.on_press(Message::TrayMenuClick(id.to_owned(), e.id)).into()
    } else {
        b.into()
    }
}

/// A row's [`menu::MARK`] cell: a hard square of the row's ink when on, the
/// same square as a hairline frame when off, and empty on a row that is not
/// checkable at all — it only holds the gridline. Drawn,
/// not an icon-theme glyph: a missing `object-select` would fall back to the
/// placeholder square, and "no icon" and "on" must not look alike.
fn tick(checked: Option<bool>, ink: Color) -> Element<'static, Message, Theme> {
    let cell = Length::Fixed(menu::MARK);
    let inner = menu::MARK_INNER;
    let body: Element<'static, Message, Theme> = match checked {
        Some(true) => parts::edge_quad(Length::Fixed(inner), Length::Fixed(inner), ink),
        Some(false) => parts::outline(
            inner,
            inner,
            space::HAIRLINE,
            color::text_tertiary(),
            menu::RADIUS_TICK,
        ),
        None => Space::new().into(),
    };
    container(body)
        .width(cell)
        .height(cell)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .into()
}

/// The popup height that fits a tray item's menu, by the same arithmetic
/// [`tray_menu`] draws: a rule is [`menu::SEP_H`], every other line a row.
pub fn tray_menu_height(entries: &[crate::radio::MenuEntry]) -> u32 {
    use ec_services::tray::MenuKind;
    let lines: f32 = entries
        .iter()
        .map(|e| match e.kind {
            MenuKind::Separator => menu::SEP_H,
            MenuKind::Item | MenuKind::Header => menu::ROW_H,
        })
        .sum();
    (lines + 2.0 * menu::PAD).ceil() as u32
}

/// The longest failure reason an inline drawer error shows before it elides.
pub(crate) const DRAWER_ERR_CHARS: usize = 34;

/// The bar draws on nothing: the layer surface itself is transparent, and the
/// opaque ground is the container in [`view`].
pub fn style(_app: &crate::app::App, theme: &Theme) -> iced::theme::Style {
    iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: theme.palette().text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The title has the line: the header gives it everything but the icon,
    /// the gaps and one close-sized slot, whatever the window's state is.
    #[test]
    fn a_title_gets_the_header_not_the_state() {
        let chars = title_chars(group_list::CARD_W);
        assert!(chars >= 16, "{chars}");
        // A narrower card keeps the floor.
        assert!(title_chars(group_list::CARD_W_MIN) >= 4);
    }

    /// The popup is sized before layout, so the sum has to be the drawing.
    #[test]
    fn a_tray_menu_is_as_tall_as_its_lines() {
        use ec_services::tray::MenuKind;
        let entries = crate::radio::preview_menu();
        let rows = entries.iter().filter(|e| e.kind != MenuKind::Separator).count() as f32;
        let rules = entries.len() as f32 - rows;
        let want = (rows * menu::ROW_H + rules * menu::SEP_H + 2.0 * menu::PAD).ceil() as u32;
        assert_eq!(tray_menu_height(&entries), want);
        assert_eq!(tray_menu_height(&entries), 210);
    }

    fn win(handle: u64, output: u64, workspace: usize, minimized: bool) -> Window {
        Window {
            handle,
            app_id: "kitty".into(),
            title: "t".into(),
            workspace: Some(workspace),
            output: Some(output),
            focused: false,
            minimized,
            pid: None,
            program: None,
            trust: crate::model::Trust::Normal,
        }
    }

    fn ws(index: usize, output: u64, active: bool, windows: usize) -> Workspace {
        Workspace {
            index,
            output,
            output_name: String::new(),
            active,
            windows,
        }
    }

    /// A workspace with only minimized windows still has windows on it.
    #[test]
    fn the_pager_keeps_occupied_and_current_workspaces_only() {
        let snapshot = Snapshot {
            workspaces: vec![
                ws(1, 0, true, 0),
                ws(2, 0, false, 0),
                ws(3, 0, false, 2),
                ws(4, 0, false, 0),
            ],
            windows: vec![win(1, 0, 4, true)],
            ..Snapshot::default()
        };
        let live: Vec<usize> = live_workspaces(&snapshot, 0).map(|w| w.index).collect();
        assert_eq!(live, vec![1, 3, 4]);
    }

    /// Each monitor runs its own bar and the compositor answers for all of
    /// them, so a bar that did not filter drew the other monitor's pager —
    /// and, because indices are per-output, drew duplicates of its own.
    #[test]
    fn a_bar_speaks_only_for_its_own_output() {
        let snapshot = Snapshot {
            workspaces: vec![ws(1, 7, false, 1), ws(2, 7, true, 1), ws(1, 9, true, 1)],
            windows: vec![win(1, 7, 1, false), win(2, 7, 2, false), win(3, 9, 1, false)],
            ..Snapshot::default()
        };

        let live: Vec<usize> = live_workspaces(&snapshot, 7).map(|w| w.index).collect();
        assert_eq!(live, vec![1, 2]);
        // The other monitor's active row must not be mistaken for ours.
        assert_eq!(active_workspace(&snapshot, 7), Some(2));
        assert_eq!(active_workspace(&snapshot, 9), Some(1));
        let mine: Vec<u64> = windows_on(&snapshot, 7).map(|w| w.handle).collect();
        assert_eq!(mine, vec![1, 2]);
        // A bar with no --output is a single-monitor dev run: filter nothing.
        assert_eq!(windows_on(&snapshot, 0).count(), 3);
        assert_eq!(live_workspaces(&snapshot, 0).count(), 3);
    }

    #[test]
    fn a_long_title_is_cut_on_a_character_boundary() {
        assert_eq!(elide("short", 18), "short");
        assert_eq!(elide("abcdefghij", 5), "abcd…");
        // Multi-byte in, multi-byte out, and no panic on the boundary.
        assert_eq!(elide("ααααα", 3), "αα…");
    }

    /// The elided title is still the *label*, so a secret window's real title
    /// cannot reach the screen by way of the elide.
    #[test]
    fn eliding_a_secret_window_elides_its_placeholder_title() {
        let mut w = win(1, 0, 1, false);
        w.title = "seed phrase correct horse".into();
        w.trust = crate::model::Trust::Secret;
        let drawn = elide(w.label(), crate::layout::TITLE_CHARS);
        assert!(!drawn.contains("seed"));
        assert!(drawn.starts_with("Protected"));
    }

    /// A popup anchored under a cell hangs from the solver's own answer:
    /// chip *n* sits one width-plus-gap past chip *n-1*, every chip is left
    /// of the widgets, and a window that is not drawn has no span at all.
    #[test]
    fn a_chip_span_follows_the_strip_it_describes() {
        let mut app = crate::app::App::new();
        // `App::new` reads the live session's mode; under `de` the three
        // kitty windows below would group into one chip.
        app.mode = crate::model::Mode::Hybrid;
        let mut on = crate::app::Bar::new(
            iced::window::Id::unique(),
            "DP-1".into(),
            0,
            ec_ui::motion::Motion::DEFAULT,
        );
        on.width = 1830.0;
        app.snapshot = Snapshot {
            workspaces: vec![ws(1, 0, true, 3)],
            windows: vec![
                win(1, 0, 1, false),
                win(2, 0, 1, false),
                win(3, 0, 1, false),
                win(9, 0, 2, false),
            ],
            ..Snapshot::default()
        };
        crate::app::relayout(&app, &mut on, std::time::Instant::now());

        let first = chip_span(&app, &on, 1).expect("chip 1 is drawn");
        let second = chip_span(&app, &on, 2).expect("chip 2 is drawn");
        assert!((first.0 - strip_left(&app, &on)).abs() < 0.01);
        assert!((second.0 - first.1 - bar::GAP).abs() < 0.01);
        assert!(second.1 < on.width);
        // On another workspace, so it is not on the strip and has no cell.
        assert_eq!(chip_span(&app, &on, 9), None);

        // The clock is measured inward from the right edge and stays there.
        let clock =
            widget_span(&app, &on, &crate::widgets::WidgetId::Clock).expect("the clock is on the bar");
        assert!((clock.1 - (on.width - bar::EDGE)).abs() < 0.01);
        assert!(clock.0 > chip_span(&app, &on, 3).expect("chip 3 is drawn").1);
    }

    /// Under `wm` the strip is empty and nothing anchors to a chip; the
    /// pager is untouched. Hybrid and de draw the chips as before.
    #[test]
    fn wm_mode_drops_the_chips_and_keeps_the_pager() {
        use crate::model::Mode;
        let mut app = crate::app::App::new();
        let mut on = crate::app::Bar::new(
            iced::window::Id::unique(),
            "DP-1".into(),
            0,
            ec_ui::motion::Motion::DEFAULT,
        );
        on.width = 1830.0;
        app.snapshot = Snapshot {
            workspaces: vec![ws(1, 0, true, 1)],
            windows: vec![win(1, 0, 1, false)],
            ..Snapshot::default()
        };
        for mode in [Mode::Hybrid, Mode::De] {
            app.mode = mode;
            crate::app::relayout(&app, &mut on, std::time::Instant::now());
            assert_eq!(strip_windows(&app, &on).len(), 1);
            assert!(chip_span(&app, &on, 1).is_some());
        }
        app.mode = Mode::Wm;
        crate::app::relayout(&app, &mut on, std::time::Instant::now());
        assert!(strip_windows(&app, &on).is_empty());
        assert_eq!(chip_span(&app, &on, 1), None);
        assert_eq!(live_workspaces(&app.snapshot, 0).count(), 1);
    }

    /// A tray item's menu hangs from the item, never from wherever the
    /// pointer last crossed the bar: a pinned item from its own mark, left
    /// of the arrow and in pin order; an overflow item from the arrow its
    /// drawer hung from.
    #[test]
    fn a_tray_menu_hangs_from_the_item_or_its_drawer() {
        use crate::radio::{TrayIcon, TrayItem};
        let item = |id: &str| TrayItem {
            id: id.into(),
            address: format!(":1.{id}"),
            title: id.into(),
            icon: TrayIcon::None,
        };
        let mut app = crate::app::App::new();
        // `App::new` reads the live compositor's widget order when one is
        // reachable; this test is about the default layout, tray included.
        app.widget_cfg = crate::widgets::Config::default();
        app.radios.tray = vec![item("steam"), item("discord"), item("slack")];
        app.tray = crate::conn::TrayConfig {
            pinned: Some(vec!["discord".into(), "steam".into()]),
            hidden: vec![],
            pinned_apps: vec![],
        };
        let mut on = crate::app::Bar::new(
            iced::window::Id::unique(),
            "DP-1".into(),
            0,
            ec_ui::motion::Motion::DEFAULT,
        );
        on.width = 1830.0;
        on.cursor = iced::Point::ORIGIN;
        crate::app::relayout(&app, &mut on, std::time::Instant::now());

        let arrow = drawer_span(&app, &on, crate::app::Drawer::Overflow).expect("the arrow is drawn");
        let discord = tray_item_span(&app, &on, ":1.discord").expect("discord is pinned");
        let steam = tray_item_span(&app, &on, ":1.steam").expect("steam is pinned");
        assert!((steam.0 - discord.0 - (bar::TRAY_MARK_W + bar::TRAY_GAP)).abs() < 0.01);
        assert!((arrow.0 - steam.1 - bar::TRAY_GAP).abs() < 0.01);
        assert_eq!(tray_item_span(&app, &on, ":1.slack"), Some(arrow));
    }

    fn foot(handle: u64, minimized: bool) -> Window {
        let mut w = win(handle, 0, 1, minimized);
        w.app_id = "foot".into();
        w.title = format!("foot {handle}");
        w
    }

    fn de_app(windows: Vec<Window>) -> (crate::app::App, crate::app::Bar) {
        let mut app = crate::app::App::new();
        app.mode = crate::model::Mode::De;
        // Under a live `de` session `App::new` already fetched the grid.
        app.grid = None;
        let on = crate::app::Bar::new(
            iced::window::Id::unique(),
            "DP-1".into(),
            0,
            ec_ui::motion::Motion::DEFAULT,
        );
        app.snapshot = Snapshot {
            workspaces: vec![ws(1, 0, true, windows.len())],
            windows,
            ..Snapshot::default()
        };
        (app, on)
    }

    /// Grouping is a `de` behaviour: `hybrid` keeps a chip per window, and `wm`
    /// has no chips, exactly as before this existed.
    #[test]
    fn grouping_happens_under_de_and_nowhere_else() {
        use crate::model::Mode;
        let (mut app, mut on) = de_app(vec![foot(1, false), foot(2, false), {
            let mut k = win(3, 0, 1, false);
            k.app_id = "firefox".into();
            k
        }]);
        on.width = 1830.0;
        for (mode, chips) in [(Mode::Hybrid, 3), (Mode::Wm, 0), (Mode::De, 2)] {
            app.mode = mode;
            crate::app::relayout(&app, &mut on, std::time::Instant::now());
            assert_eq!(strip_windows(&app, &on).len(), chips, "{mode:?}");
        }
        // Hybrid: every chip is one window, so none is a group.
        app.mode = Mode::Hybrid;
        for w in strip_windows(&app, &on) {
            assert!(!tally(&app, &on, w).is_group());
            assert_eq!(tally(&app, &on, w).count, 1);
        }
        app.mode = Mode::De;
        let strip = strip_windows(&app, &on);
        assert_eq!(
            strip[0].handle, 1,
            "the group is represented by its lowest handle"
        );
        assert_eq!(tally(&app, &on, strip[0]).count, 2);
        assert_eq!(tally(&app, &on, strip[1]).count, 1);
    }

    /// The group's order is the order of its first window, and it holds as
    /// windows come and go inside it.
    #[test]
    fn groups_keep_their_place_in_the_strip() {
        let mut other = win(2, 0, 1, false);
        other.app_id = "firefox".into();
        let (mut app, on) = de_app(vec![foot(1, false), other, foot(3, false)]);
        let reps = |app: &crate::app::App| -> Vec<u64> {
            strip_windows(app, &on).iter().map(|w| w.handle).collect()
        };
        assert_eq!(reps(&app), [1, 2]);
        app.snapshot.windows.remove(0);
        // foot's lowest handle is now 3, and it is still ahead of nothing it
        // was not ahead of: firefox first seen at 2 comes first.
        assert_eq!(reps(&app), [2, 3]);
    }

    #[test]
    fn a_pinned_app_merges_with_its_group() {
        let (mut app, on) = de_app(vec![foot(4, false), foot(5, true)]);
        app.pins = vec![crate::pins::Pinned::new("foot", "Foot")];
        let groups = strip_groups(&app, &on);
        assert_eq!(groups.len(), 1);
        assert!(!crate::pins::is_idle(groups[0].rep));
        assert_eq!(groups[0].members.len(), 2);
        // With no window the pin is an idle chip with nobody in it.
        app.snapshot.windows.clear();
        let groups = strip_groups(&app, &on);
        assert!(crate::pins::is_idle(groups[0].rep));
        assert!(groups[0].members.is_empty());
    }

    /// The window list never carries a secret window's title.
    #[test]
    fn the_group_list_redacts_a_secret_window() {
        let mut secret = foot(2, false);
        secret.title = "hunter2".into();
        secret.trust = crate::model::Trust::Secret;
        let (app, on) = de_app(vec![foot(1, false), foot(3, false), secret]);
        let rows = group_rows(&app, &on, "foot");
        assert_eq!(rows.len(), 2, "a secret window never joins a group");
        assert!(rows.iter().all(|r| !r.title.contains("hunter2")));
    }

    #[test]
    fn the_pager_is_the_grid_only_under_de_and_only_once_it_answered() {
        let (mut app, _) = de_app(vec![]);
        assert!(grid(&app).is_none(), "no answer yet: the workspace row");
        app.grid = Some(ec_ipc::DesktopGrid {
            rows: 2,
            columns: 5,
            wrap: true,
            directional: true,
            outputs: vec![],
            desktops: vec![],
        });
        assert_eq!(grid(&app).map(|g| g.count()), Some(10));
        app.mode = crate::model::Mode::Hybrid;
        assert!(grid(&app).is_none());
    }

    /// The grid draws the active desktop of this bar's output and the ones with
    /// windows on them, and nothing else. Another output's occupancy does not
    /// count, and the strip is given exactly the width those survivors take.
    #[test]
    fn the_grid_pager_draws_only_occupied_and_the_active_desktop() {
        use ec_ipc::{Desktop, DesktopGrid, OutputDesktops};
        let desk = |index: usize, windows: usize| Desktop {
            index,
            occupied: windows > 0,
            windows,
        };
        let (mut app, mut on) = de_app(vec![]);
        on.output_id = 9;
        app.grid = Some(DesktopGrid {
            rows: 2,
            columns: 5,
            wrap: true,
            directional: true,
            outputs: vec![
                // The other monitor: its desktop 2 has windows, ours does not.
                OutputDesktops {
                    output: 7,
                    name: "DP-2".into(),
                    active: 1,
                    desktops: vec![desk(1, 2), desk(2, 2)],
                },
                OutputDesktops {
                    output: 9,
                    name: "DP-1".into(),
                    active: 4,
                    desktops: vec![desk(1, 3), desk(6, 1), desk(9, 1)],
                },
            ],
            desktops: vec![],
        });
        let g = grid(&app).expect("the grid under de");
        assert_eq!(grid_shown(g, app.grid.as_ref().unwrap(), &on), vec![1, 4, 6, 9]);

        crate::app::relayout(&app, &mut on, std::time::Instant::now());
        let fixed = bar::EDGE + crate::layout::eclipse_w(on.menu.reveal.target()) + 2.0 * bar::ZONE_GAP;
        let pager_w = strip_left(&app, &on) - fixed;
        assert!((pager_w - g.size_shown(4).0).abs() < 0.01, "pager {pager_w}");
        assert!(pager_w < g.size().0, "fewer survivors than the full grid");
    }
}
