//! Tiles in six columns, as the web's dense grid lays them out: each goes to the first gap, from
//! the top, that it fits in, and all that stand in a row are as tall as the tallest of them. A
//! tile that moves takes along what belongs to it, as in [`crate::keyed`].

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector, mouse};
use std::collections::HashMap;

pub const COLUMNS: usize = 6;
/// Between two tiles.
pub const GAP: f32 = 16.0;

/// How tall a tile is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tall {
    /// As what is in it.
    Fits,
    /// At least so tall. What is in it fills it.
    Set(f32),
    /// As those beside it, and so tall where there are none.
    Gives(f32),
}

pub struct Cell<'a, M> {
    pub key: u64,
    pub columns: usize,
    pub rows: usize,
    pub tall: Tall,
    pub content: Element<'a, M>,
}

pub struct Bento<'a, M> {
    keys: Vec<u64>,
    /// Columns, rows and height of each.
    shapes: Vec<(usize, usize, Tall)>,
    tiles: Vec<Element<'a, M>>,
    /// The least height of a row.
    least: f32,
}

pub fn bento<'a, M: 'a>(least: f32, cells: impl IntoIterator<Item = Cell<'a, M>>) -> Bento<'a, M> {
    let mut bento = Bento { keys: vec![], shapes: vec![], tiles: vec![], least };
    for cell in cells {
        bento.keys.push(cell.key);
        bento.shapes.push((cell.columns.clamp(1, COLUMNS), cell.rows.max(1), cell.tall));
        bento.tiles.push(cell.content);
    }
    bento
}

/// The column and the row that each tile begins in, from its columns and rows.
fn places(shapes: impl IntoIterator<Item = (usize, usize)>) -> Vec<(usize, usize)> {
    let mut taken: Vec<[bool; COLUMNS]> = vec![];
    let mut place = |(columns, rows): (usize, usize)| {
        for row in 0.. {
            taken.resize(taken.len().max(row + rows), [false; COLUMNS]);
            let here = &mut taken[row..row + rows];
            let free = (0..=COLUMNS - columns).find(|&at| here.iter().all(|line| !line[at..at + columns].contains(&true)));
            if let Some(at) = free {
                here.iter_mut().for_each(|line| line[at..at + columns].fill(true));
                return (at, row);
            }
        }
        unreachable!("a new row has room for it")
    };
    shapes.into_iter().map(&mut place).collect()
}

/// The height of each row. `tiles`: the row it begins in, how many it has, and its height, where
/// [`Tall::Fits`] is told as [`Tall::Set`] by now.
fn heights(tiles: &[(usize, usize, Tall)], least: f32) -> Vec<f32> {
    let count = tiles.iter().map(|(row, rows, _)| row + rows).max().unwrap_or(0);
    let mut heights = vec![least; count];
    let mut said = vec![false; count];
    // What one row alone has to hold comes first; what is left over of a taller tile is shared.
    let mut tiles: Vec<_> = tiles.to_vec();
    tiles.sort_by_key(|(_, rows, tall)| (matches!(tall, Tall::Gives(_)), *rows));
    for (row, rows, tall) in tiles {
        let own = row..row + rows;
        let wants = match tall {
            Tall::Gives(_) if said[own.clone()].contains(&true) => continue,
            Tall::Gives(wants) | Tall::Set(wants) => wants,
            Tall::Fits => continue,
        };
        let has = heights[own.clone()].iter().sum::<f32>() + GAP * (rows - 1) as f32;
        let more = ((wants - has) / rows as f32).max(0.0).ceil();
        heights[own.clone()].iter_mut().for_each(|height| *height += more);
        said[own].fill(!matches!(tall, Tall::Gives(_)));
    }
    heights
}

struct Keys(Vec<u64>);

impl<M> Widget<M, iced::Theme, iced::Renderer> for Bento<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Keys>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Keys(self.keys.clone()))
    }
    fn children(&self) -> Vec<Tree> {
        self.tiles.iter().map(Tree::new).collect()
    }
    fn diff(&self, tree: &mut Tree) {
        let Keys(known) = tree.state.downcast_mut();
        if *known != self.keys {
            let mut kept: HashMap<u64, Tree> = known.drain(..).zip(tree.children.drain(..)).collect();
            tree.children = self.keys.iter().zip(&self.tiles).map(|(key, tile)| kept.remove(key).unwrap_or_else(|| Tree::new(tile))).collect();
            known.clone_from(&self.keys);
        }
        tree.diff_children(&self.tiles);
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }
    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let wide = limits.max().width;
        let column = (wide + GAP) / COLUMNS as f32;
        // Whole pixels, so that no edge is blurred.
        let across = |at: usize, columns: usize| {
            let left = (at as f32 * column).floor();
            (left, ((at + columns) as f32 * column - GAP).floor() - left)
        };
        let places = places(self.shapes.iter().map(|&(columns, rows, _)| (columns, rows)));
        let mut tiles = vec![];
        let mut fits = vec![];
        for (n, (&(columns, rows, tall), &(at, row))) in self.shapes.iter().zip(&places).enumerate() {
            let node = (tall == Tall::Fits).then(|| {
                let wide = across(at, columns).1;
                let limits = layout::Limits::new(Size::new(wide, 0.0), Size::new(wide, f32::INFINITY));
                self.tiles[n].as_widget_mut().layout(&mut tree.children[n], renderer, &limits)
            });
            tiles.push((row, rows, node.as_ref().map_or(tall, |node| Tall::Set(node.size().height))));
            fits.push(node);
        }
        let heights = heights(&tiles, self.least);
        let top = |row: usize| heights[..row].iter().sum::<f32>() + GAP * row as f32;
        let mut nodes = vec![];
        for (n, fits) in fits.into_iter().enumerate() {
            let ((columns, rows, _), (at, row)) = (self.shapes[n], places[n]);
            let (left, wide) = across(at, columns);
            let size = Size::new(wide, top(row + rows) - GAP - top(row));
            // It is laid out again only where it has to grow.
            let node = fits.filter(|node| node.size() == size).unwrap_or_else(|| self.tiles[n].as_widget_mut().layout(&mut tree.children[n], renderer, &layout::Limits::new(size, size)));
            nodes.push(node.move_to(Point::new(left, top(row))));
        }
        layout::Node::with_children(Size::new(wide, (top(heights.len()) - GAP).max(0.0)), nodes)
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &iced::Renderer, operation: &mut dyn Operation) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((tile, tree), layout) in self.tiles.iter_mut().zip(&mut tree.children).zip(layout.children()) {
                tile.as_widget_mut().operate(tree, layout, renderer, operation);
            }
        });
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: mouse::Cursor, renderer: &iced::Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, M>, viewport: &Rectangle) {
        for ((tile, tree), layout) in self.tiles.iter_mut().zip(&mut tree.children).zip(layout.children()) {
            tile.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle, renderer: &iced::Renderer) -> mouse::Interaction {
        let tiles = self.tiles.iter().zip(&tree.children).zip(layout.children());
        tiles.map(|((tile, tree), layout)| tile.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)).max().unwrap_or_default()
    }
    fn draw(&self, tree: &Tree, renderer: &mut iced::Renderer, theme: &iced::Theme, style: &renderer::Style, layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        for ((tile, tree), layout) in self.tiles.iter().zip(&tree.children).zip(layout.children()).filter(|(_, layout)| layout.bounds().intersects(viewport)) {
            tile.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, renderer: &iced::Renderer, viewport: &Rectangle, translation: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        overlay::from_children(&mut self.tiles, tree, layout, renderer, viewport, translation)
    }
}

