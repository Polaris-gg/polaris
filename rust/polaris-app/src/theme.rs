//! Design tokens (light and dark), as the Electron app computes them from
//! `apps/web/src/index.css` (read from its running page, so mixes and contrast steps are in).

use iced::Color;
use polaris_core::model::DiffColors;

#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    /// Text size multiplier from Settings → Appearance.
    pub scale: f32,
    /// What tells lines that came from lines that went.
    pub changes: DiffColors,
    pub background: Color,
    pub foreground: Color,
    /// Cards and the composer.
    pub card: Color,
    /// Menus, pop-ups and tooltips: always solid, a step above the cards.
    pub popover: Color,
    /// Your own messages.
    pub bubble: Color,
    pub muted: Color,
    pub muted_foreground: Color,
    /// Details that step back further: ages, machine names, tool steps.
    pub meta: Color,
    pub accent: Color,
    pub border: Color,
    pub input: Color,
    pub primary: Color,
    pub primary_text: Color,
    pub primary_hover: Color,
    pub primary_subtle: Color,
    pub primary_foreground: Color,
    pub sidebar: Color,
    pub sidebar_control: Color,
    pub row_hover: Color,
    /// The selected row of the sidebar and its outline (light mode needs one on its white row).
    pub row_active: Color,
    pub row_ring: Color,
    pub error: Color,
    pub error_surface: Color,
    pub success: Color,
    pub warning: Color,
    /// Something is running.
    pub info: Color,
    /// An agent waits for an answer.
    pub attention: Color,
    /// A plan waits for the user's word.
    pub plan: Color,
    /// The same four states as words on a surface (the web's `*-foreground`).
    pub error_text: Color,
    pub success_text: Color,
    pub warning_text: Color,
    pub info_text: Color,
    /// Icons of the sidebar's own buttons.
    pub sidebar_icon: Color,
    /// Titles in the sidebar, its quieter words, the line along its edge and through its shelves.
    pub sidebar_foreground: Color,
    pub sidebar_muted: Color,
    pub sidebar_line: Color,
    /// What the header artwork darkens into before it thins out.
    pub sidebar_stage: Color,
}

use polaris_core::themes::Colors;

