//! The limits of every agent on the dashboard's tile (the composer has its own card: `meters.rs`).

use crate::app::*;
use crate::popups::ago_long;
use crate::theme::Tokens;
use crate::uifont::{Wrapping, text};
use crate::view::*;
use iced::widget::{Column, container, row};
use iced::{Alignment, Color};
use polaris_core::discord::fmt_tokens;
use polaris_core::model::now_secs;
use polaris_core::usage::Window;

impl App {
    /// How tall the dashboard's usage row has to be to show every limit.
    pub fn limit_height(&self, t: Tokens) -> f32 {
        let count = |w: &[Window]| if w.is_empty() { 0 } else { w.len() + 1 };
        let opencode = self.opencode.as_ref().and_then(|o| o.as_ref().ok());
        let rows = self.usage.as_ref().map_or(0, |u| count(&u.windows))
            + self.antigravity.as_ref().and_then(|a| a.as_ref().ok()).map_or(0, |w| count(w))
            + self.codex_limits.as_ref().and_then(|a| a.as_ref().ok()).map_or(0, |w| count(w))
            + opencode.map_or(0, |u| count(&u.go) + 1);
        (110.0 + rows.max(1) as f32 * (t.s(11.0) * 1.35 + 6.0)).max(250.0)
    }

    /// One aligned grid of what is left, per agent (`UsageTile.tsx`).
    pub fn limit_grid(&self, t: Tokens) -> El<'_> {
        let claude = Color::from_rgb8(0xd9, 0x77, 0x57);
        let mut groups: Vec<(&str, Color, &[Window])> = vec![];
        if let Some(u) = &self.usage {
            groups.push(("Claude", claude, &u.windows));
        }
        if let Some(Ok(w)) = &self.codex_limits {
            groups.push(("Codex", t.foreground, w));
        }
        if let Some(Ok(w)) = &self.antigravity {
            groups.push(("Antigravity", t.foreground, w));
        }
        if let Some(Ok(u)) = &self.opencode
            && !u.go.is_empty()
        {
            groups.push(("OpenCode", t.foreground, &u.go));
        }
        let mut col = Column::new().spacing(6);
        for (name, color, windows) in &groups {
            col = col.push(text((*name).to_owned()).size(t.s(11.0)).color(t.muted_foreground));
            for w in windows.iter() {
                let left = (100.0 - w.used).clamp(0.0, 100.0);
                let low = left < 20.0;
                let ink = if low { t.error } else { *color };
                col = col.push(
                    row![
                        text(w.label.clone()).size(t.s(11.0)).color(t.muted_foreground).width(t.s(136.0)).wrapping(Wrapping::None),
                        crate::dashboard::bar(t, left / 100.0, ink, 6.0),
                        container(text(format!("{left:.0}%")).size(t.s(11.0)).color(if low { t.error } else { t.foreground })).align_right(t.s(34.0)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }
        if let Some(Ok(u)) = &self.opencode {
            col = col.push(text(format!("OpenCode · {} tokens in 30 days", fmt_tokens(u.tokens))).size(t.s(11.0)).color(t.muted_foreground));
        }
        if groups.is_empty() {
            let why = self.usage_error.clone().unwrap_or_else(|| "Reading usage…".into());
            col = col.push(text(why).size(t.s(12.0)).color(t.muted_foreground));
        }
        col.into()
    }

    pub fn updated_line(&self) -> String {
        match self.usage.as_ref().map(|u| now_secs().saturating_sub(u.fetched_at)) {
            Some(a) if a < 5 => "Updated just now".into(),
            Some(a) => format!("Claude updated {} ago", ago_long(a)),
            None => String::new(),
        }
    }
}
