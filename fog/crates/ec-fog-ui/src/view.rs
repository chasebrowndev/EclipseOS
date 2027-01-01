// SPDX-License-Identifier: AGPL-3.0-only

//! Drawing (FOG §UI and navigation, §Visual design).
//!
//! Composition: the listing is the hero, a dense sortable table laid bare on
//! the window's tinted glass and given every spare pixel. Around it the
//! chrome changes silhouette at every step so nothing reads as a stack of
//! panels: a flush, darker places column on the left; above the table a
//! strip of bare tabs (only with more than one) and the path as an inset
//! field of crumbs; then quiet column labels over a hairline, the
//! table, the job tray as a glass card of meters (only while there are
//! jobs) and one line of bare status text. The palette, the name sheet and
//! the dialogs are glass sheets over a light scrim, blurring a snapshot of
//! the window. No gradients anywhere (STYLE.md).
//!
//! One gold value, always: the cursor of whichever region has the keyboard
//! (the list's pill, the sidebar's place, the tray's job, the palette's or a
//! dialog's pick, or the caret of the path or name being typed). The active
//! tab's marker is the only other gold, and it is small. Every other
//! cursor, every mark and every progress bar goes neutral.

mod bar;
mod quick;
mod undo_bar;

use std::time::{Duration, Instant};

use ec_fog_config::{Action, Target, ViewMode};
use ec_fog_proto::{DriveOp, Entry, JobStatus, Kind, SortKey, StatReply, TrashItem};
use ec_fog_widgets::{draggable, elide, right_press, rubber_band, virtual_list, BandStyle, Rows};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position as TipAt;
use iced::widget::{
    column, container, mouse_area, opaque, responsive, row, scrollable, stack, text, Column, Row,
    Space,
};
use iced::{alignment, Background, Border, Color, Element, Length, Padding, Shadow, Size};
use jiff::tz::TimeZone;
use jiff::Timestamp;

use crate::anchored;
use crate::app::{
    list_id, sidebar_id, tool_enabled, App, CtxTarget, DropAt, Focus, Fogd, JobCtl, Message,
    Overlay,
};
use crate::clip::ClipOp;
use crate::context::{self, AppsSheet, ContextMenu};
use crate::edit::LineEdit;
use crate::marks::{self, Pick};
use crate::ops::{resolution_label, Confirm, Conflict, Job, JobKind, NameEntry, NameFor};
use crate::palette::{Item, Palette};
use crate::parts::{self, Pointer, Wash};
use crate::sidebar::{self, Row as Slot, Section, Status};
use crate::state::{join, split_parent, Browser, Notice, Phase, Search};
use crate::theme::{alpha, color, font, glass_on, look, motion, size};
use ec_ui::icons::Icon;
use ec_ui::tokens::{pane::WINDOW_LENS_BEZEL, space};
use ec_ui::widget::{glass_panel, Fade};

pub fn view(app: &App) -> Element<'_, Message> {
    // The window is one lens pane the compositor draws (ec-settings' shape);
    // the content is drawn over it. With glass off the lens is not drawn and
    // the window's own opaque ground stands in.
    ec_ui::glass::root_sole(window(app))
        .lens(look().radius, WINDOW_LENS_BEZEL)
        .into()
}

fn window(app: &App) -> Element<'_, Message> {
    let b = app.tabs.active();
    let m = &app.motion;
    let mut main = Column::new();
    if app.tabs.len() > 1 && app.pick.is_none() {
        main = main.push(tab_strip(app));
    }
    main = main.push(capsule(app)).push(
        responsive(move |room: Size| {
            // iced's embedded scrollbar only takes width while the list
            // overflows; the header's labels follow it.
            let overflow = b.len() as f32 * size::ROW_H > room.height - size::HEADER_H;
            // The list's frame is not scrolled, so the right press's
            // position is where the menu opens.
            let frame =
                right_press(list(app)).on_right_at(|at| Message::ContextAt { at, sidebar: false });
            // The undo bar floats over the foot of the list, above the tray.
            let list_area = container(frame).height(Length::Fill);
            let list_area: Element<'_, Message> = match undo_bar::bar(app, room) {
                Some(bar) => stack![list_area, bar].into(),
                None => list_area.into(),
            };
            if b.view == ViewMode::Grid {
                // The tiles have no columns to label.
                column![list_area].into()
            } else {
                column![header(app, overflow), list_area].into()
            }
        })
        .height(Length::Fill),
    );
    // While it folds away the tray shows what it last held, and its room
    // goes with the spring: the list never jumps under the pointer.
    if !app.tray.jobs.is_empty() {
        main = main.push(tray(app, &app.tray.jobs, m.tray.value));
    } else if m.tray.value > 0.0 && !app.tray.gone.is_empty() {
        main = main.push(tray(app, &app.tray.gone, m.tray.value));
    }
    main = main.push(
        container(status_line(app, b))
            .padding([size::CHROME_Y, size::PAD_X + size::PILL_X])
            .width(Length::Fill),
    );

    let mut body = Row::new();
    // Kept while it slides away, gone once it has.
    if m.sidebar.value > REST {
        body = body.push(sidebar(app, m.sidebar.value));
    }
    let body = container(body.push(main)).height(Length::Fill);
    // A picker's bar runs under the places column too.
    let page: Element<'_, Message> = match bar::bar(app) {
        Some(bar) => column![body, bar].into(),
        None => body.into(),
    };
    let base = container(page)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(ec_ui::theme::window_pane(glass_on()));

    let k = m.sheet.value;
    // A context menu floats at the pointer; it is its own layer.
    if let Overlay::Context(c) = &app.overlay {
        return context_overlay(base.into(), c);
    }
    if let Overlay::Preview(q) = &app.overlay {
        return quick::overlay(app, base.into(), q);
    }
    // A list under a toolbar button: anchored below the toolbar, under the
    // button it came from, past the sidebar when it is open.
    if let Overlay::Menu { from, entries } = &app.overlay {
        let slot = if *from == Action::Forward { 1.0 } else { 0.0 };
        let top = if app.tabs.len() > 1 && app.pick.is_none() {
            size::TAB_H
        } else {
            0.0
        } + size::INSET
            + size::CAPSULE_H
            + size::TOOL_GAP;
        let left = size::INSET
            + app.motion.sidebar.value.max(0.0) * sidebar::width(app.room_w)
            + slot * (size::CAPSULE_H + size::TOOL_GAP);
        let at = Padding {
            top,
            right: 0.0,
            bottom: 0.0,
            left,
        };
        return anchored::place(
            base.into(),
            anchored::panel(entries, None, Message::HistoryJump),
            Message::Dismiss,
            at,
        );
    }
    if let Some(menu) = app.pickui.as_ref().and_then(|u| u.menu) {
        if let Some(menu) = bar::menu(app, menu) {
            return stack![base, menu].into();
        }
    }
    // A waiting conflict outranks any overlay: its job is stalled on it.
    if let Some(c) = app.conflicts.first() {
        return modal(
            app,
            base,
            conflict_dialog(app, c, ink(k)),
            None,
            Place::Centre,
            size::DIALOG_W,
        );
    }
    match &app.overlay {
        Overlay::Palette(p) => modal(
            app,
            base,
            palette(app, p, ink(k)),
            Some(Message::Dismiss),
            Place::Top,
            size::PALETTE_W,
        ),
        Overlay::Apps(s) => modal(
            app,
            base,
            apps_sheet(s, ink(k)),
            Some(Message::Dismiss),
            Place::Top,
            size::PALETTE_W,
        ),
        Overlay::Confirm(c) => modal(
            app,
            base,
            confirm_dialog(c, ink(k)),
            Some(Message::Confirm(false)),
            Place::Centre,
            size::DIALOG_W,
        ),
        Overlay::Name(
            n @ NameEntry {
                what: NameFor::Folder | NameFor::File,
                ..
            },
        ) => modal(
            app,
            base,
            name_sheet(n, ink(k)),
            None,
            Place::Top,
            size::NAME_W,
        ),
        _ => base.into(),
    }
}

/// A spring this close to zero draws nothing.
const REST: f32 = 0.01;

/// Content opacity for a sheet or panel at spring value `k`: it trails the
/// glass a little, so text never floats without its ground.
fn ink(k: f32) -> f32 {
    ((k - 0.2) / 0.8).clamp(0.0, 1.0)
}

/// `c` faded by `k`.
pub(crate) fn fade(c: Color, k: f32) -> Color {
    alpha(c, c.a * k)
}

#[derive(Clone, Copy)]
enum Place {
    /// Under the top edge, like the palette.
    Top,
    Centre,
}

/// A sheet floating over the window: a light scrim (a click on it sends
/// `dismiss`), then the sheet, fading and rising in on its spring.
///
/// With glass on the body is left out from under the sheet: compositor glass
/// is drawn beneath the client's own content, so list text would show
/// through a glass sheet sharp. The window's lens pane and the scrim stand in
/// for it. With glass off the body stays, and the sheet's ground is opaque.
fn modal<'a>(
    app: &'a App,
    base: impl Into<Element<'a, Message>>,
    sheet: Element<'a, Message>,
    dismiss: Option<Message>,
    at: Place,
    width: f32,
) -> Element<'a, Message> {
    let l = look();
    let k = app.motion.sheet.value;
    let panel: Element<'a, Message> = Fade::new(
        opaque(sheet_pane(l.radius, sheet)),
        k,
        motion::SHEET_RISE,
        color::base(),
    )
    .into();
    let placed = container(container(panel).width(Length::Fixed(width)))
        .width(Length::Fill)
        .height(Length::Fill);
    let placed = match at {
        Place::Top => placed
            .padding(Padding::ZERO.top(size::PALETTE_TOP))
            .align_x(alignment::Horizontal::Center),
        Place::Centre => placed.center(Length::Fill),
    };
    stack![base.into(), scrim(dismiss, k.min(1.0)), placed].into()
}

/// A floating sheet's ground. Compositor glass is drawn under the client's
/// own content, so a glass sheet would show the listing through its text: the
/// sheet is ec-ui's menu material instead, over a listing that stays put.
fn sheet_pane<'a>(radius: f32, content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .padding(space::CARD)
        .width(Length::Fill)
        .style(ec_ui::theme::menu_surface(radius))
        .into()
}

/// The dimmed window under a sheet; a click on it sends `dismiss`. Opaque:
/// the wheel does not scroll the list under a sheet (its snapshot would
/// no longer match).
pub(crate) fn scrim<'a>(dismiss: Option<Message>, k: f32) -> Element<'a, Message> {
    let s = mouse_area(
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| ground(fade(color::scrim(), k), None)),
    );
    match dismiss {
        Some(m) => opaque(s.on_press(m)),
        None => opaque(s),
    }
}

fn ground(bg: Color, fg: Option<Color>) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        text_color: fg,
        ..Default::default()
    }
}

/// A rounded wash: pills, the tray's meters, an inset field.
pub(crate) fn pill(
    fill: Color,
    border: Color,
    glow: Option<Shadow>,
    radius: f32,
) -> container::Style {
    container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: border,
            width: if border.a > 0.0 { size::HAIRLINE } else { 0.0 },
            radius: radius.into(),
        },
        shadow: glow.unwrap_or_default(),
        ..Default::default()
    }
}

/// Data text: Onest, whose tabular digits keep sizes and dates aligned.
fn label<'a>(s: impl text::IntoFragment<'a>, sz: f32, c: Color) -> text::Text<'a> {
    text(s)
        .size(sz)
        .color(c)
        .font(font::DATA)
        .wrapping(Wrapping::None)
}

