//! Icons, drawn in one color. Nearly all are Lucide's (0.564.0, ISC license), the same set and
//! version the Electron app uses: `assets/lucide.txt`, made from `lucide-react`. "github" is that
//! site's own mark (`GitHubIcon` in `Icons.tsx`).

use iced::advanced::layout::{self, Layout};
use iced::advanced::svg::{self, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Widget, image, renderer};
use iced::{Color, Element, Length, Rectangle, Size, mouse};
use std::sync::LazyLock;

/// What is drawn for a name the list does not have.
const MISSING: &str = r#"<circle cx="12" cy="12" r="2"/>"#;

fn body(name: &str) -> &'static str {
    drawing(name).unwrap_or(MISSING)
}

/// Whether the list has an icon of this name: one it does not have shows as a dot.
#[cfg(test)]
pub fn known(name: &str) -> bool {
    drawing(name).is_some()
}

/// All of Lucide's icons in the order of their names, each with its drawing.
static LUCIDE: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| include_str!("../assets/lucide.txt").lines().filter_map(|line| line.split_once('\t')).collect());

fn drawing(name: &str) -> Option<&'static str> {
    let name = match name {
        "github" => return Some(r#"<path transform="scale(1.5)" fill="currentColor" stroke="none" fill-rule="evenodd" d="M8 0C3.58 0 0 3.58 0 8C0 11.54 2.29 14.53 5.47 15.59C5.87 15.66 6.02 15.42 6.02 15.21C6.02 15.02 6.01 14.39 6.01 13.72C4 14.09 3.48 13.23 3.32 12.78C3.23 12.55 2.84 11.84 2.5 11.65C2.22 11.5 1.82 11.13 2.49 11.12C3.12 11.11 3.57 11.7 3.72 11.94C4.44 13.15 5.59 12.81 6.05 12.6C6.12 12.08 6.33 11.73 6.56 11.53C4.78 11.33 2.92 10.64 2.92 7.58C2.92 6.71 3.23 5.99 3.74 5.43C3.66 5.23 3.38 4.41 3.82 3.31C3.82 3.31 4.49 3.1 6.02 4.13C6.66 3.95 7.34 3.86 8.02 3.86C8.7 3.86 9.38 3.95 10.02 4.13C11.55 3.09 12.22 3.31 12.22 3.31C12.66 4.41 12.38 5.23 12.3 5.43C12.81 5.99 13.12 6.7 13.12 7.58C13.12 10.65 11.25 11.33 9.47 11.53C9.76 11.78 10.01 12.26 10.01 13.01C10.01 14.08 10 14.94 10 15.21C10 15.42 10.15 15.67 10.55 15.59C13.71 14.53 16 11.53 16 8C16 3.58 12.42 0 8 0Z"/>"#),
        "file-plus-minus" => return Some(r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M9 10h6"/><path d="M12 13V7"/><path d="M9 17h6"/>"#),
        // The Electron app's own (`ScreenRotationIcon.tsx`, `PreviewUnreachable.tsx`).
        "screen-rotation" => return Some(r#"<rect x="7.25" y="7.25" width="9.5" height="9.5" rx="1.4" transform="rotate(-45 12 12)"/><path d="M12.5 2a10 10 0 0 1 8.4 5.4"/><path d="M20.8 3.5v4h-4"/><path d="M11.5 22a10 10 0 0 1-8.4-5.4"/><path d="M3.2 20.5v-4h4"/>"#),
        "page-broken" => return Some(r#"<g transform="scale(.375)" stroke-width="2.5"><path stroke-linejoin="miter" d="M16 12H48V52H16Z"/><path d="M22 22H42M22 30H36M22 38H40"/><path d="M52 8 12 56"/></g>"#),
        // The lower corners of a page that can be pulled.
        "corner-left" => return Some(r#"<path d="M2 6 18 22"/><path d="M2 14 10 22"/>"#),
        "corner-right" => return Some(r#"<path d="M22 6 6 22"/><path d="M22 14 14 22"/>"#),
        // Polaris's own Home mark (the Electron sidebar's), and its picture of the window.
        "home-tiles" => return Some(r#"<rect x="3" y="3" width="10" height="8" rx="2"/><rect x="15" y="3" width="6" height="8" rx="2"/><rect x="3" y="13" width="6" height="8" rx="2"/><rect x="11" y="13" width="10" height="8" rx="2"/>"#),
        "snap-shot" => return Some(r#"<path d="M8 3H6a3 3 0 0 0-3 3v2M16 3h2a3 3 0 0 1 3 3v2M21 16v2a3 3 0 0 1-3 3h-2M8 21H6a3 3 0 0 1-3-3v-2"/><rect width="10" height="8" x="7" y="8" rx="2"/><circle cx="12" cy="12" r="1.5"/>"#),
        // Other names for some of Lucide's.
        "filter" => "funnel",
        "git-commit" => "git-commit-horizontal",
        "home" => "house",
        "trash" => "trash-2",
        name => name,
    };
    LUCIDE.binary_search_by_key(&name, |(name, _)| name).ok().map(|at| LUCIDE[at].1)
}

/// The names of Lucide's icons that have these words in them, some of them when there are many.
/// Without any words, those that are picked most.
pub fn named(words: &str) -> Vec<&'static str> {
    const POPULAR: [&str; 24] = [
        "folder-code", "code-xml", "terminal", "earth", "server", "database", "bot", "sparkles", "smartphone", "monitor", "cloud-cog", "package", "book-open", "flask-conical", "shield-check", "rocket",
        "gamepad-2", "music", "image", "shopping-bag", "git-branch", "workflow", "wrench", "layers",
    ];
    let words = words.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join("-");
    if words.is_empty() { POPULAR.to_vec() } else { LUCIDE.iter().map(|(name, _)| *name).filter(|name| name.contains(&words)).take(60).collect() }
}

/// The Polaris mark: the green star, or its pale twin for dark artwork.
pub fn logo(size: f32, on_art: bool) -> Vector {
    let doc: &'static [u8] = if on_art { include_bytes!("../assets/logo-light.svg") } else { include_bytes!("../assets/logo.svg") };
    coloured(doc, size, Color::BLACK)
}

/// The ✦ beside "Polaris" at the top of the sidebar, as in the Electron app.
pub fn sparkle(size: f32, color: Color) -> Vector {
    mono(include_bytes!("../assets/sparkle.svg"), size, color)
}

/// An agent's own logo, as the Electron app draws it.
pub fn provider_logo<'a, M: 'a>(provider: &str, size: f32, t: crate::theme::Tokens) -> Element<'a, M> {
    let ink = t.foreground;
    match provider {
        "claude" => coloured(include_bytes!("../assets/providers/claude.svg"), size, ink).into(),
        "codex" | "openai" => mono(include_bytes!("../assets/providers/openai.svg"), size, ink).into(),
        "opencode" if t.dark => coloured(include_bytes!("../assets/providers/opencode-dark.svg"), size, ink).into(),
        "opencode" => coloured(include_bytes!("../assets/providers/opencode-light.svg"), size, ink).into(),
        "cursor" => mono(include_bytes!("../assets/providers/cursor.svg"), size, ink).into(),
        "grok" => mono(include_bytes!("../assets/models/grok.svg"), size, ink).into(),
        "pi" => mono(include_bytes!("../assets/providers/pi.svg"), size, ink).into(),
        "acp" => icon("plug", size, ink).into(),
        _ => Element::new(Bitmap { bytes: include_bytes!("../assets/providers/antigravity.png"), size }),
    }
}

/// A model maker's logo (`catalog::model_logo`, files from Lobe Icons: `assets/models/NOTICE.md`).
/// One-colour logos take the text colour.
pub fn model_logo<'a, M: 'a>(logo: &str, size: f32, t: crate::theme::Tokens) -> Option<Element<'a, M>> {
    let (doc, one_colour): (&'static [u8], bool) = match logo {
        "gemini" => (include_bytes!("../assets/models/gemini-color.svg"), false),
        "gemma" => (include_bytes!("../assets/models/gemma-color.svg"), false),
        "deepseek" => (include_bytes!("../assets/models/deepseek-color.svg"), false),
        "grok" => (include_bytes!("../assets/models/grok.svg"), true),
        "mistral" => (include_bytes!("../assets/models/mistral-color.svg"), false),
        "qwen" => (include_bytes!("../assets/models/qwen-color.svg"), false),
        "kimi" => (include_bytes!("../assets/models/kimi-color.svg"), false),
        "zhipu" => (include_bytes!("../assets/models/zhipu-color.svg"), false),
        "meta" => (include_bytes!("../assets/models/meta-color.svg"), false),
        "nvidia" => (include_bytes!("../assets/models/nvidia-color.svg"), false),
        "minimax" => (include_bytes!("../assets/models/minimax-color.svg"), false),
        "xiaomimimo" => (include_bytes!("../assets/models/xiaomimimo.svg"), true),
        "hunyuan" => (include_bytes!("../assets/models/hunyuan-color.svg"), false),
        "openrouter" => (include_bytes!("../assets/models/openrouter.svg"), true),
        "ollama" => (include_bytes!("../assets/models/ollama.svg"), true),
        "groq" => (include_bytes!("../assets/models/groq.svg"), true),
        "cohere" => (include_bytes!("../assets/models/cohere-color.svg"), false),
        "perplexity" => (include_bytes!("../assets/models/perplexity-color.svg"), false),
        _ => return None,
    };
    Some(if one_colour { mono(doc, size, t.foreground) } else { coloured(doc, size, t.foreground) }.into())
}

/// An editor's logo for "Open in" (`polaris_core::editors`), as the Electron app draws it
/// (`assets/editors/NOTICE.md`). One-colour logos take the text colour; a system whose file
/// manager has no logo here gets a folder in the quiet colour.
pub fn editor_logo<'a, M: 'a>(id: &str, size: f32, t: crate::theme::Tokens) -> Element<'a, M> {
    let ink = t.foreground;
    let (doc, one_colour): (&'static [u8], bool) = match id {
        "cursor" => (include_bytes!("../assets/providers/cursor.svg"), true),
        "trae" => (include_bytes!("../assets/editors/trae.svg"), true),
        "zed" => (include_bytes!("../assets/editors/zed.svg"), true),
        "kiro" => (include_bytes!("../assets/editors/kiro.svg"), false),
        "vscode" => (include_bytes!("../assets/editors/vscode.svg"), false),
        "vscode-insiders" => (include_bytes!("../assets/editors/vscode-insiders.svg"), false),
        "vscodium" => (include_bytes!("../assets/editors/vscodium.svg"), false),
        "idea" => (include_bytes!("../assets/editors/idea.svg"), false),
        "aqua" => (include_bytes!("../assets/editors/aqua.svg"), false),
        "clion" => (include_bytes!("../assets/editors/clion.svg"), false),
        "datagrip" => (include_bytes!("../assets/editors/datagrip.svg"), false),
        "dataspell" => (include_bytes!("../assets/editors/dataspell.svg"), false),
        "goland" => (include_bytes!("../assets/editors/goland.svg"), false),
        "phpstorm" => (include_bytes!("../assets/editors/phpstorm.svg"), false),
        "pycharm" => (include_bytes!("../assets/editors/pycharm.svg"), false),
        "rider" => (include_bytes!("../assets/editors/rider.svg"), false),
        "rubymine" => (include_bytes!("../assets/editors/rubymine.svg"), false),
        "rustrover" => (include_bytes!("../assets/editors/rustrover.svg"), false),
        "webstorm" => (include_bytes!("../assets/editors/webstorm.svg"), false),
        "antigravity" => return Element::new(Bitmap { bytes: include_bytes!("../assets/providers/antigravity.png"), size }),
        "file-manager" if cfg!(target_os = "macos") => (include_bytes!("../assets/editors/finder.svg"), false),
        "file-manager" if cfg!(windows) => (include_bytes!("../assets/editors/file-explorer.svg"), false),
        _ => return icon("folder-closed", size, t.muted_foreground).into(),
    };
    if one_colour { mono(doc, size, ink) } else { coloured(doc, size, ink) }.into()
}

/// An icon of `size` px tinted `color`.
pub fn icon(name: &str, size: f32, color: Color) -> Vector {
    Vector::one(handle(name, "none"), Some(color), size)
}

/// Drawings of one's own, laid over each other from the bottom up, each a whole SVG document in
/// `currentColor` and the colour that stands for.
pub fn drawn(layers: Vec<(String, Color)>, size: f32) -> Vector {
    Vector { layers: layers.into_iter().map(|(doc, ink)| (svg::Handle::from_memory(doc.into_bytes()), Some(ink))).collect(), whole: None, size }
}

/// Like `icon`, but filled inside too (a starred star).
pub fn icon_filled(name: &str, size: f32, color: Color) -> Vector {
    Vector::one(handle(name, "currentColor"), Some(color), size)
}

/// An icon that turns while `turning` (what is running right now).
pub fn spinner<'a, M: 'a>(name: &str, size: f32, color: Color, turning: bool) -> Element<'a, M> {
    crate::anim::spin(handle(name, "none"), size, color, turning)
}

fn handle(name: &str, fill: &str) -> svg::Handle {
    let doc = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="{fill}" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        body(name)
    );
    svg::Handle::from_memory(doc.into_bytes())
}

// --------------------------------------------------------------- sharp pictures

/// The device pixels a box covers at scale `k`: its corner on a whole pixel and a whole number of
/// pixels each way, at least one. (x, y, width, height)
pub(crate) fn device_box(b: Rectangle, k: f32) -> (f32, f32, f32, f32) {
    ((b.x * k).round(), (b.y * k).round(), (b.width * k).round().max(1.0), (b.height * k).round().max(1.0))
}

/// How far under a whole pixel a picture's size is kept. iced rounds the size it rasterizes up,
/// so a size that came out as 16.000002 would be drawn 17 pixels wide.
const HAIR: f32 = 0.25;

/// Where a picture of `natural` size is drawn in `b` at scale `k`: as large as fits, in the
/// middle, on whole device pixels. `None` when either is empty.
pub(crate) fn fitted(b: Rectangle, natural: Size, k: f32) -> Option<Rectangle> {
    if !(natural.width > 0.0 && natural.height > 0.0 && b.width > 0.0 && b.height > 0.0 && k > 0.0) {
        return None;
    }
    let (x, y, bw, bh) = device_box(b, k);
    // The side that fills the box is the box's own; the other is rounded up, as the rasterizer
    // rounds it, so the picture it makes and the room it gets are the same pixels.
    let (w, h) = if natural.width * bh >= natural.height * bw {
        (bw, (bw * natural.height / natural.width).ceil().clamp(1.0, bh))
    } else {
        ((bh * natural.width / natural.height).ceil().clamp(1.0, bw), bh)
    };
    let (x, y) = (x + ((bw - w) / 2.0).floor(), y + ((bh - h) / 2.0).floor());
    Some(Rectangle { x: x / k, y: y / k, width: (w - HAIR) / k, height: (h - HAIR) / k })
}

/// `handle` drawn in one colour, or in its own. iced takes red, green and blue from the colour
/// and leaves out how strong it is: an icon at 60 % came out as strong as one at 100 %.
pub(crate) fn tinted(handle: &svg::Handle, tint: Option<Color>) -> svg::Svg {
    let mut picture = svg::Svg::new(handle.clone());
    picture.color = tint.map(|c| Color { a: 1.0, ..c });
    picture.opacity = tint.map_or(1.0, |c| c.a);
    picture
}

/// A vector picture, as sharp as the screen allows at any scale.
///
/// iced's own `svg` widget rasterizes a picture at its size rounded up and then picks single
/// pixels out of that wherever its room is another size: a 14 px icon on a 125 % screen, a logo
/// that is not square. Strokes come out uneven. This draws on whole device pixels in a room of
/// exactly the size that is rasterized, so no pixel is picked or doubled.
///
/// A picture with colours of its own is drawn colour by colour (`layers`), each as a tinted
/// picture: iced blends an untinted one as if its colours were not already multiplied by their
/// opacity, which darkens every soft edge until the picture looks cut out with scissors. One
/// that cannot be taken apart (a gradient, a mask) is rasterized here for the same reason
/// (`painted`) and drawn as an image.
pub struct Vector {
    /// Bottom first; `None` keeps the picture's own colours.
    layers: Vec<(svg::Handle, Option<Color>)>,
    /// The picture to rasterize here, in place of `layers`.
    whole: Option<&'static [u8]>,
    size: f32,
}

impl Vector {
    fn one(handle: svg::Handle, tint: Option<Color>, size: f32) -> Self {
        Self { layers: vec![(handle, tint)], whole: None, size }
    }
}

impl<M, T> Widget<M, T, iced::Renderer> for Vector {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn draw(&self, _: &Tree, renderer: &mut iced::Renderer, _: &T, _: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, viewport: &Rectangle) {
        self.paint(renderer, layout.bounds(), viewport);
    }
}

impl Vector {
    /// Draws it in `b`, for a widget that draws its icons itself.
    pub fn paint(&self, renderer: &mut iced::Renderer, b: Rectangle, viewport: &Rectangle) {
        if !b.intersects(viewport) {
            return;
        }
        let k = crate::bot::scale();
        if let Some(doc) = self.whole {
            let (x, y, px, _) = device_box(b, k);
            if let Some(handle) = painted(doc, px as u32) {
                stamp(renderer, handle, (x, y, px), k, viewport);
            }
            return;
        }
        for (handle, tint) in &self.layers {
            let natural = renderer.measure_svg(handle);
            let Some(room) = fitted(b, Size::new(natural.width as f32, natural.height as f32), k) else { continue };
            renderer.draw_svg(tinted(handle, *tint), room, room.expand(1.0));
        }
    }
}

impl<'a, M: 'a, T: 'a> From<Vector> for Element<'a, M, T, iced::Renderer> {
    fn from(v: Vector) -> Self {
        Element::new(v)
    }
}

/// A picture in one colour, `ink`.
pub fn mono(doc: &'static [u8], size: f32, ink: Color) -> Vector {
    Vector::one(svg::Handle::from_memory(doc), Some(ink), size)
}

/// A picture in its own colours; what it draws in `currentColor` takes `ink`. A flat picture is
/// drawn colour by colour, any other as it is.
pub fn coloured(doc: &'static [u8], size: f32, ink: Color) -> Vector {
    type Split = Option<std::sync::Arc<[(svg::Handle, Paint)]>>;
    static SPLIT: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<usize, Split>>> = std::sync::OnceLock::new();
    // Bundled pictures: where one lies in memory tells it from the others.
    let key = doc.as_ptr() as usize;
    let split = |doc: &'static [u8]| -> Split {
        let parts = layers(std::str::from_utf8(doc).ok()?)?;
        Some(parts.into_iter().map(|(part, paint)| (svg::Handle::from_memory(part.into_bytes()), paint)).collect())
    };
    let known = match SPLIT.get_or_init(Default::default).lock() {
        Ok(mut cache) => cache.entry(key).or_insert_with(|| split(doc)).clone(),
        Err(_) => split(doc),
    };
    match known {
        Some(parts) => Vector {
            layers: parts
                .iter()
                .map(|(handle, paint)| {
                    let tint = match paint {
                        Paint::Ink => ink,
                        Paint::Solid([r, g, b]) => Color::from_rgb8(*r, *g, *b),
                    };
                    (handle.clone(), Some(tint))
                })
                .collect(),
            whole: None,
            size,
        },
        None => Vector { layers: Vec::new(), whole: Some(doc), size },
    }
}

