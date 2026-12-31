//! Your own picture or video behind the window (`polaris/background`): where it is kept, how much
//! of it may show so that words stay readable, and its rows under Settings → Appearance.

use crate::app::*;
use crate::looks::{LookMsg, dialog, home_path};
use crate::settings_view::{card, setting_row, small_button, sw};
use crate::theme::{Tokens, contrast, mix_pub};
use crate::uifont::text;
use crate::view::*;
use anyhow::{Context, Result, bail, ensure};
use iced::widget::{Stack, container, image, row, slider, space, stack};
use iced::{Color, ContentFit, Length, Task};
use polaris_core::film::{Film, Sparing};
use polaris_core::store;
use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

const DIM: std::ops::RangeInclusive<u32> = 30..=90;
const BLUR_MAX: u32 = 24;
const PICKED: [&str; 9] = ["png", "jpg", "jpeg", "webp", "gif", "mp4", "m4v", "webm", "mov"];

/// What there is to show.
#[derive(Debug)]
pub struct Shown {
    /// The picture, or the first one of the video.
    still: image::Handle,
    film: Option<Arc<Film>>,
    /// Its colors on a coarse grid.
    cells: Vec<Color>,
}

#[derive(Default)]
pub struct Backdrop {
    shown: Option<Arc<Shown>>,
    sparing: Sparing,
    /// The least Dim, and the colors it was worked out for.
    floor: Cell<Option<([Color; 3], u32)>>,
}

fn ending(file: &Path) -> String {
    file.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase()
}

fn is_film(file: &Path) -> bool {
    matches!(ending(file).as_str(), "mp4" | "m4v" | "webm" | "mov")
}

/// Whether it can be behind the window, by its name and size (`checkBackgroundFile`).
fn check(file: &Path, bytes: u64) -> Result<()> {
    if !PICKED.contains(&ending(file).as_str()) {
        bail!("Pick a PNG, JPEG, WebP or GIF image, or an MP4, WebM or MOV video.");
    }
    ensure!(bytes > 0, "That file is empty.");
    let (what, most) = if is_film(file) { ("video", 200) } else { ("image", 25) };
    ensure!(bytes <= most << 20, "That {what} is {} MB; the limit is {most} MB.", bytes.div_ceil(1 << 20));
    Ok(())
}

/// Copies it into Polaris's folder. A video that cannot be played is not taken.
fn keep(from: &Path) -> Result<String> {
    check(from, std::fs::metadata(from)?.len())?;
    if is_film(from) {
        drop(Film::open(from, 0)?);
    }
    let home = store::home_dir();
    store::private_dir(&home)?;
    // Never the name of the one that shows, which may be open.
    let name = (polaris_core::model::now_secs()..).map(|n| format!("background-{n}.{}", ending(from))).find(|name| !home.join(name).exists()).unwrap_or_default();
    store::copy_private(from, &home.join(&name))?;
    Ok(name)
}

/// Decodes, shrinks and blurs it.
fn prepare(file: &Path, blur: u32) -> Result<Shown> {
    let (pixels, film) = if is_film(file) {
        let film = Film::open(file, blur)?;
        let first = ::image::RgbaImage::from_raw(film.width, film.height, film.still()).context("That video could not be read.")?;
        (first, Some(Arc::new(film)))
    } else {
        let read = || ::image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.decode().ok();
        let picture = read().context("That picture could not be read.")?;
        let width = if blur > 0 { 960 } else { 1920 };
        let picture = if picture.width() > width { picture.resize(width, u32::MAX, ::image::imageops::FilterType::Triangle) } else { picture };
        let pixels = picture.to_rgba8();
        (if blur > 0 { ::image::imageops::fast_blur(&pixels, blur as f32 * 0.6) } else { pixels }, None)
    };
    let cells = ::image::imageops::thumbnail(&pixels, 32, 32).pixels().filter(|p| p.0[3] >= 8).map(|p| Color::from_rgb8(p.0[0], p.0[1], p.0[2])).collect();
    let (width, height) = pixels.dimensions();
    Ok(Shown { still: image::Handle::from_rgba(width, height, pixels.into_raw()), film, cells })
}