/// Interface text: Onest.
fn caption<'a>(s: impl text::IntoFragment<'a>, sz: f32, c: Color) -> text::Text<'a> {
    label(s, sz, c).font(font::UI)
}

/// A filled block: rules, the caret, a meter.
fn block<'a>(w: impl Into<Length>, h: impl Into<Length>, c: Option<Color>) -> Element<'a, Message> {
    container(Space::new())
        .width(w)
        .height(h)
        .style(move |_| container::Style {
            background: c.map(Background::Color),
            ..Default::default()
        })
        .into()
}

fn rule_h<'a>(k: f32) -> Element<'a, Message> {
    block(Length::Fill, size::HAIRLINE, Some(fade(color::rule(), k)))
}

/// Nothing modal is open: the regions' own cursors may take the gold.
fn unobstructed(app: &App) -> bool {
    matches!(app.overlay, Overlay::None) && app.conflicts.is_empty() && !app.pick_typing()
}

/// An inset field's ground: one step off the window, a hairline edge.
fn field_style() -> impl Fn(&iced::Theme) -> container::Style {
    let r = look().inset_radius;
    move |_| pill(color::field(), color::border(), None, r)
}

/// Which cursor is the gold one.
pub(crate) fn list_focused(app: &App) -> bool {
    app.focus == Focus::List && unobstructed(app)
}

/// How a cursor, mark or pick is drawn: a flat wash while its region has the
/// keyboard, else a neutral one. Dark: the gold wash, no edge, no glow
/// (STYLE.md: "no gradients of the accent", accent tints are flat fills).
/// Light: the neutral lift with a crisp ink rim ([`color::focus_fill`]).
fn cursor_style(focused: bool) -> container::Style {
    let (fill, rim) = if focused {
        (color::focus_fill(), color::focus_rim())
    } else {
        (color::mark(), Color::TRANSPARENT)
    };
    pill(fill, rim, None, look().chip_radius)
}

// ---------------------------------------------------------------- tabs

/// Tabs, only when there are two or more: bare names, the active one white
/// over a short gold marker.
fn tab_strip(app: &App) -> Element<'_, Message> {
    let l = look();
    let mut strip = Row::new()
        .height(size::TAB_H)
        .spacing(size::PILL_X)
        .align_y(alignment::Vertical::Bottom);
    for (i, b) in app.tabs.iter().enumerate() {
        let on = i == app.tabs.index();
        let name = basename(b.target());
        let marker = container(Space::new())
            .width(size::TAB_MARK_W)
            .height(size::TAB_MARK_H)
            .style(move |_| {
                pill(
                    if on {
                        color::accent()
                    } else {
                        Color::TRANSPARENT
                    },
                    Color::TRANSPARENT,
                    None,
                    l.chip_radius,
                )
            });
        let tab = column![
            container(caption(
                name,
                size::TEXT_SMALL,
                if on {
                    color::text()
                } else {
                    color::text_tertiary()
                },
            ))
            .max_width(size::TAB_MAX_W)
            .clip(true),
            marker,
        ]
        .spacing(size::PILL_X / 2.0)
        .align_x(alignment::Horizontal::Center)
        .padding([0.0, size::PAD_X / 2.0]);
        strip = strip.push(mouse_area(tab).on_press(Message::Tab(i)));
    }
    container(strip)
        .padding(
            Padding::ZERO
                .left(size::INSET + size::PILL_X)
                .top(size::INSET / 2.0),
        )
        .width(Length::Fill)
        .into()
}

/// A tray row's subject: the first item the job named (its top-level
/// source, never a file inside it) and how many more; for another client's
/// job, whose spec we never saw, the path being worked on. An undo says
/// what it undoes, as far as the tray knows. A new folder or file, once
/// made, says so: "created NewDir".
fn job_subject(j: &Job) -> String {
    if j.subject.is_empty() && j.kind == JobKind::Other && !j.current.is_empty() {
        return basename(&j.current);
    }
    let mut s = if j.subject.is_empty() {
        String::new()
    } else {
        basename(&j.subject)
    };
    if j.count > 1 {
        s.push_str(&format!(" +{}", group(j.count - 1)));
    }
    match (j.kind, j.undoes) {
        (JobKind::Mount | JobKind::Unmount | JobKind::Eject, _) => {
            format!("{} {s}", j.kind.label())
        }
        (JobKind::Undo, Some(k)) => format!("undo {} {s}", k.label()),
        (JobKind::Undo, None) => "undo last change".to_owned(),
        (k, _) if s.is_empty() => k.label().to_owned(),
        (JobKind::Mkdir | JobKind::CreateFile, _) if j.status == JobStatus::Done => {
            format!("created {s}")
        }
        _ => s,
    }
}

pub fn basename(path: &[u8]) -> String {
    match path.iter().rposition(|&c| c == b'/') {
        Some(i) if i + 1 < path.len() => String::from_utf8_lossy(&path[i + 1..]).into_owned(),
        _ => "/".to_owned(),
    }
}

// ---------------------------------------------------------------- sidebar

/// The places column: flush with the window's left edge on a darker shade
/// (STYLE.md "Left sidebar: rgba(0,0,0,.4) + blur"), a hairline on its right,
/// three headed sections (Favourites, Drives, Trash; sidebar.rs). A drive is
/// the column's only two-line row, so its block breaks the silhouette of the
/// single-line places around it. The column scrolls when a tile is short.
/// The keyboard cursor is the one accented thing in it, and only while the
/// column has the keyboard. `k` is its spring: it opens by width alone and
/// never fades, so its edge is always where the list begins.
fn sidebar(app: &App, k: f32) -> Element<'_, Message> {
    let here = app.tabs.active().target();
    let focused = app.focus == Focus::Places && unobstructed(app);
    let drop = app.drop_at();
    let rows = sidebar::rows(&app.places, app.drives.list());
    let mut col = Column::new();
    let mut last: Option<Section> = None;
    for (idx, (section, row)) in rows.iter().copied().enumerate() {
        if last != Some(section) {
            last = Some(section);
            col = col.push(block(Length::Fill, size::SECTION_GAP, None));
            col = col.push(
                container(label(
                    section.title().to_uppercase(),
                    size::MICRO,
                    color::text_tertiary(),
                ))
                .height(size::HEADER_H)
                .align_y(alignment::Vertical::Center)
                .padding([0.0, size::PAD_X]),
            );
        }
        let cursor = focused && idx == app.place_sel;
        match row {
            Slot::Place(i) => {
                let p = &app.places[i];
                let state = PlaceState {
                    cursor,
                    current: p.path == here,
                    hover: app.place_hover == Some(i) && app.drag.is_none(),
                    hot: drop == Some(DropAt::Place(i)),
                };
                let mark = Pick::plain(marks::place(p.kind, &p.path));
                let place = mouse_area(place_row(&p.label, mark, state))
                    .on_press(Message::Go(p.path.clone()))
                    .on_enter(Message::PlaceHover(i))
                    .on_exit(Message::PlaceUnhover(i));
                col = col
                    .push(right_press(place).on_right(Message::ContextTarget(CtxTarget::Place(i))));
            }
            Slot::Drive(j) => {
                if let Some(d) = app.drives.list().get(j) {
                    col = col.push(drive_row(app, d, j, cursor, here));
                }
            }
        }
    }
    if rows.is_empty() {
        col = col.push(block(Length::Fill, size::SECTION_GAP, None)).push(
            container(caption(
                "no places",
                size::TEXT_SMALL,
                color::text_tertiary(),
            ))
            .padding([0.0, size::PAD_X]),
        );
    }
    let width = (sidebar::width(app.room_w) * k).max(0.0);
    let scroll = scrollable(col)
        .id(sidebar_id())
        .width(Length::Fill)
        .height(Length::Fill);
    let column = container(
        container(scroll)
            .width(sidebar::width(app.room_w) - size::HAIRLINE)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .clip(true)
    .style(ec_ui::theme::sidebar(glass_on()));
    // A right press here opens the row's menu, or the sidebar's own menu when
    // it lands on no row.
    let column = right_press(column).on_right_at(|at| Message::ContextAt { at, sidebar: true });
    row![
        column,
        block(size::HAIRLINE, Length::Fill, Some(color::rule()))
    ]
    .width(width)
    .height(Length::Fill)
    .clip(true)
    .into()
}

#[derive(Clone, Copy)]
struct PlaceState {
    /// The sidebar's cursor, with the keyboard here: the gold one.
    cursor: bool,
    /// The folder shown is this place (or, for a drive, lies under it).
    current: bool,
    hover: bool,
    /// A drag over it would land here.
    hot: bool,
}

/// One drive: its mark, its name, and a second line with its size or what is
/// happening to it, in words. Under the pointer it offers the eject cell,
/// or the unmount one when it cannot be ejected. Nothing is offered while an
/// operation runs, and the status line says which.
fn drive_row(
    app: &App,
    d: &ec_fog_proto::Drive,
    j: usize,
    cursor: bool,
    here: &[u8],
) -> Element<'static, Message> {
    let status = app.drives.status(&d.id);
    let busy = app.drives.busy(&d.id).is_some();
    let current = d
        .mount_point
        .as_deref()
        .is_some_and(|mp| sidebar::inside(here, mp));
    let hover = app.drive_hover.as_deref() == Some(d.id.as_str()) && app.drag.is_none();
    let (detail, detail_ink) = match &status {
        Some(s) => {
            let ink = if matches!(s, Status::Failed(_)) {
                color::danger()
            } else {
                color::text_secondary()
            };
            (s.text(), ink)
        }
        None => (sidebar::detail(d), color::text_tertiary()),
    };
    let fg = if cursor || current {
        color::text()
    } else {
        color::text_secondary()
    };
    let slot: Element<'static, Message> =
        match (hover && !busy, d.ejectable, d.mount_point.is_some()) {
            (true, true, _) => eject_cell(&d.id, DriveOp::Eject),
            (true, false, true) => eject_cell(&d.id, DriveOp::Unmount),
            _ => block(size::DRIVE_BTN, size::DRIVE_BTN, None),
        };
    let names = column![
        elide(d.label.clone())
            .size(size::TEXT)
            .font(font::UI)
            .color(fg),
        elide(detail)
            .size(size::CAPTION)
            .font(font::DATA)
            .color(detail_ink),
    ];
    let body = row![
        parts::glyph(Pick::plain(marks::Mark::Drive)),
        container(names)
            .width(Length::Fill)
            .align_y(alignment::Vertical::Center),
        slot,
    ]
    .spacing(size::GLYPH_GAP)
    .align_y(alignment::Vertical::Center);
    let state = PlaceState {
        cursor,
        current,
        hover,
        hot: false,
    };
    let item = mouse_area(side_row(body.into(), size::DRIVE_H, state))
        .on_press(Message::DriveOpen(d.id.clone()))
        .on_enter(Message::DriveHover(d.id.clone()))
        .on_exit(Message::DriveUnhover(d.id.clone()));
    right_press(item)
        .on_right(Message::ContextTarget(CtxTarget::Drive(j)))
        .into()
}

/// The eject (or unmount) cell at a drive row's right: a small button with
/// the eject mark, under the pointer's wash.
fn eject_cell(id: &str, op: DriveOp) -> Element<'static, Message> {
    let glyph = marks::draw(
        Pick::plain(marks::Mark::Eject),
        size::DRIVE_ICON,
        color::text_secondary(),
    );
    let cell = container(glyph)
        .width(size::DRIVE_BTN)
        .height(size::DRIVE_BTN)
        .center(size::DRIVE_BTN);
    parts::hover(cell, Message::DriveRun(id.to_owned(), op), 0.0).into()
}

