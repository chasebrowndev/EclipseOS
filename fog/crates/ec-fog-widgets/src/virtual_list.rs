// SPDX-License-Identifier: AGPL-3.0-only

//! A virtualized, fixed-row-height list (FOG §Performance model, item 6).
//!
//! # Why this exists (the spec's open question)
//!
//! *Does the pinned iced have a virtual list that handles 100k rows?* No.
//! Checked against the `iced_widget` 0.14.2 source:
//!
//! - `scrollable` lays out and diffs its whole content. A `column` of 100k
//!   rows builds 100k elements in `view`, diffs 100k tree nodes and lays out
//!   100k children on every rebuild; only drawing is culled to the viewport.
//! - `lazy` caches a subtree keyed by a hash of its dependencies. It skips
//!   rebuilding an *unchanged* subtree, but the cached subtree still holds
//!   every row, so the first build and every change (a sort, a diff from
//!   `ec-fogd`, a selection move) cost O(n).
//! - `responsive` hands its closure the available size during layout, which
//!   is half of what a virtual list needs; it knows nothing about the scroll
//!   offset.
//!
//! So `ec-fog-widgets` ships its own. It is a thin custom [`Widget`] wrapped
//! around iced's own `scrollable`, which keeps the scrollbar, wheel, drag,
//! kinetic and `scroll_to` behaviour identical to every other iced list:
//!
//! - Rows are materialized in **`layout`**, like `responsive` does: the
//!   viewport height comes from the layout limits, so the very first frame and
//!   every resize are correct without waiting for a scroll event.
//! - The scroll offset is read back from the inner scrollable after every
//!   event it handles (a one-node widget [`Operation`] reads its translation).
//!   When the visible rows leave the materialized window the widget
//!   invalidates layout, and iced re-lays-out *within the same event*, before
//!   drawing. There is no message round trip through the application, so a
//!   fast fling or a scrollbar drag never shows blank rows for a frame.
//! - The content is `[spacer, rows[start..end], spacer]` whose height is
//!   always `len * row_height`, so the scrollbar is exact.
//!
//! Cost per rebuild is O(visible rows + 2 × overscan), independent of `len`.
//! Materialized rows are re-diffed by position, so row widgets should not
//! keep interaction state that matters across scrolling (a hover highlight is
//! fine; an embedded text input is not). Rows are clipped to `row_height`.
//!
//! The list must be given a bounded height (the default `Fill` inside a
//! window is). Nested inside another vertical scrollable it would receive an
//! unbounded viewport and materialize every row.

use std::ops::Range;
use std::rc::Rc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse;
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::text;
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, Scrollable as ScrollState};
use iced::advanced::widget::{self, tree, Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::widget::scrollable::{self, Viewport};
use iced::widget::{container, space, Column, Row, Scrollable, Stack};
use iced::{Element, Event, Length, Padding, Rectangle, Size, Task, Vector};

use crate::grid::Grid;

/// Screens of rows materialized above and below the viewport by default.
pub const DEFAULT_OVERSCAN_SCREENS: f32 = 1.0;

/// The rows that must exist as widgets for a viewport at `offset_y` of height
/// `viewport_h`, plus `overscan_screens` viewports' worth above and below.
///
/// The offset is clamped exactly as a scrollable clamps it (to
/// `0..=len * row_height - viewport_h`), so an offset past the end yields the
/// last screen. Degenerate input (no rows, a non-positive row height, a zero
/// viewport) yields an empty range. An unbounded viewport yields every row.
pub fn visible_range(
    len: usize,
    row_height: f32,
    offset_y: f32,
    viewport_h: f32,
    overscan_screens: f32,
) -> Range<usize> {
    let positive = |x: f32| x.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater);
    if len == 0 || !positive(row_height) || !positive(viewport_h) {
        return 0..0;
    }

    let content_h = len as f32 * row_height;
    let max_offset = (content_h - viewport_h).max(0.0);
    let offset = if offset_y.is_nan() {
        0.0
    } else {
        offset_y.clamp(0.0, max_offset)
    };
    let overscan = if overscan_screens > 0.0 {
        viewport_h * overscan_screens
    } else {
        0.0
    };

    let top = (offset - overscan).max(0.0);
    let bottom = offset + viewport_h + overscan;

    // `as usize` saturates: +inf becomes usize::MAX, clamped by `len`.
    let end = ((bottom / row_height).ceil() as usize).min(len);
    let start = ((top / row_height).floor() as usize).min(end);
    start..end
}

