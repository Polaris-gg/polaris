//! Pictures in a project's files, for the tabs that show them (`file_tab.rs`), and diagrams seen
//! large (`diagrams.rs`): taken apart and scaled off the window's thread, and drawn from the size
//! that is next to their place.

use ::image::{DynamicImage, ImageDecoder, ImageReader, Limits, Rgba, RgbaImage};
use crate::uifont;
use iced::Size;
use iced::advanced::graphics::text::font_system;
use iced::widget::image::Handle;
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

/// No side of one is kept longer than this, in pixels.
const LARGEST: u32 = 2560;
/// The long side of the smallest copy is about this at least.
const SMALLEST: u32 = 256;
/// What the pixels of one may take, in bytes.
const MEMORY: u64 = 256 << 20;

#[derive(Clone, Debug)]
pub struct Picture {
    /// As large as it says it is.
    pub size: Size,
    /// By their width: the picture, and copies that are each half as large as the one before.
    /// Drawn from one that is much larger than its place, it would be grainy.
    copies: Vec<(u32, Handle)>,
}

fn ending(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Whether a file with this name should hold a picture that can be shown.
pub fn known(path: &Path) -> bool {
    ["png", "jpg", "jpeg", "gif", "webp", "ico", "svg"].contains(&ending(path).as_str())
}

impl Picture {
    /// `None`: there is none in there, or it is too large.
    pub fn of(path: &Path, bytes: &[u8]) -> Option<Picture> {
        if ending(path) == "svg" { drawn(bytes) } else { taken(bytes) }
    }

    /// One in vectors, with `scale` pixels for one of its own, but no more than `largest` along a side.
    pub fn vector(svg: &[u8], scale: f32, largest: u32) -> Option<Picture> {
        use resvg::{tiny_skia, usvg};
        let tree = usvg::Tree::from_data(svg, &options(svg.windows(4).any(|w| w == b"text"))).ok()?;
        let size = Size::new(tree.size().width(), tree.size().height());
        let scale = (largest as f32 / size.width.max(size.height)).min(scale);
        let side = |length: f32| ((length * scale).round() as u32).max(1);
        let mut pixels = tiny_skia::Pixmap::new(side(size.width), side(size.height))?;
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixels.as_mut());
        let (width, height) = (pixels.width(), pixels.height());
        let mut pixels = pixels.take();
        pixels.as_chunks_mut::<4>().0.iter_mut().for_each(crate::icons::straight);
        Some(Picture::new(size, RgbaImage::from_raw(width, height, pixels)?, largest))
    }

    fn new(size: Size, mut pixels: RgbaImage, largest: u32) -> Picture {
        let long = |p: &RgbaImage| p.width().max(p.height());
        while long(&pixels) > largest {
            pixels = half(&pixels);
        }
        let mut copies = vec![];
        loop {
            let next = (long(&pixels) >= 2 * SMALLEST).then(|| half(&pixels));
            let (width, height) = pixels.dimensions();
            copies.push((width, Handle::from_rgba(width, height, pixels.into_raw())));
            match next {
                Some(next) => pixels = next,
                None => return Picture { size, copies },
            }
        }
    }

    /// What to draw it from where it takes `width` of the screen's own pixels.
    pub fn at(&self, width: f32) -> Handle {
        let (_, copy) = self.copies.iter().rev().find(|(w, _)| *w as f32 >= width - 0.5).unwrap_or(&self.copies[0]);
        copy.clone()
    }
}

/// Half as wide and half as high: each pixel is the mean of four, by how much there is of each.
fn half(of: &RgbaImage) -> RgbaImage {
    let (width, height) = of.dimensions();
    RgbaImage::from_fn(width.div_ceil(2), height.div_ceil(2), |x, y| {
        let four = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(right, down)| of.get_pixel((2 * x + right).min(width - 1), (2 * y + down).min(height - 1)).0.map(u32::from));
        let there: u32 = four.iter().map(|p| p[3]).sum();
        let mean = |c: usize| (four.iter().map(|p| p[c] * p[3]).sum::<u32>() + there / 2).checked_div(there).unwrap_or(0) as u8;
        Rgba([mean(0), mean(1), mean(2), ((there + 2) / 4) as u8])
    })
}

/// A photo, a screenshot; of a moving one the first picture.
fn taken(bytes: &[u8]) -> Option<Picture> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > MEMORY {
        return None;
    }
    // Cameras keep a picture as the sensor saw it, and note how they were held.
    let held = decoder.orientation().ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(held);
    let pixels = picture.into_rgba8();
    Some(Picture::new(Size::new(pixels.width() as f32, pixels.height() as f32), pixels, LARGEST))
}

