// SPDX-License-Identifier: AGPL-3.0-only
//! Content that fades in and out as a sheet opens and closes.
//!
//! iced has no opacity on a subtree, and a drawer's rows are dozens of widgets
//! with their own colours, so this draws the content as it is and then lays
//! the panel's own ground over it at `1 - alpha` (the opaque base, then the
//! sheet's tint on it, which is what the glass looks like with nothing
//! interesting behind it), in a layer of its own so the quad lands above the
//! content's text. At `alpha >= 1` nothing extra is drawn
//! and the content is untouched; events always reach the content. It is a
//! widget and not a styled container because a container cannot paint above
//! its child. The quad is cut to the part of the content the viewport shows,
//! so a panel that is only partly out is covered only where it is out.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, Widget};
use iced::advanced::{mouse, overlay, renderer, Clipboard, Shell};
use iced::{Background, Color, Element, Event, Length, Rectangle, Size, Vector};

pub struct Dissolve<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    alpha: f32,
    base: Color,
    tint: Color,
    radius: f32,
}

impl<'a, Message, Theme, Renderer> Dissolve<'a, Message, Theme, Renderer> {
    /// `content` at `alpha` (`0.0..=1.0`) over a ground of `base` with `tint`
    /// on it.
    pub fn new(
        content: impl Into<Element<'a, Message, Theme, Renderer>>,
        alpha: f32,
        base: Color,
        tint: Color,
    ) -> Self {
        Self {
            content: content.into(),
            alpha: alpha.clamp(0.0, 1.0),
            base,
            tint,
            radius: 0.0,
        }
    }

    /// The covering quad's corners, to follow the glass it sits on.
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().expect("a dissolve has one child"),
            cursor,
            viewport,
        );
        if self.alpha >= 1.0 {
            return;
        }
        let Some(shown) = layout.bounds().intersection(viewport) else {
            return;
        };
        let k = 1.0 - self.alpha;
        renderer.with_layer(shown, |renderer| {
            for layer in [self.base, self.tint] {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: shown,
                        border: iced::border::rounded(self.radius),
                        ..renderer::Quad::default()
                    },
                    Background::Color(layer.scale_alpha(k)),
                );
            }
        });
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