/// One place: its stand-in icon and name. The focused cursor is a gold
/// wash with a 3px gold bar at its left (STYLE.md: "active item gets a
/// translucent fill + a 3px yellow left bar"); the current place, a
/// neutral wash; under the pointer, the hover wash; under a drag, the drop
/// well.
fn place_row(name: &str, mark: Pick, st: PlaceState) -> Element<'static, Message> {
    let fg = if st.cursor || st.current {
        color::text()
    } else {
        color::text_secondary()
    };
    let body = row![
        parts::glyph(mark),
        elide(name.to_owned())
            .size(size::TEXT)
            .font(font::UI)
            .color(fg),
    ]
    .spacing(size::GLYPH_GAP)
    .align_y(alignment::Vertical::Center);
    side_row(body.into(), size::PLACE_H, st)
}

/// The shell every sidebar row shares: the cursor's bar, the wash for its
/// state, and its body inside, `height` tall.
fn side_row(
    body: Element<'static, Message>,
    height: f32,
    st: PlaceState,
) -> Element<'static, Message> {
    let r = look().chip_radius;
    let style = move |_: &iced::Theme| {
        if st.hot {
            return parts::drop_well();
        }
        match (st.cursor, st.current, st.hover) {
            (true, _, _) => cursor_style(true),
            (false, true, _) => cursor_style(false),
            (false, false, true) => pill(color::hover(), Color::TRANSPARENT, None, r),
            _ => container::Style::default(),
        }
    };
    let bar = block(
        size::NAV_BAR_W,
        Length::Fill,
        st.cursor.then_some(color::accent()),
    );
    container(
        container(row![
            bar,
            container(body)
                .padding([0.0, size::PAD_X - size::PILL_X - size::NAV_BAR_W])
                .width(Length::Fill)
                .height(Length::Fill)
                .align_y(alignment::Vertical::Center),
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .style(style),
    )
    .padding([size::HAIRLINE, size::PILL_X])
    .width(Length::Fill)
    .height(height)
    .into()
}

// ---------------------------------------------------------------- path bar

/// The toolbar over the table: Back, Forward and Up, then the path as an
/// inset field (one step off the window's tint with a hairline edge: STYLE.md
/// inset radius 9-11, borders rgba(255,255,255,.10)), then New folder. Every
/// button is a square the height of the field, so the row never clips; the
/// field takes what is left and its crumbs elide.
fn capsule(app: &App) -> Element<'_, Message> {
    let r = look().inset_radius;
    // The search field is always here. On a narrow tile it gives the path
    // bar the room and drops its hint.
    responsive(move |room: Size| {
        let wide = room.width >= size::SEARCH_NARROW_W;
        let search_w = if wide {
            size::SEARCH_W
        } else {
            size::SEARCH_MIN_W
        };
        let field = container(path_bar(app))
            .padding([0.0, size::PILL_X])
            .height(size::CAPSULE_H)
            .width(Length::Fill)
            .align_y(alignment::Vertical::Center)
            .style(move |_| pill(color::field(), color::border(), None, r));
        container(
            row![
                tool(app, Action::Back, Icon::GoPrevious, "Back"),
                tool(app, Action::Forward, Icon::GoNext, "Forward"),
                tool(app, Action::Parent, Icon::GoUp, "Up"),
                field,
                view_switch(app),
                search_field(app, search_w, wide),
                tool(app, Action::NewFolder, Icon::FolderNew, "New folder"),
            ]
            .spacing(size::TOOL_GAP)
            .align_y(alignment::Vertical::Center),
        )
        .padding(size::INSET)
        .width(Length::Fill)
        .into()
    })
    // The toolbar is its own height: a Fill here would take half the column
    // from the listing.
    .height(Length::Shrink)
    .into()
}

/// The list and grid switch (FOG §UI and navigation, Views). Two cells; the
/// shown view's is filled. Each cell's chord is in its tooltip: `view-list`
/// and `view-grid` bind them.
fn view_switch(app: &App) -> Element<'_, Message> {
    let current = app.tabs.active().view;
    let cell =
        |mode: ViewMode, action: Action, icon: Icon, name: &'static str| -> Element<'_, Message> {
            let keys = chord_of(app, Target::Action(action));
            let on = current == mode;
            let r = look().inset_radius;
            let ink = if on {
                color::text()
            } else {
                color::text_secondary()
            };
            let cell = iced::widget::button(ec_ui::icons::icon(icon, size::TOOL_ICON, ink))
                .width(size::CAPSULE_H)
                .height(size::CAPSULE_H)
                .padding(iced::Padding::ZERO)
                .on_press_maybe((!on).then_some(Message::SetView(mode)))
                .style(move |_, status| {
                    let fill = match (on, status) {
                        (true, _) => color::lift_strong(),
                        (false, iced::widget::button::Status::Hovered) => color::hover(),
                        (false, iced::widget::button::Status::Pressed) => color::mark(),
                        _ => Color::TRANSPARENT,
                    };
                    iced::widget::button::Style {
                        background: Some(Background::Color(fill)),
                        border: Border {
                            radius: r.into(),
                            ..Default::default()
                        },
                        text_color: ink,
                        ..Default::default()
                    }
                });
            let tip = container(
                row![
                    caption(name, size::TEXT_SMALL, color::text()),
                    label(keys.clone(), size::MONO, color::text_tertiary()),
                ]
                .spacing(size::GLYPH_GAP)
                .align_y(alignment::Vertical::Center),
            )
            .padding([size::MENU_PAD, size::PILL_X * 2.0])
            .style(ec_ui::theme::menu_surface(look().inset_radius));
            iced::widget::tooltip(cell, tip, TipAt::Bottom)
                .gap(size::TOOL_GAP)
                .into()
        };
    row![
        cell(
            ViewMode::List,
            Action::ViewList,
            Icon::ViewList,
            "List view"
        ),
        cell(ViewMode::Grid, Action::ViewGrid, Icon::AppGrid, "Grid view"),
    ]
    .spacing(0.0)
    .align_y(alignment::Vertical::Center)
    .into()
}

/// The search field (FOG §UI and navigation, Search). Its text is the
/// folder's live filter. Focused, it has the caret, a brighter fill and a
/// crisp rim: the one live value of the window (the list's cursor goes
/// neutral meanwhile). Wide, it names its chord and offers "search below"
/// once there is text; narrow, it is the bare text.
fn search_field(app: &App, width: f32, wide: bool) -> Element<'_, Message> {
    let b = app.tabs.active();
    let focused = app.focus == Focus::Search;
    let (fill, rim) = if focused {
        (color::lift_strong(), color::rim())
    } else if app.search_hover {
        (color::mark(), color::border())
    } else {
        (color::field(), color::border())
    };
    let mut inner = Row::new()
        .spacing(size::GLYPH_GAP)
        .align_y(alignment::Vertical::Center);
    inner = inner.push(ec_ui::icons::icon(
        Icon::EditFind,
        size::TOOL_ICON,
        color::text_tertiary(),
    ));
    let caret = || block(size::CARET_W, size::TEXT, Some(color::accent()));
    if b.filter.is_empty() {
        if focused {
            inner = inner.push(caret());
        } else {
            inner = inner.push(label("search", size::TEXT, color::text_tertiary()));
            if wide {
                let keys = chord_of(app, Target::Action(Action::Search));
                inner = inner.push(label(keys, size::MONO, color::text_tertiary()));
            }
        }
    } else {
        inner = inner.push(label(b.filter.clone(), size::TEXT, color::text()));
        if focused {
            inner = inner.push(caret());
        }
    }
    inner = inner.push(Space::new().width(Length::Fill));
    if wide && !b.filter.is_empty() {
        if b.searching() {
            inner = inner.push(caption(
                "searching…",
                size::TEXT_SMALL,
                color::text_tertiary(),
            ));
        } else if b.search.is_none() {
            inner = inner.push(parts::hover(
                caption("↵ search below", size::TEXT_SMALL, color::text_secondary()),
                Message::SearchBelow,
                [size::HAIRLINE * 2.0, size::CRUMB_X * 2.0],
            ));
        }
    }
    let l = look();
    let cell = container(inner)
        .padding([0.0, size::PILL_X])
        .width(width)
        .height(size::CAPSULE_H)
        .clip(true)
        .align_y(alignment::Vertical::Center)
        .style(move |_| pill(fill, rim, None, l.inset_radius));
    mouse_area(cell)
        .interaction(iced::mouse::Interaction::Text)
        .on_press(Message::Act(Action::Search))
        .on_enter(Message::SearchHover(true))
        .on_exit(Message::SearchHover(false))
        .into()
}

/// What a search says of itself, in words: its state and its count. Only a
/// failure is danger; a running or stopped search is quiet.
fn search_state(s: &Search) -> (String, Color) {
    let q = &s.query;
    let n = s.hits.len();
    match s.phase {
        Phase::Failed(errno) => (
            format!(
                "couldn’t search: {} — {}",
                strerror(errno),
                basename(&s.root)
            ),
            color::danger(),
        ),
        Phase::Running if n == 0 => (format!("searching below “{q}”…"), color::text_tertiary()),
        Phase::Running => (
            format!("{} so far · searching…", results(n)),
            color::text_tertiary(),
        ),
        Phase::Done { truncated: false } if n == 0 => {
            (format!("no results below “{q}”"), color::text_secondary())
        }
        Phase::Done { truncated: false } => (
            format!("{} below “{q}”", results(n)),
            color::text_secondary(),
        ),
        Phase::Done { truncated: true } => (
            format!("{} below “{q}” · stopped at the limit", results(n)),
            color::text_tertiary(),
        ),
        Phase::Cancelled if n == 0 => ("search stopped".to_owned(), color::text_tertiary()),
        Phase::Cancelled => (
            format!("{} below “{q}” · stopped", results(n)),
            color::text_tertiary(),
        ),
    }
}

fn results(n: usize) -> String {
    match n {
        1 => "1 result".to_owned(),
        n => format!("{} results", group(n)),
    }
}

/// One toolbar button with its tooltip: the name and every chord bound to
/// the action. Disabled, it draws off and says so in the tooltip too.
fn tool<'a>(app: &'a App, a: Action, icon: Icon, name: &'static str) -> Element<'a, Message> {
    let on = tool_enabled(app, a);
    let held = app.tool.held.is_some_and(|(h, _)| h == a);
    let wash = if !on {
        Wash::Rest
    } else if held {
        Wash::Press
    } else if app.tool.hover == Some(a) {
        Wash::Hover
    } else {
        Wash::Rest
    };
    let pointer = on.then(|| Pointer {
        enter: Message::ToolEnter(a),
        exit: Message::ToolExit(a),
        down: Message::ToolDown(a),
        up: Message::ToolUp(a),
        right: Message::ToolMenu(a),
    });
    let keys = chords_of(app, Target::Action(a)).join("  ·  ");
    let tip = container(
        row![
            caption(name, size::TEXT_SMALL, color::text()),
            label(keys, size::MONO, color::text_tertiary()),
        ]
        .spacing(size::GLYPH_GAP)
        .align_y(alignment::Vertical::Center),
    )
    .padding([size::MENU_PAD, size::PILL_X * 2.0])
    .style(ec_ui::theme::menu_surface(look().inset_radius));
    iced::widget::tooltip(
        parts::tool(icon, size::CAPSULE_H, on, wash, pointer),
        tip,
        TipAt::Bottom,
    )
    .gap(size::TOOL_GAP)
    .into()
}

