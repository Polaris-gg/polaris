//! Speaking instead of typing (the Electron app's `polaris/voice` and `polarisVoiceHttp.ts`): what
//! the microphone heard (`voice/ear.rs`) goes to a server that writes it down, one that speaks as
//! OpenAI's does or the app Clide on this computer, and the words come back. A recording is there
//! for that one request only. No key, no recording and nothing that was said goes into a log.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

mod clide;
mod ear;

pub use clide::{Dictation, follow};
pub use ear::{Deaf, Ear};

/// Samples a second, of one channel: what the models are trained on.
pub const RATE: u32 = 16_000;

/// A shorter recording was a slip of the finger.
const LEAST: Duration = Duration::from_millis(300);

/// Clide does not take more, and more than ten minutes of it is no prompt.
const MOST: usize = 25 << 20;

/// So long a server may think about it.
const PATIENCE: &str = "120";

/// The recordings that are on their way, in Polaris's folder.
const CLIP: &str = "voice-clip-";

/// Who writes down what is said, and how. All of it can be changed in the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    /// The composer has a button for it.
    pub on: bool,
    /// Clide does it, not a server.
    pub clide: bool,
    /// Where Clide's local API is. 0: not said yet.
    pub port: u16,
    /// `http://localhost:8080/v1`, and the model it should use (`whisper-1` if none is named).
    pub server: String,
    pub model: String,
    /// "en". Without one it finds out by itself.
    pub language: String,
}

/// The keys for them. They are never in the file with the settings.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub clide: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server: String,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keys {{ clide: {}, server: {} }}", !self.clide.is_empty(), !self.server.is_empty())
    }
}

/// The file with the keys, which only its owner can read.
pub const KEYS: &str = "voice-keys.json";

