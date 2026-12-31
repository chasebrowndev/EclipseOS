// SPDX-License-Identifier: AGPL-3.0-only

//! Rubber-band (box) selection over a scrolling item list (FOG §UI, selection).
//!
//! A press on the *ground* of a list starts a band: the ground is the empty
//! space below the rows and the blank part of a row (its metadata columns,
//! see [`Items::handle_at`]). Past [`TAP_SLOP`] the press becomes a band
//! that runs from where it was taken to the pointer, in the list's own
//! content coordinates, so rows scrolled out of view are still covered. The
//! band reports what it covers as a [`Gesture`]; the owner decides what the
//! selection means (Ctrl toggles, Shift extends, none replaces).
//!
//! Presses on an item's handle (its name and icon) are passed on untouched,
//! so the item's drag-and-drop works as before. Presses on the scrollbar
//! gutter are passed on too. Every other event reaches the content, so hover
//! and the scrollable keep working while a band is drawn.
//!
//! Auto-scroll: while the pointer is held past the viewport's top or bottom
//! edge, each frame scrolls the content as a wheel would, faster the further
//! past the edge it is, and the band follows the content.
//!
//! The layout supplies the geometry through [`Items`]. [`Rows`] is the fixed
//! row list (row arithmetic, O(rows covered)). A grid implements the same
//! trait over its item rects: `covered` intersects the band with each cell,
//! and `item_at` finds the cell that holds a point. The one contract the
//! owner relies on is that `covered` is exact. For a list that is one
//! contiguous run of indices; a grid whose band covers runs of cells per row
//! will need the selection math to take runs rather than one range.

use std::ops::Range;

use iced::advanced::layout::{self, Layout};
use iced::advanced::mouse::{self, click};
use iced::advanced::overlay;
use iced::advanced::renderer::Quad;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::border::Radius;
use iced::window;
use iced::{Background, Border, Color, Element, Event, Length, Point, Rectangle, Size, Vector};

use crate::dnd::TAP_SLOP;
use crate::virtual_list::Probe;

/// Pixels scrolled per frame for each pixel the pointer is past the edge.
const EDGE_GAIN: f32 = 0.5;
/// The most a frame scrolls while a band is held past an edge.
const EDGE_MAX: f32 = 32.0;

/// The items a band covers, as ascending, non-overlapping runs of indices.
/// A list covers one run; a grid covers one run per row it crosses (a run
/// of cells in each row). Empty when the band covers nothing.
pub type Covered = Vec<Range<usize>>;

/// What the layout's items look like to a band, in content coordinates
/// (y = 0 at the first item, x = 0 at the left edge).
pub trait Items {
    /// The items whose rects meet `band`, as runs. Exact.
    fn covered(&self, band: Rectangle) -> Covered;
    /// The item under `p`, if any.
    fn item_at(&self, p: Point) -> Option<usize>;
    /// Whether a press at `p` is on an item's handle (or the scrollbar),
    /// and so goes to the content. `width` is the content's width. `false`
    /// is the ground: a press there starts a band.
    fn handle_at(&self, p: Point, width: f32) -> bool;
}

/// Fixed-height rows: `len` of them, `row_h` tall. The rightmost `trailing`
/// pixels before the `gutter` are the metadata columns (not a handle), and
/// the `gutter` is the scrollbar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rows {
    pub len: usize,
    pub row_h: f32,
    pub trailing: f32,
    pub gutter: f32,
}

impl Items for Rows {
    fn covered(&self, band: Rectangle) -> Covered {
        let rows = rows_in(self.len, self.row_h, band.y, band.y + band.height);
        if rows.is_empty() {
            Vec::new()
        } else {
            vec![rows]
        }
    }

    fn item_at(&self, p: Point) -> Option<usize> {
        row_at(self.len, self.row_h, p.y)
    }

    fn handle_at(&self, p: Point, width: f32) -> bool {
        let right = width - self.gutter;
        p.x >= right || (self.item_at(p).is_some() && p.x < right - self.trailing)
    }
}

/// `a > b`, false when either is NaN.
fn greater(a: f32, b: f32) -> bool {
    a.partial_cmp(&b) == Some(std::cmp::Ordering::Greater)
}

