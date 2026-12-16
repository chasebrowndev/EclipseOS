// SPDX-License-Identifier: AGPL-3.0-only
//! Hover ink: a clickable bar widget's text and glyphs step one rung up the
//! ink ladder while the pointer is on it, the way the launcher's eclipse ring
//! steps from `text_secondary` to `text` ([`super::hover_ring`]).
//!
//! A widget and not a styled container because iced hands a button's hover
//! status to the button's own style only; the content never sees it. So the
//! caller hands over a builder that makes its content for a given state
//! (`build(false)` at rest, `build(true)` lit, inks through [`hover_ink`]) and
//! this draws whichever the pointer calls for. Nothing else changes: no fill,
//! no rim, no glow.
//!
//! "Hovered" means the pointer is on the enclosing glass cell (see
//! [`CellHover`], set by the cell as it draws its content) or, outside a
//! cell, on the content itself. The eclipse's step is instantaneous, so this
//! is too and there is no motion to reduce.

use std::cell::Cell;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Operation, Tree, Widget};
use iced::advanced::{overlay, Clipboard, Shell};
use iced::{mouse, Color, Element, Event, Length, Rectangle, Size, Theme, Vector};

use crate::tokens::color;

thread_local! {
    /// Whether the pointer is on the glass cell currently drawing its content.
    static CELL_HOVERED: Cell<bool> = const { Cell::new(false) };
}

/// Marks the pointer as on (or off) the enclosing cell while its content
/// draws; restores the previous mark on drop, so nested cells stay correct.
pub(crate) struct CellHover(bool);

impl CellHover {
    pub(crate) fn set(hovered: bool) -> Self {
        Self(CELL_HOVERED.replace(hovered))
    }
}

impl Drop for CellHover {
    fn drop(&mut self) {
        CELL_HOVERED.set(self.0);
    }
}

/// `ink` one rung brighter when `lit`: `text_secondary` to `text` (what the
/// eclipse ring does), `text_tertiary` to `text_secondary`. Any other colour
/// (the accent, danger) is a status and does not move.
pub fn hover_ink(ink: Color, lit: bool) -> Color {
    if !lit {
        ink
    } else if ink == color::text_secondary() {
        color::text()
    } else if ink == color::text_tertiary() {
        color::text_secondary()
    } else {
        ink
    }
}

struct Lit<'a, Message> {
    rest: Element<'a, Message, Theme>,
    lit: Element<'a, Message, Theme>,
}

/// `build` as a face that is lit while its widget is hovered. `build(lit)`
/// makes the content with its inks through [`hover_ink`]`(ink, lit)`.
pub fn hover_lit<'a, Message: 'a>(
    build: impl Fn(bool) -> Element<'a, Message, Theme>,
) -> Element<'a, Message, Theme> {
    Element::new(Lit {
        rest: build(false),
        lit: build(true),
    })
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Lit<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::stateless()
    }

    fn size(&self) -> Size<Length> {
        self.rest.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.rest), Tree::new(&self.lit)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.rest, &self.lit]);
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let rest = self
            .rest
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        let lit = self
            .lit
            .as_widget_mut()
            .layout(&mut tree.children[1], renderer, limits);
        layout::Node::with_children(rest.size(), vec![rest, lit])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.rest.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().expect("a rest face"),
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
        self.rest.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().expect("a rest face"),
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
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.rest.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().expect("a rest face"),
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
        let mut kids = layout.children();
        let (rest, lit) = (
            kids.next().expect("a rest face"),
            kids.next().expect("a lit face"),
        );
        if CELL_HOVERED.get() || cursor.is_over(layout.bounds()) {
            self.lit
                .as_widget()
                .draw(&tree.children[1], renderer, theme, style, lit, cursor, viewport);
        } else {
            self.rest
                .as_widget()
                .draw(&tree.children[0], renderer, theme, style, rest, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.rest.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().expect("a rest face"),
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ink_steps_one_rung_and_only_when_lit() {
        let (t, s, q) = (color::text(), color::text_secondary(), color::text_tertiary());
        assert_eq!(hover_ink(s, false), s);
        assert_eq!(hover_ink(s, true), t, "the eclipse ring's own step");
        assert_eq!(hover_ink(q, true), s);
        assert_eq!(hover_ink(t, true), t);
    }

    #[test]
    fn a_status_colour_does_not_move() {
        for c in [color::accent(), color::accent_text(), color::danger()] {
            assert_eq!(hover_ink(c, true), c);
        }
    }
}