/// Breadcrumbs, or the path editor while it is open.
fn path_bar(app: &App) -> Element<'_, Message> {
    if let Overlay::Path(p) = &app.overlay {
        let ghost = p.ghost(app.tabs.active().show_hidden).unwrap_or_default();
        return container(line_edit(&p.line, color::accent(), ghost, 1.0))
            .padding([0.0, size::CRUMB_X])
            .into();
    }
    let path = app.tabs.active().target().to_vec();
    let crumbs = crumb_bar(path);
    if !app.in_trash() {
        return crumbs;
    }
    // In the trash the bar carries what can be done there.
    let act = |name: &'static str, a: Action| {
        parts::hover(
            row![
                caption(name, size::TEXT_SMALL, color::text_secondary()),
                label(
                    format!(" {}", chord_of(app, Target::Action(a))),
                    size::MONO,
                    color::text_tertiary()
                ),
            ]
            .align_y(alignment::Vertical::Center),
            Message::Act(a),
            [size::HAIRLINE * 2.0, size::CRUMB_X * 2.0],
        )
    };
    row![
        container(crumbs).width(Length::Fill),
        row![
            act("restore", Action::Restore),
            act("delete permanently", Action::Delete)
        ]
        .spacing(size::PILL_X),
    ]
    .spacing(size::GAP)
    .align_y(alignment::Vertical::Center)
    .into()
}

/// The path's crumbs: ancestors secondary, each a hover target
/// that opens it; the current folder in full white.
fn crumb_bar<'a>(path: Vec<u8>) -> Element<'a, Message> {
    responsive(move |room: Size| {
        // The path font's average advance gives a character count for a width,
        // less each crumb's own padding.
        let per = |w: f32| (w / (size::MONO * size::MONO_ADVANCE)) as usize;
        let mut segs = crumbs(&path, per(room.width));
        let pads = segs.len() as f32 * size::CRUMB_X * 2.0;
        if pads > 0.0 {
            segs = crumbs(&path, per(room.width - pads));
        }
        let last = segs.len().saturating_sub(1);
        let mut r = Row::new().align_y(alignment::Vertical::Center);
        for (i, (s, to)) in segs.into_iter().enumerate() {
            let fg = if i == last {
                color::text()
            } else {
                color::text_secondary()
            };
            // An ancestor's trailing `/` is drawn apart, quieter, outside
            // its hover wash: the wash holds the name alone.
            let (name, sep) = match s.strip_suffix('/') {
                Some(n) if !n.is_empty() => (n.to_owned(), true),
                _ => (s, false),
            };
            let l = label(name, size::MONO, fg);
            let pad = [size::HAIRLINE * 2.0, size::CRUMB_X];
            r = match to {
                Some(to) if i != last => r.push(parts::hover(l, Message::Go(to), pad)),
                _ => r.push(container(l).padding(pad)),
            };
            if sep {
                r = r.push(label("/", size::MONO, color::text_tertiary()));
            }
        }
        container(r).width(Length::Fill).clip(true).into()
    })
    .height(Length::Shrink)
    .into()
}

/// One editable line: text, a caret in `caret`'s colour, then `ghost` (the
/// completion Tab would take) in tertiary; all faded by `k`.
pub(crate) fn line_edit<'a>(
    line: &LineEdit,
    caret: Color,
    ghost: String,
    k: f32,
) -> Element<'a, Message> {
    let (before, after) = line.halves();
    row![
        label(before.to_owned(), size::TEXT, fade(color::text(), k)),
        block(size::CARET_W, size::TEXT, Some(fade(caret, k))),
        label(after.to_owned(), size::TEXT, fade(color::text(), k)),
        label(ghost, size::TEXT, fade(color::text_tertiary(), k)),
    ]
    .align_y(alignment::Vertical::Center)
    .into()
}

/// `path` as breadcrumbs, the root first: each segment's text (ancestors
/// keep their trailing `/`) and the folder a click opens. Too wide for
/// `fits` characters, the leading crumbs give way to one `…/`; if even the
/// current folder's name does not fit, its own tail is kept.
pub fn crumbs(path: &[u8], fits: usize) -> Vec<(String, Option<Vec<u8>>)> {
    let parts: Vec<&[u8]> = path
        .split(|&c| c == b'/')
        .filter(|p| !p.is_empty())
        .collect();
    let mut out = vec![("/".to_owned(), Some(b"/".to_vec()))];
    let mut at = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        at.push(b'/');
        at.extend_from_slice(p);
        let mut s = String::from_utf8_lossy(p).into_owned();
        if i + 1 < parts.len() {
            s.push('/');
        }
        out.push((s, Some(at.clone())));
    }
    let width =
        |v: &[(String, Option<Vec<u8>>)]| -> usize { v.iter().map(|c| c.0.chars().count()).sum() };
    if out.len() == 1 || width(&out) <= fits {
        return out;
    }
    const ELLIPSIS: &str = "…/";
    let last = out.len() - 1;
    let start = (1..last)
        .find(|&s| ELLIPSIS.chars().count() + width(&out[s..]) <= fits)
        .unwrap_or(last);
    if ELLIPSIS.chars().count() + width(&out[start..]) <= fits {
        let mut v = vec![(ELLIPSIS.to_owned(), None)];
        v.extend(out.drain(start..));
        return v;
    }
    let (name, to) = out.pop().unwrap_or_default();
    let n = name.chars().count();
    let keep = fits.saturating_sub(1);
    let tail: String = name.chars().skip(n.saturating_sub(keep)).collect();
    vec![(format!("…{tail}"), to)]
}

// ---------------------------------------------------------------- header

/// Caption-height column labels over the table, or the path editor's
/// completions while it is open. Clicking a label sorts by it (in ec-fogd).
fn header(app: &App, scrollbar: bool) -> Element<'_, Message> {
    let b = app.tabs.active();
    let lead = size::PILL_X + size::PAD_X;
    let content: Element<'_, Message> = match &app.overlay {
        Overlay::Path(p) => {
            let cands = p.candidates(b.show_hidden);
            let mut r = Row::new().spacing(size::GAP);
            if cands.is_empty() {
                r = r.push(caption(
                    "no folders",
                    size::TEXT_SMALL,
                    color::text_tertiary(),
                ));
            }
            for (i, e) in cands.iter().enumerate() {
                let fg = if i == p.pick % cands.len().max(1) {
                    color::text()
                } else {
                    color::text_tertiary()
                };
                r = r.push(label(format!("{}/", e.display()), size::TEXT_SMALL, fg));
            }
            container(r)
                .padding([0.0, lead])
                .width(Length::Fill)
                .clip(true)
                .into()
        }
        _ => {
            let s = b.sort;
            let trash = app.in_trash();
            // Hits are in the walk's order, which no column sorts: a search's
            // labels are plain.
            let searching = b.search.is_some();
            // A column label: quiet, the sorted one a step up, each a hover
            // target that sorts by it (in ec-fogd).
            let col =
                |name: &'static str, key: SortKey, w: Length, at| -> Element<'static, Message> {
                    let on = s.key == key;
                    let arrow = match (on && !searching, s.reverse) {
                        (false, _) => "",
                        (true, false) => " ↑",
                        (true, true) => " ↓",
                    };
                    let text = caption(
                        format!("{name}{arrow}"),
                        size::TEXT_SMALL,
                        if on {
                            color::text_secondary()
                        } else {
                            color::text_tertiary()
                        },
                    )
                    .width(Length::Fill)
                    .align_x(at);
                    if searching {
                        return container(text)
                            .padding([size::HAIRLINE * 2.0, size::COL_PAD])
                            .width(w)
                            .into();
                    }
                    parts::hover(
                        text,
                        Message::Header(key),
                        [size::HAIRLINE * 2.0, size::COL_PAD],
                    )
                    .width(w)
                    .into()
                };
            let left = alignment::Horizontal::Left;
            let right = alignment::Horizontal::Right;
            let name = if searching { "location" } else { "name" };
            let mut r = row![col(name, SortKey::Name, Length::Fill, left)];
            if trash {
                r = r.push(
                    container(caption("from", size::TEXT_SMALL, color::text_tertiary()))
                        .width(size::FROM_W),
                );
            }
            r = r
                .push(col("size", SortKey::Size, size::SIZE_W.into(), right))
                // ec-fogd sorts the trash by the files' own times: the label
                // says what the column shows.
                .push(col(
                    if trash { "deleted" } else { "modified" },
                    SortKey::Modified,
                    size::DATE_W.into(),
                    right,
                ));
            if !trash {
                r = r.push(col("kind", SortKey::Type, size::TYPE_W.into(), left));
            }
            container(r.align_y(alignment::Vertical::Center))
                .padding(
                    Padding::from([0.0, size::PILL_X])
                        .right(size::PILL_X + if scrollbar { size::SCROLLBAR_W } else { 0.0 }),
                )
                .into()
        }
    };
    column![
        container(content)
            .height(size::HEADER_H)
            .width(Length::Fill)
            .align_y(alignment::Vertical::Center),
        container(rule_h(1.0)).padding([0.0, lead]),
    ]
    .into()
}

// ---------------------------------------------------------------- list

fn list(app: &App) -> Element<'_, Message> {
    let b = app.tabs.active();
    if let (Some(s), 0) = (&b.search, b.len()) {
        // No hit yet: the search's own state, in the list's place.
        let (msg, c) = search_state(s);
        return container(caption(msg, size::TEXT_SMALL, c))
            .center(Length::Fill)
            .into();
    }
    if b.len() == 0 && b.complete && b.pending.is_none() {
        // An empty folder, or a filter with no match, says so quietly.
        let msg = if b.filter.is_empty() {
            "empty folder".to_owned()
        } else {
            format!("nothing matches “{}”", b.filter)
        };
        return container(caption(msg, size::TEXT_SMALL, color::text_tertiary()))
            .center(Length::Fill)
            .into();
    }
    if b.view == ViewMode::Grid {
        return crate::grid::grid(app);
    }
    let focused = list_focused(app);
    let tz = &app.tz;
    let renaming = match &app.overlay {
        Overlay::Name(NameEntry {
            what: NameFor::Rename { path, .. },
            line,
            ..
        }) => Some((path.as_slice(), line)),
        _ => None,
    };
    let trash = app.in_trash().then_some(&app.trash);
    let m = &app.motion;
    let hover = m.hovered.map(|i| (i, m.hover.value));
    let dragging = app.drag.is_some();
    let hot = match app.drop_at() {
        Some(DropAt::Row(i)) => Some(i),
        _ => None,
    };
    let ghost = app.drag.as_ref().map(|d| {
        let kind = if d.dir { Kind::Dir } else { Kind::File };
        (marks::entry(kind, d.name.as_bytes(), None), d.name.clone())
    });
    let len = b.len();
    // The metadata columns, right of the name, are the band's ground: a
    // press there starts a box, a press on the name drags the row.
    let trailing = if app.in_trash() {
        size::FROM_W + size::SIZE_W + size::DATE_W
    } else {
        size::SIZE_W + size::DATE_W + size::TYPE_W
    };
    let rows: Element<'_, Message> = virtual_list(len, size::ROW_H, move |i| {
        let cursor = match (i == b.selected, focused) {
            (false, _) => Cursor::No,
            (true, true) => Cursor::Focused,
            (true, false) => Cursor::Idle,
        };
        let entry = b.row(i);
        let path = || entry.map(|e| join(&b.path, &e.name)).unwrap_or_default();
        let extra = Extra {
            edit: renaming.filter(|(p, _)| *p == path()).map(|(_, l)| l),
            trash: trash.map(|t| t.get(&path())),
            // Under a drag the pointer aims; only the target lights.
            hover: hover
                .filter(|(h, _)| *h == i && !dragging)
                .map_or(0.0, |(_, k)| k),
            hot: hot == Some(i),
        };
        let r = list_row(entry, cursor, b.is_marked(i), tz, extra);
        // The whole row is the handle: a click picks it, a double click
        // opens it, a drag carries it (with the selection it is in).
        let mut d = draggable(r)
            .on_click(Message::Row(i))
            .on_double_click(Message::OpenRow(i))
            .on_drag(Message::Lift(i))
            .on_release(Message::Release)
            .lifted(dragging);
        if let Some((g, name)) = &ghost {
            d = d.ghost(parts::ghost(*g, name.clone()), size::GHOST_GAP);
        }
        let row = mouse_area(d)
            .on_enter(Message::Hover(i))
            .on_exit(Message::Unhover(i));
        right_press(row)
            .on_right(Message::ContextTarget(CtxTarget::Row(i)))
            .into()
    })
    // The cursor's pill slides under the rows on its spring.
    .underlay(m.pill.value, move || {
        container(
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| cursor_style(focused)),
        )
        .padding([size::HAIRLINE, size::PILL_X])
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    })
    .id(list_id())
    .into();
    rubber_band(
        rows,
        Rows {
            len,
            row_h: size::ROW_H,
            trailing,
            gutter: size::SCROLLBAR_W,
        },
        Message::Band,
    )
    .style(BandStyle {
        fill: color::mark(),
        rim: color::rim(),
        rim_width: size::HAIRLINE,
        radius: look().chip_radius,
    })
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cursor {
    No,
    /// The cursor, with the keyboard here: the pane's gold value.
    Focused,
    /// The cursor while another region has the keyboard.
    Idle,
}

