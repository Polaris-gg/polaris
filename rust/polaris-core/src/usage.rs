//! Claude subscription usage: how much of the 5-hour session and the weekly
//! limit is used. Same read Claude Code's own `/usage` does: the OAuth token in
//! `~/.claude/.credentials.json` is sent to Anthropic's usage endpoint, nowhere
//! else. `curl` does the HTTPS (no extra crate); the token goes over stdin so it
//! never shows up in the process list. Read-only: the token file is not changed,
//! and an expired token is reported, not refreshed (Claude Code refreshes it).

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub label: String,
    /// 0..=100.
    pub used: f32,
    /// Unix seconds.
    pub resets_at: Option<u64>,
    /// How long it is, in minutes, where that is known.
    pub minutes: Option<u64>,
}

/// Five hours and a week, in minutes: how long the usual limits are.
pub const SESSION: u64 = 5 * 60;
pub const WEEK: u64 = 7 * 24 * 60;

/// How a limit is spent, against the clock (`LimitPace` in the Electron app).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Faster than the window goes by: it may run dry first.
    Ahead,
    On,
    Under,
}

impl Window {
    /// Whole percent left.
    pub fn left(&self) -> u32 {
        (100.0 - self.used.clamp(0.0, 100.0)).round() as u32
    }

    /// How much of the window has gone by at `now`, 0 to 1; `None` where its length or its
    /// reset is not known.
    pub fn elapsed(&self, now: u64) -> Option<f32> {
        let length = self.minutes.filter(|m| *m > 0)? * 60;
        let to_go = self.resets_at?.saturating_sub(now).min(length);
        Some(1.0 - to_go as f32 / length as f32)
    }

    /// Spent evenly, a limit has as much left as its window has time left; within five points
    /// of that it is on pace.
    pub fn pace(&self, now: u64) -> Option<Pace> {
        let gap = self.used - self.elapsed(now)? * 100.0;
        Some(if gap > 5.0 {
            Pace::Ahead
        } else if gap < -5.0 {
            Pace::Under
        } else {
            Pace::On
        })
    }

    /// "resets in 2h 13m"; `None` where no reset is known.
    pub fn resets_in(&self, now: u64) -> Option<String> {
        let to_go = self.resets_at?.checked_sub(now).filter(|s| *s > 0);
        Some(to_go.map_or_else(|| "resets now".to_owned(), |s| format!("resets in {}", duration(s))))
    }
}

/// "2h 13m", "3d 4h", "12m" (`formatDuration`).
fn duration(secs: u64) -> String {
    let (days, hours, minutes) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    pub fetched_at: u64,
}

fn credentials_path() -> PathBuf {
    let home = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::platform::home().join(".claude"));
    home.join(".credentials.json")
}

/// What Claude Code keeps of its sign-in in this file. On a Mac that is in the Keychain, so there
/// a computer that has Claude Code still has no file.
fn signed_in(file: &Path) -> Result<String> {
    std::fs::read_to_string(file).map_err(|e| {
        if e.kind() != std::io::ErrorKind::NotFound {
            return anyhow!(e).context("Could not read Claude Code's sign-in");
        }
        let in_use = file.parent().is_some_and(Path::is_dir);
        anyhow!(if cfg!(target_os = "macos") && in_use {
            "Claude Code keeps its sign-in in the Mac's Keychain, so its limits cannot be shown here."
        } else {
            "Sign in to Claude Code to see its limits here."
        })
    })
}

pub async fn fetch() -> Result<Usage> {
    let raw = signed_in(&credentials_path())?;
    let creds: Value = serde_json::from_str(&raw).context("Could not read Claude Code's credentials")?;
    let oauth = &creds["claudeAiOauth"];
    let token = oauth["accessToken"].as_str().context("Claude Code is signed in without a subscription (no usage to show)")?;
    if let Some(exp) = oauth["expiresAt"].as_u64() && exp / 1000 < crate::model::now_secs() {
        bail!("The Claude sign-in has expired. Run Claude Code once to refresh it.");
    }
    let plan = oauth["subscriptionType"].as_str().map(str::to_owned);
    let (code, body) = get_with_token(
        token,
        "https://api.anthropic.com/api/oauth/usage",
        &["anthropic-beta: oauth-2025-04-20"],
        "Claude Code",
    )
    .await?;
    if code != "200" {
        bail!("Anthropic answered {code} for the usage request");
    }
    parse(&body, plan)
}

