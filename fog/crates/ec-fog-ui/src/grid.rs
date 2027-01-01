// SPDX-License-Identifier: AGPL-3.0-only

//! The grid view (FOG §UI and navigation, Views: Grid): the folder as tiles,
//! a thumbnail over each name.
//!
//! The tiles are a virtual list in tile mode ([`ec_fog_widgets::Tiles`]):
//! only the rows on screen, plus one screen of overscan, exist as widgets,
//! and the columns are what the window's width holds, so the grid reflows
//! as the window changes width. Its band and its keys read the same geometry
//! ([`geometry`]), and the column count comes back from the widget through
//! `Message::Columns`.
//!
//! The cursor is the tile's own fill: a brighter fill and a crisp rim, the
//! label in the accent (the one live value of the pane). Marks and the
//! pointer's wash are the list's. A tile with no thumbnail yet shows its
//! file-type mark; the thumbnail replaces it when it arrives (thumbs.rs).

use ec_fog_proto::Kind;
use ec_fog_widgets::{
    draggable, elide, right_press, rubber_band, virtual_list, BandStyle, Grid, Tiles,
};
use iced::widget::{column, container, image, mouse_area, Space};
use iced::{alignment, Color, ContentFit, Element, Length, Size};

use crate::app::{list_id, App, CtxTarget, DropAt, Message, Overlay};
use crate::edit::LineEdit;
use crate::filekind::{self, Pick};
use crate::ops::{NameEntry, NameFor};
use crate::parts;
use crate::state::{join, Browser};
use crate::theme::{color, font, look, size};
use crate::view::{fade, line_edit, list_focused, pill};

/// The tile grid's geometry for `len` items in `cols` columns: what the
/// widget lays out, what the rubber band covers and what the keys step by.
pub fn geometry(len: usize, cols: usize) -> Grid {
    Grid {
        len,
        cols: cols.max(1),
        tile: Size::new(size::GRID_TILE_W, size::GRID_TILE_H),
        gap: size::GRID_GAP,
        pad: size::PAD_X,
        gutter: size::SCROLLBAR_W,
    }
}

/// The widget's tile mode for the grid.
fn tiles() -> Tiles {
    Tiles {
        tile: Size::new(size::GRID_TILE_W, size::GRID_TILE_H),
        gap: size::GRID_GAP,
        pad: size::PAD_X,
        gutter: size::SCROLLBAR_W,
    }
}

/// The distance between two rows of tiles: what a scroll to a row uses.
pub fn row_h() -> f32 {
    size::GRID_TILE_H + size::GRID_GAP
}

/// The file whose thumbnail `item` shows, if it has one: regular files.
/// Folders and special files keep their marks.
pub fn thumb_path(b: &Browser, item: usize) -> Option<Vec<u8>> {
    let e = b.row(item)?;
    (e.kind == Kind::File).then(|| join(&b.path, &e.name))
}

/// The cursor state of one tile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cursor {
    No,
    /// The cursor, with the keyboard here: the pane's one live value.
    Focused,
    /// The cursor while another region has the keyboard.
    Idle,
}

/// What every tile of one frame shares.
struct Frame<'a> {
    focused: bool,
    renaming: Option<(&'a [u8], &'a LineEdit)>,
    dragging: bool,
    hover: Option<(usize, f32)>,
    hot: Option<usize>,
    ghost: Option<(Pick, String)>,
}

/// The grid of the active tab. Reached from `list` when the tab is in grid
/// view; the empty-folder and search states were answered before it.
pub fn grid(app: &App) -> Element<'_, Message> {
    let b = app.tabs.active();
    let m = &app.motion;
    let renaming = match &app.overlay {
        Overlay::Name(NameEntry {
            what: NameFor::Rename { path, .. },
            line,
            ..
        }) => Some((path.as_slice(), line)),
        _ => None,
    };
    let dragging = app.drag.is_some();
    let frame = Frame {
        focused: list_focused(app),
        renaming,
        dragging,
        hover: m.hovered.map(|i| (i, m.hover.value)),
        hot: match app.drop_at() {
            Some(DropAt::Row(i)) => Some(i),
            _ => None,
        },
        ghost: app.drag.as_ref().map(|d| {
            let kind = if d.dir { Kind::Dir } else { Kind::File };
            (
                filekind::entry(kind, d.name.as_bytes(), None),
                d.name.clone(),
            )
        }),
    };
    let len = b.len();
    let geo = geometry(len, app.grid_cols);
    let tiles: Element<'_, Message> = virtual_list(len, 0.0, move |i| tile(app, &frame, i))
        .tiles(tiles())
        .id(list_id())
        .on_scroll(|v| Message::GridScrolled {
            top: v.absolute_offset().y,
            height: v.bounds().height,
        })
        .on_columns(Message::Columns)
        .into();
    rubber_band(tiles, geo, Message::Band)
        .style(BandStyle {
            fill: color::mark(),
            rim: color::rim(),
            rim_width: size::HAIRLINE,
            radius: look().chip_radius,
        })
        .into()
}

