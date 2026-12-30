//! One of two pictures in the same place: the second one while the pointer is over it. A pin that
//! turns into the pin crossed out says what a click on it does.

use iced::advanced::widget::{Tree, Widget};
use iced::advanced::{Layout, layout, mouse, renderer};
use iced::{Element, Length, Rectangle, Size};

struct Either<'a, M, T, R> {
    faces: [Element<'a, M, T, R>; 2],
}

/// Both faces are only looked at: what is pressed is the button around them.
pub fn either<'a, M: 'a, T: 'a, R: iced::advanced::Renderer + 'a>(rest: impl Into<Element<'a, M, T, R>>, over: impl Into<Element<'a, M, T, R>>) -> Element<'a, M, T, R> {
    Element::new(Either { faces: [rest.into(), over.into()] })
}

impl<M, T, R: iced::advanced::Renderer> Widget<M, T, R> for Either<'_, M, T, R> {
    fn children(&self) -> Vec<Tree> {
        self.faces.iter().map(Tree::new).collect()
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.faces);
    }
    fn size(&self) -> Size<Length> {
        self.faces[0].as_widget().size()
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        let faces: Vec<_> = self.faces.iter_mut().zip(&mut tree.children).map(|(face, tree)| face.as_widget_mut().layout(tree, renderer, limits)).collect();
        layout::Node::with_children(faces[0].size(), faces)
    }
    fn draw(&self, tree: &Tree, renderer: &mut R, theme: &T, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        let shown = usize::from(cursor.is_over(layout.bounds()));
        if let Some(face) = layout.children().nth(shown) {
            self.faces[shown].as_widget().draw(&tree.children[shown], renderer, theme, style, face, cursor, viewport);
        }
    }
}