/// The offset that brings row `index` fully into a viewport currently at
/// `offset_y` with height `viewport_h`, or `None` if it is already fully
/// visible.
///
/// Scrolls the minimum distance: a row above the viewport is aligned to the
/// top, a row below it to the bottom. A viewport shorter than a row aligns
/// the row's top.
pub fn reveal_offset(index: usize, row_height: f32, offset_y: f32, viewport_h: f32) -> Option<f32> {
    reveal_span(index as f32 * row_height, row_height, offset_y, viewport_h)
}

/// [`reveal_offset`] for a span of content at `top`, `height` tall. For rows
/// of uneven height (a sidebar with headed sections): the same minimum
/// distance, the same rule for a span taller than the viewport.
pub fn reveal_span(top: f32, height: f32, offset_y: f32, viewport_h: f32) -> Option<f32> {
    let bottom = top + height;

    if top < offset_y || viewport_h < height {
        (top != offset_y).then_some(top)
    } else if bottom > offset_y + viewport_h {
        Some(bottom - viewport_h)
    } else {
        None
    }
}

/// A [`Task`] that scrolls the [`VirtualList`] with the given `id` so that row
/// `index` is fully visible, moving the minimum distance (see
/// [`reveal_offset`]).
///
/// The offset and viewport height are read from the live scrollable when the
/// operation runs, so the application does not have to track them. It is a
/// no-op when the row is already visible or no list has that id.
pub fn scroll_into_view<T>(id: impl Into<widget::Id>, index: usize, row_height: f32) -> Task<T>
where
    T: Send + 'static,
{
    struct ScrollIntoView {
        target: widget::Id,
        index: usize,
        row_height: f32,
    }

    impl<T> Operation<T> for ScrollIntoView {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            id: Option<&widget::Id>,
            bounds: Rectangle,
            _content_bounds: Rectangle,
            translation: Vector,
            state: &mut dyn ScrollState,
        ) {
            if Some(&self.target) != id {
                return;
            }
            if let Some(y) =
                reveal_offset(self.index, self.row_height, translation.y, bounds.height)
            {
                state.scroll_to(AbsoluteOffset {
                    x: None,
                    y: Some(y),
                });
            }
        }
    }

    widget::operate(ScrollIntoView {
        target: id.into(),
        index,
        row_height,
    })
}

/// [`scroll_into_view`] for a span at `top`, `height` tall, in a scrollable
/// with the given `id` (see [`reveal_span`]). Used where rows have uneven
/// heights and so no index times a row height.
pub fn scroll_span_into_view<T>(id: impl Into<widget::Id>, top: f32, height: f32) -> Task<T>
where
    T: Send + 'static,
{
    struct ScrollSpan {
        target: widget::Id,
        top: f32,
        height: f32,
    }

    impl<T> Operation<T> for ScrollSpan {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            id: Option<&widget::Id>,
            bounds: Rectangle,
            _content_bounds: Rectangle,
            translation: Vector,
            state: &mut dyn ScrollState,
        ) {
            if Some(&self.target) != id {
                return;
            }
            if let Some(y) = reveal_span(self.top, self.height, translation.y, bounds.height) {
                state.scroll_to(AbsoluteOffset {
                    x: None,
                    y: Some(y),
                });
            }
        }
    }

    widget::operate(ScrollSpan {
        target: id.into(),
        top,
        height,
    })
}

/// Creates a [`VirtualList`] of `len` rows, each `row_height` logical pixels
/// tall, built on demand by `view_row(index)`.
pub fn virtual_list<'a, Message, Theme, Renderer>(
    len: usize,
    row_height: f32,
    view_row: impl Fn(usize) -> Element<'a, Message, Theme, Renderer> + 'a,
) -> VirtualList<'a, Message, Theme, Renderer>
where
    Renderer: text::Renderer,
{
    VirtualList::new(len, row_height, view_row)
}

/// Tile mode (FOG §UI, Grid view): the list holds `len` items of `tile` size,
/// as many to a row as the width holds (see [`Grid::columns`]), and each row
/// is one line of cells. The columns are computed at layout, from the width
/// the list is given, so the grid reflows with the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tiles {
    pub tile: Size,
    /// Between tiles, across and down.
    pub gap: f32,
    /// Left margin of the first column.
    pub pad: f32,
    /// The scrollbar's width; taken from the width only while rows overflow.
    pub gutter: f32,
}