/// A picture that is not flat at `px` device pixels square.
fn painted(doc: &'static [u8], px: u32) -> Option<image::Handle> {
    type Sized = std::collections::HashMap<(usize, u32), Option<image::Handle>>;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Sized>> = std::sync::OnceLock::new();
    // Bundled pictures: where one lies in memory tells it from the others.
    let key = (doc.as_ptr() as usize, px);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(known) = cache.lock().ok()?.get(&key) {
        return known.clone();
    }
    let made = raster(doc, px).map(|rgba| image::Handle::from_rgba(px, px, rgba));
    let mut cache = cache.lock().ok()?;
    if cache.len() > 256 {
        cache.clear();
    }
    cache.insert(key, made.clone());
    made
}

/// The pixels of a vector picture at `px` square, the picture as large as fits and in the
/// middle: four bytes each, the colours not multiplied by their opacity (what an image holds).
pub(crate) fn raster(doc: &[u8], px: u32) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(doc, &usvg::Options::default()).ok()?;
    let (wide, high, side) = (tree.size().width(), tree.size().height(), px as f32);
    let mut pixels = tiny_skia::Pixmap::new(px, px)?;
    let scale = (side / wide).min(side / high);
    let place = tiny_skia::Transform::from_scale(scale, scale).post_translate((side - wide * scale) / 2.0, (side - high * scale) / 2.0);
    resvg::render(&tree, place, &mut pixels.as_mut());
    let mut rgba = pixels.take();
    rgba.as_chunks_mut::<4>().0.iter_mut().for_each(straight);
    Some(rgba)
}

