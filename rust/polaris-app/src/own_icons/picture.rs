//! A picture from a file as a project's sign (`ProjectFaviconPickerDialog.tsx`). The file stays
//! where it is. It is read in the background, once until the next start; as long as nothing was
//! read, or when the file is gone, the project has its star.

use super::IconMsg;
use crate::app::{App, Msg};
use crate::file_picture::Picture;
use crate::view::El;
use iced::Task;
use iced::widget::image::Handle;
use ::image::{RgbaImage, imageops};
use polaris_core::model::Project;
use polaris_core::platform::{Pick, pick};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// What can be picked.
const ENDINGS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "ico", "svg"];
/// No larger file is read.
const MOST: u64 = 20 << 20;
/// About as many pixels as are kept along a side: more than the largest sign takes on any screen.
const KEPT: f32 = 256.0;

struct Sign {
    /// Its colours multiplied by their opacity, so that a clear edge does not darken the copies.
    /// `None`: there is no picture in the file.
    pixels: Option<RgbaImage>,
    /// By their longer side in the screen's own pixels.
    copies: HashMap<u32, Handle>,
}

static READ: LazyLock<Mutex<HashMap<PathBuf, Sign>>> = LazyLock::new(Mutex::default);

fn read(path: &Path) -> Option<RgbaImage> {
    let about = std::fs::metadata(path).ok()?;
    if !about.is_file() || about.len() > MOST {
        return None;
    }
    let Handle::Rgba { width, height, pixels, .. } = Picture::of(path, &std::fs::read(path).ok()?)?.at(KEPT) else { return None };
    let mut pixels = RgbaImage::from_raw(width, height, pixels.to_vec())?;
    for p in pixels.pixels_mut() {
        let there = u32::from(p.0[3]);
        p.0[..3].iter_mut().for_each(|c| *c = ((u32::from(*c) * there + 127) / 255) as u8);
    }
    Some(pixels)
}

impl Sign {
    fn at(&mut self, px: u32) -> Option<Handle> {
        let pixels = self.pixels.as_ref()?;
        let copy = self.copies.entry(px).or_insert_with(|| {
            let (width, height) = pixels.dimensions();
            let side = |of: u32| ((of as f32 * px as f32 / width.max(height) as f32).round() as u32).max(1);
            let mut copy = imageops::resize(pixels, side(width), side(height), imageops::FilterType::CatmullRom);
            copy.pixels_mut().for_each(|p| crate::icons::straight(&mut p.0));
            Handle::from_rgba(copy.width(), copy.height(), copy.into_raw())
        });
        Some(copy.clone())
    }
}

/// Whether there is a picture in a file. `None`: it was not read yet.
pub(super) fn is_there(path: &Path) -> Option<bool> {
    READ.lock().ok()?.get(path).map(|sign| sign.pixels.is_some())
}

pub(super) fn drawn<'a>(path: &Path, size: f32, opacity: f32) -> Option<El<'a>> {
    let px = (size * crate::bot::scale()).round().max(1.0) as u32;
    let copy = READ.lock().ok()?.get_mut(path)?.at(px)?;
    Some(iced::widget::image(copy).width(size).height(size).border_radius(size * 0.2).opacity(opacity).into())
}

/// Where a project's picture is.
pub(super) fn place(p: &Project) -> Option<PathBuf> {
    p.picture.as_ref().map(|at| p.path.join(at))
}

/// How a project keeps it: from its own folder on when the picture lies in there, so that both
/// can move together. `None`: the name cannot be written down.
pub(super) fn kept(project: &Path, picture: &Path) -> Option<String> {
    match picture.strip_prefix(project) {
        Ok(inside) => inside.to_str().map(|at| if cfg!(windows) { at.replace('\\', "/") } else { at.to_owned() }),
        Err(_) => picture.to_str().map(str::to_owned),
    }
}

/// A project's own picture, `size` px large. `None`: it has none, or none that can be shown.
pub fn of<'a>(p: &Project, size: f32, opacity: f32) -> Option<El<'a>> {
    drawn(&place(p)?, size, opacity)
}

pub(super) fn read_all(paths: Vec<PathBuf>) -> Task<Msg> {
    if paths.is_empty() {
        return Task::none();
    }
    let work = move || {
        for path in paths {
            let sign = Sign { pixels: read(&path), copies: HashMap::new() };
            if let Ok(mut all) = READ.lock() {
                all.insert(path, sign);
            }
        }
    };
    Task::perform(async move { drop(tokio::task::spawn_blocking(work).await) }, |()| Msg::Icon(IconMsg::Read))
}

/// Asks for a file.
pub(super) fn ask() -> Task<Msg> {
    let picked = async { pick(Pick::File, "Choose a picture", &ENDINGS).await.into_iter().next() };
    Task::perform(picked, |path| Msg::Icon(IconMsg::Picked(path)))
}

impl App {
    /// Reads the projects' own pictures.
    pub(crate) fn read_pictures(&self) -> Task<Msg> {
        read_all(self.store.state.projects.iter().filter_map(place).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_keeps_shape_and_colour() {
        // Twice as wide as high; the left half is red, the right one clear.
        let pixels = RgbaImage::from_fn(200, 100, |x, _| ::image::Rgba(if x < 100 { [255, 0, 0, 255] } else { [0; 4] }));
        let mut sign = Sign { pixels: Some(pixels), copies: HashMap::new() };
        let Some(Handle::Rgba { width, height, pixels, .. }) = sign.at(16) else { panic!("no copy") };
        assert_eq!((width, height), (16, 8));
        assert_eq!(pixels[..4], [255, 0, 0, 255]);
        assert_eq!(pixels[15 * 4 + 3], 0);
        // Where red runs into nothing it gets thinner, not darker.
        assert!(pixels.chunks(4).filter(|p| p[3] > 8).all(|p| p[0] > 240), "{pixels:?}");
        assert_eq!(sign.copies.len(), 1);
        sign.at(16);
        assert_eq!(sign.copies.len(), 1);
    }

    #[test]
    fn a_picture_in_the_project_is_kept_from_there_on() {
        let project = Path::new("/home/ann/harbor");
        assert_eq!(kept(project, &project.join("art").join("mark.svg")).unwrap(), "art/mark.svg");
        assert_eq!(kept(project, Path::new("/home/ann/marks/mark.svg")).unwrap(), "/home/ann/marks/mark.svg");
    }
}