/// A read-only HTTPS GET with a bearer token, through `curl`: returns the
/// status code and body.
pub(crate) async fn get_with_token(token: &str, url: &str, headers: &[&str], owner: &str) -> Result<(String, String)> {
    // The token goes into a curl config file on stdin: a quote, backslash or
    // line break in it would end the header and add options of its own.
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') {
        bail!("{owner}'s sign-in token looks malformed. Sign in again.");
    }
    let mut config = format!("header = \"Authorization: Bearer {token}\"\nheader = \"Accept: application/json\"\n");
    for h in headers {
        config.push_str(&format!("header = \"{h}\"\n"));
    }
    let mut child = crate::platform::acmd("curl")
        // `-q` first: ignore ~/.curlrc. `--proto =https`: never follow a redirect to another scheme.
        .args(["-q", "-sS", "-m", "15", "--proto", "=https", "--config", "-", "-w", "\n%{http_code}", url])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("curl is needed to read usage and was not found")?;
    child.stdin.take().context("curl stdin")?.write_all(config.as_bytes()).await?;
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        bail!("Could not reach {url} ({})", String::from_utf8_lossy(&out.stderr).trim());
    }
    let body = String::from_utf8_lossy(&out.stdout);
    let (json, code) = body.rsplit_once('\n').unwrap_or((&body, ""));
    Ok((code.trim().to_owned(), json.to_owned()))
}

pub fn parse(json: &str, plan: Option<String>) -> Result<Usage> {
    let v: Value = serde_json::from_str(json).context("Unexpected usage response")?;
    let mut windows: Vec<Window> = v["limits"].as_array().into_iter().flatten().filter_map(limit).collect();
    if windows.is_empty() {
        // An answer without that list names its windows one by one.
        for (key, label, minutes) in [
            ("five_hour", "Session", SESSION),
            ("seven_day", "Weekly", WEEK),
            ("seven_day_sonnet", "Weekly · Sonnet", WEEK),
            ("seven_day_opus", "Weekly · Opus", WEEK),
        ] {
            let w = &v[key];
            if let Some(used) = w["utilization"].as_f64() {
                windows.push(Window {
                    label: label.to_owned(),
                    used: (used as f32).clamp(0.0, 100.0),
                    resets_at: w["resets_at"].as_str().and_then(parse_iso),
                    minutes: Some(minutes),
                });
            }
        }
    }
    if windows.is_empty() {
        bail!("No usage limits reported for this account");
    }
    Ok(Usage { plan, windows, fetched_at: crate::model::now_secs() })
}

/// One of the answer's `limits`: the session's, the week's, or the week's of one model.
fn limit(l: &Value) -> Option<Window> {
    let (label, minutes) = match l["kind"].as_str()? {
        "session" => ("Session".to_owned(), SESSION),
        "weekly_all" => ("Weekly".to_owned(), WEEK),
        "weekly_scoped" => (format!("Weekly · {}", l["scope"]["model"]["display_name"].as_str()?), WEEK),
        _ => return None,
    };
    let used = (l["percent"].as_f64()? as f32).clamp(0.0, 100.0);
    Some(Window { label, used, resets_at: l["resets_at"].as_str().and_then(parse_iso), minutes: Some(minutes) })
}

/// `2026-11-12T21:20:00.489985+00:00` to unix seconds.
pub(crate) fn parse_iso(s: &str) -> Option<u64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time: String = rest.chars().take(8).collect();
    let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
    let (hh, mm, ss) = (t.next()??, t.next()??, t.next()??);
    let tail = &rest[8.min(rest.len())..];
    let tail = tail.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match tail.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let (oh, om) = tail[1..].split_once(':').unwrap_or((&tail[1..], "0"));
            let secs = oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60;
            if sign == '+' { secs } else { -secs }
        }
        _ => 0,
    };
    let days = crate::calendar::day(y, m, day)?;
    (days * 86_400).checked_add_signed(hh * 3600 + mm * 60 + ss - offset)
}