/// Gives a pixel its own colour back: the rasterizer keeps colours multiplied by their opacity.
pub(crate) fn straight(pixel: &mut [u8; 4]) {
    let opacity = u32::from(pixel[3]);
    if opacity > 0 && opacity < 255 {
        for colour in &mut pixel[..3] {
            *colour = ((u32::from(*colour) * 255 + opacity / 2) / opacity).min(255) as u8;
        }
    }
}

/// Draws a picture made for `px` device pixels square on exactly those, from (x, y) on.
fn stamp(renderer: &mut iced::Renderer, handle: image::Handle, (x, y, px): (f32, f32, f32), k: f32, viewport: &Rectangle) {
    let mut picture = image::Image::new(handle);
    picture.filter_method = image::FilterMethod::Nearest;
    picture.snap = true;
    image::Renderer::draw_image(renderer, picture, Rectangle { x: x / k, y: y / k, width: px / k, height: px / k }, *viewport);
}

/// What a shape is painted with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Paint {
    /// `currentColor`: the colour of the text around it.
    Ink,
    Solid([u8; 3]),
}

impl Paint {
    fn of(named: &str) -> Option<Self> {
        let hex = |s: &str| u8::from_str_radix(s, 16).ok();
        match named {
            "currentColor" => Some(Self::Ink),
            "black" => Some(Self::Solid([0, 0, 0])),
            "white" => Some(Self::Solid([255, 255, 255])),
            "gold" => Some(Self::Solid([255, 215, 0])),
            s if s.len() == 7 && s.starts_with('#') => Some(Self::Solid([hex(&s[1..3])?, hex(&s[3..5])?, hex(&s[5..7])?])),
            s if s.len() == 4 && s.starts_with('#') => {
                let twice = |i: usize| hex(&s[i..=i]).map(|v| v * 17);
                Some(Self::Solid([twice(1)?, twice(2)?, twice(3)?]))
            }
            _ => None,
        }
    }
}