/// What a row shows beyond its entry.
struct Extra<'a> {
    /// The name being typed, while this row is renamed.
    edit: Option<&'a LineEdit>,
    /// In the trash view: the item's record, if `ListTrash` named it.
    trash: Option<Option<&'a TrashItem>>,
    /// The pointer's wash, 0 to 1.
    hover: f32,
    /// A drag over this folder would land in it.
    hot: bool,
}

/// One row: `[icon] name … size modified kind`. The name is the reading
/// line, in the interface face, elided to its column; the metadata is Onest with tabular digits
/// and a step quieter, and still-coming metadata reads `·`. In the trash a
/// row is named by where it came from: `name from size deleted`. The
/// cursor's pill is not the row's: it slides beneath (see [`list`]).
fn list_row(
    entry: Option<&Entry>,
    cursor: Cursor,
    marked: bool,
    tz: &TimeZone,
    extra: Extra<'_>,
) -> Element<'static, Message> {
    let Some(entry) = entry else {
        return Space::new().into();
    };
    let fill = match (cursor, marked) {
        _ if extra.hot => None,
        (Cursor::No, true) => Some(color::mark()),
        (Cursor::No, false) if extra.hover > 0.0 => Some(fade(color::hover(), extra.hover)),
        _ => None,
    };
    let item = extra.trash.flatten();
    let shown = match item {
        Some(t) => basename(&t.original_path),
        None => entry.display().into_owned(),
    };
    let glyph = parts::glyph(marks::entry(entry.kind, &entry.name, entry.mode));
    let name: Element<'static, Message> = match extra.edit {
        // The caret is the gold while a name is typed; the row idles.
        Some(line) => line_edit(line, color::accent(), String::new(), 1.0),
        None => elide(shown)
            .size(size::TEXT)
            .font(if cursor == Cursor::Focused {
                font::UI_MEDIUM
            } else {
                font::UI
            })
            .color(if cursor == Cursor::Focused {
                color::accent_text()
            } else {
                color::text()
            })
            .into(),
    };
    let cell = |e: Element<'static, Message>, w: Length| {
        container(e)
            .padding([0.0, size::COL_PAD])
            .width(w)
            .clip(true)
    };
    let data = |s: String, w: f32| {
        cell(
            label(s, size::MONO, color::text_secondary())
                .width(Length::Fill)
                .align_x(alignment::Horizontal::Right)
                .into(),
            w.into(),
        )
    };
    let mut body = row![cell(
        row![glyph, name]
            .spacing(size::GLYPH_GAP)
            .align_y(alignment::Vertical::Center)
            .into(),
        Length::Fill
    )];
    match extra.trash {
        Some(item) => {
            let from = item
                .and_then(|t| split_parent(&t.original_path))
                // Elided from the left, like the path bar: the tail is what
                // tells two trashed items' folders apart.
                .map(|(dir, _)| {
                    let room = size::FROM_W - 2.0 * size::COL_PAD;
                    let fits = (room / (size::MONO * size::MONO_ADVANCE)) as usize;
                    crumbs(&dir, fits).into_iter().map(|(t, _)| t).collect()
                })
                .unwrap_or_else(|| PENDING.to_owned());
            let deleted = item
                .and_then(|t| t.deleted_s)
                .map(|s| i128::from(s) * 1_000_000_000);
            body = body
                .push(cell(
                    label(from, size::MONO, color::text_tertiary()).into(),
                    size::FROM_W.into(),
                ))
                .push(data(size_text(entry), size::SIZE_W))
                .push(data(date_text(deleted, tz), size::DATE_W));
        }
        None => {
            body = body
                .push(data(size_text(entry), size::SIZE_W))
                .push(data(date_text(entry.mtime_ns, tz), size::DATE_W))
                .push(cell(
                    caption(kind_text(entry), size::TEXT_SMALL, color::text_tertiary()).into(),
                    size::TYPE_W.into(),
                ));
        }
    }
    let body = body
        .align_y(alignment::Vertical::Center)
        .height(Length::Fill);
    let r = look().chip_radius;
    let hot = extra.hot;
    container(
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| match (hot, fill) {
                (true, _) => parts::drop_well(),
                (false, Some(f)) => pill(f, Color::TRANSPARENT, None, r),
                (false, None) => container::Style::default(),
            }),
    )
    .padding([size::HAIRLINE, size::PILL_X])
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// The kind column, in words: `Folder`, `Link`, an extension in capitals
/// (`PDF`), `Program`, `Document`. The sort key stays ec-fogd's `type_label`;
/// this only names it.
pub fn kind_text(e: &Entry) -> String {
    match e.kind {
        Kind::Dir => return "Folder".to_owned(),
        Kind::Symlink => return "Link".to_owned(),
        Kind::Unknown => return PENDING.to_owned(),
        Kind::File | Kind::Other => {}
    }
    match e.type_label().as_ref() {
        "file" => "Document".to_owned(),
        "exec" => "Program".to_owned(),
        "fifo" => "Pipe".to_owned(),
        "socket" => "Socket".to_owned(),
        "char" | "block" => "Device".to_owned(),
        "other" => "Other".to_owned(),
        ext => ext.to_uppercase(),
    }
}

/// Metadata ec-fogd has not sent yet.
const PENDING: &str = "·";

fn size_text(e: &Entry) -> String {
    match (e.kind, e.size) {
        (Kind::Dir, _) => String::new(),
        (_, None) => PENDING.to_owned(),
        (_, Some(n)) => bytes(n),
    }
}

fn date_text(mtime_ns: Option<i128>, tz: &TimeZone) -> String {
    let Some(ns) = mtime_ns else {
        return PENDING.to_owned();
    };
    match Timestamp::from_nanosecond(ns) {
        Ok(t) => t
            .to_zoned(tz.clone())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
        Err(_) => PENDING.to_owned(),
    }
}

/// Binary units: `812 B`, `4.0 KiB`, `12 KiB`, `1.5 GiB`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{:.0} {}", v.floor(), UNITS[u])
    }
}

// ---------------------------------------------------------------- status

fn status_line<'a>(app: &'a App, b: &'a Browser) -> Element<'a, Message> {
    let mut left = Row::new().spacing(size::GAP);
    if let Some(s) = &b.search {
        let (text, c) = search_state(s);
        left = left.push(caption(text, size::TEXT_SMALL, c));
    } else {
        let count = if b.filter.is_empty() {
            items(b.len())
        } else {
            format!("{} of {}", group(b.len()), items(b.unfiltered()))
        };
        left = left.push(caption(count, size::TEXT_SMALL, color::text_secondary()));
        let hidden = b.total() - b.unfiltered();
        if hidden > 0 {
            left = left.push(caption(
                format!("{} hidden", group(hidden)),
                size::TEXT_SMALL,
                color::text_tertiary(),
            ));
        }
        if !b.filter.is_empty() {
            left = left.push(row![
                caption("filter ", size::TEXT_SMALL, color::text_tertiary()),
                caption(b.filter.clone(), size::TEXT_SMALL, color::text()),
            ]);
        }
    }
    let sel = b.selection();
    if !sel.is_empty() {
        left = left.push(caption(
            match b.selected_bytes() {
                Some(n) => format!("{} selected · {}", group(sel.len()), bytes(n)),
                None => format!("{} selected", group(sel.len())),
            },
            size::TEXT_SMALL,
            color::text(),
        ));
    }
    if b.pending.is_some() || !b.complete {
        left = left.push(caption(
            "listing…",
            size::TEXT_SMALL,
            color::text_tertiary(),
        ));
    }
    if let Overlay::Name(n) = &app.overlay {
        let rename = matches!(n.what, NameFor::Rename { .. });
        // A new name's error sits in the header beside it; an inline
        // rename has no room in its row, so its error comes here.
        let (s, c) = match n.error {
            Some(e) if rename => (e.to_owned(), color::danger()),
            _ if rename => (
                "enter rename · esc cancel".to_owned(),
                color::text_tertiary(),
            ),
            _ => (
                "enter create · esc cancel".to_owned(),
                color::text_tertiary(),
            ),
        };
        left = left.push(caption(s, size::TEXT_SMALL, c));
    } else if let Some((path, errno)) = &b.error {
        left = left.push(caption(
            format!("{} — {}", strerror(*errno), String::from_utf8_lossy(path)),
            size::TEXT_SMALL,
            color::danger(),
        ));
    } else if let Some(n) = &b.notice {
        let (s, c) = notice(n);
        left = left.push(caption(s, size::TEXT_SMALL, c));
    }
    let mut right = Row::new().spacing(size::GAP);
    if let Some((free, _total)) = b.space {
        right = right.push(caption(
            format!("{} free", bytes(free)),
            size::TEXT_SMALL,
            color::text_tertiary(),
        ));
    }
    // Jobs and the daemon speak only when there is something to say.
    let live = app.tray.live();
    if live > 0 {
        right = right.push(caption(
            match live {
                1 => "1 job".to_owned(),
                n => format!("{} jobs", group(n)),
            },
            size::TEXT_SMALL,
            color::text_secondary(),
        ));
    }
    match app.fogd {
        Fogd::Up => {}
        Fogd::Connecting => {
            right = right.push(caption(
                "connecting…",
                size::TEXT_SMALL,
                color::text_tertiary(),
            ));
        }
        Fogd::Down => {
            right = right.push(caption(
                "ec-fogd not running",
                size::TEXT_SMALL,
                color::danger(),
            ));
        }
    }
    // The left side yields and clips; the right side never does.
    row![container(left).width(Length::Fill).clip(true), right]
        .spacing(size::GAP)
        .into()
}

