// SPDX-License-Identifier: AGPL-3.0-only

//! A right press, reported where it landed (FOG §UI and navigation: the
//! context menus). `iced::widget::mouse_area` reports a right press without
//! its position, and a menu opens at the pointer, so this part publishes
//! the press's window position when asked for it.
//!
//! The press is never captured: a row and the list around it both hear it,
//! so a row can say which object was pressed while the list says where. The
//! caller orders the two messages (the row's first, as the widget tree
//! updates children before parents). The widget decides nothing else.

use iced::advanced::layout::{self, Layout};
use iced::advanced::overlay;
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::mouse;
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector};

/// `content`, with right presses over it reported.
pub struct RightPress<'a, Message> {
    content: Element<'a, Message, Theme>,
    on_right: Option<Message>,
    on_right_at: Option<Box<dyn Fn(Point) -> Message + 'a>>,
}

/// `content`, reporting its right presses.
pub fn right_press<'a, Message>(
    content: impl Into<Element<'a, Message, Theme>>,
) -> RightPress<'a, Message> {
    RightPress {
        content: content.into(),
        on_right: None,
        on_right_at: None,
    }
}

impl<'a, Message> RightPress<'a, Message> {
    /// Published on a right press over the content.
    pub fn on_right(mut self, message: Message) -> Self {
        self.on_right = Some(message);
        self
    }

    /// Published on a right press over the content, with the pointer's
    /// position in window coordinates. The content must not be scrolled:
    /// the position is in the coordinates the widget is laid out in.
    pub fn on_right_at(mut self, f: impl Fn(Point) -> Message + 'a) -> Self {
        self.on_right_at = Some(Box::new(f));
        self
    }
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for RightPress<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
    }

    fn state(&self) -> tree::State {
        tree::State::None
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
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(child.size(), vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout
                .children()
                .next()
                .expect("right press has its content"),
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
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout
                .children()
                .next()
                .expect("right press has its content"),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event {
            if let Some(p) = cursor.position_over(bounds) {
                if let Some(m) = &self.on_right {
                    shell.publish(m.clone());
                }
                if let Some(f) = &self.on_right_at {
                    shell.publish(f(p));
                }
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout
                .children()
                .next()
                .expect("right press has its content"),
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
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
            layout
                .children()
                .next()
                .expect("right press has its content"),
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout
                .children()
                .next()
                .expect("right press has its content"),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: Clone + 'a> From<RightPress<'a, Message>> for Element<'a, Message, Theme> {
    fn from(w: RightPress<'a, Message>) -> Self {
        Element::new(w)
    }
}