/// The value of attribute `name` in the tag `tag`.
fn attribute<'d>(tag: &'d str, name: &str) -> Option<&'d str> {
    let lead = format!(" {name}=\"");
    let from = tag.find(&lead)? + lead.len();
    Some(&tag[from..from + tag[from..].find('"')?])
}

/// A flat picture as one picture per run of shapes in one colour, bottom first: its root with
/// only those shapes in it. `None` for anything else (gradients, groups, see-through parts, a
/// shape filled in one colour and outlined in another, a colour name not known here), which is
/// then drawn whole.
fn layers(doc: &str) -> Option<Vec<(String, Paint)>> {
    const SHAPES: [&str; 7] = ["path", "circle", "ellipse", "rect", "polygon", "polyline", "line"];
    if ["url(", "opacity", "<style", "<!"].iter().any(|not_flat| doc.contains(not_flat)) {
        return None;
    }
    let start = doc.find("<svg")?;
    let root = &doc[start..start + doc[start..].find('>')? + 1];
    let inherited = |name: &str| attribute(root, name);
    let mut rest = &doc[start + root.len()..];
    let mut out: Vec<(String, Paint)> = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with("</svg") {
            break;
        }
        let end = rest.find('>')? + 1;
        let tag = &rest[..end];
        let name = tag[1..].split(|c: char| c.is_whitespace() || c == '>' || c == '/').next()?;
        // The whole element: a tag that closes itself, or a tag, what it holds and its end tag.
        let whole = if tag.ends_with("/>") {
            end
        } else {
            let close = format!("</{name}>");
            rest.find(&close)? + close.len()
        };
        let (element, after) = rest.split_at(whole);
        rest = after;
        if name == "title" || name == "desc" {
            continue;
        }
        if !SHAPES.contains(&name) {
            return None;
        }
        let paint = |own: Option<&str>, name: &str, default: &'static str| own.or_else(|| inherited(name)).unwrap_or(default).to_owned();
        let fill = paint(attribute(tag, "fill"), "fill", "black");
        let stroke = paint(attribute(tag, "stroke"), "stroke", "none");
        let colour = match (fill.as_str(), stroke.as_str()) {
            ("none", "none") => continue,
            (fill, "none") => Paint::of(fill)?,
            ("none", stroke) => Paint::of(stroke)?,
            (fill, stroke) if fill == stroke => Paint::of(fill)?,
            _ => return None,
        };
        match out.last_mut() {
            Some((part, last)) if *last == colour => part.push_str(element),
            _ => out.push((format!("{root}{element}"), colour)),
        }
    }
    for (part, _) in &mut out {
        part.push_str("</svg>");
    }
    (!out.is_empty()).then_some(out)
}