fn items(n: usize) -> String {
    match n {
        1 => "1 item".to_owned(),
        n => format!("{} items", group(n)),
    }
}

fn strerror(errno: i32) -> String {
    let msg = std::io::Error::from_raw_os_error(errno).to_string();
    msg.split(" (os error").next().unwrap_or(&msg).to_owned()
}

fn notice(n: &Notice) -> (String, Color) {
    let lossy = |p: &[u8]| String::from_utf8_lossy(p).into_owned();
    match n {
        Notice::Opened(p) => (format!("opened {}", basename(p)), color::text_tertiary()),
        Notice::OpenFailed(p, e) => (
            format!("cannot open {}: {}", lossy(p), strerror(*e)),
            color::danger(),
        ),
        Notice::Ran(name) => (format!("ran {name}"), color::text_tertiary()),
        Notice::RunFailed(name, why) => (format!("{name}: {why}"), color::danger()),
        Notice::Unavailable(a) => (format!("{a}: not in this build"), color::text_tertiary()),
        Notice::Hint(s) => ((*s).to_owned(), color::text_tertiary()),
        Notice::Clipboard(op, n) => (
            if *op == ClipOp::Cut {
                format!("{} cut · paste to move", items(*n))
            } else {
                format!("{} on the clipboard", items(*n))
            },
            color::text_secondary(),
        ),
        Notice::NothingToPaste => ("nothing to paste".to_owned(), color::text_tertiary()),
        Notice::Skipped(k) => (
            format!("{} skipped · nothing changed", k.label()),
            color::text_secondary(),
        ),
    }
}

/// `100002` as `100,002`.
pub fn group(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

// ---------------------------------------------------------------- tray

/// The job tray: a glass card of meters under the table, one per job,
/// each `kind  file  amount  eta  controls` over a rounded progress bar.
/// The cursor is gold only while the tray has the keyboard. `k` is its
/// spring: it fades and settles in when the first job arrives, and its
/// room opens and closes with it.
fn tray<'a>(app: &'a App, jobs: &'a [Job], k: f32) -> Element<'a, Message> {
    let l = look();
    let focused = app.focus == Focus::Jobs && unobstructed(app);
    let now = Instant::now();
    let ink = ink(k);
    let start = app.tray.cursor.saturating_sub(size::TRAY_ROWS - 1);
    let mut col = Column::new().spacing(size::HAIRLINE * 2.0);
    for (i, j) in jobs.iter().enumerate().skip(start).take(size::TRAY_ROWS) {
        col = col.push(job_row(j, focused && i == app.tray.cursor, now, ink));
    }
    let hidden = jobs.len().saturating_sub(size::TRAY_ROWS);
    if hidden > 0 {
        let hint = chord_of(app, Target::Action(Action::FocusJobs));
        col = col.push(
            container(caption(
                format!("{} more · {hint}", group(hidden)),
                size::TEXT_SMALL,
                fade(color::text_tertiary(), ink),
            ))
            .padding([0.0, size::PAD_X])
            .height(size::HEADER_H)
            .align_y(alignment::Vertical::Center),
        );
    }
    let card = Fade::new(
        glass_panel(l.radius, !glass_on(), container(col).width(Length::Fill)),
        k,
        0.0,
        color::base(),
    );
    let shown = jobs.len().min(size::TRAY_ROWS) as f32;
    let full = size::INSET
        + 2.0 * space::CARD
        + shown * (size::ROW_H + size::PROGRESS_H + 4.0 * size::HAIRLINE)
        + (shown - 1.0) * 2.0 * size::HAIRLINE
        + if hidden > 0 {
            size::HEADER_H + 2.0 * size::HAIRLINE
        } else {
            0.0
        };
    container(card)
        .padding(Padding::from(size::INSET).bottom(0.0))
        .width(Length::Fill)
        .height(full * k.clamp(0.0, 1.0))
        .clip(true)
        .into()
}

fn job_row(j: &Job, cursor: bool, now: Instant, k: f32) -> Element<'static, Message> {
    let kind_fg = if cursor {
        color::accent_text()
    } else {
        color::text_secondary()
    };
    let failed = matches!(j.status, JobStatus::Failed { .. });
    let mut what = job_subject(j);
    if let JobStatus::Failed { msg, .. } = &j.status {
        what = format!("{what} — {msg}");
    }
    let amount = job_amount(j);
    let (state, state_fg) = match &j.status {
        JobStatus::Queued => ("queued".to_owned(), color::text_tertiary()),
        JobStatus::Running => (
            j.eta(now).map(clock).unwrap_or_default(),
            color::text_tertiary(),
        ),
        JobStatus::Paused => ("paused".to_owned(), color::text()),
        JobStatus::Conflict { .. } | JobStatus::Waiting { .. } => {
            ("waiting".to_owned(), color::text())
        }
        JobStatus::Done if j.skipped_all() => ("skipped".to_owned(), color::text_secondary()),
        JobStatus::Done => ("done".to_owned(), color::text_tertiary()),
        JobStatus::Failed { .. } => ("failed".to_owned(), color::danger()),
        JobStatus::Cancelled => ("cancelled".to_owned(), color::text_tertiary()),
    };
    let ctl = |key: &'static str, word: &'static str, c: JobCtl| {
        parts::hover(
            row![
                label(key, size::MONO, fade(color::text_tertiary(), k)),
                caption(
                    format!(" {word}"),
                    size::TEXT_SMALL,
                    fade(color::text_secondary(), k)
                ),
            ]
            .align_y(alignment::Vertical::Center),
            Message::Job(j.id, c),
            [size::HAIRLINE * 2.0, size::CRUMB_X * 2.0],
        )
    };
    let mut controls = Row::new().spacing(size::PILL_X);
    if j.live() {
        // A drive job has nothing to pause: it waits or runs its calls. Only
        // cancel is offered while it waits.
        let drive = matches!(j.kind, JobKind::Mount | JobKind::Unmount | JobKind::Eject);
        if !drive && !matches!(j.status, JobStatus::Waiting { .. }) {
            let pause = if j.status == JobStatus::Paused {
                "resume"
            } else {
                "pause"
            };
            controls = controls.push(ctl("p", pause, JobCtl::Pause));
        }
        controls = controls.push(ctl("c", "cancel", JobCtl::Cancel));
    } else {
        controls = controls.push(ctl("x", "dismiss", JobCtl::Dismiss));
    }
    let right = |s: String, w: f32, c: Color| {
        label(s, size::TEXT_SMALL, fade(c, k))
            .width(w)
            .align_x(alignment::Horizontal::Right)
    };
    let body = row![
        caption(j.kind.label(), size::TEXT_SMALL, fade(kind_fg, k)).width(size::KIND_W),
        elide(what).size(size::TEXT).font(font::UI).color(fade(
            if failed {
                color::danger()
            } else {
                color::text()
            },
            k
        )),
        right(amount, size::AMOUNT_W, color::text_secondary()),
        right(state, size::ETA_W, state_fg),
        container(controls).padding(Padding::ZERO.left(size::GAP)),
    ]
    .align_y(alignment::Vertical::Center)
    .height(size::ROW_H);
    container(column![body, progress(j.fraction(), failed, k)])
        .padding([
            size::HAIRLINE * 2.0,
            size::PAD_X - size::PANEL_PAD + size::PILL_X,
        ])
        .width(Length::Fill)
        .style(move |_| {
            if cursor {
                cursor_style(true)
            } else {
                container::Style::default()
            }
        })
        .into()
}

/// A tray row's amount: bytes, files or what was skipped. A new folder or
/// file is one thing: its subject says it all ("1 / 1 files" said nothing).
fn job_amount(j: &Job) -> String {
    if matches!(j.kind, JobKind::Mkdir | JobKind::CreateFile) {
        return String::new();
    }
    // A drive job says what it waits for, in the amount column.
    if let JobStatus::Waiting { jobs } = j.status {
        let word = if jobs == 1 { "job" } else { "jobs" };
        return format!("for {} {word} on the drive", group(jobs as usize));
    }
    if j.files_skipped > 0 && !j.live() {
        // Bytes read as copied; say what was left alone instead.
        format!(
            "{} / {} skipped",
            group(j.files_skipped as usize),
            group(j.files_total as usize)
        )
    } else if j.bytes_total > 0 {
        format!("{} / {}", bytes(j.bytes_done), bytes(j.bytes_total))
    } else if j.files_total > 0 {
        format!(
            "{} / {} files",
            group(j.files_done as usize),
            group(j.files_total as usize)
        )
    } else {
        String::new()
    }
}

/// A rounded meter: the done part over the track.
fn progress<'a>(fraction: Option<f32>, failed: bool, k: f32) -> Element<'a, Message> {
    const STEPS: f32 = 1000.0;
    let done = (fraction.unwrap_or(0.0).clamp(0.0, 1.0) * STEPS) as u16;
    let tone = fade(
        if failed {
            color::danger()
        } else {
            color::progress()
        },
        k,
    );
    let r = size::PROGRESS_H / 2.0;
    let mut bar = Row::new().height(size::PROGRESS_H);
    if done > 0 {
        bar = bar.push(
            container(Space::new())
                .width(Length::FillPortion(done))
                .height(Length::Fill)
                .style(move |_| pill(tone, Color::TRANSPARENT, None, r)),
        );
    }
    if done < STEPS as u16 {
        bar = bar.push(Space::new().width(Length::FillPortion(STEPS as u16 - done)));
    }
    let track = fade(color::track(), k);
    container(bar)
        .width(Length::Fill)
        .style(move |_| pill(track, Color::TRANSPARENT, None, r))
        .into()
}

/// `0:42`, `12:05`, `1:02:03`.
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02} left", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02} left", s / 60, s % 60)
    }
}

// ---------------------------------------------------------------- sheets

/// One of a dialog's choices: `key word`, the pick a gold pill, or a
/// danger one when the choice destroys. Choices share the sheet's width
/// equally.
fn choice(
    key: &'static str,
    word: &'static str,
    on: bool,
    fg: Color,
    press: Message,
    k: f32,
) -> Element<'static, Message> {
    let danger = fg == color::danger();
    let fg = if on && !danger {
        color::accent_text()
    } else {
        fg
    };
    let mut words = Row::new();
    if !key.is_empty() {
        words = words.push(label(
            format!("{key} "),
            size::TEXT_SMALL,
            fade(color::text_tertiary(), k),
        ));
    }
    words = words.push(caption(word, size::TEXT, fade(fg, k)).font(if on {
        font::UI_MEDIUM
    } else {
        font::UI
    }));
    let cell = container(words.align_y(alignment::Vertical::Center))
        .padding([size::CHOICE_PAD_Y, size::CHOICE_PAD_X])
        .width(Length::Fill)
        .height(size::ROW_H + size::CHOICE_PAD_Y)
        .align_x(alignment::Horizontal::Center)
        .align_y(alignment::Vertical::Center)
        .style(move |_| match (on && k > 0.0, danger) {
            (false, _) => container::Style::default(),
            (true, false) => cursor_style(true),
            (true, true) => pill(
                color::danger_fill(),
                color::danger(),
                None,
                look().chip_radius,
            ),
        });
    if on {
        mouse_area(cell).on_press(press).into()
    } else {
        parts::hover(cell, press, 0.0).width(Length::Fill).into()
    }
}