/// A virtual list's geometry at one layout: how many rows, how tall, and how
/// many items to a row (1 for a plain list).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Geom {
    cols: usize,
    rows: usize,
    row_h: f32,
}

/// A vertically scrolling list that only creates widgets for the visible rows
/// plus overscan. See the [module docs](self) for how and why.
pub struct VirtualList<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    /// Rows in a list; items in tile mode.
    len: usize,
    row_height: f32,
    overscan_screens: f32,
    id: Option<widget::Id>,
    width: Length,
    height: Length,
    tiles: Option<Tiles>,
    view_row: Box<dyn Fn(usize) -> Element<'a, Message, Theme, Renderer> + 'a>,
    on_scroll: Option<Rc<dyn Fn(Viewport) -> Message + 'a>>,
    on_columns: Option<Rc<dyn Fn(usize) -> Message + 'a>>,
    underlay: Option<Underlay<'a, Message, Theme, Renderer>>,
    content: Element<'a, Message, Theme, Renderer>,
}

/// One row-high element under the rows at a fractional row position.
struct Underlay<'a, Message, Theme, Renderer> {
    at: f32,
    view: Box<dyn Fn() -> Element<'a, Message, Theme, Renderer> + 'a>,
}

impl<'a, Message, Theme, Renderer> VirtualList<'a, Message, Theme, Renderer>
where
    Renderer: text::Renderer,
{
    /// See [`virtual_list`].
    pub fn new(
        len: usize,
        row_height: f32,
        view_row: impl Fn(usize) -> Element<'a, Message, Theme, Renderer> + 'a,
    ) -> Self {
        Self {
            len,
            row_height,
            overscan_screens: DEFAULT_OVERSCAN_SCREENS,
            id: None,
            width: Length::Fill,
            height: Length::Fill,
            tiles: None,
            view_row: Box::new(view_row),
            on_scroll: None,
            on_columns: None,
            underlay: None,
            content: Element::new(space()),
        }
    }

    /// Tile mode: `len` is the number of items, and `view_row` builds one
    /// item (the row height is the tiles'). See [`Tiles`].
    pub fn tiles(mut self, tiles: Tiles) -> Self {
        self.tiles = Some(tiles);
        self
    }

    /// Emits a message with the column count whenever the width changes it
    /// (tile mode), so the owner can navigate and select by columns.
    pub fn on_columns(mut self, f: impl Fn(usize) -> Message + 'a) -> Self {
        self.on_columns = Some(Rc::new(f));
        self
    }

    /// Sets the id of the inner scrollable, for [`scroll_into_view`] and
    /// iced's own scroll operations.
    pub fn id(mut self, id: impl Into<widget::Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Screens of rows kept above and below the viewport. Default `1.0`.
    pub fn overscan(mut self, screens: f32) -> Self {
        self.overscan_screens = screens;
        self
    }

    /// Emits a message whenever the viewport moves. Not needed for rendering;
    /// the list tracks its own offset.
    pub fn on_scroll(mut self, f: impl Fn(Viewport) -> Message + 'a) -> Self {
        self.on_scroll = Some(Rc::new(f));
        self
    }

    /// Draws `view` one row high under the rows, at row position `at`
    /// (fractional: a selection pill sliding between rows). It scrolls with
    /// the rows and is built whatever the materialized window, so it never
    /// pops in; it takes no input the rows would.
    pub fn underlay(
        mut self,
        at: f32,
        view: impl Fn() -> Element<'a, Message, Theme, Renderer> + 'a,
    ) -> Self {
        self.underlay = Some(Underlay {
            at,
            view: Box::new(view),
        });
        self
    }

    /// Sets the width. Default [`Length::Fill`].
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// Sets the height. Default [`Length::Fill`]; must resolve to a bounded
    /// height.
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }
}

