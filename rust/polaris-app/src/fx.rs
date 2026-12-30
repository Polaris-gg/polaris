//! Composer effects: effort tiers, what each beam looks like, and which one the composer shows.
//! Ported from `apps/web/src/polaris/fx/` (`effortTier.ts`, `beamLooks.ts`, `composerFx.css`,
//! `composerFxState.ts`) and `polaris/quota/quotaLow.ts`. `beam.rs` draws a look.

use iced::Color;
use polaris_core::catalog::effort_args;
use polaris_core::model::ProviderKind;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    None,
    Low,
    Medium,
    High,
    XHigh,
    Max,
    /// A level that did not resolve: the grey fallback.
    Neutral,
}

/// Tier for a picker level. Explicit names win; "ultra…" is max.
pub fn tier_for(level: Option<&str>) -> Tier {
    let Some(l) = level else { return Tier::Neutral };
    let l = l.trim().to_lowercase();
    if l.is_empty() {
        return Tier::Neutral;
    }
    if l.starts_with("ultra") {
        return Tier::Max;
    }
    match l.as_str() {
        "off" | "none" => Tier::None,
        "minimal" | "low" => Tier::Low,
        "medium" => Tier::Medium,
        "high" => Tier::High,
        "xhigh" | "extra high" | "extrahigh" => Tier::XHigh,
        "max" => Tier::Max,
        _ => Tier::Neutral,
    }
}

/// Whether a message goes out with one of Claude's magic words: its level adds it ("ultracode",
/// "ultrathink"), or "ultrathink" stands in the message itself.
pub fn keyword(provider: ProviderKind, level: &str, words: &str) -> bool {
    let whole = |c: char| c.is_ascii_alphanumeric() || c == '_';
    effort_args(provider, level).1.is_some() || provider == ProviderKind::Claude && words.split(|c| !whole(c)).any(|w| w.eq_ignore_ascii_case("ultrathink"))
}

/// How a level with a magic word shows (`flames.rs` draws both).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heat {
    Flames,
    /// A ring of embers that stands still.
    Embers,
}

/// How a look moves: the beam library's "size".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `md`: a window of light turns around the border, a white highlight in its lead.
    Ring,
    /// `pulse-inner`: the whole border breathes and nothing turns.
    Breath,
    /// `line`: a glow travels along the bottom edge.
    Line,
    /// A plain ring that pulses a few times and goes out (the low-usage warning).
    Flash,
}

/// What a beam looks like. The nine colours sit at the library's nine places around the card:
/// two along the top left (the second leftmost), two on the left side, two along the bottom
/// (the first rightmost), one at the top right and two on the right side.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub shape: Shape,
    pub blobs: [Color; 9],
    /// Seconds for one lap, breath or pass; for a flash, how long it lasts.
    pub duration: f32,
    pub strength: f32,
    /// The grey look: the library draws every layer at half strength.
    pub mono: bool,
    /// How far the colours drift to either side, in degrees of hue. 0 keeps them as they are.
    pub drift: f32,
    /// The library's `brightness` filter. A ring only applies it while its colours drift.
    pub brightness: f32,
    pub dark: bool,
    /// A flash is told when it began, so it plays once however often the composer is rebuilt.
    pub since: Option<Instant>,
}

fn hex(h: u32) -> Color {
    Color::from_rgb8((h >> 16) as u8, (h >> 8) as u8, h as u8)
}

/// A short list of colours laid over the nine places in turn, as the library's `colors` does.
fn cycle(list: &[u32]) -> [Color; 9] {
    std::array::from_fn(|i| hex(list[i % list.len()]))
}

/// High, in place of the library's rainbow: a sunset. Going round the card each colour sits
/// next to its neighbours on the colour wheel, so the turning light slides from violet at the
/// top left through magenta and pink to rose and coral at the right and orange at the bottom
/// right, and back through rose and orchid along the bottom and the left. The colours are as
/// vivid as the library's own, so they hold up under its brightening. No gold (that is
/// medium), no green and no blue.
const HIGH_DARK: [u32; 9] = [0xff47e0, 0xb247ff, 0xff47c2, 0xf047ff, 0xff8547, 0xff4766, 0xff4794, 0xff476c, 0xff6647];
const HIGH_LIGHT: [u32; 9] = [0xf61ed2, 0x9c1ef6, 0xf61eae, 0xe41ef6, 0xf6661e, 0xf61e42, 0xf61e78, 0xf61e49, 0xf6421e];
/// High is the one level whose colours move: a few degrees, so the order above still reads.
const HIGH_DRIFT: f32 = 8.0;