/// Padding around a sheet's section.
fn section<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding([size::CHROME_Y * 1.5, size::SHEET_PAD])
        .width(Length::Fill)
        .into()
}

/// A job found its destination taken: the two files side by side, then
/// the choices. Skip is picked first; `a` applies the answer to the rest
/// of this job's conflicts. `k` fades the content in with its sheet.
fn conflict_dialog<'a>(app: &'a App, c: &'a Conflict, k: f32) -> Element<'a, Message> {
    let lossy = |p: Vec<u8>| String::from_utf8_lossy(&p).into_owned();
    let dir = |p: &[u8]| split_parent(p).map(|(d, _)| lossy(d)).unwrap_or_default();
    let waiting = app.conflicts.len();
    let f = |c: Color| fade(c, k);
    let head = column![
        row![
            container(
                caption(
                    format!("“{}” already exists", basename(&c.dest)),
                    size::TEXT,
                    f(color::text())
                )
                .font(font::UI_SEMIBOLD)
            )
            .width(Length::Fill)
            .clip(true),
            caption(
                if waiting > 1 {
                    format!("1 of {}", group(waiting))
                } else {
                    String::new()
                },
                size::TEXT_SMALL,
                f(color::text_tertiary())
            ),
        ],
        container(label(
            format!("in {}", dir(&c.dest)),
            size::TEXT_SMALL,
            f(color::text_tertiary())
        ))
        .clip(true),
    ]
    .spacing(size::HAIRLINE * 2.0);
    let tz = &app.tz;
    let side =
        |title: &'static str, path: &[u8], st: Option<&StatReply>, other: Option<&StatReply>| {
            let files = |s: &StatReply| s.kind != Kind::Dir;
            let (size_s, date) = match st {
                Some(s) if s.kind == Kind::Dir => {
                    ("folder".to_owned(), date_text(Some(s.mtime_ns), tz))
                }
                Some(s) => (bytes(s.size), date_text(Some(s.mtime_ns), tz)),
                None => (PENDING.to_owned(), PENDING.to_owned()),
            };
            let (larger, newer) = match (st, other) {
                (Some(a), Some(b)) => (
                    files(a) && files(b) && a.size > b.size,
                    a.mtime_ns > b.mtime_ns,
                ),
                _ => (false, false),
            };
            let fact = |v: String, tag: bool, word: &'static str| {
                row![
                    label(v, size::TEXT_SMALL, f(color::text_secondary())),
                    caption(
                        if tag {
                            format!("  {word}")
                        } else {
                            String::new()
                        },
                        size::TEXT_SMALL,
                        f(color::text())
                    ),
                ]
            };
            container(
                column![
                    caption(title, size::CAPTION, f(color::text_tertiary())),
                    // The header names the full folder; each side needs only
                    // its own folder's name to tell the two apart.
                    container(label(
                        format!("{}/", basename(dir(path).as_bytes())),
                        size::TEXT_SMALL,
                        f(color::text_secondary())
                    ))
                    .clip(true),
                    fact(size_s, larger, "larger"),
                    fact(date, newer, "newer"),
                ]
                .spacing(size::HAIRLINE * 2.0),
            )
            .width(Length::Fill)
        };
    let sides = row![
        side(
            "existing",
            &c.dest,
            c.dest_stat.as_ref(),
            c.src_stat.as_ref()
        ),
        side(
            "incoming",
            &c.src,
            c.src_stat.as_ref(),
            c.dest_stat.as_ref()
        ),
    ]
    .spacing(size::GAP);
    let mut choices = Row::new().spacing(size::PILL_X);
    for r in c.choices() {
        choices = choices.push(choice(
            resolution_key(r),
            resolution_label(r),
            r == c.pick,
            color::text_secondary(),
            Message::Resolve(r),
            k,
        ));
    }
    let footer = row![
        parts::hover(
            row![
                label("a ", size::TEXT_SMALL, f(color::text_tertiary())),
                caption(
                    if c.apply_all {
                        "apply to all: on"
                    } else {
                        "apply to all: off"
                    },
                    size::TEXT_SMALL,
                    f(if c.apply_all {
                        color::text()
                    } else {
                        color::text_secondary()
                    })
                ),
            ]
            .align_y(alignment::Vertical::Center),
            Message::ApplyAll,
            [size::HAIRLINE * 2.0, size::CRUMB_X * 2.0],
        ),
        Space::new().width(Length::Fill),
        caption(
            "enter choose · esc skip",
            size::TEXT_SMALL,
            f(color::text_tertiary())
        ),
    ];
    container(column![
        section(head),
        container(rule_h(k)).padding([0.0, size::SHEET_PAD]),
        section(sides),
        container(choices).padding([0.0, size::PANEL_PAD]),
        section(footer),
    ])
    .width(size::DIALOG_W)
    .into()
}

/// The letter that picks `r` in the conflict dialog.
fn resolution_key(r: ec_fog_proto::Resolution) -> &'static str {
    use ec_fog_proto::Resolution as R;
    match r {
        R::Replace => "r",
        R::Skip => "s",
        R::KeepBoth => "k",
        R::Merge => "m",
    }
}

/// Permanent delete: what goes, that it cannot come back, and Cancel
/// picked until the user moves to Delete.
fn confirm_dialog(c: &Confirm, k: f32) -> Element<'_, Message> {
    let f = |c: Color| fade(c, k);
    let head = column![
        caption(c.headline(), size::TEXT, f(color::text())).font(font::UI_SEMIBOLD),
        container(label(
            c.listing(),
            size::TEXT_SMALL,
            f(color::text_secondary())
        ))
        .clip(true),
        caption(
            "this cannot be undone",
            size::TEXT_SMALL,
            f(color::text_tertiary())
        ),
    ]
    .spacing(size::HAIRLINE * 2.0);
    let choices = row![
        choice(
            "esc",
            "cancel",
            !c.delete,
            color::text_secondary(),
            Message::Confirm(false),
            k
        ),
        choice(
            "",
            "delete permanently",
            c.delete,
            color::danger(),
            Message::Confirm(true),
            k
        ),
    ]
    .spacing(size::PILL_X);
    container(column![
        section(head),
        container(choices).padding([0.0, size::PANEL_PAD]),
        section(row![
            Space::new().width(Length::Fill),
            caption(
                "← → choose · enter confirm",
                size::TEXT_SMALL,
                f(color::text_tertiary())
            ),
        ]),
    ])
    .width(size::DIALOG_W)
    .into()
}

/// Naming a new folder or file: a small sheet under the top edge, the
/// caret the gold, an error below the line.
fn name_sheet(n: &NameEntry, k: f32) -> Element<'_, Message> {
    let what = if n.what == NameFor::Folder {
        "new folder"
    } else {
        "new file"
    };
    let (hint, hint_fg) = match n.error {
        Some(e) => (e.to_owned(), color::danger()),
        None => (
            "enter create · esc cancel".to_owned(),
            color::text_tertiary(),
        ),
    };
    container(
        column![
            caption(what, size::CAPTION, fade(color::text_tertiary(), k)),
            field(line_edit(&n.line, color::accent(), String::new(), k), k),
            caption(hint, size::TEXT_SMALL, fade(hint_fg, k)),
        ]
        .spacing(size::PILL_X),
    )
    .padding(size::SHEET_PAD)
    .width(size::NAME_W)
    .into()
}

/// An inset input field inside a sheet.
fn field<'a>(content: Element<'a, Message>, k: f32) -> Element<'a, Message> {
    let l = look();
    let (fill, border) = (fade(color::mark(), k), fade(color::border(), k));
    container(content)
        .padding([0.0, size::PAD_X - size::PILL_X])
        .height(size::INPUT_H)
        .width(Length::Fill)
        .align_y(alignment::Vertical::Center)
        .clip(true)
        .style(move |_| pill(fill, border, None, l.inset_radius))
        .into()
}

/// The context menu over the window: a scrim (a click outside closes the
/// menu), the main panel at the pointer, and an open submenu beside its row.
/// Both are kept inside the window: the menu is clamped to the room, so it
/// never runs off an edge, and a submenu flips left when the right has none.
fn context_overlay<'a>(base: Element<'a, Message>, c: &'a ContextMenu) -> Element<'a, Message> {
    let layer = responsive(move |room: Size| context_layer(c, room));
    stack![base, layer].into()
}

/// The context menu's layer for a window of `room`.
fn context_layer(c: &ContextMenu, room: Size) -> Element<'_, Message> {
    let w = size::MENU_W;
    let x = clamp_to(c.at.0 as f32, room.width - w);
    let y = clamp_to(c.at.1 as f32, room.height - context::panel_height(&c.items));
    let cursor = match c.sub {
        Some(_) => None,
        None => Some(c.cursor),
    };
    let main = anchored::panel(
        &context::entries(&c.items, &[]),
        cursor,
        Message::ContextPick,
    );
    let mut layers = stack![scrim(Some(Message::Dismiss), 0.0), placed(main, x, y),];
    if let (Some((p, j)), Some(items)) = (c.sub, c.sub_items()) {
        let sub_h = context::panel_height(items);
        let right = x + w;
        let sx = if right + w <= room.width {
            right
        } else {
            x - w
        };
        let sx = clamp_to(sx, room.width - w);
        let sy = clamp_to(
            y + size::MENU_PAD + context::rows_before(&c.items, p),
            room.height - sub_h,
        );
        let sub = anchored::panel(
            &context::entries(items, &[p]),
            Some(j),
            Message::ContextPick,
        );
        layers = layers.push(placed(sub, sx, sy));
    }
    layers.into()
}

/// `v` kept in `[0, max]`; a window too small for the menu pins it to the
/// top or left.
fn clamp_to(v: f32, max: f32) -> f32 {
    v.min(max).max(0.0)
}

/// A panel placed at `(x, y)` from the window's top left, filling the layer.
fn placed<'a>(panel: Element<'a, Message>, x: f32, y: f32) -> Element<'a, Message> {
    container(panel)
        .padding(Padding {
            top: y,
            right: 0.0,
            bottom: 0.0,
            left: x,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Left)
        .align_y(alignment::Vertical::Top)
        .into()
}

/// "Choose another app": a sheet under the top edge like the palette, the
/// type-to-filter query in an inset field, the installed applications below
/// with the pick as the gold pill. Enter opens with the pick.
fn apps_sheet(s: &AppsSheet, k: f32) -> Element<'_, Message> {
    let f = |c: Color| fade(c, k);
    let items = s.matches();
    let pick = s.pick.min(items.len().saturating_sub(1));
    let start = pick.saturating_sub(size::PALETTE_ROWS - 1);
    let input = field(
        row![
            label(": ", size::TEXT, f(color::text_tertiary())),
            line_edit(&s.line, color::text(), String::new(), k),
        ]
        .into(),
        k,
    );
    let mut rows = Column::new();
    if items.is_empty() {
        let msg = if s.apps.is_none() {
            "looking for applications"
        } else {
            "no application matches"
        };
        rows = rows.push(
            container(caption(msg, size::TEXT_SMALL, f(color::text_tertiary())))
                .padding([size::CHROME_Y, size::PAD_X - size::PILL_X]),
        );
    }
    for (i, app) in items
        .iter()
        .enumerate()
        .skip(start)
        .take(size::PALETTE_ROWS)
    {
        let on = i == pick;
        let fg = if on {
            color::accent_text()
        } else {
            color::text_secondary()
        };
        let r = container(
            container(caption(app.name.clone(), size::TEXT, f(fg)))
                .width(Length::Fill)
                .clip(true),
        )
        .padding([0.0, size::PAD_X - size::PILL_X])
        .width(Length::Fill)
        .height(size::ROW_H)
        .align_y(alignment::Vertical::Center)
        .style(move |_| {
            if on && k > 0.0 {
                cursor_style(true)
            } else {
                container::Style::default()
            }
        });
        rows = rows.push(if on && k > 0.0 {
            Element::from(mouse_area(r).on_press(Message::AppsPick(i)))
        } else {
            parts::hover(r, Message::AppsPick(i), Padding::ZERO)
                .width(Length::Fill)
                .into()
        });
    }
    container(
        column![
            caption("open with", size::CAPTION, f(color::text_tertiary())),
            input,
            rows,
            caption(
                "enter open · esc cancel",
                size::TEXT_SMALL,
                f(color::text_tertiary())
            ),
        ]
        .spacing(size::PILL_X),
    )
    .padding(size::PANEL_PAD)
    .width(size::PALETTE_W)
    .into()
}