impl<'a, Message, Theme, Renderer> VirtualList<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: scrollable::Catalog + container::Catalog + 'a,
    Renderer: text::Renderer + 'a,
{
    /// The geometry for a list `width` wide and `viewport_h` tall. In tile
    /// mode the columns are what the width holds, less the scrollbar when
    /// the rows overflow the viewport.
    fn geometry(&self, width: f32, viewport_h: f32) -> Geom {
        let Some(t) = &self.tiles else {
            return Geom {
                cols: 1,
                rows: self.len,
                row_h: self.row_height,
            };
        };
        let cols_for = |w: f32| Grid::columns(w, t.tile.width, t.gap, t.pad);
        let row_h = t.tile.height + t.gap;
        let mut cols = cols_for(width);
        if Grid::rows_for(self.len, cols) as f32 * row_h > viewport_h {
            cols = cols_for(width - t.gutter);
        }
        Geom {
            cols,
            rows: Grid::rows_for(self.len, cols),
            row_h,
        }
    }

    /// One row: a list row, or in tile mode the cells of row `index`.
    fn row(&self, index: usize, geom: Geom) -> Element<'a, Message, Theme, Renderer> {
        let Some(t) = &self.tiles else {
            return container((self.view_row)(index))
                .width(Length::Fill)
                .height(geom.row_h)
                .clip(true)
                .into();
        };
        let mut cells = Row::new().spacing(t.gap);
        let items = index * geom.cols..((index + 1) * geom.cols).min(self.len);
        for i in items {
            cells = cells.push(
                container((self.view_row)(i))
                    .width(t.tile.width)
                    .height(t.tile.height)
                    .clip(true),
            );
        }
        container(cells)
            .padding(Padding {
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
                left: t.pad,
            })
            .width(Length::Fill)
            .height(geom.row_h)
            .clip(true)
            .into()
    }

    fn build(&self, range: Range<usize>, geom: Geom) -> Element<'a, Message, Theme, Renderer> {
        let above = range.start as f32 * geom.row_h;
        let below = (geom.rows - range.end) as f32 * geom.row_h;

        let mut rows = Column::with_capacity(range.len() + 2)
            .width(Length::Fill)
            .push(space().height(above));
        for index in range {
            rows = rows.push(self.row(index, geom));
        }
        rows = rows.push(space().height(below));
        let content: Element<'a, Message, Theme, Renderer> = match &self.underlay {
            Some(u) if geom.rows > 0 => {
                // A stack takes its first layer's size: the underlay's column
                // spans the whole list, like the rows'.
                let at = u.at.clamp(0.0, (geom.rows - 1) as f32) * geom.row_h;
                let rest = geom.rows as f32 * geom.row_h - at - geom.row_h;
                Stack::new()
                    .width(Length::Fill)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(space().height(at))
                            .push(
                                container((u.view)())
                                    .width(Length::Fill)
                                    .height(self.row_height),
                            )
                            .push(space().height(rest.max(0.0))),
                    )
                    .push(rows)
                    .into()
            }
            _ => rows.into(),
        };

        // Embedded scrollbar: it takes layout width instead of floating over
        // the right-aligned columns of a file list.
        let mut list = Scrollable::new(content)
            .spacing(0.0)
            .width(Length::Fill)
            .height(Length::Fill);
        if let Some(id) = &self.id {
            list = list.id(id.clone());
        }
        if let Some(on_scroll) = &self.on_scroll {
            let on_scroll = Rc::clone(on_scroll);
            list = list.on_scroll(move |viewport| on_scroll(viewport));
        }
        list.into()
    }
}

/// Persistent state: the last offset read back from the scrollable and the
/// rows currently materialized.
#[derive(Debug, Default)]
struct State {
    offset_y: f32,
    built: Range<usize>,
    /// The geometry of the last layout.
    geom: Geom,
    /// The column count last reported through `on_columns`.
    reported: usize,
}

/// Reads the offset and viewport height of the first scrollable it meets
/// without descending into its rows.
#[derive(Default)]
pub(crate) struct Probe {
    pub(crate) found: Option<(f32, f32)>,
}

impl Operation for Probe {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&widget::Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn ScrollState,
    ) {
        if self.found.is_none() {
            self.found = Some((translation.y, bounds.height));
        }
    }
}

fn covers(built: &Range<usize>, needed: &Range<usize>) -> bool {
    needed.is_empty() || (built.start <= needed.start && needed.end <= built.end)
}