fn palette_colors(p: &crate::palettes::Palette) -> Colors {
    [
        ("canvas", p.canvas),
        ("surface", p.surface),
        ("surfaceRaised", p.surface_raised),
        ("text", p.text),
        ("mutedForeground", p.muted_foreground),
        ("border", p.border),
        ("input", p.input),
        ("accent", p.accent),
        ("messageAction", p.message_action),
        ("messageActionHover", p.message_action_hover),
        ("messageActionForeground", p.message_action_foreground),
        ("sidebar", p.sidebar),
        ("sidebarRowHover", p.sidebar_row_hover),
        ("sidebarRowActive", p.sidebar_row_active),
        ("error", p.error),
        ("errorSurface", p.error_surface),
        ("warning", p.warning),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

fn hex(h: u32) -> Color {
    Color::from_rgb8((h >> 16) as u8, (h >> 8) as u8, h as u8)
}

fn alpha(c: Color, a: f32) -> Color {
    Color { a, ..c }
}

pub fn mix_pub(under: Color, over: Color, amount: f32) -> Color {
    mix(under, over, amount)
}

/// Source-over blend of `over` (with its own alpha) on `under`.
fn mix(under: Color, over: Color, amount: f32) -> Color {
    let f = |a: f32, b: f32| a * (1.0 - amount) + b * amount;
    Color::from_rgb(f(under.r, over.r), f(under.g, over.g), f(under.b, over.b))
}

/// The color that at `a` of its strength makes `under` look like `shown`.
fn showing(under: Color, shown: Color, a: f32) -> Color {
    let f = |under: f32, shown: f32| ((shown - under * (1.0 - a)) / a).clamp(0.0, 1.0);
    Color { a, ..Color::from_rgb(f(under.r, shown.r), f(under.g, shown.g), f(under.b, shown.b)) }
}

/// A border color as the browser shows it: `border` composited over the
/// surface's `bg`. Iced's quad shader *replaces* the background with the
/// border color instead of blending, so a translucent border (the web's
/// `white/6%`) would otherwise punch a dark, jagged ring into rounded corners.
pub fn edge(bg: Color, border: Color) -> Color {
    if border.a >= 0.999 {
        return border;
    }
    let a = border.a + bg.a * (1.0 - border.a);
    if a <= 0.0 {
        return Color::TRANSPARENT;
    }
    let f = |b: f32, u: f32| (b * border.a + u * bg.a * (1.0 - border.a)) / a;
    Color::from_rgba(f(border.r, bg.r), f(border.g, bg.g), f(border.b, bg.b), a)
}

/// The least solid a see-through surface over text gets: under this the words behind it run into
/// its own.
const OVER_TEXT: f32 = 0.86;

/// CSS `oklch(l c h)` to sRGB.
pub fn oklch(l: f32, c: f32, h_deg: f32) -> Color {
    let h = h_deg.to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let bl = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    let enc = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
    };
    Color::from_rgb(enc(r), enc(g), enc(bl))
}

impl Tokens {
    /// These tokens for a see-through window: cards and chat messages are as solid as `solid`
    /// (0 to 1) says; menus and tooltips, which open over text, never less than [`OVER_TEXT`].
    pub fn glass(self, solid: f32) -> Self {
        let thin = |c: Color, k: f32| alpha(c, c.a * k);
        Self { card: thin(self.card, solid), muted: thin(self.muted, solid), bubble: thin(self.bubble, solid), popover: thin(self.popover, solid.max(OVER_TEXT)), ..self }
    }

    /// [`Self::glass`] for what opens over the page (dialogs, menus, pop-ups): every surface of
    /// it lies over text, so none gets thinner than [`OVER_TEXT`].
    pub fn glass_over(self, solid: f32) -> Self {
        self.glass(solid.max(OVER_TEXT))
    }

    /// These tokens with words and lines that stand out less (under 100 percent) or more
    /// (`appearanceContrast.ts`). Less brings them nearer to what they are on, more nearer to white or
    /// black; lines go there a quarter as far.
    pub fn contrast(self, percent: u32) -> Self {
        let percent = percent.clamp(50, 200);
        if percent == 100 {
            return self;
        }
        let (base, boost) = (percent.min(100) as f32 / 100.0, percent.saturating_sub(100) as f32 / 100.0);
        let far = if self.dark { Color::WHITE } else { Color::BLACK };
        let word = |c: Color, on: Color| alpha(mix(mix(on, c, base), far, boost), c.a);
        // Most lines are a thin veil of a color, so more of the words' color also makes them thicker.
        let line = |c: Color, words: Color| {
            let (old, new) = (c.a * base * (1.0 - boost / 4.0), boost / 4.0);
            alpha(mix(c, words, new / (old + new).max(f32::EPSILON)), old + new)
        };
        Self {
            foreground: word(self.foreground, self.background),
            muted_foreground: word(self.muted_foreground, self.background),
            meta: word(self.meta, self.background),
            border: line(self.border, self.foreground),
            input: line(self.input, self.foreground),
            sidebar_foreground: word(self.sidebar_foreground, self.sidebar),
            sidebar_muted: word(self.sidebar_muted, self.sidebar),
            sidebar_icon: word(self.sidebar_icon, self.sidebar),
            sidebar_line: line(self.sidebar_line, self.sidebar_foreground),
            ..self
        }
    }

    /// These tokens under ice: lines and tints turn a cold blue and surfaces take a breath of it.
    /// Words keep their colors.
    pub fn icy(self) -> Self {
        let ice = if self.dark { hex(0xb9e4f7) } else { hex(0x7fbfe2) };
        // A thin line gets colder and shows more; a solid one only leans to blue.
        let line = |c: Color| {
            let thin = c.a < 0.3;
            alpha(mix(c, ice, if thin { 0.75 } else { 0.3 }), if thin { c.a * 1.6 } else { c.a })
        };
        let face = |c: Color| alpha(mix(c, ice, if self.dark { 0.045 } else { 0.09 }), c.a);
        let tint = |c: Color| if c.a < 0.3 { alpha(mix(c, ice, 0.6), c.a * 1.25) } else { face(c) };
        Self {
            card: face(self.card),
            popover: face(self.popover),
            bubble: face(self.bubble),
            muted: tint(self.muted),
            accent: tint(self.accent),
            border: line(self.border),
            input: line(self.input),
            row_hover: tint(self.row_hover),
            row_active: tint(self.row_active),
            sidebar_control: tint(self.sidebar_control),
            sidebar_line: line(self.sidebar_line),
            ..self
        }
    }

    /// Scaled text size.
    pub fn s(&self, px: f32) -> f32 {
        (px * self.scale).round()
    }

    pub fn light() -> Self {
        let white = Color::WHITE;
        let primary = hex(0x007955);
        Self {
            dark: false,
            scale: 1.0,
            changes: DiffColors::RedGreen,
            background: hex(0xfcfcfc),
            foreground: hex(0x27272a),
            card: white,
            popover: white,
            bubble: hex(0xf4f4f5),
            muted: hex(0xfafafa),
            muted_foreground: hex(0x71717b),
            meta: hex(0x71717b),
            accent: hex(0xf4f4f5),
            border: hex(0xe4e4e7),
            input: hex(0xd4d4d8),
            primary,
            primary_text: primary,
            primary_hover: hex(0x008665),
            primary_subtle: alpha(hex(0x007250), 0.12),
            primary_foreground: white,
            sidebar: hex(0xfafafa),
            sidebar_control: hex(0xf4f4f5),
            row_hover: hex(0xfcfcfc),
            row_active: white,
            row_ring: alpha(Color::BLACK, 0.08),
            error: hex(0xfb2c36),
            error_surface: alpha(hex(0xff1b29), 0.08),
            success: hex(0x00bc7d),
            warning: hex(0xfe9a00),
            info: hex(0x2b7fff),
            attention: hex(0x4f39f6),
            plan: hex(0x7f22fe),
            error_text: hex(0xc10007),
            success_text: hex(0x008236),
            warning_text: hex(0xbb4d00),
            info_text: hex(0x1447e6),
            sidebar_icon: hex(0xa8a8ae),
            sidebar_foreground: hex(0x27272a),
            sidebar_muted: hex(0x71717b),
            sidebar_line: hex(0xe4e4e7),
            sidebar_stage: hex(0xfafafa),
        }
    }

    pub fn dark() -> Self {
        let white = Color::WHITE;
        Self {
            dark: true,
            scale: 1.0,
            changes: DiffColors::RedGreen,
            background: hex(0x0a0a0a),
            foreground: hex(0xf5f5f5),
            card: hex(0x111111),
            popover: hex(0x111111),
            // The web's white at 4 % on the page.
            bubble: hex(0x141414),
            muted: alpha(white, 0.03),
            muted_foreground: hex(0x818181),
            meta: hex(0x818181),
            accent: alpha(white, 0.04),
            border: alpha(white, 0.06),
            input: alpha(white, 0.08),
            primary: hex(0x00805a),
            primary_text: hex(0x00d49c),
            primary_hover: hex(0x007251),
            primary_subtle: alpha(hex(0x007e57), 0.18),
            primary_foreground: white,
            sidebar: Color::BLACK,
            sidebar_control: alpha(white, 0.03),
            row_hover: alpha(white, 0.04),
            row_active: alpha(hex(0xecf6f6), 0.11),
            row_ring: Color::TRANSPARENT,
            error: hex(0xfb414a),
            error_surface: alpha(hex(0xf93a46), 0.16),
            success: hex(0x00bc7d),
            warning: hex(0xfe9a00),
            info: hex(0x2b7fff),
            attention: hex(0xa3b3ff),
            plan: alpha(hex(0xc4b4ff), 0.9),
            error_text: hex(0xff6467),
            success_text: hex(0x05df72),
            warning_text: hex(0xffb900),
            info_text: hex(0x50a2ff),
            sidebar_icon: hex(0x545454),
            sidebar_foreground: hex(0xf1f3f8),
            sidebar_muted: hex(0xa3a3a3),
            sidebar_line: alpha(white, 0.078),
            sidebar_stage: hex(0x111111),
        }
    }

    /// Calm mode's own colors (`calmPalette.ts`): warm paper or charcoal, flat surfaces with thin
    /// lines, ink for buttons, and one muted clay for links, the focus and what is picked. Worn over
    /// the chosen theme, in its light or dark. The colors of states that are no fault or warning
    /// stay as they are, as with every theme.
    pub fn calm(dark: bool) -> Self {
        let pick = |light: u32, night: u32| hex(if dark { night } else { light });
        let canvas = pick(0xfaf9f5, 0x262624);
        let raised = pick(0xffffff, 0x30302e);
        let soft = pick(0x6b6a64, 0xa6a39a);
        let faint = pick(0x7a786f, 0x8f8c84);
        let clay = pick(0xb4532f, 0xd97757);
        Self {
            background: canvas,
            foreground: pick(0x1f1e1d, 0xf5f4ee),
            card: raised,
            popover: raised,
            bubble: pick(0xf0eee6, 0x1c1b1a),
            // Seen through, so that they show on cards and menus as well as on the page.
            muted: showing(canvas, pick(0xf0eee6, 0x2d2c2a), 0.08),
            muted_foreground: soft,
            meta: soft,
            accent: showing(canvas, pick(0xf0eee6, 0x34332f), 0.08),
            border: pick(0xe5e3d9, 0x3a3935),
            input: pick(0xd6d3c7, 0x4a4843),
            primary: pick(0x2b2a27, 0xe8e6dc),
            primary_text: pick(0x9a4a2e, 0xe8a48c),
            primary_hover: pick(0x3d3c38, 0xf5f4ee),
            primary_subtle: alpha(clay, 0.18),
            primary_foreground: pick(0xfaf9f5, 0x1f1e1d),
            sidebar: pick(0xf5f4ed, 0x1f1e1d),
            sidebar_control: pick(0xebe9df, 0x2b2a27),
            sidebar_icon: faint,
            sidebar_foreground: pick(0x1f1e1d, 0xf0eee6),
            sidebar_muted: pick(0x6b6a64, 0x9c9a92),
            sidebar_line: pick(0xe8e6dc, 0x2f2e2b),
            sidebar_stage: pick(0xf5f4ed, 0x1f1e1d),
            row_hover: pick(0xebe9df, 0x2b2a27),
            row_active: pick(0xe5e3d9, 0x33322e),
            row_ring: Color::TRANSPARENT,
            error: pick(0xd93a35, 0xe5534b),
            error_surface: pick(0xfbeae8, 0x3b2523),
            error_text: pick(0xb42318, 0xf28b82),
            warning: pick(0xc98a1b, 0xd4a23c),
            warning_text: pick(0x8a5a00, 0xe6c27a),
            // A step darker than usual by day: the picked row is darker here than the white one.
            success_text: pick(0x016630, 0x05df72),
            ..if dark { Tokens::dark() } else { Tokens::light() }
        }
    }

    /// The look for a theme id: Polaris's own tokens, or a built-in palette.
    pub fn themed(id: &str, dark: bool) -> Self {
        let base = if dark { Tokens::dark() } else { Tokens::light() };
        match crate::palettes::THEMES.iter().find(|p| p.0 == id) {
            Some((_, _, light, night)) => base.with_colors(&palette_colors(if dark { night } else { light })),
            None => base,
        }
    }

    /// A user's theme over the Polaris look; roles it leaves out keep ours.
    pub fn custom(theme: &polaris_core::themes::CustomTheme, dark: bool) -> Self {
        let dark = theme.only_dark.unwrap_or(dark);
        let base = if dark { Tokens::dark() } else { Tokens::light() };
        let mut colors = base.colors();
        colors.extend(if dark { &theme.dark } else { &theme.light }.clone());
        base.with_colors(&colors)
    }

    /// These tokens as theme colors by role (translucent ones flattened).
    pub fn colors(&self) -> Colors {
        let flat = |c: Color| {
            let c = mix(self.background, c, c.a);
            let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            b(c.r) << 16 | b(c.g) << 8 | b(c.b)
        };
        [
            ("canvas", self.background),
            ("surface", self.card),
            ("surfaceRaised", self.card),
            ("text", self.foreground),
            ("mutedForeground", self.muted_foreground),
            ("border", self.border),
            ("input", self.input),
            ("accent", self.primary_text),
            ("messageAction", self.primary),
            ("messageActionHover", self.primary_hover),
            ("messageActionForeground", self.primary_foreground),
            ("sidebar", self.sidebar),
            ("sidebarRowHover", self.row_hover),
            ("sidebarRowActive", self.row_active),
            ("error", self.error),
            ("errorSurface", self.error_surface),
            ("warning", self.warning),
        ]
        .into_iter()
        .map(|(k, c)| (k.to_owned(), flat(c)))
        .collect()
    }

    fn with_colors(self, c: &Colors) -> Self {
        let get = |role: &str, or: Color| c.get(role).copied().map(hex).unwrap_or(or);
        let dark = self.dark;
        let text = get("text", self.foreground);
        let raised = get("surfaceRaised", self.card);
        let accent = get("accent", self.primary_text);
        let action = get("messageAction", self.primary);
        let canvas = get("canvas", self.background);
        let soft = get("mutedForeground", self.muted_foreground);
        Self {
            background: canvas,
            foreground: text,
            card: if dark { raised } else { get("surface", self.card) },
            popover: raised,
            bubble: mix(canvas, text, if dark { 0.04 } else { 0.05 }),
            muted: alpha(text, 0.03),
            muted_foreground: soft,
            meta: soft,
            accent: alpha(text, if dark { 0.04 } else { 0.05 }),
            border: alpha(get("border", self.border), 0.7),
            input: get("input", self.input),
            primary: action,
            primary_text: accent,
            primary_hover: get("messageActionHover", action),
            primary_subtle: alpha(accent, 0.18),
            primary_foreground: ink_on(action, get("messageActionForeground", self.primary_foreground)),
            sidebar: get("sidebar", self.sidebar),
            sidebar_control: alpha(text, 0.03),
            sidebar_icon: mix(get("sidebar", self.sidebar), soft, 0.6),
            sidebar_foreground: text,
            sidebar_muted: soft,
            sidebar_line: if dark { alpha(text, 0.078) } else { get("border", self.border) },
            sidebar_stage: get("sidebar", self.sidebar),
            row_hover: get("sidebarRowHover", self.row_hover),
            row_active: get("sidebarRowActive", self.row_active),
            row_ring: Color::TRANSPARENT,
            error: get("error", self.error),
            error_surface: get("errorSurface", self.error_surface),
            warning: get("warning", self.warning),
            ..self
        }
    }

    /// Lines that came, and how many (`--diff-addition`).
    pub fn added(&self) -> Color {
        match (self.changes, self.dark) {
            (DiffColors::RedGreen, _) => self.success,
            (DiffColors::BlueOrange, true) => oklch(0.707, 0.165, 254.624),
            (DiffColors::BlueOrange, false) => oklch(0.546, 0.245, 262.881),
        }
    }

    /// Lines that went (`--diff-deletion`).
    pub fn removed(&self) -> Color {
        match (self.changes, self.dark) {
            (DiffColors::RedGreen, _) => self.error,
            (DiffColors::BlueOrange, true) => oklch(0.75, 0.183, 55.934),
            (DiffColors::BlueOrange, false) => oklch(0.646, 0.222, 41.116),
        }
    }

    pub fn iced_theme(&self) -> iced::Theme {
        iced::Theme::custom(
            if self.dark { "Polaris Dark" } else { "Polaris Light" }.to_string(),
            iced::theme::Palette {
                background: self.background,
                text: self.foreground,
                primary: self.primary,
                success: self.success,
                warning: self.warning,
                danger: self.error,
            },
        )
    }
}

/// WCAG contrast of `over` (flattened) on `under`.
pub(crate) fn contrast(over: Color, under: Color) -> f32 {
    let lum = |c: Color| {
        let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    };
    let (a, b) = (lum(mix(under, over, over.a)), lum(under));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The words on a button filled with `fill`: the theme's own color, unless it all but vanishes
/// there (white on white); then black or white, whichever reads better.
fn ink_on(fill: Color, own: Color) -> Color {
    if contrast(own, fill) >= 2.0 {
        return own;
    }
    let (dark, light) = (hex(0x18181b), Color::WHITE);
    if contrast(dark, fill) > contrast(light, fill) { dark } else { light }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_thins_surfaces_and_not_words() {
        let t = Tokens::light();
        let g = t.glass(0.5);
        assert_eq!((g.card.a, g.muted.a, g.bubble.a), (0.5, 0.5, 0.5));
        assert_eq!(g.popover.a, OVER_TEXT, "a menu over the page stays readable");
        let over = t.glass_over(0.5);
        assert_eq!((over.card.a, over.popover.a), (OVER_TEXT, OVER_TEXT), "and so does a dialog");
        assert_eq!((t.glass_over(0.9).card.a, t.glass(0.9).popover.a), (0.9, 0.9), "a more solid window has them as solid as itself");
        assert_eq!((g.foreground, g.background, g.sidebar), (t.foreground, t.background, t.sidebar));
        // Already translucent colors get thinner, never more solid.
        assert!(Tokens::dark().glass(0.5).muted.a < Tokens::dark().muted.a);
    }

    #[test]
    fn contrast_moves_words_and_lines() {
        for t in [Tokens::light(), Tokens::dark()] {
            // How far a color is from the page it is on.
            let far = |c: Color, on: Color| (c.r - on.r).abs() + (c.g - on.g).abs() + (c.b - on.b).abs();
            let (less, more, all) = (t.contrast(50), t.contrast(130), t.contrast(200));
            for word in [|t: &Tokens| (t.foreground, t.background), |t: &Tokens| (t.muted_foreground, t.background), |t: &Tokens| (t.meta, t.background), |t: &Tokens| (t.sidebar_muted, t.sidebar)] {
                let [a, b, c] = [&less, &t, &more].map(word).map(|(c, on)| far(c, on));
                assert!(a < b && b <= c, "{a} {b} {c}");
                assert_eq!(word(&all).0, if t.dark { Color::WHITE } else { Color::BLACK });
            }
            // A line is a veil in the dark and solid in the light: what counts is how it looks on the page.
            let [a, b, c, d] = [&less, &t, &more, &all].map(|t| far(mix(t.background, t.border, t.border.a), t.background));
            assert!(a < b && b < c && c < d && all.border.a <= 1.0, "{a} {b} {c} {d}");
            assert_eq!((t.contrast(100).foreground, t.contrast(100).border), (t.foreground, t.border));
            assert_eq!((all.background, all.primary, all.error), (t.background, t.primary, t.error), "surfaces and states stay");
        }
    }

    #[test]
    fn text_and_states_stay_readable() {
        for t in [Tokens::light(), Tokens::dark(), Tokens::light().icy(), Tokens::dark().icy(), Tokens::calm(false), Tokens::calm(true)] {
            for under in [t.background, t.card, t.popover, mix(t.sidebar, t.row_active, t.row_active.a)] {
                assert!(contrast(t.foreground, under) > 11.0, "text on {under:?}");
                // Words in a state's color are the web's `*-foreground` roles.
                for (name, c) in [("error", t.error_text), ("success", t.success_text), ("warning", t.warning_text), ("info", t.info_text), ("attention", t.attention), ("plan", t.plan), ("link", t.primary_text)] {
                    assert!(contrast(c, under) >= 4.5, "{name} on {under:?} in dark {}: {}", t.dark, contrast(c, under));
                }
                // The web's own muted gray: readable, a little under AA on the selected row.
                assert!(contrast(t.muted_foreground, under) >= 4.0, "muted on {under:?}: {}", contrast(t.muted_foreground, under));
            }
            assert!(contrast(t.primary_foreground, t.primary) >= 4.5, "button label");
        }
    }

    #[test]
    fn calm_mode_is_paper_and_charcoal() {
        let near = |a: Color, b: Color| [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(a, b)| (a - b).abs() < 0.003);
        for (t, canvas, hovered) in [(Tokens::calm(false), 0xfaf9f5, 0xf0eee6), (Tokens::calm(true), 0x262624, 0x34332f)] {
            assert_eq!(t.background, hex(canvas));
            assert!(near(mix(t.background, t.accent, t.accent.a), hex(hovered)), "{:?}", mix(t.background, t.accent, t.accent.a));
            // What is seen through shows on a card, too.
            let on_card = mix(t.card, t.accent, t.accent.a);
            assert!(!near(on_card, t.card) && contrast(t.foreground, on_card) > 9.0);
            // Quiet words on the page, on what is a shade darker, and in the sidebar.
            for (ink, under) in [(t.muted_foreground, t.background), (t.muted_foreground, mix(t.background, t.muted, t.muted.a)), (t.sidebar_muted, t.sidebar), (t.foreground, t.bubble)] {
                assert!(contrast(ink, under) >= 4.5, "{ink:?} on {under:?}: {}", contrast(ink, under));
            }
            assert!(contrast(t.sidebar_icon, t.sidebar) >= 3.0, "icons");
        }
    }

    #[test]
    fn changes_can_be_told_apart_without_red_and_green() {
        for mut t in [Tokens::light(), Tokens::dark()] {
            assert_eq!((t.added(), t.removed()), (t.success, t.error));
            t.changes = DiffColors::BlueOrange;
            for (name, c) in [("added", t.added()), ("removed", t.removed())] {
                assert!(contrast(c, t.background) >= 3.0, "{name} in dark {}: {}", t.dark, contrast(c, t.background));
            }
            assert!(t.added().b > t.removed().b + 0.5, "one is blue, the other is not");
        }
    }

    #[test]
    fn a_button_never_has_words_in_its_own_color() {
        let base = Tokens::dark();
        let with = |fill: u32, ink: u32| base.with_colors(&Colors::from([("messageAction".to_owned(), fill), ("messageActionForeground".to_owned(), ink)])).primary_foreground;
        assert_eq!(with(0xffffff, 0xffffff), hex(0x18181b), "white on white");
        assert_eq!(with(0x111111, 0x000000), Color::WHITE, "black on black");
        assert_eq!(with(0x007955, 0xfff0e0), hex(0xfff0e0), "a color that reads is the theme's own");
        for (id, ..) in crate::palettes::THEMES {
            for dark in [false, true] {
                let t = Tokens::themed(id, dark);
                assert!(contrast(t.primary_foreground, t.primary) >= 2.0, "{id} dark {dark}");
            }
        }
    }

    #[test]
    fn a_theme_fills_every_new_role() {
        for (id, ..) in crate::palettes::THEMES {
            for dark in [false, true] {
                let t = Tokens::themed(id, dark);
                assert!(t.popover.a == 1.0 && t.bubble.a == 1.0 && t.meta.a == 1.0, "{id}");
                for t in [t, t.icy()] {
                    assert!(contrast(t.foreground, t.bubble) >= 4.5, "{id} dark {dark}: message {}", contrast(t.foreground, t.bubble));
                }
            }
        }
    }

    #[test]
    fn oklch_matches_css() {
        // oklch(0.5 0.125 168) is a dark teal-green; sanity-check the channels.
        let c = oklch(0.5, 0.125, 168.0);
        assert!(c.g > c.r && c.g > c.b, "{c:?}");
        assert!(c.g < 0.6 && c.r < 0.1);
        // White stays white.
        let w = oklch(1.0, 0.0, 0.0);
        assert!((w.r - 1.0).abs() < 0.01 && (w.g - 1.0).abs() < 0.01);
    }
}

/// A colour per agent of a thread, so their tabs and messages are easy to tell apart.
/// The first is the theme's primary; the rest turn its hue by the golden angle, keeping
/// its lightness and saturation, so every theme gets its own matching set.
pub fn lane(t: Tokens, i: usize) -> Color {
    if i == 0 {
        return t.primary_text;
    }
    let (h, s, l) = to_hsl(t.primary_text);
    crate::fx::hsl(h + i as f32 * 137.5, s.max(0.45), l.clamp(0.45, 0.7))
}

/// `c` as hue (degrees), saturation and lightness.
pub(crate) fn to_hsl(c: Color) -> (f32, f32, f32) {
    let (max, min) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if max == c.r {
        60.0 * ((c.g - c.b) / d).rem_euclid(6.0)
    } else if max == c.g {
        60.0 * ((c.b - c.r) / d + 2.0)
    } else {
        60.0 * ((c.r - c.g) / d + 4.0)
    };
    (h, s, l)
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    #[test]
    fn hsl_round_trips() {
        for c in [Color::from_rgb(0.2, 0.7, 0.4), Color::from_rgb(0.9, 0.3, 0.1), Color::from_rgb(0.3, 0.3, 0.8)] {
            let (h, s, l) = to_hsl(c);
            let back = crate::fx::hsl(h, s, l);
            assert!((back.r - c.r).abs() < 0.01 && (back.g - c.g).abs() < 0.01 && (back.b - c.b).abs() < 0.01, "{c:?} → {back:?}");
        }
    }
}
