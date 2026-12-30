//! The interface font and its weights, changeable while the app runs.
//!
//! Like the Electron app, Polaris wears the system's interface font where the text engine can
//! find it with its weights (Segoe UI on Windows); elsewhere it wears Inter, which it ships (SIL
//! Open Font License, `assets/fonts/Inter-LICENSE.txt`). Settings → Appearance can pick another
//! family. iced fixes its default font at startup, so every
//! `text` in the app goes through [`text`] here instead, which sets the current family on each
//! widget; [`medium`], [`semibold`] and [`bold`] are the same family, heavier. The widget tree is
//! rebuilt on every update, so a new family shows at once. Code, tool output and file changes set
//! [`code_font`] themselves.

use iced::Font;
use iced::advanced::graphics::text::font_system;
use iced::font::Weight;
use iced::widget::text::{self as iced_text, IntoFragment, Text};
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};

pub use iced_text::Wrapping;

/// The family Polaris brings along.
pub const BUNDLED_FAMILY: &str = "Inter";

/// Its files: the four weights the interface uses, and italics for replies.
pub const BUNDLED: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/Inter-Italic.ttf"),
    include_bytes!("../assets/fonts/Inter-BoldItalic.ttf"),
];

/// Code is drawn in the first of these that is installed, unless one is picked: the Electron
/// app's stack, then two that stand in for its closing `monospace`.
const CODE_FAMILIES: [&str; 6] = ["SF Mono", "Menlo", "Consolas", "Liberation Mono", "DejaVu Sans Mono", "Noto Sans Mono"];

/// What the Electron app's stack (`-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui`)
/// lands on, where that family can be asked for by name.
const SYSTEM_FAMILIES: &[&str] = if cfg!(windows) { &["Segoe UI"] } else { &[] };

/// A family and the weight to ask for when normal, medium, semibold or bold is wanted.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Face {
    family: &'static str,
    weights: [Weight; 4],
}

const INTER: Face = Face { family: BUNDLED_FAMILY, weights: [Weight::Normal, Weight::Medium, Weight::Semibold, Weight::Bold] };

static WANTED: RwLock<Option<&'static str>> = RwLock::new(None);
static CURRENT: RwLock<Face> = RwLock::new(INTER);
static CODE: RwLock<Option<&'static str>> = RwLock::new(None);
/// Those that only the terminals wear, and the text being typed in the composer.
static TERMINAL: RwLock<(Option<&'static str>, u32)> = RwLock::new((None, 12));
static PROMPT: RwLock<(Option<&'static str>, u32)> = RwLock::new((None, 14));
static NAMES: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);

/// iced wants `&'static str` names, so each distinct family is leaked once and reused.
fn leaked(family: &str) -> &'static str {
    let mut names = NAMES.lock().unwrap();
    names.get_or_insert_with(HashMap::new).entry(family.to_owned()).or_insert_with(|| Box::leak(family.to_owned().into_boxed_str()))
}

fn slot(family: Option<&str>) -> Option<&'static str> {
    family.map(str::trim).filter(|f| !f.is_empty()).map(leaked)
}

/// The upright weights installed for a family (none: it is not installed).
fn installed(family: &str) -> Vec<u16> {
    let mut fonts = font_system().write().expect("the font list");
    let mut weights: Vec<u16> = fonts
        .raw()
        .db()
        .faces()
        .filter(|f| f.style == cosmic_text::Style::Normal && f.families.iter().any(|(name, _)| name == family))
        .map(|f| f.weight.0)
        .collect();
    weights.sort_unstable();
    weights.dedup();
    weights
}

/// The weight to ask for when `want` is wanted: the family's own when it has it, else the closest
/// one. Medium goes to the nearer neighbour and, between two equally near, to the heavier: that
/// is how the Electron app draws Segoe UI, which has no medium (its labels are semibold). Lighter
/// weights look lighter first, heavier ones heavier first. The text engine only finds exact
/// weights and would draw the word in another family otherwise.
fn closest(have: &[u16], want: u16) -> u16 {
    if have.is_empty() || have.contains(&want) {
        return want;
    }
    let lighter = have.iter().rev().find(|w| **w < want).copied();
    let heavier = have.iter().find(|w| **w > want).copied();
    let (first, second) = match (lighter, heavier) {
        (Some(l), Some(h)) if (450..550).contains(&want) && h - want <= want - l => (heavier, lighter),
        _ if want >= 550 => (heavier, lighter),
        _ => (lighter, heavier),
    };
    first.or(second).unwrap_or(want)
}

