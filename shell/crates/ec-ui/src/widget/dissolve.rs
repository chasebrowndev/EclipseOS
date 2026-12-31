// SPDX-License-Identifier: AGPL-3.0-only
//! Content that comes and goes as a sheet opens and closes.
//!
//! iced has no opacity on a subtree, and a drawer's rows are dozens of widgets
//! with their own colours, so a true cross-fade is not on offer. This used to
//! fake one by laying an opaque ground (the base, then the sheet's tint) over
//! the content at `1 - alpha`. That ground is the bug it was written to hide:
//! the sheet's glass is the compositor's, drawn *under* the client, and an
//! opaque quad over it hides the blur and shows a black rounded card for the
//! whole fold. The content is therefore only ever drawn or not drawn: below
//! half opacity it is skipped, and what shows through is the glass itself
//! (or the client's own ground, when blur is off). Events always reach the
//! content, drawn or not, and layout is unchanged so nothing reflows.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{mouse, overlay, renderer, Clipboard, Shell};
use iced::{Element, Event, Length, Rectangle, Size, Vector};

pub struct Dissolve<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    alpha: f32,
}

/// Whether content at `alpha` (`0.0..=1.0`) is drawn at all: from half
/// opacity up. There is no half-way; see the module doc.
pub fn is_drawn(alpha: f32) -> bool {
    alpha >= 0.5
}

impl<'a, Message, Theme, Renderer> Dissolve<'a, Message, Theme, Renderer> {
    /// `content`, drawn while `alpha` (`0.0..=1.0`) is at least a half
    /// ([`is_drawn`]).
    pub fn new(content: impl Into<Element<'a, Message, Theme, Renderer>>, alpha: f32) -> Self {
        Self {
            content: content.into(),
            alpha: alpha.clamp(0.0, 1.0),
        }
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Dissolve<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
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
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().expect("a dissolve has one child"),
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().expect("a dissolve has one child"),
            cursor,
            renderer,
            clipboard,
            shell,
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
            layout.children().next().expect("a dissolve has one child"),
            cursor,
            viewport,
            renderer,
        )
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
        if !is_drawn(self.alpha) {
            return;
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().expect("a dissolve has one child"),
            cursor,
            viewport,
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
            layout.children().next().expect("a dissolve has one child"),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<Dissolve<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(d: Dissolve<'a, Message, Theme, Renderer>) -> Self {
        Element::new(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fold's regression: nothing is ever painted over the content, so a
    /// closing sheet shows its glass, not an opaque card. Content is drawn from
    /// half opacity and skipped below it, with no ground in between.
    #[test]
    fn content_is_drawn_or_skipped_never_covered() {
        assert!(is_drawn(1.0));
        assert!(is_drawn(0.5));
        assert!(!is_drawn(0.49));
        assert!(!is_drawn(0.0));
    }
}