/// One tile: its thumbnail or mark over its name, with the list's gestures
/// (click, double click, drag, right press, hover).
fn tile<'a>(app: &'a App, f: &Frame<'a>, i: usize) -> Element<'a, Message> {
    let b: &Browser = app.tabs.active();
    let Some(entry) = b.row(i) else {
        return Space::new().into();
    };
    let path = join(&b.path, &entry.name);
    let cursor = match (i == b.selected, f.focused) {
        (false, _) => Cursor::No,
        (true, true) => Cursor::Focused,
        (true, false) => Cursor::Idle,
    };
    let edit = f
        .renaming
        .filter(|(p, _)| *p == path.as_slice())
        .map(|(_, l)| l);
    let hover = f
        .hover
        .filter(|(h, _)| *h == i && !f.dragging)
        .map_or(0.0, |(_, k)| k);
    let hot = f.hot == Some(i);

    let pick = filekind::entry(entry.kind, &entry.name, entry.mode);
    let thumb: Element<'a, Message> = match app.thumbs.handle(&path) {
        Some(h) => image(h.clone())
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Contain)
            .into(),
        None => parts::mark(
            pick,
            size::GRID_MARK,
            filekind::ink(pick, color::glyph_folder(), color::text_secondary()),
        ),
    };
    let label: Element<'a, Message> = match edit {
        // The caret is the accent while a name is typed.
        Some(line) => line_edit(line, color::accent(), String::new(), 1.0),
        None => elide(entry.display().into_owned())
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
    let body = column![
        container(thumb)
            .width(Length::Fill)
            .height(size::GRID_THUMB)
            .center(Length::Fill),
        container(label)
            .width(Length::Fill)
            .height(size::GRID_LABEL_H)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center),
    ];
    let r = look().chip_radius;
    let framed = container(body)
        .padding(size::GRID_TILE_PAD)
        .width(size::GRID_TILE_W)
        .height(size::GRID_TILE_H)
        .clip(true)
        .style(move |_| tile_style(cursor, entry_marked(app, i), hot, hover, r));

    // The whole tile is the handle: a click picks it, a double click opens
    // it, a drag carries it (with the selection it is in).
    let mut d = draggable(framed)
        .on_click(Message::Row(i))
        .on_double_click(Message::OpenRow(i))
        .on_drag(Message::Lift(i))
        .on_release(Message::Release)
        .lifted(f.dragging);
    if let Some((g, name)) = &f.ghost {
        d = d.ghost(parts::ghost(*g, name.clone()), size::GHOST_GAP);
    }
    let area = mouse_area(d)
        .on_enter(Message::Hover(i))
        .on_exit(Message::Unhover(i));
    right_press(area)
        .on_right(Message::ContextTarget(CtxTarget::Row(i)))
        .into()
}

fn entry_marked(app: &App, i: usize) -> bool {
    app.tabs.active().is_marked(i)
}

/// A tile's frame. The cursor is a brighter fill and a crisp rim, never a
/// glow; a marked tile is the mark's fill; a drop target is the drop well.
fn tile_style(
    cursor: Cursor,
    marked: bool,
    hot: bool,
    hover: f32,
    r: f32,
) -> iced::widget::container::Style {
    if hot {
        return parts::drop_well();
    }
    match (cursor, marked) {
        (Cursor::Focused, _) => pill(color::focus_fill(), color::focus_rim(), None, r),
        (Cursor::Idle, _) | (Cursor::No, true) => pill(color::mark(), Color::TRANSPARENT, None, r),
        (Cursor::No, false) if hover > 0.0 => {
            pill(fade(color::hover(), hover), Color::TRANSPARENT, None, r)
        }
        _ => iced::widget::container::Style::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_geometry_is_the_tiles_and_the_columns_it_is_given() {
        let g = geometry(100, 4);
        assert_eq!(g.len, 100);
        assert_eq!(g.cols, 4);
        assert_eq!(g.tile, Size::new(size::GRID_TILE_W, size::GRID_TILE_H));
        // Zero columns is never a grid: it is one.
        assert_eq!(geometry(3, 0).cols, 1);
        assert_eq!(row_h(), size::GRID_TILE_H + size::GRID_GAP);
    }

    #[test]
    fn only_regular_files_are_asked_for() {
        use crate::state::Browser;
        use ec_fog_proto::Entry;
        let mut b = Browser::new(b"/d".to_vec());
        let _ = b.on_reply(ec_fog_proto::Reply::DirSnapshot {
            path: b"/d".to_vec(),
            dir: 1,
            generation: 0,
            entries: vec![
                Entry::new(b"sub".to_vec(), Kind::Dir),
                Entry::new(b"pic.png".to_vec(), Kind::File),
                Entry::new(b"link".to_vec(), Kind::Symlink),
            ],
            order: vec![0, 1, 2],
            complete: true,
        });
        assert_eq!(thumb_path(&b, 0), None, "a folder keeps its mark");
        assert_eq!(thumb_path(&b, 1), Some(b"/d/pic.png".to_vec()));
        assert_eq!(thumb_path(&b, 2), None, "a link keeps its mark");
        assert_eq!(thumb_path(&b, 9), None);
    }

    #[test]
    fn the_cursor_is_a_brighter_fill_and_a_rim_not_a_glow() {
        let focused = tile_style(Cursor::Focused, false, false, 0.0, 6.0);
        assert!(focused.shadow.color.a == 0.0, "no glow");
        let idle = tile_style(Cursor::Idle, false, false, 0.0, 6.0);
        assert!(idle.background.is_some());
        let none = tile_style(Cursor::No, false, false, 0.0, 6.0);
        assert!(none.background.is_none());
        let hot = tile_style(Cursor::No, false, true, 0.0, 6.0);
        assert!(hot.background.is_some(), "a drop target lights");
    }
}