impl<'a, Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for VirtualList<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: scrollable::Catalog + container::Catalog + 'a,
    Renderer: text::Renderer + 'a,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&self, _tree: &mut Tree) {
        // Deferred to layout, where the rows are built.
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(self.width).height(self.height);
        let viewport_h = limits.max().height;
        let geom = self.geometry(limits.max().width, viewport_h);

        let state = tree.state.downcast_mut::<State>();
        let range = visible_range(
            geom.rows,
            geom.row_h,
            state.offset_y,
            viewport_h,
            self.overscan_screens,
        );
        state.built = range.clone();
        state.geom = geom;

        self.content = self.build(range, geom);
        tree.diff_children(std::slice::from_ref(&self.content));

        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &limits);
        let size = limits.resolve(self.width, self.height, node.size());

        layout::Node::with_children(size, vec![node])
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let content_layout = layout.children().next().unwrap();
        let content = self.content.as_widget_mut();

        content.update(
            &mut tree.children[0],
            event,
            content_layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        // Covers wheel, drag, keyboard and `scroll_to` operations alike:
        // whatever moved the scrollable, read where it is now.
        let mut probe = Probe::default();
        content.operate(&mut tree.children[0], content_layout, renderer, &mut probe);

        let state = tree.state.downcast_mut::<State>();
        if let Some((offset_y, viewport_h)) = probe.found {
            state.offset_y = offset_y;

            let needed =
                visible_range(state.geom.rows, state.geom.row_h, offset_y, viewport_h, 0.0);
            if !covers(&state.built, &needed) {
                shell.invalidate_layout();
                shell.request_redraw();
            }
        }
        // The width decides the columns at layout; the owner hears of a change.
        if let Some(on_columns) = &self.on_columns {
            if state.geom.cols != state.reported {
                state.reported = state.geom.cols;
                shell.publish(on_columns(state.geom.cols));
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().unwrap(),
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().unwrap(),
            cursor,
            viewport,
            renderer,
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            operation,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<VirtualList<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: scrollable::Catalog + container::Catalog + 'a,
    Renderer: text::Renderer + 'a,
{
    fn from(list: VirtualList<'a, Message, Theme, Renderer>) -> Self {
        Element::new(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::clipboard;
    use iced::mouse::ScrollDelta;
    use iced::Point;
    use std::cell::RefCell;

    type Counter = Rc<RefCell<Vec<usize>>>;

    const ROW: f32 = 20.0;

    #[test]
    fn empty_and_degenerate_inputs() {
        assert_eq!(visible_range(0, ROW, 0.0, 600.0, 1.0), 0..0);
        assert_eq!(visible_range(100, 0.0, 0.0, 600.0, 1.0), 0..0);
        assert_eq!(visible_range(100, -1.0, 0.0, 600.0, 1.0), 0..0);
        assert_eq!(visible_range(100, f32::NAN, 0.0, 600.0, 1.0), 0..0);
        assert_eq!(visible_range(100, ROW, 0.0, 0.0, 1.0), 0..0);
        assert_eq!(visible_range(100, ROW, 0.0, f32::NAN, 1.0), 0..0);
    }

    #[test]
    fn top_of_list_has_overscan_below_only() {
        // 600px viewport = 30 rows; one screen of overscan below.
        assert_eq!(visible_range(100_000, ROW, 0.0, 600.0, 1.0), 0..60);
        assert_eq!(visible_range(100_000, ROW, 0.0, 600.0, 0.0), 0..30);
    }

    #[test]
    fn middle_has_overscan_both_sides() {
        let r = visible_range(100_000, ROW, 1_000_000.0, 600.0, 1.0);
        assert_eq!(r, 49_970..50_060);
        assert_eq!(r.len(), 90);
    }

    #[test]
    fn partial_rows_are_included() {
        // Offset 10px into row 0: rows 0..=30 are (partly) visible.
        assert_eq!(visible_range(1000, ROW, 10.0, 600.0, 0.0), 0..31);
    }

    #[test]
    fn offset_beyond_end_shows_last_screen() {
        let r = visible_range(100_000, ROW, 1e12, 600.0, 0.0);
        assert_eq!(r, 99_970..100_000);
        let r = visible_range(100_000, ROW, 1e12, 600.0, 1.0);
        assert_eq!(r, 99_940..100_000);
    }

    #[test]
    fn negative_and_nan_offsets_clamp_to_top() {
        assert_eq!(visible_range(1000, ROW, -500.0, 600.0, 0.0), 0..30);
        assert_eq!(visible_range(1000, ROW, f32::NAN, 600.0, 0.0), 0..30);
    }

    #[test]
    fn short_list_fits_entirely() {
        assert_eq!(visible_range(5, ROW, 300.0, 600.0, 1.0), 0..5);
    }

    #[test]
    fn unbounded_viewport_materializes_everything() {
        assert_eq!(visible_range(1000, ROW, 0.0, f32::INFINITY, 1.0), 0..1000);
    }

    #[test]
    fn cost_is_independent_of_len() {
        let small = visible_range(100, ROW, 0.0, 600.0, 1.0).len();
        let huge = visible_range(1_000_000, ROW, 0.0, 600.0, 1.0).len();
        assert_eq!(small, 60);
        assert_eq!(huge, 60);
    }

    #[test]
    fn reveal_span_moves_minimum_distance_for_uneven_rows() {
        // A 38px row at 200 in a viewport [180, 480): fully shown, no move.
        assert_eq!(reveal_span(200.0, 38.0, 180.0, 300.0), None);
        // Below the viewport: bottom aligns with the viewport's bottom.
        assert_eq!(reveal_span(470.0, 38.0, 180.0, 300.0), Some(208.0));
        // Above the viewport: top aligns with the viewport's top.
        assert_eq!(reveal_span(100.0, 24.0, 180.0, 300.0), Some(100.0));
    }

    #[test]
    fn reveal_offset_moves_minimum_distance() {
        // Viewport [200, 800) shows rows 10..40.
        assert_eq!(reveal_offset(20, ROW, 200.0, 600.0), None);
        assert_eq!(reveal_offset(10, ROW, 200.0, 600.0), None);
        assert_eq!(reveal_offset(39, ROW, 200.0, 600.0), None);
        // Above: align top.
        assert_eq!(reveal_offset(9, ROW, 200.0, 600.0), Some(180.0));
        // Below: align bottom.
        assert_eq!(reveal_offset(40, ROW, 200.0, 600.0), Some(220.0));
        assert_eq!(reveal_offset(99, ROW, 200.0, 600.0), Some(1400.0));
        // Partly visible at the top.
        assert_eq!(reveal_offset(9, ROW, 190.0, 600.0), Some(180.0));
        // Viewport shorter than a row: align top.
        assert_eq!(reveal_offset(3, ROW, 0.0, 10.0), Some(60.0));
        assert_eq!(reveal_offset(3, ROW, 60.0, 10.0), None);
    }

    type TestList<'a> = VirtualList<'a, (), iced::Theme, ()>;

    fn counting_list(len: usize, built: &Counter) -> TestList<'static> {
        let built = Rc::clone(built);
        virtual_list(len, ROW, move |i| {
            built.borrow_mut().push(i);
            Element::new(space().height(ROW))
        })
    }

    fn lay_out(element: &mut Element<'_, (), iced::Theme, ()>, tree: &mut Tree) -> layout::Node {
        element.as_widget_mut().layout(
            tree,
            &(),
            &layout::Limits::new(Size::ZERO, Size::new(400.0, 600.0)),
        )
    }

    #[test]
    fn layout_builds_only_the_window_for_100k_rows() {
        let built: Counter = Rc::default();
        let mut element: Element<'_, (), iced::Theme, ()> = counting_list(100_000, &built).into();
        let mut tree = Tree::new(&element);

        let node = lay_out(&mut element, &mut tree);

        // First layout already knows the 600px viewport: 30 visible + 30 below.
        assert_eq!(*built.borrow(), (0..60).collect::<Vec<_>>());
        // The scrollable's content spans every row.
        let content = &node.children()[0].children()[0];
        assert_eq!(content.size().height, 100_000.0 * ROW);
    }

    #[test]
    fn wheel_past_the_window_rebuilds_before_draw() {
        let built: Counter = Rc::default();
        let mut element: Element<'_, (), iced::Theme, ()> = counting_list(100_000, &built).into();
        let mut tree = Tree::new(&element);
        let node = lay_out(&mut element, &mut tree);
        built.borrow_mut().clear();

        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Pixels {
                x: 0.0,
                y: -5_000.0,
            },
        });
        element.as_widget_mut().update(
            &mut tree,
            &wheel,
            Layout::new(&node),
            mouse::Cursor::Available(Point::new(100.0, 100.0)),
            &(),
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0)),
        );
        assert!(shell.is_layout_invalid(), "left the window: must relayout");

        lay_out(&mut element, &mut tree);
        // Offset 5000 = row 250; one screen (30 rows) either side.
        assert_eq!(*built.borrow(), (220..310).collect::<Vec<_>>());
    }

    #[test]
    fn small_scroll_inside_overscan_does_not_rebuild() {
        let built: Counter = Rc::default();
        let mut element: Element<'_, (), iced::Theme, ()> = counting_list(100_000, &built).into();
        let mut tree = Tree::new(&element);
        let node = lay_out(&mut element, &mut tree);

        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Pixels { x: 0.0, y: -200.0 },
        });
        element.as_widget_mut().update(
            &mut tree,
            &wheel,
            Layout::new(&node),
            mouse::Cursor::Available(Point::new(100.0, 100.0)),
            &(),
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0)),
        );
        assert!(!shell.is_layout_invalid());
    }
}