impl<'a, M: 'a> From<Bento<'a, M>> for Element<'a, M> {
    fn from(bento: Bento<'a, M>) -> Self {
        Element::new(bento)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_goes_to_the_first_gap_it_fits_in() {
        // Start, Threads over two rows, Today under Start, then two halves.
        assert_eq!(places([(2, 1), (4, 2), (2, 1), (3, 1), (3, 1)]), [(0, 0), (2, 0), (0, 1), (0, 2), (3, 2)]);
        // A later one fills what a wide one left open.
        assert_eq!(places([(2, 1), (6, 1), (4, 1), (2, 1)]), [(0, 0), (0, 1), (2, 0), (0, 2)]);
        // Two rows need the gap in both.
        assert_eq!(places([(4, 1), (3, 2), (2, 1), (2, 1)]), [(0, 0), (0, 1), (4, 0), (3, 1)]);
        assert!(places([]).is_empty());
    }

    #[test]
    fn a_row_is_as_tall_as_what_stands_in_it() {
        use Tall::*;
        // The tall one gives way to the two beside it.
        assert_eq!(heights(&[(0, 1, Set(300.0)), (0, 2, Gives(700.0)), (1, 1, Set(200.0))], 176.0), [300.0, 200.0]);
        // Alone it is as tall as it likes to be, and never lower than a row.
        assert_eq!(heights(&[(0, 1, Gives(400.0)), (1, 1, Gives(100.0))], 176.0), [400.0, 176.0]);
        assert_eq!(heights(&[(0, 2, Gives(416.0))], 176.0), [200.0, 200.0]);
        // What is taller than its rows makes both taller.
        assert_eq!(heights(&[(0, 1, Set(180.0)), (0, 2, Set(416.0)), (1, 1, Set(200.0))], 176.0), [190.0, 210.0]);
        assert_eq!(heights(&[(0, 1, Set(192.0)), (0, 1, Set(250.0))], 176.0), [250.0]);
    }
}