/// Unix seconds to ISO 8601 (UTC), for tests that need a recent timestamp.
#[cfg(test)]
pub(crate) fn tests_iso(secs: u64) -> String {
    let rest = secs % 86_400;
    let (year, month, day) = crate::calendar::civil(secs / 86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.000Z", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_sign_in_the_words_say_what_to_do() {
        let dir = std::env::temp_dir().join(format!("polaris-sign-in-{}", std::process::id()));
        let file = dir.join(".credentials.json");
        assert_eq!(signed_in(&file).unwrap_err().to_string(), "Sign in to Claude Code to see its limits here.");
        std::fs::create_dir_all(&dir).unwrap();
        let why = format!("{:#}", signed_in(&file).unwrap_err());
        assert_eq!(why.contains("Keychain"), cfg!(target_os = "macos"), "{why}");
        assert!(!why.contains("os error"), "{why}");
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(signed_in(&file).unwrap(), "{}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn iso_to_unix() {
        assert_eq!(parse_iso("1970-01-02T00:00:00+00:00"), Some(86_400));
        assert_eq!(parse_iso("2026-11-12T21:20:00.489985+00:00"), parse_iso("2026-11-12T21:20:00+00:00"));
        assert_eq!(parse_iso("2000-03-01T01:00:00+01:00"), Some(951_868_800));
    }

    #[test]
    fn reads_windows() {
        let j = r#"{"five_hour":{"utilization":87.0,"resets_at":"2026-11-12T21:20:00.489985+00:00"},"seven_day":{"utilization":21.0,"resets_at":null},"seven_day_opus":null}"#;
        let u = parse(j, None).unwrap();
        assert_eq!(u.windows.len(), 2);
        assert_eq!(u.windows[0].used, 87.0);
        assert!(u.windows[0].resets_at.is_some() && u.windows[1].resets_at.is_none());
    }

    #[test]
    fn a_list_of_limits_names_the_model_a_week_is_for() {
        let j = r#"{"five_hour":{"utilization":24.0},"seven_day":{"utilization":12.0},"limits":[
            {"kind":"session","percent":24,"resets_at":"2026-12-28T07:10:00+00:00","scope":null},
            {"kind":"weekly_all","percent":12,"resets_at":null,"scope":null},
            {"kind":"weekly_scoped","percent":10,"resets_at":null,"scope":{"model":{"id":null,"display_name":"Fable"},"surface":null}},
            {"kind":"weekly_scoped","percent":10,"scope":{"model":null}},
            {"kind":"something_new","percent":1}]}"#;
        let all = parse(j, None).unwrap().windows;
        let told: Vec<_> = all.iter().map(|w| (w.label.as_str(), w.left(), w.minutes)).collect();
        assert_eq!(told, [("Session", 76, Some(300)), ("Weekly", 88, Some(10_080)), ("Weekly · Fable", 90, Some(10_080))]);
    }

    #[test]
    fn a_limit_is_held_against_the_clock() {
        let w = |used: f32, to_go: Option<u64>, minutes: Option<u64>| Window { label: "Session".into(), used, resets_at: to_go.map(|s| 1_000_000 + s), minutes };
        let now = 1_000_000;
        let half = Some(150 * 60);
        assert_eq!(w(50.0, half, Some(300)).elapsed(now), Some(0.5));
        assert_eq!([40.0, 46.0, 54.0, 60.0].map(|used| w(used, half, Some(300)).pace(now).unwrap()), [Pace::Under, Pace::On, Pace::On, Pace::Ahead]);
        assert_eq!((w(5.0, None, Some(300)).pace(now), w(5.0, half, None).pace(now)), (None, None));
        assert_eq!(w(5.0, Some(9_999_999), Some(300)).elapsed(now), Some(0.0), "a reset further off than the window is long");
        assert_eq!([12 * 60, 2 * 3600 + 13 * 60, 3 * 86_400 + 4 * 3600 + 59].map(|s| w(0.0, Some(s), None).resets_in(now).unwrap()), ["resets in 12m", "resets in 2h 13m", "resets in 3d 4h"]);
        assert_eq!(w(0.0, Some(0), None).resets_in(now).as_deref(), Some("resets now"));
        assert_eq!(w(0.0, None, None).resets_in(now), None);
    }
}