#[cfg(test)]
mod tile_tests {
    use super::*;
    use iced::widget::space;
    use std::cell::RefCell;

    type Counter = Rc<RefCell<Vec<usize>>>;

    fn tiles() -> Tiles {
        Tiles {
            tile: Size::new(100.0, 80.0),
            gap: 10.0,
            pad: 0.0,
            gutter: 10.0,
        }
    }

    fn lay_out(
        element: &mut Element<'_, (), iced::Theme, ()>,
        tree: &mut Tree,
        w: f32,
    ) -> layout::Node {
        element.as_widget_mut().layout(
            tree,
            &(),
            &layout::Limits::new(Size::ZERO, Size::new(w, 600.0)),
        )
    }

    #[test]
    fn tile_mode_builds_the_cells_of_the_visible_rows_for_the_width() {
        let built: Counter = Rc::default();
        let seen = Rc::clone(&built);
        // 100 items, 400px wide: 3 columns (3*100 + 2*10 = 320; 4 would be 430).
        let mut element: Element<'_, (), iced::Theme, ()> = VirtualList::new(100, 0.0, move |i| {
            seen.borrow_mut().push(i);
            Element::new(space().height(80.0))
        })
        .tiles(tiles())
        .into();
        let mut tree = Tree::new(&element);
        lay_out(&mut element, &mut tree, 400.0);

        // 90px rows; 600px viewport, one screen of overscan: rows 0..14,
        // which is 42 cells of 3.
        let got = built.borrow().clone();
        assert_eq!(got, (0..42).collect::<Vec<_>>());
        let geom = tree.state.downcast_ref::<State>().geom;
        assert_eq!(geom.cols, 3);
        assert_eq!(geom.rows, 34);
        assert_eq!(geom.row_h, 90.0);
    }

    #[test]
    fn a_narrower_width_reflows_to_fewer_columns_and_reports_them() {
        let mut element: Element<'_, (), iced::Theme, ()> =
            VirtualList::new(50, 0.0, |_| Element::new(space().height(80.0)))
                .tiles(tiles())
                .on_columns(|_| ())
                .into();
        let mut tree = Tree::new(&element);
        lay_out(&mut element, &mut tree, 400.0);
        assert_eq!(tree.state.downcast_ref::<State>().geom.cols, 3);

        // 230px holds two tiles (2*100 + 10 = 210), and the overflowing
        // rows take the gutter: 220px still holds two.
        lay_out(&mut element, &mut tree, 230.0);
        assert_eq!(tree.state.downcast_ref::<State>().geom.cols, 2);
    }

    #[test]
    fn the_scrollbar_only_takes_width_while_rows_overflow() {
        let t = tiles();
        // The column count the list computes, as `geometry` does it.
        let cols = |len: usize, w: f32, vh: f32| {
            let cols_for = |w: f32| Grid::columns(w, t.tile.width, t.gap, t.pad);
            let mut cols = cols_for(w);
            if Grid::rows_for(len, cols) as f32 * (t.tile.height + t.gap) > vh {
                cols = cols_for(w - t.gutter);
            }
            cols
        };
        // Three items fit one row of three in 320px: no overflow, full width.
        assert_eq!(cols(3, 320.0, 600.0), 3);
        // The same width holds two when 320px is not quite there.
        assert_eq!(cols(3, 319.0, 600.0), 2);
        // Nine items at three to a row overflow a 200px viewport, so the
        // gutter comes off the 320px and two columns remain.
        assert_eq!(cols(9, 320.0, 200.0), 2);
    }
}