impl Keys {
    pub fn read(dir: &Path) -> Keys {
        std::fs::read(dir.join(KEYS)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        if *self == Keys::default() {
            return match std::fs::remove_file(dir.join(KEYS)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        crate::store::private_dir(dir)?;
        crate::store::write_private(&dir.join(KEYS), &serde_json::to_vec(self)?)
    }

    pub fn of(&self, voice: &Voice) -> &str {
        if voice.clide { &self.clide } else { &self.server }
    }
}

impl Voice {
    pub(crate) fn is_default(&self) -> bool {
        *self == Voice::default()
    }

    /// What has to be said in the settings before anybody can write something down.
    pub fn missing(&self) -> Option<String> {
        self.address().err().map(|e| e.to_string())
    }

    /// Where a recording goes, or what is missing for that.
    fn address(&self) -> Result<String> {
        if self.clide {
            ensure!(self.port != 0, "Set Clide's Local API port in Settings.");
            // (By its number: `localhost` can be another computer.)
            return Ok(format!("http://127.0.0.1:{}/v1/audio/transcriptions", self.port));
        }
        let said = "Set an http(s) transcription server URL in Settings.";
        let server = self.server.trim();
        let (way, rest) = server.split_once("://").context(said)?;
        let rest = rest.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
        let host = rest.split('/').next().unwrap_or_default();
        // A name and a password in it would be shown with it.
        let odd = |c: char| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\' | '{' | '}' | '[' | ']');
        ensure!((way.eq_ignore_ascii_case("http") || way.eq_ignore_ascii_case("https")) && !host.is_empty() && !host.contains('@') && !rest.replace("[::1]", "").contains(odd), said);
        Ok(format!("{}://{rest}/audio/transcriptions", way.to_ascii_lowercase()))
    }
}

/// How loud a piece of a recording is, from 0 to 1, as the glow shows it.
pub fn loudness(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|s| (f64::from(*s) / 32768.0).powi(2)).sum();
    ((sum / samples.len() as f64).sqrt() as f32 * 5.0).min(1.0)
}

/// Whether there is enough of it to be a word.
pub fn is_slip(samples: &[i16]) -> bool {
    samples.len() < (RATE as f32 * LEAST.as_secs_f32()) as usize
}

/// A recording as a file.
fn wave(samples: &[i16]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend(b"RIFF");
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    // Plain numbers, one channel.
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(bytes.to_le_bytes());
    samples.iter().for_each(|s| out.extend(s.to_le_bytes()));
    out
}

/// A recording on its way. It is gone when nobody needs it any more, whatever happened.
struct Clip(PathBuf);

impl Clip {
    fn new(dir: &Path, bytes: &[u8]) -> std::io::Result<Clip> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        crate::store::private_dir(dir)?;
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let clip = Clip(dir.join(format!("{CLIP}{}-{n}.wav", std::process::id())));
        crate::store::write_private(&clip.0, bytes)?;
        Ok(clip)
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(crate) fn is_clip(name: &str) -> bool {
    name.starts_with(CLIP)
}

/// Removes recordings that a Polaris left behind which ended while one was on its way.
pub fn forget(dir: &Path) {
    for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if is_clip(&file.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// A value in a file of settings for `curl`.
fn quoted(words: &str) -> String {
    let mut out = String::from("\"");
    for c in words.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What was said in a recording. `dir`: Polaris's folder, where it lies until the answer is there.
/// An error says why there is none, in words for the user.
pub async fn write_down(voice: &Voice, key: &str, samples: &[i16], dir: &Path) -> Result<String> {
    ensure!(!samples.is_empty(), "Nothing was recorded.");
    ensure!(samples.len() * 2 <= MOST - 44, "The recording is longer than the 25 MB upload cap.");
    ensure!(key.chars().all(|c| c.is_ascii_graphic()), "The key for it has signs in it that a key cannot have. Paste it again in Settings.");
    let address = voice.address()?;
    let clip = Clip::new(dir, &wave(samples)).context("The recording could not be kept for the request")?;
    // `curl` reads a name in quotes with its own signs for those in it.
    let file = clip.0.display().to_string().replace('\\', if cfg!(windows) { "/" } else { "\\\\" }).replace('"', "\\\"");
    let mut asked = format!("url = {}\nform = {}\nform-string = \"response_format=json\"\nheader = \"Expect:\"\n", quoted(&address), quoted(&format!("file=@\"{file}\";filename=clip.wav;type=audio/wav")));
    if !voice.clide {
        let model = voice.model.trim();
        asked.push_str(&format!("form-string = {}\n", quoted(&format!("model={}", if model.is_empty() { "whisper-1" } else { model }))));
    }
    if !voice.language.trim().is_empty() {
        asked.push_str(&format!("form-string = {}\n", quoted(&format!("language={}", voice.language.trim()))));
    }
    if !key.is_empty() {
        asked.push_str(&format!("header = {}\n", quoted(&format!("Authorization: Bearer {key}"))));
    }
    let mut child = crate::platform::acmd("curl")
        // `-q` first: ignore ~/.curlrc. The key goes over stdin, so that nobody sees it in a list of programs.
        .args(["-q", "-sS", "-m", PATIENCE, "--proto", "=http,https", "--config", "-", "-w", "\n%{http_code}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("curl is needed for that and was not found")?;
    child.stdin.take().context("curl's input")?.write_all(asked.as_bytes()).await?;
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        match (out.status.code(), voice.clide) {
            // Nobody answers there, or there is no such computer.
            (Some(6 | 7), true) => bail!("Clide is not running, or its Local API is off."),
            (Some(6 | 7), false) => bail!("The transcription server is not reachable."),
            (Some(28), _) => bail!("The transcription server did not answer in time."),
            _ => bail!("Could not reach the transcription server."),
        }
    }
    answer(&String::from_utf8_lossy(&out.stdout))
}

/// The words in an answer, which ends with its number.
fn answer(text: &str) -> Result<String> {
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", text));
    let body = serde_json::from_str::<serde_json::Value>(body).unwrap_or_default();
    if !code.trim().starts_with('2') {
        let said = body["error"]["message"].as_str().or(body["error"].as_str()).map(|said| crate::provider::short(said, 300));
        bail!(said.filter(|said| !said.trim().is_empty()).unwrap_or_else(|| format!("The transcription server answered {}.", code.trim())));
    }
    Ok(body["text"].as_str().context("The transcription server sent no text.")?.trim().to_owned())
}

#[cfg(test)]
mod tests;