/// The least Dim, in steps of 5, at which words can be read all over it: 4.5 to 1 for the text's,
/// 3 to 1 for muted ones (`contrastFloorPercent`). Never more than can be picked, or nothing of it
/// would be left in a theme whose words are faint on the bare page.
fn floor(cells: &[Color], [page, words, muted]: [Color; 3]) -> u32 {
    let reads = |dim: u32| {
        cells.iter().all(|cell| {
            let under = mix_pub(*cell, page, dim as f32 / 100.0);
            contrast(words, under) >= 4.5 && contrast(muted, under) >= 3.0
        })
    };
    (0..*DIM.end()).step_by(5).find(|dim| reads(*dim)).unwrap_or(*DIM.end())
}

/// Does what takes a while beside the window's thread.
fn beside<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static, then: fn(Result<T, String>) -> LookMsg) -> Task<Msg> {
    let work = async move { tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| Err(e.into())).map_err(|e| format!("{e:#}")) };
    Task::perform(work, move |done| Msg::Look(then(done)))
}

fn spare() -> Task<Msg> {
    beside(|| Ok(Sparing::now()), |now| LookMsg::Spared(now.unwrap_or_default()))
}

impl App {
    /// What to draw behind the window, when something should show. Transparent mode shows the
    /// desktop there instead.
    pub fn backdrop(&self) -> Option<&Shown> {
        let st = self.settings();
        self.looks.backdrop.shown.as_deref().filter(|_| st.background_enabled && !st.calm && !st.transparent)
    }

    pub fn load_backdrop(&self) -> Task<Msg> {
        let st = self.settings();
        let Some(file) = st.background.as_ref().filter(|_| st.background_enabled).map(|name| home_path(name)) else { return Task::none() };
        let blur = st.background_blur;
        beside(move || prepare(&file, blur).map(Arc::new), LookMsg::Ready)
    }

    /// Every few seconds: whether a video should hold still by now.
    pub(crate) fn backdrop_tick(&self) -> Task<Msg> {
        if self.ticks % 6 == 0 && self.backdrop().is_some_and(|shown| shown.film.is_some()) { spare() } else { Task::none() }
    }