/// The library's grey palette (`colorPalettes.mono`).
const MONO: [u32; 9] = [0xb4b4b4, 0x8c8c8c, 0xa0a0a0, 0x828282, 0xaaaaaa, 0x969696, 0xbebebe, 0x919191, 0xa5a5a5];
/// The library's green `line` palette (`lineColorPalettes.forest`).
const FOREST_DARK: [u32; 9] = [0x2ea05a, 0x1ebe78, 0x46b446, 0x149682, 0x5ac850, 0x28aa6e, 0x78d246, 0x239164, 0x3cc38c];
const FOREST_LIGHT: [u32; 9] = [0x217341, 0x168956, 0x328232, 0x0e6c5e, 0x41903a, 0x1d7a4f, 0x569732, 0x196848, 0x2b8c65];

/// The beam of a reasoning level (`beamLooks.ts`, colours from `composerFx.css`).
pub fn look(tier: Tier, dark: bool) -> Option<Look> {
    let ring = |colors: &[u32], duration: f32, strength: f32| Look { shape: Shape::Ring, blobs: cycle(colors), duration, strength, mono: false, drift: 0.0, brightness: 1.3, dark, since: None };
    let by = |d: &[u32], l: &[u32], duration: f32, strength: f32| ring(if dark { d } else { l }, duration, strength);
    Some(match tier {
        Tier::None => return None,
        Tier::Low => Look { shape: Shape::Breath, brightness: if dark { 0.75 } else { 1.3 }, ..by(&[0x3b82f6, 0x2563eb, 0x60a5fa, 0x1d6bff], &[0x1d4ed8, 0x2563eb, 0x1e40af, 0x3b82f6], 2.3, 0.75) },
        Tier::Medium => by(&[0xf5c542, 0xffe9a8, 0xf2b824, 0xfff3d1], &[0xd99a00, 0xc28a00, 0xe6a700, 0xb07d00], 1.96, 0.9),
        Tier::High => Look { drift: HIGH_DRIFT, ..by(&HIGH_DARK, &HIGH_LIGHT, 1.5, 1.0) },
        Tier::XHigh => by(&[0x2dd4bf, 0x22d3ee, 0x5eead4, 0x67e8f9], &[0x0d9488, 0x0891b2, 0x0f766e, 0x06b6d4], 1.3, 1.0),
        Tier::Max => Look { brightness: 1.5, ..by(&[0xf0f9ff, 0xbae6fd, 0xe0f2fe, 0x7dd3fc], &[0x4a90c8, 0x8fc4ea, 0x2f6fa3, 0xb8dcf5], 1.1, 1.0) },
        Tier::Neutral => Look { mono: true, ..ring(&MONO, 2.0, 1.0) },
    })
}

/// A level's own colour, for small marks that stand for it.
pub fn ink(tier: Tier, dark: bool) -> Option<Color> {
    look(tier, dark).map(|l| l.blobs[0])
}

/// While a message is written the composer shows the beam it will run with, this much slower
/// and fainter. The web app has no such preview; it is Polaris's own.
const TYPING_SLOWER: f32 = 2.4;
const TYPING_FAINTER: f32 = 0.6;

pub fn typing_look(tier: Tier, dark: bool) -> Option<Look> {
    look(tier, dark).map(|l| Look { duration: l.duration * TYPING_SLOWER, strength: l.strength * TYPING_FAINTER, ..l })
}

/// The subtle idle beam: the library's green line, slow.
pub fn idle_look(dark: bool) -> Look {
    Look { shape: Shape::Line, blobs: cycle(if dark { &FOREST_DARK } else { &FOREST_LIGHT }), duration: 7.0, strength: 0.6, mono: false, drift: 0.0, brightness: 1.3, dark, since: None }
}

/// The low-usage warning: `color` (the theme's error colour) pulsing for [`FLASH_SECS`] from `since`.
pub fn flash_look(color: Color, since: Instant, dark: bool) -> Look {
    Look { shape: Shape::Flash, blobs: [color; 9], duration: FLASH_SECS, strength: 1.0, mono: false, drift: 0.0, brightness: 1.0, dark, since: Some(since) }
}

/// What the composer's border shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glow {
    /// Usage just fell to a fifth: a red ring pulses for four seconds.
    LowQuota,
    /// A turn runs with a magic word, or a message with one is being written.
    Keyword(Heat),
    /// A turn is running: the beam of its reasoning level.
    Working(Tier),
    /// A message is being written: the beam it will run with, slower and fainter.
    Typing(Tier),
    /// The optional idle beam.
    Idle,
}