/// A stored picture, shrunk on the CPU to the device pixels it covers (as the bots are) and
/// drawn on them, so the GPU has nothing to filter.
struct Bitmap {
    bytes: &'static [u8],
    size: f32,
}

impl Bitmap {
    /// The picture at `px` device pixels square.
    fn at(&self, px: u32) -> Option<image::Handle> {
        type Sized = std::collections::HashMap<(usize, u32), image::Handle>;
        static CACHE: std::sync::OnceLock<std::sync::Mutex<Sized>> = std::sync::OnceLock::new();
        let key = (self.bytes.as_ptr() as usize, px);
        let cache = CACHE.get_or_init(Default::default);
        if let Some(known) = cache.lock().ok()?.get(&key) {
            return Some(known.clone());
        }
        let stored = ::image::load_from_memory(self.bytes).ok()?.into_rgba8();
        let sized = if px < stored.width() { crate::bot::shrink(stored, px) } else { stored };
        let handle = image::Handle::from_rgba(sized.width(), sized.height(), sized.into_raw());
        let mut cache = cache.lock().ok()?;
        if cache.len() > 64 {
            cache.clear();
        }
        cache.insert(key, handle.clone());
        Some(handle)
    }
}

impl<M, T> Widget<M, T, iced::Renderer> for Bitmap {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn draw(&self, _: &Tree, renderer: &mut iced::Renderer, _: &T, _: &renderer::Style, layout: Layout<'_>, _: mouse::Cursor, viewport: &Rectangle) {
        let b = layout.bounds();
        if !b.intersects(viewport) {
            return;
        }
        let k = crate::bot::scale();
        let (x, y, px, _) = device_box(b, k);
        if let Some(handle) = self.at(px as u32) {
            stamp(renderer, handle, (x, y, px), k, viewport);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_of_lucide_can_be_drawn_and_found() {
        assert!(LUCIDE.len() > 1600 && LUCIDE.is_sorted_by_key(|(name, _)| *name));
        for (name, _) in LUCIDE.iter() {
            assert!(known(name), "{name}");
        }
        // Each is one line of whole elements.
        let odd: Vec<_> = LUCIDE.iter().filter(|(_, body)| !body.starts_with('<') || !body.ends_with("/>") || body.matches('<').count() != body.matches("/>").count()).collect();
        assert!(odd.is_empty(), "{odd:?}");
        assert_eq!(named("").len(), 24);
        assert!(named("").into_iter().chain(["home", "filter", "git-commit", "trash", "github", "snap-shot"]).all(known));
        assert!(named("Git  Branch").contains(&"git-branch-plus") && named("a").len() == 60 && named("no such thing").is_empty());
    }

    #[test]
    fn an_icon_is_as_strong_as_its_colour() {
        let handle = handle("star", "none");
        let faint = tinted(&handle, Some(Color { a: 0.4, ..Color::WHITE }));
        assert_eq!((faint.opacity, faint.color), (0.4, Some(Color::WHITE)));
        let own = tinted(&handle, None);
        assert_eq!((own.opacity, own.color), (1.0, None), "a picture in its own colours is as it is");
    }

    /// The pixels iced rasterizes a picture drawn in `room` at: its size times the scale, rounded up.
    fn rasterized(room: Rectangle, k: f32) -> (f32, f32) {
        ((room.width * k).ceil(), (room.height * k).ceil())
    }

    /// The pixels the picture is then shown on: iced rounds each corner to a whole pixel.
    fn shown(room: Rectangle, k: f32) -> (f32, f32) {
        (((room.x + room.width) * k).round() - (room.x * k).round(), ((room.y + room.height) * k).round() - (room.y * k).round())
    }

    #[test]
    fn a_picture_is_rasterized_at_the_pixels_it_is_shown_on() {
        for k in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            for tenths in 80..=480 {
                let size = tenths as f32 / 10.0;
                for at in [0.0, 0.3, 7.5, 123.45, 911.9] {
                    let b = Rectangle { x: at, y: at * 0.7 + 0.2, width: size, height: size };
                    for natural in [Size::new(24.0, 24.0), Size::new(256.0, 257.0), Size::new(32.0, 40.0), Size::new(40.0, 32.0)] {
                        let room = fitted(b, natural, k).unwrap();
                        assert_eq!(rasterized(room, k), shown(room, k), "{size} px at {at}, scale {k}, {natural:?}");
                        // On whole pixels, inside the box's own.
                        let (x, y, bw, bh) = device_box(b, k);
                        let (left, top) = (room.x * k, room.y * k);
                        assert!((left - left.round()).abs() < 1e-3 && (top - top.round()).abs() < 1e-3);
                        assert!(left.round() >= x && top.round() >= y);
                        let (w, h) = shown(room, k);
                        assert!(left.round() + w <= x + bw && top.round() + h <= y + bh);
                    }
                }
            }
        }
    }

    #[test]
    fn a_picture_keeps_its_shape_and_the_middle() {
        // Square in a square: all of it.
        let b = Rectangle { x: 10.0, y: 20.0, width: 16.0, height: 16.0 };
        assert_eq!(shown(fitted(b, Size::new(24.0, 24.0), 1.0).unwrap(), 1.0), (16.0, 16.0));
        // 32 × 40 in 16 px: 13 wide (12.8 rounded up), all 16 tall, one pixel in from the left.
        let room = fitted(b, Size::new(32.0, 40.0), 1.0).unwrap();
        assert_eq!(shown(room, 1.0), (13.0, 16.0));
        assert_eq!((room.x, room.y), (11.0, 20.0));
        // A 14 px icon on a 125 % screen covers 18 pixels, not 17.5.
        let b = Rectangle { x: 10.0, y: 20.0, width: 14.0, height: 14.0 };
        assert_eq!(shown(fitted(b, Size::new(24.0, 24.0), 1.25).unwrap(), 1.25), (18.0, 18.0));
        assert!(fitted(Rectangle { width: 0.0, ..b }, Size::new(24.0, 24.0), 1.0).is_none());
        assert!(fitted(b, Size::new(0.0, 24.0), 1.0).is_none());
    }

    fn doc(bytes: &'static [u8]) -> &'static str {
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn flat_logos_split_into_their_colours() {
        let paints = |bytes: &'static [u8]| layers(doc(bytes)).map(|l| l.into_iter().map(|(_, p)| p).collect::<Vec<_>>());
        assert_eq!(paints(include_bytes!("../assets/providers/claude.svg")), Some(vec![Paint::Solid([0xd9, 0x77, 0x57])]));
        assert_eq!(paints(include_bytes!("../assets/providers/opencode-dark.svg")), Some(vec![Paint::Solid([0x4b, 0x46, 0x46]), Paint::Solid([0xf1, 0xec, 0xec])]));
        // The star and its outline are one green; the eyes and the smile, an outline alone, one dark.
        assert_eq!(paints(include_bytes!("../assets/logo.svg")), Some(vec![Paint::Solid([0x0f, 0x8a, 0x64]), Paint::Solid([0x08, 0x27, 0x1d])]));
        assert_eq!(paints(include_bytes!("../assets/models/kimi-color.svg")).map(|p| p.contains(&Paint::Ink)), Some(true));
        assert_eq!(paints(include_bytes!("../assets/models/mistral-color.svg")).map(|p| p.len()), Some(5));
        // Shapes without a colour of their own take the root's.
        assert_eq!(paints(include_bytes!("../assets/models/grok.svg")), Some(vec![Paint::Ink]));
        for flat in [
            include_bytes!("../assets/models/cohere-color.svg").as_slice(),
            include_bytes!("../assets/models/deepseek-color.svg"),
            include_bytes!("../assets/models/hunyuan-color.svg"),
            include_bytes!("../assets/models/nvidia-color.svg"),
            include_bytes!("../assets/models/perplexity-color.svg"),
            include_bytes!("../assets/models/qwen-color.svg"),
            include_bytes!("../assets/models/zhipu-color.svg"),
            include_bytes!("../assets/providers/opencode-light.svg"),
            include_bytes!("../assets/logo-light.svg"),
        ] {
            assert!(layers(std::str::from_utf8(flat).unwrap()).is_some(), "{}", &std::str::from_utf8(flat).unwrap()[..80]);
        }
    }

    #[test]
    fn a_layer_is_the_root_with_its_own_shapes() {
        let parts = layers(doc(include_bytes!("../assets/providers/opencode-dark.svg"))).unwrap();
        assert_eq!(parts[0].0, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 40"><path fill="#4B4646" d="M24 32H8V16H24V32Z"/></svg>"##);
        assert!(parts[1].0.starts_with(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 40"><path fill="#F1ECEC""##) && parts[1].0.ends_with("</svg>"));
        // Lobe's files close each path with an end tag and carry a title: both are understood.
        let parts = layers(doc(include_bytes!("../assets/models/cohere-color.svg"))).unwrap();
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|(part, _)| part.matches("<path").count() == 1 && !part.contains("<title")));
    }

    #[test]
    fn pictures_that_are_not_flat_are_left_whole() {
        for whole in [
            include_bytes!("../assets/models/gemini-color.svg").as_slice(),
            include_bytes!("../assets/models/gemma-color.svg"),
            include_bytes!("../assets/models/meta-color.svg"),
            include_bytes!("../assets/models/minimax-color.svg"),
        ] {
            assert!(layers(std::str::from_utf8(whole).unwrap()).is_none());
        }
        assert!(layers(r##"<svg viewBox="0 0 4 4"><g><path fill="#fff" d="M0 0h4v4z"/></g></svg>"##).is_none(), "a group");
        assert!(layers(r##"<svg viewBox="0 0 4 4"><path fill="#fff" stroke="#000" d="M0 0h4v4z"/></svg>"##).is_none(), "two colours on one shape");
        assert!(layers(r##"<svg viewBox="0 0 4 4"><path fill="rebeccapurple" d="M0 0h4v4z"/></svg>"##).is_none(), "a name not known here");
        assert!(layers(r##"<svg viewBox="0 0 4 4"><path fill="#fff" fill-opacity=".5" d="M0 0h4v4z"/></svg>"##).is_none(), "see-through");
        assert!(layers(r##"<svg viewBox="0 0 4 4"></svg>"##).is_none(), "nothing to draw");
    }

    #[test]
    fn pictures_that_are_not_flat_are_painted_at_the_size_asked() {
        for whole in [
            include_bytes!("../assets/models/gemini-color.svg").as_slice(),
            include_bytes!("../assets/models/gemma-color.svg"),
            include_bytes!("../assets/models/meta-color.svg"),
            include_bytes!("../assets/models/minimax-color.svg"),
        ] {
            for px in [14, 16, 20, 35] {
                let rgba = raster(whole, px).unwrap();
                assert_eq!(rgba.len(), (px * px * 4) as usize);
                // A logo of thin lines has no pixel to itself at the small sizes.
                let drawn = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count() as u32;
                assert!(drawn > px * px / 4 && drawn < px * px, "{drawn} of {} pixels", px * px);
            }
        }
        assert!(raster(b"not a picture", 16).is_none());
        assert!(raster(include_bytes!("../assets/models/gemini-color.svg"), 0).is_none());
    }

    #[test]
    fn a_soft_edge_keeps_the_colour_of_its_shape() {
        // Half of a red pixel, as the rasterizer keeps it and as an image holds it.
        let mut edge = [64, 0, 0, 128];
        straight(&mut edge);
        assert_eq!(edge, [128, 0, 0, 128]);
        for same in [[10, 20, 30, 255], [0, 0, 0, 0]] {
            let mut pixel = same;
            straight(&mut pixel);
            assert_eq!(pixel, same);
        }
        // A red square, half of its left column covered: the column is as red as the rest.
        let doc = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4" viewBox="0 0 4 4"><path fill="#ff0000" d="M0.5 0h3.5v4h-3.5z"/></svg>"##;
        let rgba = raster(doc, 4).unwrap();
        assert_eq!(rgba[..4], [255, 0, 0, 128]);
        assert_eq!(rgba[4..8], [255, 0, 0, 255]);
    }

    #[test]
    fn colours_are_read_in_every_spelling_used() {
        assert_eq!(Paint::of("#0f8a64"), Some(Paint::Solid([0x0f, 0x8a, 0x64])));
        assert_eq!(Paint::of("#FA0"), Some(Paint::Solid([0xff, 0xaa, 0x00])));
        assert_eq!(Paint::of("gold"), Some(Paint::Solid([255, 215, 0])));
        assert_eq!(Paint::of("currentColor"), Some(Paint::Ink));
        assert_eq!(Paint::of("#12345"), None);
        assert_eq!(Paint::of("#ggg"), None);
    }

    #[test]
    fn the_stored_logo_comes_out_at_the_size_asked() {
        let logo = Bitmap { bytes: include_bytes!("../assets/providers/antigravity.png"), size: 16.0 };
        assert!(logo.at(20).is_some());
        assert!(logo.at(20).is_some(), "and again, from the cache");
    }
}