fn weight(w: u16) -> Weight {
    match w {
        0..=149 => Weight::Thin,
        150..=249 => Weight::ExtraLight,
        250..=349 => Weight::Light,
        350..=449 => Weight::Normal,
        450..=549 => Weight::Medium,
        550..=649 => Weight::Semibold,
        650..=749 => Weight::Bold,
        750..=849 => Weight::ExtraBold,
        _ => Weight::Black,
    }
}

/// An installed family with the weights to ask it for.
fn named(family: &'static str) -> Option<Face> {
    let have = installed(family);
    (!have.is_empty()).then(|| Face { family, weights: [400, 500, 600, 700].map(|w| weight(closest(&have, w))) })
}

/// What Polaris wears when nothing is picked.
fn default_face() -> Face {
    SYSTEM_FAMILIES.iter().find_map(|f| named(f)).unwrap_or(INTER)
}

fn face(family: Option<&'static str>) -> Face {
    match family {
        Some(BUNDLED_FAMILY) => INTER,
        // Not installed (a state file from another computer, an upload still loading): the default.
        Some(f) => named(f).unwrap_or_else(default_face),
        None => default_face(),
    }
}

/// Switches the family (`None` is the system's, or Inter).
pub fn set(family: Option<&str>) {
    let family = slot(family);
    *WANTED.write().unwrap() = family;
    refresh();
}

/// Looks the chosen family up again, after a font was loaded.
pub fn refresh() {
    let family = *WANTED.read().unwrap();
    let face = face(family);
    *CURRENT.write().unwrap() = face;
}

/// Switches the code family (`None` picks a good installed one).
pub fn set_code(family: Option<&str>) {
    let family = slot(family).or_else(|| CODE_FAMILIES.into_iter().find(|f| !installed(f).is_empty()));
    *CODE.write().unwrap() = family;
}

/// Switches the fonts that parts of the window have for themselves to what the settings say.
pub fn set_own(st: &polaris_core::model::Settings) {
    set_code(st.code_font_family.as_deref());
    *TERMINAL.write().unwrap() = (slot(st.terminal_font_family.as_deref()), st.terminal_font_size.clamp(8, 20));
    *PROMPT.write().unwrap() = (slot(st.prompt_font_family.as_deref()), st.prompt_font_size.clamp(12, 20));
}

fn styled(slot: usize) -> Font {
    let face = *CURRENT.read().unwrap();
    Font { weight: face.weights[slot], ..Font::with_name(face.family) }
}

/// The interface font at its normal weight.
pub fn current() -> Font {
    styled(0)
}

/// The name of its family.
pub fn family() -> &'static str {
    CURRENT.read().unwrap().family
}

/// For what you act on: titles in lists, buttons, labels of settings.
pub fn medium() -> Font {
    styled(1)
}

/// For headings.
pub fn semibold() -> Font {
    styled(2)
}

pub fn bold() -> Font {
    styled(3)
}

/// The family code, tool output and file changes are drawn in.
pub fn code_font() -> Font {
    match *CODE.read().unwrap() {
        Some(name) => Font::with_name(name),
        None => Font::MONOSPACE,
    }
}

/// What terminals are drawn in, the font of code unless they have one, and how large.
pub fn terminal() -> (Font, f32) {
    let (family, size) = *TERMINAL.read().unwrap();
    (family.map_or_else(code_font, Font::with_name), size as f32)
}

/// What is typed in the composer, the interface font unless it has one, and how large.
pub fn prompt() -> (Font, f32) {
    let (family, size) = *PROMPT.read().unwrap();
    (family.and_then(named).map_or_else(current, |face| Font { weight: face.weights[0], ..Font::with_name(face.family) }), size as f32)
}