/// The rows of height `row_h` (`len` of them) whose extent meets the span
/// `top..bottom`. A row the span only touches at an edge is not covered.
/// Degenerate input (no rows, a non-positive height, an empty span) covers
/// nothing.
pub fn rows_in(len: usize, row_h: f32, top: f32, bottom: f32) -> Range<usize> {
    if len == 0 || !greater(row_h, 0.0) || !greater(bottom, top) {
        return 0..0;
    }
    // `as usize` saturates, so an out-of-range span clamps to `len`.
    let start = ((top.max(0.0) / row_h).floor() as usize).min(len);
    let end = ((bottom.max(0.0) / row_h).ceil() as usize).min(len);
    start..end.max(start)
}

/// The row containing content height `y`, if there is one.
pub fn row_at(len: usize, row_h: f32, y: f32) -> Option<usize> {
    if y.is_nan() || y < 0.0 || !greater(row_h, 0.0) {
        return None;
    }
    let i = (y / row_h).floor() as usize;
    (i < len).then_some(i)
}

/// The rectangle spanned by two corners, whichever way round they are.
pub fn band_between(a: Point, b: Point) -> Rectangle {
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    Rectangle::new(Point::new(x0, y0), Size::new(x1 - x0, y1 - y0))
}

/// Scroll per frame while the pointer is held past the viewport `top..bottom`
/// (screen coordinates). Positive scrolls up, negative down, 0 inside.
pub fn edge_scroll(pointer_y: f32, top: f32, bottom: f32) -> f32 {
    if pointer_y < top {
        ((top - pointer_y) * EDGE_GAIN).clamp(1.0, EDGE_MAX)
    } else if pointer_y > bottom {
        -((pointer_y - bottom) * EDGE_GAIN).clamp(1.0, EDGE_MAX)
    } else {
        0.0
    }
}

/// What a band reports to its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gesture {
    /// A press on the ground released without travel. `item` is the row it
    /// was over, if any; `double` is the second press of a double click.
    Tap { item: Option<usize>, double: bool },
    /// The press travelled past [`TAP_SLOP`]: the band begins.
    Begin,
    /// The band now covers these items. Sent on change only.
    Cover(Covered),
    /// The button came up at the end of a band.
    End,
}

/// How the band is drawn: a fill and a crisp edge, from the owner's tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BandStyle {
    pub fill: Color,
    pub rim: Color,
    pub rim_width: f32,
    pub radius: f32,
}

/// A list whose ground starts a band; see the module note.
pub struct RubberBand<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    items: Box<dyn Items + 'a>,
    on_gesture: Box<dyn Fn(Gesture) -> Message + 'a>,
    style: BandStyle,
}

/// Wraps `content` (a list, normally a `virtual_list`) so its ground starts
/// a band. `items` says what the rows are; `on_gesture` turns each
/// [`Gesture`] into the owner's message.
pub fn rubber_band<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    items: impl Items + 'a,
    on_gesture: impl Fn(Gesture) -> Message + 'a,
) -> RubberBand<'a, Message, Theme, Renderer> {
    RubberBand {
        content: content.into(),
        items: Box::new(items),
        on_gesture: Box::new(on_gesture),
        style: BandStyle::default(),
    }
}

impl<Message, Theme, Renderer> RubberBand<'_, Message, Theme, Renderer> {
    /// Sets how the band is drawn.
    pub fn style(mut self, style: BandStyle) -> Self {
        self.style = style;
        self
    }
}

/// A press on the ground, not yet a band.
#[derive(Debug, Clone, Copy)]
struct Press {
    /// Screen position, for the slop.
    origin: Point,
    /// Content position: where the band is anchored.
    anchor: Point,
    item: Option<usize>,
    double: bool,
}

/// A band in progress. The anchor is in content coordinates so it stays on
/// its row while the list scrolls; the pointer is in screen coordinates.
#[derive(Debug, Clone, Copy)]
struct Active {
    anchor: Point,
    pointer: Point,
}

#[derive(Debug, Default)]
struct State {
    /// The position of the last motion event.
    pointer: Option<Point>,
    /// The scroll offset, read back from the content after each event.
    offset_y: f32,
    press: Option<Press>,
    band: Option<Active>,
    /// The items the band last reported.
    covered: Covered,
    last_click: Option<click::Click>,
}

fn to_content(p: Point, bounds: Rectangle, offset_y: f32) -> Point {
    Point::new(p.x - bounds.x, p.y - bounds.y + offset_y)
}