/// A vector picture, at twice its size.
fn drawn(bytes: &[u8]) -> Option<Picture> {
    // Packed, it could be of any size.
    if bytes.starts_with(&[0x1f, 0x8b]) { None } else { Picture::vector(bytes, 2.0, LARGEST) }
}

/// How a vector picture is read, and one that has `words` in it.
pub fn options(words: bool) -> resvg::usvg::Options<'static> {
    let mut options = resvg::usvg::Options::default();
    // What it refers to outside of itself stays out: looking at a picture reads no other files,
    // and asks no other computer for any.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    if words {
        options.font_family = uifont::family().to_owned();
        options.fontdb = Arc::new(fonts());
    }
    options
}

/// The fonts that the window has, which are those of this computer and our own. Where a picture
/// asks only for a kind of font, it gets one that the window wears.
fn fonts() -> resvg::usvg::fontdb::Database {
    let mut fonts = font_system().write().expect("the font list").raw().db().clone();
    fonts.set_sans_serif_family(uifont::family());
    let serif = ["Times New Roman", "Times", "Liberation Serif", "DejaVu Serif", "Noto Serif"];
    let serif = serif.into_iter().find(|name| fonts.faces().any(|face| face.families.iter().any(|(family, _)| family == name)));
    fonts.set_serif_family(serif.unwrap_or(uifont::family()));
    if let iced::font::Family::Name(code) = uifont::code_font().family {
        fonts.set_monospace_family(code);
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths(picture: &Picture) -> Vec<u32> {
        picture.copies.iter().map(|(width, _)| *width).collect()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(vec![]);
        RgbaImage::from_pixel(width, height, Rgba([200, 100, 0, 255])).write_to(&mut out, ::image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_picture_is_drawn_from_the_copy_next_to_its_place() {
        let picture = Picture::of(Path::new("a.PNG"), &png(1100, 500)).unwrap();
        assert_eq!((picture.size, widths(&picture)), (Size::new(1100.0, 500.0), vec![1100, 550, 275]));
        let at = |width: f32| picture.copies.iter().position(|(_, copy)| copy.id() == picture.at(width).id()).unwrap();
        assert_eq!([at(2000.0), at(1100.0), at(551.0), at(550.0), at(300.0), at(20.0)], [0, 0, 0, 1, 1, 2]);
        // One that is larger than any screen is not kept as it is.
        let large = Picture::of(Path::new("b.png"), &png(6000, 40)).unwrap();
        assert_eq!((large.size.width, widths(&large)), (6000.0, vec![1500, 750, 375]));
        assert_eq!(widths(&Picture::of(Path::new("c.png"), &png(1, 1)).unwrap()), [1]);
        assert!(Picture::of(Path::new("d.png"), b"no picture at all").is_none());
    }

    #[test]
    fn half_of_a_picture_keeps_the_color_of_what_can_be_seen() {
        let mut one = RgbaImage::from_pixel(3, 2, Rgba([0, 0, 0, 0]));
        one.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        one.put_pixel(2, 0, Rgba([0, 10, 0, 255]));
        one.put_pixel(2, 1, Rgba([0, 20, 0, 255]));
        let small = half(&one);
        assert_eq!(small.dimensions(), (2, 1));
        // The edge does not get darker from what is not there.
        assert_eq!((small.get_pixel(0, 0).0, small.get_pixel(1, 0).0), ([255, 0, 0, 64], [0, 15, 0, 255]));
    }

    #[test]
    fn a_vector_picture_is_drawn_without_looking_at_other_files() {
        let dir = std::env::temp_dir().join(format!("polaris-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let other = dir.join("other.png");
        std::fs::write(&other, png(20, 10)).unwrap();
        let svg = |href: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="20" height="10"><image xlink:href="{href}" width="20" height="10"/></svg>"##);
        let seen = |href: &str| {
            let picture = Picture::of(Path::new("a.svg"), svg(href).as_bytes()).unwrap();
            assert_eq!((picture.size, widths(&picture)), (Size::new(20.0, 10.0), vec![40]));
            let Handle::Rgba { pixels, .. } = &picture.copies[0].1 else { panic!("no pixels") };
            pixels.iter().any(|b| *b != 0)
        };
        assert!(!seen(&other.to_string_lossy()), "a file by its name");
        assert!(!seen(&format!("file:///{}", other.to_string_lossy().replace('\\', "/"))));
        // One inside of it is part of the picture.
        let inside = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
        assert!(seen(inside));
        assert!(Picture::of(Path::new("b.svg"), &[0x1f, 0x8b, 0, 0]).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pictures_are_known_by_their_name() {
        assert!(["a/b.png", "C.JPG", "d.svg", "e.ico"].iter().all(|p| known(Path::new(p))));
        assert!(!["a.txt", "png", "b.avif", "c"].iter().any(|p| known(Path::new(p))));
    }
}