/// What `pick` looks at.
#[derive(Clone, Copy, Debug)]
pub struct Scene {
    /// Calm mode: nothing moves.
    pub calm: bool,
    /// Settings → Effects → Composer beam.
    pub beam: bool,
    /// Settings → Effects → Idle beam.
    pub idle_beam: bool,
    /// The low-usage flash is playing.
    pub flashing: bool,
    pub running: bool,
    /// There is something in the composer to send.
    pub typing: bool,
    pub tier: Tier,
    /// The running turn, or else the message being written, has a magic word ([`keyword`]).
    pub keyword: bool,
}

/// One effect at a time, most pressing first (`resolveComposerFx`): the low-usage flash, a magic
/// word's flames, the running turn's beam, the typing preview, then the idle beam. A level
/// without reasoning has no beam.
pub fn pick(s: Scene) -> Option<Glow> {
    if s.calm {
        return (s.beam && s.keyword && s.typing && !s.running).then_some(Glow::Keyword(Heat::Embers));
    }
    if s.beam {
        if s.flashing {
            return Some(Glow::LowQuota);
        }
        if s.keyword && (s.running || s.typing) {
            return Some(Glow::Keyword(Heat::Flames));
        }
        if s.tier != Tier::None && s.running {
            return Some(Glow::Working(s.tier));
        }
        if s.tier != Tier::None && s.typing {
            return Some(Glow::Typing(s.tier));
        }
    }
    s.idle_beam.then_some(Glow::Idle)
}

/// The beam a glow is drawn with; flames and embers have none. `warn` is the theme's error colour,
/// and `since` when the flash began.
pub fn glow_look(glow: Glow, dark: bool, warn: Color, since: Instant) -> Option<Look> {
    match glow {
        Glow::LowQuota => Some(flash_look(warn, since, dark)),
        Glow::Keyword(_) => None,
        Glow::Working(tier) => look(tier, dark),
        Glow::Typing(tier) => typing_look(tier, dark),
        Glow::Idle => Some(idle_look(dark)),
    }
}

/// It has to climb this far over the line before falling under it flashes again.
const QUOTA_REARM: f32 = 5.0;
/// How long the warning flashes.
pub const FLASH_SECS: f32 = 4.0;

/// Raises one flash when usage falls to the line (`stepQuotaLow`); after it, the percent left
/// beside the usage button is the warning.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuotaLow {
    /// Already flashed for this fall.
    spent: bool,
    flash_at: Option<Instant>,
}

impl QuotaLow {
    /// Takes the percent left for the thread on screen (`None` while unknown or without limits), and
    /// at how many it is low. 0: it never is, not even when nothing is left.
    pub fn step(&mut self, left: Option<f32>, line: u32, now: Instant) {
        let line = line as f32;
        match left.filter(|_| line > 0.0) {
            Some(l) if l <= line => {
                if !self.spent {
                    self.spent = true;
                    self.flash_at = Some(now);
                }
            }
            Some(l) if l < line + QUOTA_REARM => {}
            _ => self.spent = false,
        }
    }

    /// When the flash that is playing began.
    pub fn flashing(&self, now: Instant) -> Option<Instant> {
        self.flash_at.filter(|at| now.saturating_duration_since(*at).as_secs_f32() < FLASH_SECS)
    }
}

