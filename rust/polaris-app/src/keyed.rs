//! A column whose rows go by their keys: one that moves takes along what belongs to it, such as
//! that the pointer lit it or what is typed in it. iced's own keyed column only follows a run of
//! rows that comes or goes, and it gives the state of one kind of row to another kind, which ends
//! the program.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::widget::Column;
use iced::{Element, Event, Length, Padding, Rectangle, Size, Vector, mouse};
use std::collections::HashMap;

pub struct Keyed<'a, M> {
    keys: Vec<u64>,
    rows: Column<'a, M>,
}

struct Keys(Vec<u64>);

/// `rows`: each with its key, for example from [`crate::view::key_of`]. Two with the same key are
/// two rows, but only one of them keeps its state.
pub fn keyed<'a, M: 'a>(rows: impl IntoIterator<Item = (u64, Element<'a, M>)>) -> Keyed<'a, M> {
    rows.into_iter().fold(Keyed { keys: vec![], rows: Column::new() }, |all, (key, row)| all.push(key, row))
}

impl<'a, M: 'a> Keyed<'a, M> {
    pub fn push(mut self, key: u64, row: impl Into<Element<'a, M>>) -> Self {
        let row = row.into();
        // A column leaves these out.
        if !row.as_widget().size_hint().is_void() {
            self.keys.push(key);
            self.rows = self.rows.push(row);
        }
        self
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn spacing(mut self, px: f32) -> Self {
        self.rows = self.rows.spacing(px);
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.rows = self.rows.padding(padding);
        self
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Keyed<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Keys>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Keys(self.keys.clone()))
    }
    fn children(&self) -> Vec<Tree> {
        self.rows.children()
    }
    fn diff(&self, tree: &mut Tree) {
        let Keys(known) = tree.state.downcast_mut();
        if *known != self.keys {
            let mut kept: HashMap<u64, Tree> = known.drain(..).zip(tree.children.drain(..)).collect();
            let new = self.rows.children();
            tree.children = self.keys.iter().zip(new).map(|(key, new)| kept.remove(key).unwrap_or(new)).collect();
            known.clone_from(&self.keys);
        }
        // It looks whether a row is still of the kind it was.
        self.rows.diff(tree);
    }
    fn size(&self) -> Size<Length> {
        self.rows.size()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        self.rows.layout(tree, renderer, limits)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        self.rows.operate(tree, layout, renderer, operation);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        self.rows.update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        self.rows.mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        self.rows.draw(tree, renderer, theme, style, layout, cursor, viewport);
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.rows.overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a, M: 'a> From<Keyed<'a, M>> for Element<'a, M> {
    fn from(rows: Keyed<'a, M>) -> Self {
        Element::new(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{container, mouse_area, space, text_input};

    type Field = text_input::State<<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>;

    fn field<'a>() -> Element<'a, ()> {
        text_input("", "").into()
    }

    /// Which of the rows are fields with the focus.
    fn focused(tree: &Tree) -> Vec<bool> {
        let is = |row: &Tree| row.tag == tree::Tag::of::<Field>() && row.state.downcast_ref::<Field>().is_focused();
        tree.children.iter().map(is).collect()
    }

    #[test]
    fn a_row_keeps_what_belongs_to_it_wherever_it_goes() {
        let other = || Element::from(mouse_area(space().width(9).height(9)));
        let mut tree = Tree::new(&Element::from(keyed([(1, field()), (2, field()), (3, other())])));
        tree.children[1].state.downcast_mut::<Field>().focus();
        let mut seen = |rows: Vec<(u64, Element<'static, ()>)>| {
            tree.diff(&Element::from(keyed(rows)));
            focused(&tree)
        };
        assert_eq!(seen(vec![(1, field()), (2, field()), (3, other())]), [false, true, false]);
        // It moves, and others come and go around it.
        assert_eq!(seen(vec![(2, field()), (4, other()), (1, field())]), [true, false, false]);
        assert_eq!(seen(vec![(5, field()), (6, other()), (7, field()), (2, field())]), [false, false, false, true]);
        // A slot without a size has no place in a column.
        assert_eq!(seen(vec![(8, space().width(0).height(0).into()), (2, field())]), [true]);
        // Another kind of row with its key begins anew, and so does one that was away.
        assert_eq!(seen(vec![(2, container(other()).into()), (5, field())]), [false, false]);
        assert_eq!(seen(vec![]), [false; 0]);
        assert_eq!(seen(vec![(2, field()), (2, field())]), [false, false]);
    }
}