/// The command palette: a glass sheet under the top edge, the query in an
/// inset field, then the matches with their chords right-aligned. The pick
/// is the gold pill; the caret stays white so the pick keeps the only gold.
fn palette<'a>(app: &'a App, p: &'a Palette, k: f32) -> Element<'a, Message> {
    let f = |c: Color| fade(c, k);
    let items = p.matches(&app.actions);
    let pick = p.pick.min(items.len().saturating_sub(1));
    let start = pick.saturating_sub(size::PALETTE_ROWS - 1);
    let input = field(
        row![
            label(": ", size::TEXT, f(color::text_tertiary())),
            line_edit(&p.line, color::text(), String::new(), k),
        ]
        .into(),
        k,
    );
    let mut rows = Column::new();
    if items.is_empty() {
        rows = rows.push(
            container(caption(
                "no match",
                size::TEXT_SMALL,
                f(color::text_tertiary()),
            ))
            .padding([size::CHROME_Y, size::PAD_X - size::PILL_X]),
        );
    }
    for (i, item) in items
        .iter()
        .enumerate()
        .skip(start)
        .take(size::PALETTE_ROWS)
    {
        let on = i == pick;
        let (name, hint) = match item {
            Item::Action(a) => (a.name().to_owned(), chord_of(app, Target::Action(*a))),
            Item::Custom(c) => {
                let a = &app.actions[*c];
                (
                    a.name.clone(),
                    a.key.map(|k| k.to_string()).unwrap_or_else(|| {
                        Some(chord_of(app, Target::Custom(a.name.clone())))
                            .filter(|c| !c.is_empty())
                            .unwrap_or_else(|| "action".to_owned())
                    }),
                )
            }
        };
        let fg = if on {
            color::accent_text()
        } else {
            color::text_secondary()
        };
        let r = container(
            row![
                container(caption(name, size::TEXT, f(fg)))
                    .width(Length::Fill)
                    .clip(true),
                label(hint, size::TEXT_SMALL, f(color::text_tertiary())),
            ]
            .align_y(alignment::Vertical::Center),
        )
        .padding([0.0, size::PAD_X - size::PILL_X])
        .width(Length::Fill)
        .height(size::ROW_H)
        .align_y(alignment::Vertical::Center)
        .style(move |_| {
            if on && k > 0.0 {
                cursor_style(true)
            } else {
                container::Style::default()
            }
        });
        // The picked row wears the cursor; the others wash under the
        // pointer.
        rows = rows.push(if on && k > 0.0 {
            Element::from(mouse_area(r).on_press(Message::Run(*item)))
        } else {
            parts::hover(r, Message::Run(*item), Padding::ZERO)
                .width(Length::Fill)
                .into()
        });
    }
    container(column![input, rows].spacing(size::PILL_X))
        .padding(size::PANEL_PAD)
        .width(size::PALETTE_W)
        .into()
}

/// Every chord bound to `t`, as fog.kdl spells it, in the config's order.
pub(crate) fn chords_of(app: &App, t: Target) -> Vec<String> {
    app.keys
        .iter()
        .filter(|(_, v)| **v == t)
        .map(|(k, _)| k.to_string())
        .collect()
}

fn chord_of(app: &App, t: Target) -> String {
    app.keys
        .iter()
        .find(|(_, v)| **v == t)
        .map(|(k, _)| k.to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{bytes, crumbs, group, job_amount, job_subject, kind_text};
    use ec_fog_proto::{Entry, Kind};

    fn texts(v: Vec<(String, Option<Vec<u8>>)>) -> Vec<String> {
        v.into_iter().map(|c| c.0).collect()
    }

    #[test]
    fn crumbs_elide_from_the_left() {
        assert_eq!(texts(crumbs(b"/", 10)), ["/"]);
        assert_eq!(
            texts(crumbs(b"/home/u/src", 40)),
            ["/", "home/", "u/", "src"]
        );
        // 11 chars do not fit in 9: keep "…/u/src".
        assert_eq!(texts(crumbs(b"/home/u/src", 9)), ["…/", "u/", "src"]);
        assert_eq!(texts(crumbs(b"/home/u/src", 6)), ["…/", "src"]);
        // Not even "…/src": the name's own tail.
        assert_eq!(texts(crumbs(b"/home/u/src", 3)), ["…rc"]);
        assert_eq!(texts(crumbs(b"/home/u/src", 0)), ["…"]);
    }

    #[test]
    fn crumbs_open_their_folder() {
        let c = crumbs(b"/home/u/src", 40);
        let to: Vec<Option<&[u8]>> = c.iter().map(|c| c.1.as_deref()).collect();
        assert_eq!(
            to,
            [
                Some(&b"/"[..]),
                Some(&b"/home"[..]),
                Some(&b"/home/u"[..]),
                Some(&b"/home/u/src"[..])
            ]
        );
        assert_eq!(crumbs(b"/home/u/src", 9)[0].1, None);
    }

    #[test]
    fn bytes_are_binary() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(812), "812 B");
        assert_eq!(bytes(4096), "4.0 KiB");
        assert_eq!(bytes(12 * 1024 + 700), "12 KiB");
        assert_eq!(bytes(3 << 29), "1.5 GiB");
    }

    #[test]
    fn group_thousands() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(1000), "1,000");
        assert_eq!(group(100_002), "100,002");
        assert_eq!(group(1_234_567), "1,234,567");
    }

    #[test]
    fn an_undo_row_names_what_it_undoes_never_slash() {
        use crate::ops::Tray;
        use ec_fog_proto::{ConflictPolicy, JobSpec, JobStatus, Reply};
        let now = std::time::Instant::now();
        let state = |id, state| Reply::JobState { id, state };
        let mut t = Tray::default();
        t.undo();
        t.on_reply(&state(1, JobStatus::Queued), now);
        assert_eq!(job_subject(t.get(1).unwrap()), "undo last change");
        t.submit(JobSpec::Trash {
            paths: vec![b"/w/a.txt".to_vec()],
            on_conflict: ConflictPolicy::Fail,
        });
        t.on_reply(&Reply::JobAccepted { id: 2 }, now);
        t.on_reply(
            &Reply::Journaled {
                id: 2,
                undoable: true,
            },
            now,
        );
        t.on_reply(&state(2, JobStatus::Done), now);
        assert_eq!(job_subject(t.get(2).unwrap()), "a.txt");
        t.undo();
        t.on_reply(&state(3, JobStatus::Queued), now);
        assert_eq!(job_subject(t.get(3).unwrap()), "undo trash a.txt");
        // Another client's job with nothing known yet.
        t.on_reply(&state(4, JobStatus::Queued), now);
        assert_eq!(job_subject(t.get(4).unwrap()), "job");
    }

    #[test]
    fn a_new_folder_is_named_not_counted() {
        use crate::ops::Tray;
        use ec_fog_proto::{ConflictPolicy, JobSpec, JobStatus, Reply};
        let now = std::time::Instant::now();
        let mut t = Tray::default();
        t.submit(JobSpec::Mkdir {
            path: b"/w/NewDir".to_vec(),
            on_conflict: ConflictPolicy::Fail,
        });
        t.on_reply(&Reply::JobAccepted { id: 1 }, now);
        t.on_reply(
            &Reply::JobProgress {
                id: 1,
                bytes_done: 0,
                bytes_total: 0,
                files_done: 1,
                files_total: 1,
                files_skipped: 0,
                current: b"/w/NewDir".to_vec(),
            },
            now,
        );
        assert_eq!(job_subject(t.get(1).unwrap()), "NewDir");
        t.on_reply(
            &Reply::JobState {
                id: 1,
                state: JobStatus::Done,
            },
            now,
        );
        let j = t.get(1).unwrap();
        assert_eq!(job_subject(j), "created NewDir");
        assert_eq!(job_amount(j), "");
    }

    #[test]
    fn a_folder_copy_is_named_by_its_source_not_its_last_file() {
        use crate::ops::Tray;
        use ec_fog_proto::{ConflictPolicy, JobSpec, JobStatus, Reply};
        let now = std::time::Instant::now();
        let progress = |id, current: &[u8], skipped| Reply::JobProgress {
            id,
            bytes_done: 10,
            bytes_total: 10,
            files_done: 2,
            files_total: 2,
            files_skipped: skipped,
            current: current.to_vec(),
        };
        let mut t = Tray::default();
        t.submit(JobSpec::Copy {
            srcs: vec![b"/w/bulk".to_vec()],
            dest: b"/d".to_vec(),
            on_conflict: ConflictPolicy::Ask,
        });
        t.on_reply(&Reply::JobAccepted { id: 1 }, now);
        t.on_reply(&progress(1, b"/w/bulk/f00000", 0), now);
        assert_eq!(job_subject(t.get(1).unwrap()), "bulk");
        t.on_reply(
            &Reply::JobState {
                id: 1,
                state: JobStatus::Done,
            },
            now,
        );
        assert_eq!(job_subject(t.get(1).unwrap()), "bulk");
        assert!(!t.get(1).unwrap().skipped_all());

        // Skipped whole: finished, but it says so.
        t.submit(JobSpec::Copy {
            srcs: vec![b"/w/bulk".to_vec()],
            dest: b"/d".to_vec(),
            on_conflict: ConflictPolicy::Ask,
        });
        t.on_reply(&Reply::JobAccepted { id: 2 }, now);
        t.on_reply(&progress(2, b"/w/bulk", 2), now);
        t.on_reply(
            &Reply::JobState {
                id: 2,
                state: JobStatus::Done,
            },
            now,
        );
        assert!(t.get(2).unwrap().skipped_all());
        assert_eq!(job_subject(t.get(2).unwrap()), "bulk");

        // Another client's job: all we know is the path being worked on.
        t.on_reply(&progress(3, b"/x/other.bin", 0), now);
        assert_eq!(job_subject(t.get(3).unwrap()), "other.bin");
    }

    #[test]
    fn the_kind_column_names_types_in_words() {
        let e = |n: &str, k| Entry::new(n.as_bytes().to_vec(), k);
        assert_eq!(kind_text(&e("src", Kind::Dir)), "Folder");
        assert_eq!(kind_text(&e("l", Kind::Symlink)), "Link");
        assert_eq!(kind_text(&e("a.pdf", Kind::File)), "PDF");
        assert_eq!(kind_text(&e("README", Kind::File)), "Document");
        // A file named like a folder's label is still a file.
        assert_eq!(kind_text(&e("x.dir", Kind::File)), "DIR");
    }
}