/// A colour from its hue in degrees, saturation and lightness. A saturation or lightness a
/// rounding step outside 0..1 (`to_hsl` of a pure red can say 1.0000001) counts as the nearest
/// value inside: a colour part past 1 stops a debug build.
pub fn hsl(h: f32, s: f32, l: f32) -> Color {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let h = h.rem_euclid(360.0) / 60.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let part = |v: f32| (v + m).clamp(0.0, 1.0);
    Color::from_rgb(part(r), part(g), part(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saturation_or_lightness_a_hair_out_of_range_is_still_a_colour() {
        // What `to_hsl` can say of a pure red that was mixed with its hover colour.
        assert_eq!(hsl(0.0, 1.000_000_2, 0.5), Color::from_rgb(1.0, 0.0, 0.0));
        assert_eq!(hsl(0.0, -0.000_001, 0.5), Color::from_rgb(0.5, 0.5, 0.5));
        assert_eq!(hsl(120.0, 1.0, 1.000_001), Color::WHITE);
        assert_eq!(hsl(240.0, 1.0, -0.000_001), Color::BLACK);
    }
    use std::time::Duration;

    fn scene() -> Scene {
        Scene { calm: false, beam: true, idle_beam: false, flashing: false, running: false, typing: false, tier: Tier::High, keyword: false }
    }

    #[test]
    fn a_magic_word_burns() {
        let word = Scene { tier: Tier::Max, keyword: true, ..scene() };
        assert_eq!(pick(word), None, "the level alone lights nothing");
        assert_eq!(pick(Scene { typing: true, ..word }), Some(Glow::Keyword(Heat::Flames)));
        assert_eq!(pick(Scene { running: true, ..word }), Some(Glow::Keyword(Heat::Flames)));
        assert_eq!(pick(Scene { running: true, flashing: true, ..word }), Some(Glow::LowQuota));
        assert_eq!(pick(Scene { running: true, beam: false, ..word }), None);
        // Nothing moves in Calm mode: a still ring while the message is written, and no more.
        assert_eq!(pick(Scene { typing: true, calm: true, ..word }), Some(Glow::Keyword(Heat::Embers)));
        assert_eq!(pick(Scene { running: true, typing: true, calm: true, ..word }), None);

        let claude = |level: &str, words: &str| keyword(ProviderKind::Claude, level, words);
        assert!(claude("ultracode", "") && claude("ultrathink", "count the piers"));
        assert!(claude("low", "Please UltraThink, then count") && claude("low", "(ultrathink)"));
        assert!(!claude("max", "count the piers") && !claude("low", "ultrathinking ultra_think my_ultrathink"));
        assert!(!keyword(ProviderKind::Codex, "ultra", "ultrathink"), "only Claude knows the word");
    }

    #[test]
    fn one_effect_at_a_time_most_pressing_first() {
        let all = Scene { flashing: true, running: true, typing: true, idle_beam: true, ..scene() };
        assert_eq!(pick(all), Some(Glow::LowQuota));
        assert_eq!(pick(Scene { flashing: false, ..all }), Some(Glow::Working(Tier::High)), "a running turn beats the draft");
        assert_eq!(pick(Scene { flashing: false, running: false, ..all }), Some(Glow::Typing(Tier::High)));
        assert_eq!(pick(Scene { flashing: false, running: false, typing: false, ..all }), Some(Glow::Idle));
        assert_eq!(pick(scene()), None);
        // Reasoning off: no beam for the turn or the draft, only the idle one if it is wanted.
        let off = Scene { tier: Tier::None, running: true, typing: true, ..scene() };
        assert_eq!(pick(off), None);
        assert_eq!(pick(Scene { idle_beam: true, ..off }), Some(Glow::Idle));
        // The beam switched off leaves the idle beam its own switch; Calm mode stops both.
        assert_eq!(pick(Scene { beam: false, ..all }), Some(Glow::Idle));
        assert_eq!(pick(Scene { calm: true, ..all }), None);
    }

    #[test]
    fn tiers() {
        assert_eq!(tier_for(Some("High")), Tier::High);
        assert_eq!(tier_for(Some("ultrathink")), Tier::Max);
        assert_eq!(tier_for(None), Tier::Neutral);
        assert_eq!(tier_for(Some("off")), Tier::None);
        assert!(look(Tier::None, true).is_none());
    }

    #[test]
    fn every_level_has_its_own_beam() {
        let low = look(Tier::Low, true).unwrap();
        assert_eq!((low.shape, low.duration, low.strength, low.brightness), (Shape::Breath, 2.3, 0.75, 0.75));
        assert_eq!(look(Tier::Low, false).unwrap().brightness, 1.3);
        // A short palette goes round the nine places in turn.
        let medium = look(Tier::Medium, true).unwrap();
        assert_eq!((medium.shape, medium.duration, medium.strength), (Shape::Ring, 1.96, 0.9));
        assert_eq!(medium.blobs[0], hex(0xf5c542));
        assert_eq!(medium.blobs[4], medium.blobs[0]);
        assert_eq!(medium.blobs[5], hex(0xffe9a8));
        assert_eq!(look(Tier::XHigh, false).unwrap().blobs[1], hex(0x0891b2));
        assert_eq!(look(Tier::Max, true).unwrap().brightness, 1.5);
        let grey = look(Tier::Neutral, true).unwrap();
        assert!(grey.mono && grey.blobs.iter().all(|c| c.r == c.g && c.g == c.b));
        // Faster with every level.
        let secs = [Tier::Low, Tier::Medium, Tier::High, Tier::XHigh, Tier::Max].map(|t| look(t, true).unwrap().duration);
        assert!(secs.windows(2).all(|w| w[0] > w[1]), "{secs:?}");
        // Only high drifts, and only a little.
        for t in [Tier::Low, Tier::Medium, Tier::XHigh, Tier::Max, Tier::Neutral] {
            assert_eq!(look(t, true).unwrap().drift, 0.0);
        }
        assert!(look(Tier::High, true).unwrap().drift > 0.0 && look(Tier::High, true).unwrap().drift <= 12.0);
    }

    fn hue(c: Color) -> f32 {
        let (max, min) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
        let d = (max - min).max(1e-6);
        let h = if max == c.r { (c.g - c.b) / d } else if max == c.g { 2.0 + (c.b - c.r) / d } else { 4.0 + (c.r - c.g) / d };
        (h * 60.0).rem_euclid(360.0)
    }

    /// The shortest way round the colour wheel from one hue to another, in degrees.
    fn apart(a: f32, b: f32) -> f32 {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    }

    #[test]
    fn high_is_a_sunset_in_order() {
        // The nine places, clockwise from the top left. Two places hold two colours each.
        const ROUND: [usize; 9] = [1, 0, 6, 7, 8, 4, 5, 2, 3];
        for dark in [true, false] {
            let l = look(Tier::High, dark).unwrap();
            let hues: Vec<f32> = ROUND.iter().map(|i| hue(l.blobs[*i])).collect();
            for (i, h) in hues.iter().enumerate() {
                // Violet to orange, the short way round through red: never green or blue.
                assert!(*h >= 265.0 || *h <= 25.0, "{dark}: place {} is at {h}", ROUND[i]);
                let next = hues[(i + 1) % hues.len()];
                assert!(apart(*h, next) <= 45.0, "{dark}: {h} then {next}");
            }
            // It is a spread, not one colour: at least a quarter of the wheel end to end.
            let widest = hues.iter().flat_map(|a| hues.iter().map(move |b| apart(*a, *b))).fold(0.0, f32::max);
            assert!(widest >= 60.0, "{dark}: {widest}");
            // Gold is medium's.
            assert!(hues.iter().all(|h| apart(*h, 45.0) > 20.0));
            // Vivid: every colour is at least three quarters saturated.
            assert!(l.blobs.iter().all(|c| { let (max, min) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b)); (max - min) / (1.0 - (max + min - 1.0).abs()).max(1e-6) >= 0.75 }), "{dark}");
        }
    }

    #[test]
    fn typing_previews_the_level_quietly() {
        for tier in [Tier::Low, Tier::Medium, Tier::High, Tier::XHigh, Tier::Max, Tier::Neutral] {
            let (run, draft) = (look(tier, true).unwrap(), typing_look(tier, true).unwrap());
            assert_eq!((run.shape, run.blobs), (draft.shape, draft.blobs), "the same colours in the same places");
            assert!(draft.duration > run.duration * 2.0 && draft.strength < run.strength);
        }
        assert!(typing_look(Tier::None, true).is_none());
    }

    #[test]
    fn low_usage_flashes_once_per_fall() {
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let mut q = QuotaLow::default();
        q.step(None, 20, t0);
        q.step(Some(60.0), 20, t0);
        assert_eq!(q.flashing(t0), None);
        q.step(Some(20.0), 20, at(1));
        assert_eq!(q.flashing(at(1)), Some(at(1)), "at the line counts as low");
        assert_eq!(q.flashing(at(4)), Some(at(1)));
        assert_eq!(q.flashing(at(5)), None, "four seconds and it is over");
        // Still low, or back up but not clear of the line: no second flash.
        q.step(Some(12.0), 20, at(10));
        q.step(Some(23.0), 20, at(11));
        q.step(Some(19.0), 20, at(12));
        assert_eq!(q.flashing(at(12)), None);
        // Clear of the line by five points and down again: it flashes again.
        q.step(Some(25.0), 20, at(20));
        q.step(Some(18.0), 20, at(21));
        assert_eq!(q.flashing(at(21)), Some(at(21)));
        // A thread without limits arms it again too.
        q.step(None, 20, at(30));
        q.step(Some(5.0), 20, at(31));
        assert_eq!(q.flashing(at(31)), Some(at(31)));
        // The line is where the user puts it, and there may be none.
        q.step(Some(90.0), 10, at(40));
        q.step(Some(12.0), 10, at(41));
        assert_eq!(q.flashing(at(41)), None);
        q.step(Some(10.0), 10, at(42));
        assert_eq!(q.flashing(at(42)), Some(at(42)));
        let mut never = QuotaLow::default();
        never.step(Some(0.0), 0, t0);
        assert_eq!(never.flashing(t0), None);
    }
}