    fn film_rests(&self) -> Option<&'static str> {
        self.backdrop()?.film.as_ref()?;
        self.looks.backdrop.sparing.rests(self.focused)
    }

    /// How much of the page's color is over it at least, in percent.
    fn dim_floor(&self, t: Tokens) -> u32 {
        let backdrop = &self.looks.backdrop;
        let Some(shown) = &backdrop.shown else { return 0 };
        let colors = [t.background, t.foreground, t.muted_foreground];
        match backdrop.floor.get() {
            Some((of, floor)) if of == colors => floor,
            _ => {
                let floor = floor(&shown.cells, colors);
                backdrop.floor.set(Some((colors, floor)));
                floor
            }
        }
    }

    /// The page over it, with the page's color between them.
    pub(crate) fn over_backdrop<'a>(&self, t: Tokens, shown: &Shown, page: El<'a>) -> Stack<'a, Msg> {
        let radius = crate::cover::WINDOW_RADIUS;
        let still = image(shown.still.clone()).width(Length::Fill).height(Length::Fill).content_fit(ContentFit::Cover).border_radius(radius);
        let film = shown.film.as_ref().map(|film| crate::film::screen(film.clone(), self.film_rests().is_none(), radius));
        let veil = Color { a: self.settings().background_dim.max(self.dim_floor(t)) as f32 / 100.0, ..t.background };
        let scrim = container(space()).width(Length::Fill).height(Length::Fill).style(move |_| surface(veil, Color::TRANSPARENT, radius));
        stack![still].push(film).push(scrim).push(page)
    }

    /// Lets go of what shows. A video's file is free then.
    fn end_backdrop(&mut self) {
        if let Some(film) = self.looks.backdrop.shown.take().as_ref().and_then(|shown| shown.film.as_ref()) {
            film.stop();
        }
    }

    fn forget_backdrop(&mut self) {
        self.end_backdrop();
        if let Some(name) = self.store.state.settings.background.take() {
            std::fs::remove_file(home_path(&name)).ok();
        }
    }

    pub(crate) fn backdrop_update(&mut self, msg: LookMsg) -> Task<Msg> {
        match msg {
            LookMsg::PickImage => return Task::perform(dialog("Choose a background", &PICKED), |p| Msg::Look(LookMsg::ImageFile(p))),
            LookMsg::ImageFile(Some(file)) => return beside(move || keep(&file), LookMsg::Kept),
            LookMsg::Kept(Ok(name)) => {
                self.forget_backdrop();
                let st = &mut self.store.state.settings;
                (st.background, st.background_enabled) = (Some(name), true);
                self.persist();
                return self.load_backdrop();
            }
            LookMsg::RemoveImage => {
                self.forget_backdrop();
                self.store.state.settings.background_enabled = false;
                self.persist();
            }
            LookMsg::Show(on) => {
                self.store.state.settings.background_enabled = on;
                self.persist();
                if on {
                    return self.load_backdrop();
                }
                self.end_backdrop();
            }
            LookMsg::Dim(v) => {
                self.store.state.settings.background_dim = v.clamp(*DIM.start(), *DIM.end());
                self.persist();
            }
            LookMsg::Blur(v) => self.store.state.settings.background_blur = v.min(BLUR_MAX),
            LookMsg::ApplyBlur => {
                self.persist();
                return self.load_backdrop();
            }
            // (It may have been turned off meanwhile.)
            LookMsg::Ready(Ok(shown)) if self.settings().background_enabled => {
                let plays = shown.film.is_some();
                self.looks.backdrop = Backdrop { shown: Some(shown), sparing: self.looks.backdrop.sparing, floor: Cell::default() };
                if plays {
                    return spare();
                }
            }
            LookMsg::Kept(Err(why)) | LookMsg::Ready(Err(why)) => self.looks.note = Some(why),
            LookMsg::Spared(sparing) => self.looks.backdrop.sparing = sparing,
            _ => {}
        }
        Task::none()
    }

    pub fn s_background(&self, t: Tokens) -> El<'_> {
        let st = self.settings();
        let small = |label: &'static str, msg: LookMsg, danger: bool| small_button(t, label, Msg::Look(msg), danger);
        let mut buttons = row![small(if st.background.is_some() { "Change…" } else { "Choose…" }, LookMsg::PickImage, false)].spacing(8);
        if st.background.is_some() {
            buttons = buttons.push(small("Remove", LookMsg::RemoveImage, true));
        }
        let mut rows: Vec<El<'_>> = self.paused_note(t).into_iter().collect();
        rows.push(setting_row(t, "Image or video", "Your own, behind the whole window. It stays on this computer. A video plays without sound, and holds still in the background, on low battery and with less motion.", buttons.into()));
        if st.background.is_some() {
            rows.push(setting_row(t, "Show it", self.film_rests().unwrap_or_default(), sw(t, st.background_enabled, |on| Msg::Look(LookMsg::Show(on)))));
            let (dim, floor) = (st.background_dim, if st.background_enabled { self.dim_floor(t) } else { 0 });
            let says = if floor > dim {
                format!("{dim}% of the page color over it. Text needs at least {floor}% over this one in this theme, so Polaris dims it that far.")
            } else {
                format!("{dim}% of the page color over it.")
            };
            rows.push(setting_row(t, "Dim", &says, slider(DIM, dim, |v| Msg::Look(LookMsg::Dim(v))).width(220).into()));
            let blur = slider(0..=BLUR_MAX, st.background_blur, |v| Msg::Look(LookMsg::Blur(v))).on_release(Msg::Look(LookMsg::ApplyBlur)).width(220);
            rows.push(setting_row(t, "Blur", &format!("{} px", st.background_blur), blur.into()));
        }
        if let Some(note) = &self.looks.note {
            rows.push(container(text(note.clone()).size(t.s(12.0)).color(t.muted_foreground)).padding([12, 16]).into());
        }
        card(t, Some("Background"), rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_picked() {
        let says = |file: &str, bytes: u64| check(Path::new(file), bytes).map_err(|e| e.to_string());
        for file in ["pier.PNG", "pier.jpeg", "pier.gif", "tide.mp4", "tide.WebM", "tide.mov"] {
            assert_eq!(says(file, 25 << 20), Ok(()), "{file}");
        }
        assert_eq!(says("tide.mp4", 200 << 20), Ok(()));
        assert_eq!(says("tide.mp4", 250 << 20), Err("That video is 250 MB; the limit is 200 MB.".into()));
        assert_eq!(says("pier.png", (25 << 20) + 1), Err("That image is 26 MB; the limit is 25 MB.".into()));
        assert_eq!(says("pier.png", 0), Err("That file is empty.".into()));
        for file in ["pier.svg", "tide.m3u8", "mp4", "pier"] {
            assert!(says(file, 9).unwrap_err().starts_with("Pick a PNG"), "{file}");
        }
    }

    #[test]
    fn words_can_be_read_over_it() {
        let gray = |v: u8| Color::from_rgb8(v, v, v);
        let (dark, light) = ([gray(10), gray(250), gray(140)], [gray(255), gray(20), gray(110)]);
        let (night, snow) = (vec![gray(8); 9], vec![gray(255); 9]);
        assert_eq!((floor(&night, dark), floor(&snow, light), floor(&[], dark)), (0, 0, 0));
        let (over_snow, over_night) = (floor(&snow, dark), floor(&night, light));
        assert!((60..90).contains(&over_snow) && (40..90).contains(&over_night), "{over_snow} {over_night}");
        // One bright place among dark ones counts as much.
        let moon = [night.clone(), snow[..1].to_vec()].concat();
        assert_eq!(floor(&moon, dark), over_snow);
        // Words that are faint on the bare page: something of the picture stays.
        assert_eq!(floor(&snow, [gray(10), gray(250), gray(40)]), 90);
        for theme in [Tokens::dark(), Tokens::light()] {
            assert!(floor(&[gray(0), gray(128), gray(255)], [theme.background, theme.foreground, theme.muted_foreground]) < 90, "it shows in our own themes");
        }
    }

    #[test]
    fn it_is_kept_shown_and_forgotten() {
        crate::alone::run("backdrop::tests::in_the_app");
    }

    #[ignore = "`it_is_kept_shown_and_forgotten` runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let picture = |name: &str, light: u8| {
            let file = dir.join(name);
            ::image::RgbaImage::from_pixel(64, 40, ::image::Rgba([light, light, light, 255])).save(&file).unwrap();
            file
        };
        let kept = || {
            let mut names: Vec<String> = std::fs::read_dir(store::home_dir()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("background")).collect();
            names.sort();
            names
        };
        let (mut app, _) = App::new();
        let t = app.tokens();
        assert!(app.backdrop().is_none() && kept().is_empty());
        // One picture, and another one in its place.
        for (name, light) in [("night.png", 0), ("snow.png", 255)] {
            let task = app.update(Msg::Look(LookMsg::ImageFile(Some(picture(name, light)))));
            crate::alone::see_through(&mut app, task).await;
            assert_eq!(kept(), [app.settings().background.clone().unwrap()], "{name}: the one before is gone");
            assert!(app.backdrop().is_some_and(|shown| shown.film.is_none() && shown.cells.len() == 32 * 32), "{name}");
            assert_eq!(app.dim_floor(t) > 50, (light == 255) == t.dark, "{name}: {}", app.dim_floor(t));
        }
        // What cannot be shown changes nothing.
        let before = app.settings().background.clone();
        std::fs::write(dir.join("tide.mp4"), "no video").unwrap();
        std::fs::write(dir.join("notes.txt"), "no picture").unwrap();
        for (name, why) in [("notes.txt", "Pick a PNG"), ("gone.png", ""), ("tide.mp4", "")] {
            let task = app.update(Msg::Look(LookMsg::ImageFile(Some(dir.join(name)))));
            crate::alone::see_through(&mut app, task).await;
            assert!(app.looks.note.as_deref().is_some_and(|note| note.starts_with(why)), "{name}: {:?}", app.looks.note);
            assert!(app.settings().background == before && app.backdrop().is_some(), "{name}");
        }
        drop(app.update(Msg::Look(LookMsg::Show(false))));
        assert!(app.backdrop().is_none() && kept().len() == 1, "it waits");
        let task = app.update(Msg::Look(LookMsg::Show(true)));
        crate::alone::see_through(&mut app, task).await;
        assert!(app.backdrop().is_some());
        drop(app.update(Msg::Look(LookMsg::RemoveImage)));
        assert!(app.backdrop().is_none() && kept().is_empty() && app.settings().background.is_none() && !app.settings().background_enabled);
    }
}