/// `iced::widget::text` wearing the current interface font.
pub fn text<'a, Theme, Renderer>(content: impl IntoFragment<'a>) -> Text<'a, Theme, Renderer>
where
    Theme: iced_text::Catalog + 'a,
    Renderer: iced::advanced::text::Renderer<Font = Font>,
{
    iced::widget::text(content).font(current())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_code_font_is_used() {
        set_code(Some("DejaVu Sans Mono"));
        assert_eq!(code_font(), Font::with_name("DejaVu Sans Mono"));
        // Without a pick: one of the good ones, or the system's own.
        set_code(None);
        let default = code_font();
        assert!(default == Font::MONOSPACE || CODE_FAMILIES.iter().any(|f| default == Font::with_name(f)), "{default:?}");
    }

    #[test]
    fn terminals_and_the_composer_can_have_fonts_of_their_own() {
        use polaris_core::model::Settings;
        let own = |family: &str| Settings { terminal_font_family: Some(family.into()), terminal_font_size: 15, prompt_font_family: Some(family.into()), prompt_font_size: 17, ..Settings::default() };
        set_own(&own(BUNDLED_FAMILY));
        assert_eq!((terminal(), prompt()), ((Font::with_name(BUNDLED_FAMILY), 15.0), (Font { weight: INTER.weights[0], ..Font::with_name(BUNDLED_FAMILY) }, 17.0)));
        // One that is not on this computer: what everything else in the window is written in.
        set_own(&own("No Such Family 7"));
        assert_eq!(prompt().0.family, current().family);
        set_own(&Settings::default());
        assert_eq!((terminal(), prompt()), ((code_font(), 12.0), (current(), 14.0)));
    }

    #[test]
    fn a_missing_weight_falls_to_the_closest_one() {
        // Segoe UI has no medium: semibold, as the Electron app draws it.
        assert_eq!(closest(&[300, 350, 400, 600, 700, 900], 500), 600);
        assert_eq!(closest(&[300, 350, 400, 600, 700, 900], 600), 600);
        // Many families have only normal and bold.
        assert_eq!([500, 600, 700].map(|w| closest(&[400, 700], w)), [400, 700, 700]);
        assert_eq!([400, 600].map(|w| closest(&[500], w)), [500, 500]);
        assert_eq!(closest(&[], 600), 600);
    }

    #[test]
    fn a_family_that_is_not_installed_shows_in_the_default() {
        assert_eq!(face(Some("No Such Family 7")), default_face());
        assert_eq!(face(None), default_face());
        assert_eq!(face(Some(BUNDLED_FAMILY)), INTER);
        // The default is the system's own family or the one we ship, never a guess.
        let d = default_face();
        assert!(d == INTER || SYSTEM_FAMILIES.contains(&d.family), "{d:?}");
    }

    #[test]
    fn the_bundled_files_are_inter_in_the_weights_we_ask_for() {
        let mut db = cosmic_text::fontdb::Database::new();
        for bytes in BUNDLED {
            db.load_font_data(bytes.to_vec());
        }
        let has = |w: u16, style| db.faces().any(|f| f.weight.0 == w && f.style == style && f.families.iter().any(|(n, _)| n == BUNDLED_FAMILY));
        for w in [400, 500, 600, 700] {
            assert!(has(w, cosmic_text::Style::Normal), "Inter {w}");
        }
        assert!(has(400, cosmic_text::Style::Italic) && has(700, cosmic_text::Style::Italic));
    }

    /// `vendor/cosmic-text`: letters of several parts got thinner, and looked faint among the others.
    #[test]
    fn font_smoothing_makes_every_letter_heavier() {
        use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache};
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_font_data(BUNDLED[0].to_vec());
        let mut fonts = FontSystem::new_with_locale_and_db("en".into(), db);
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(14.0, 20.0));
        let words = "aeouxyz äéöüãçñ ĒĔĖĚīĹŹŻżŽžǆ ЩщҒғӖ ¼½⅓‰";
        buffer.set_text(&mut fonts, words, &Attrs::new().family(Family::Name(BUNDLED_FAMILY)), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let glyphs: Vec<_> = buffer.layout_runs().flat_map(|run| run.glyphs.iter().map(|g| (&words[g.start..g.end], g.physical((0.0, 0.0), 1.0).cache_key))).filter(|(c, _)| *c != " ").collect();
        assert_eq!(glyphs.len(), words.chars().filter(|c| *c != ' ').count());
        let mut ink = |smooth: bool| -> Vec<u32> {
            cosmic_text::set_smoothing(smooth);
            let mut cache = SwashCache::new();
            glyphs.iter().map(|(_, key)| cache.get_image_uncached(&mut fonts, *key).unwrap().data.iter().map(|v| u32::from(*v)).sum()).collect()
        };
        let (plain, smooth) = (ink(false), ink(true));
        cosmic_text::set_smoothing(false);
        for ((c, _), (plain, smooth)) in glyphs.iter().zip(plain.into_iter().zip(smooth)) {
            assert!(smooth * 4 > plain * 5, "{c}: {plain} without, {smooth} with it");
        }
    }
}