/// The offset the content's scrollable is at, read without descending into
/// its rows (the same probe a virtual list uses).
fn read_offset<Message, Theme, Renderer: iced::advanced::Renderer>(
    content: &mut Element<'_, Message, Theme, Renderer>,
    tree: &mut Tree,
    layout: Layout<'_>,
    renderer: &Renderer,
) -> Option<f32> {
    let mut probe = Probe::default();
    content
        .as_widget_mut()
        .operate(tree, layout, renderer, &mut probe);
    probe.found.map(|(offset_y, _)| offset_y)
}

/// Recomputes the band from the anchor to the pointer, and reports it when
/// the items it covers have changed.
fn cover<Message>(
    items: &dyn Items,
    st: &mut State,
    bounds: Rectangle,
    on: &dyn Fn(Gesture) -> Message,
    shell: &mut Shell<'_, Message>,
) {
    let Some(active) = st.band else {
        return;
    };
    let now = band_between(
        active.anchor,
        to_content(active.pointer, bounds, st.offset_y),
    );
    let covered = items.covered(now);
    if covered != st.covered {
        st.covered = covered.clone();
        shell.publish(on(Gesture::Cover(covered)));
    }
    shell.request_redraw();
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for RubberBand<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(node.size(), vec![node])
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
            layout.children().next().expect("a band has its content"),
            renderer,
            operation,
        );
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
        let bounds = layout.bounds();
        let content_layout = layout.children().next().expect("a band has its content");
        if let Some(offset_y) = read_offset(
            &mut self.content,
            &mut tree.children[0],
            content_layout,
            renderer,
        ) {
            tree.state.downcast_mut::<State>().offset_y = offset_y;
        }
        let on = self.on_gesture.as_ref();
        let items = self.items.as_ref();
        let st = tree.state.downcast_mut::<State>();

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                // A press while a band or a press is held: its release was
                // lost. The old band ends where it was; the new press starts.
                if st.band.take().is_some() {
                    st.covered = Covered::new();
                    shell.publish(on(Gesture::End));
                }
                st.press = None;
                // Where the pointer was when the button went down: `cursor`
                // already holds the end of this batch of events, which a
                // fast drag has moved far from the press.
                let at = cursor
                    .position()
                    .map(|now| st.pointer.unwrap_or(now))
                    .filter(|p| bounds.contains(*p));
                if let Some(p) = at {
                    let anchor = to_content(p, bounds, st.offset_y);
                    if !items.handle_at(anchor, bounds.width) {
                        let click = click::Click::new(p, mouse::Button::Left, st.last_click);
                        st.last_click = Some(click);
                        st.press = Some(Press {
                            origin: p,
                            anchor,
                            item: items.item_at(anchor),
                            double: click.kind() == click::Kind::Double,
                        });
                        shell.capture_event();
                        return;
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                // The event's own position: `cursor` is where the press was
                // taken as far as this widget is concerned, not where the
                // pointer is now.
                let p = *position;
                st.pointer = Some(p);
                {
                    if let Some(press) = st.press {
                        if press.origin.distance(p) > TAP_SLOP {
                            st.press = None;
                            st.band = Some(Active {
                                anchor: press.anchor,
                                pointer: p,
                            });
                            st.covered = Covered::new();
                            shell.publish(on(Gesture::Begin));
                            cover(items, st, bounds, on, shell);
                        }
                    } else if let Some(active) = st.band.as_mut() {
                        active.pointer = p;
                        cover(items, st, bounds, on, shell);
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(press) = st.press.take() {
                    shell.publish(on(Gesture::Tap {
                        item: press.item,
                        double: press.double,
                    }));
                    shell.capture_event();
                    return;
                }
                if st.band.take().is_some() {
                    st.covered = Covered::new();
                    shell.publish(on(Gesture::End));
                    shell.capture_event();
                    return;
                }
            }
            Event::Window(window::Event::RedrawRequested(_)) => {
                if let Some(active) = st.band {
                    let dy = edge_scroll(active.pointer.y, bounds.y, bounds.y + bounds.height);
                    if dy != 0.0 {
                        // Held past the edge: scroll as a wheel at the edge
                        // would, the pointer clamped inside the viewport.
                        let at = Point::new(
                            active.pointer.x.clamp(bounds.x, bounds.x + bounds.width),
                            active
                                .pointer
                                .y
                                .min(bounds.y + bounds.height - 1.0)
                                .max(bounds.y),
                        );
                        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: dy },
                        });
                        self.content.as_widget_mut().update(
                            &mut tree.children[0],
                            &wheel,
                            content_layout,
                            mouse::Cursor::Available(at),
                            renderer,
                            clipboard,
                            shell,
                            viewport,
                        );
                        if let Some(offset_y) = read_offset(
                            &mut self.content,
                            &mut tree.children[0],
                            content_layout,
                            renderer,
                        ) {
                            tree.state.downcast_mut::<State>().offset_y = offset_y;
                        }
                        let st = tree.state.downcast_mut::<State>();
                        cover(items, st, bounds, on, shell);
                    }
                }
            }
            _ => {}
        }

        // Everything else, the pointer's own events included, goes to the
        // content: its rows keep their hover, its scrollbar keeps its drag.
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            content_layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &iced::advanced::renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().expect("a band has its content"),
            cursor,
            viewport,
        );
        let st = tree.state.downcast_ref::<State>();
        let Some(active) = st.band else {
            return;
        };
        // Content to screen: the offset the list is scrolled by.
        let now = band_between(
            active.anchor,
            to_content(active.pointer, bounds, st.offset_y),
        );
        let on_screen = Rectangle {
            x: bounds.x + now.x,
            y: bounds.y + now.y - st.offset_y,
            width: now.width,
            height: now.height,
        };
        if let Some(rect) = on_screen.intersection(&bounds) {
            renderer.fill_quad(
                Quad {
                    bounds: rect,
                    border: Border {
                        color: self.style.rim,
                        width: self.style.rim_width,
                        radius: Radius::from(self.style.radius),
                    },
                    ..Quad::default()
                },
                Background::Color(self.style.fill),
            );
        }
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
            layout.children().next().expect("a band has its content"),
            cursor,
            viewport,
            renderer,
        )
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
            layout.children().next().expect("a band has its content"),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<RubberBand<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(band: RubberBand<'a, Message, Theme, Renderer>) -> Self {
        Element::new(band)
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use crate::virtual_list::virtual_list;
    use iced::mouse::ScrollDelta;
    use iced::widget::space;

    const ROW: f32 = 20.0;
    const W: f32 = 400.0;
    const H: f32 = 600.0;

    #[test]
    fn rows_in_covers_exactly_the_rows_the_span_meets() {
        // 20px rows: a span over rows 1 and 2 touches 20..60.
        assert_eq!(rows_in(100, ROW, 20.0, 60.0), 1..3);
        // Touching an edge covers nothing beyond it.
        assert_eq!(rows_in(100, ROW, 20.0, 40.0), 1..2);
        assert_eq!(rows_in(100, ROW, 21.0, 40.0), 1..2);
        // A point-thin or inverted span covers nothing.
        assert_eq!(rows_in(100, ROW, 30.0, 30.0), 0..0);
        assert_eq!(rows_in(100, ROW, 50.0, 30.0), 0..0);
        // Past the end, and above the top, clamp.
        assert_eq!(rows_in(5, ROW, 60.0, 10_000.0), 3..5);
        assert_eq!(rows_in(5, ROW, -500.0, 30.0), 0..2);
        // Degenerate input.
        assert_eq!(rows_in(0, ROW, 0.0, 100.0), 0..0);
        assert_eq!(rows_in(100, 0.0, 0.0, 100.0), 0..0);
        assert_eq!(rows_in(100, f32::NAN, 0.0, 100.0), 0..0);
        assert_eq!(rows_in(100, ROW, f32::NAN, 100.0), 0..0);
    }

    #[test]
    fn row_at_is_the_row_holding_the_height() {
        assert_eq!(row_at(10, ROW, 0.0), Some(0));
        assert_eq!(row_at(10, ROW, 19.9), Some(0));
        assert_eq!(row_at(10, ROW, 20.0), Some(1));
        assert_eq!(row_at(10, ROW, 199.9), Some(9));
        // Below the last row is ground, not a row.
        assert_eq!(row_at(10, ROW, 200.0), None);
        assert_eq!(row_at(10, ROW, -1.0), None);
        assert_eq!(row_at(10, ROW, f32::NAN), None);
    }

    #[test]
    fn rows_are_handle_outside_the_metadata_and_below_them_is_ground() {
        let rows = Rows {
            len: 3,
            row_h: ROW,
            trailing: 100.0,
            gutter: 10.0,
        };
        // The name cell (left of 400 - 10 - 100 = 290): a handle.
        assert!(rows.handle_at(Point::new(10.0, 5.0), W));
        assert!(rows.handle_at(Point::new(289.0, 5.0), W));
        // The metadata columns: ground, so a band starts there.
        assert!(!rows.handle_at(Point::new(300.0, 5.0), W));
        // Below the rows, even left of the metadata: ground.
        assert!(!rows.handle_at(Point::new(10.0, 200.0), W));
        // The scrollbar gutter is always passed on.
        assert!(rows.handle_at(Point::new(395.0, 500.0), W));
        assert!(rows.handle_at(Point::new(395.0, 5.0), W));
    }

    #[test]
    fn rows_cover_by_span_and_hit_by_height() {
        let rows = Rows {
            len: 50,
            row_h: ROW,
            trailing: 0.0,
            gutter: 0.0,
        };
        let band = band_between(Point::new(0.0, 100.0), Point::new(400.0, 45.0));
        assert_eq!(rows.covered(band), vec![2..5]);
        assert_eq!(rows.item_at(Point::new(0.0, 45.0)), Some(2));
    }

    #[test]
    fn band_is_normalised_whichever_way_it_is_dragged() {
        let down = band_between(Point::new(10.0, 10.0), Point::new(50.0, 90.0));
        let up = band_between(Point::new(50.0, 90.0), Point::new(10.0, 10.0));
        assert_eq!(down, up);
        assert_eq!(down.y, 10.0);
        assert_eq!(down.height, 80.0);
    }

    #[test]
    fn edge_scroll_is_zero_inside_and_grows_with_distance_outside() {
        assert_eq!(edge_scroll(50.0, 0.0, 100.0), 0.0);
        assert_eq!(edge_scroll(0.0, 0.0, 100.0), 0.0);
        // Above the top: scroll up (positive), faster further out.
        let near = edge_scroll(-2.0, 0.0, 100.0);
        let far = edge_scroll(-20.0, 0.0, 100.0);
        assert!(near > 0.0 && far > near);
        // Below the bottom: scroll down (negative).
        assert!(edge_scroll(110.0, 0.0, 100.0) < 0.0);
        // Capped.
        assert_eq!(edge_scroll(-10_000.0, 0.0, 100.0), EDGE_MAX);
        assert_eq!(edge_scroll(10_000.0, 0.0, 100.0), -EDGE_MAX);
    }

    /// Rows that stand in for a file list, wrapped in a band.
    fn band_over(len: usize) -> Element<'static, Gesture, iced::Theme, ()> {
        let items = Rows {
            len,
            row_h: ROW,
            trailing: 100.0,
            gutter: 10.0,
        };
        let list: Element<'static, Gesture, iced::Theme, ()> =
            virtual_list(len, ROW, |_| Element::new(space().height(ROW))).into();
        rubber_band(list, items, |g| g).into()
    }

    fn lay_out(
        element: &mut Element<'_, Gesture, iced::Theme, ()>,
        tree: &mut Tree,
    ) -> layout::Node {
        element
            .as_widget_mut()
            .layout(tree, &(), &layout::Limits::new(Size::ZERO, Size::new(W, H)))
    }

    fn send(
        element: &mut Element<'_, Gesture, iced::Theme, ()>,
        tree: &mut Tree,
        node: &layout::Node,
        event: Event,
        at: Point,
        messages: &mut Vec<Gesture>,
    ) -> bool {
        let mut shell = Shell::new(messages);
        element.as_widget_mut().update(
            tree,
            &event,
            Layout::new(node),
            mouse::Cursor::Available(at),
            &(),
            &mut iced::advanced::clipboard::Null,
            &mut shell,
            &Rectangle::new(Point::ORIGIN, Size::new(W, H)),
        );
        shell.is_event_captured()
    }

    fn press() -> Event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
    }

    fn release() -> Event {
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
    }

    fn moved(at: Point) -> Event {
        Event::Mouse(mouse::Event::CursorMoved { position: at })
    }

    #[test]
    fn a_press_on_a_name_passes_through_and_a_press_on_the_ground_is_captured() {
        let mut element = band_over(100);
        let mut tree = Tree::new(&element);
        let node = lay_out(&mut element, &mut tree);
        let mut out = Vec::new();

        // A name: the content gets the press (its draggable captures it).
        let at = Point::new(10.0, 10.0);
        assert!(!send(&mut element, &mut tree, &node, press(), at, &mut out));
        // Released without travel on a name: nothing from the band.
        send(&mut element, &mut tree, &node, release(), at, &mut out);
        assert!(out.is_empty());

        // The metadata columns of a row: the band takes the press.
        let at = Point::new(350.0, 30.0);
        assert!(send(&mut element, &mut tree, &node, press(), at, &mut out));
        send(&mut element, &mut tree, &node, release(), at, &mut out);
        assert_eq!(
            out,
            [Gesture::Tap {
                item: Some(1),
                double: false
            }]
        );
    }

    #[test]
    fn dragging_on_the_ground_covers_rows_past_the_window_and_ends() {
        let mut element = band_over(1000);
        let mut tree = Tree::new(&element);
        let node = lay_out(&mut element, &mut tree);
        let mut out = Vec::new();

        // Start on the metadata of row 0 and drag down past the viewport's
        // bottom (row 30 at 600px).
        let start = Point::new(350.0, 5.0);
        send(&mut element, &mut tree, &node, press(), start, &mut out);
        // Under the slop: still a click.
        send(
            &mut element,
            &mut tree,
            &node,
            moved(Point::new(350.0, 7.0)),
            Point::new(350.0, 7.0),
            &mut out,
        );
        assert!(out.is_empty());
        send(
            &mut element,
            &mut tree,
            &node,
            moved(Point::new(350.0, 130.0)),
            Point::new(350.0, 130.0),
            &mut out,
        );
        assert_eq!(out.first(), Some(&Gesture::Begin));
        assert_eq!(out.last(), Some(&Gesture::Cover(vec![0..7])));

        // Past the bottom of the viewport: the band covers rows the window
        // does not show. Rows 0..=29 are on screen; this reaches row 40.
        send(
            &mut element,
            &mut tree,
            &node,
            moved(Point::new(350.0, 800.0)),
            Point::new(350.0, 800.0),
            &mut out,
        );
        assert_eq!(out.last(), Some(&Gesture::Cover(vec![0..40])));

        send(
            &mut element,
            &mut tree,
            &node,
            release(),
            Point::new(350.0, 800.0),
            &mut out,
        );
        assert_eq!(out.last(), Some(&Gesture::End));
        // Released: a later move does nothing.
        let n = out.len();
        send(
            &mut element,
            &mut tree,
            &node,
            moved(Point::new(350.0, 90.0)),
            Point::new(350.0, 90.0),
            &mut out,
        );
        assert_eq!(out.len(), n);
    }

    #[test]
    fn a_band_is_anchored_in_content_so_it_follows_a_scroll() {
        let mut element = band_over(1000);
        let mut tree = Tree::new(&element);
        let node = lay_out(&mut element, &mut tree);
        let mut out = Vec::new();

        // Press on row 10's metadata, drag up to the top edge.
        let start = Point::new(350.0, 10.0 * ROW + 5.0);
        send(&mut element, &mut tree, &node, press(), start, &mut out);
        send(
            &mut element,
            &mut tree,
            &node,
            moved(Point::new(350.0, 0.0)),
            Point::new(350.0, 0.0),
            &mut out,
        );
        assert_eq!(out.last(), Some(&Gesture::Cover(vec![0..11])));

        // Wheel the content down 100px. The anchor stays on row 10 in
        // content, while the pointer at the top edge now sits at content
        // y = 100: the band runs from row 5 to row 10.
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: ScrollDelta::Pixels { x: 0.0, y: -100.0 },
        });
        send(
            &mut element,
            &mut tree,
            &node,
            wheel,
            Point::new(100.0, 300.0),
            &mut out,
        );
        send(
            &mut element,
            &mut tree,
            &node,
            moved(Point::new(350.0, 0.0)),
            Point::new(350.0, 0.0),
            &mut out,
        );
        assert_eq!(out.last(), Some(&Gesture::Cover(vec![5..11])));
    }
}
