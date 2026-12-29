//! What is left of an agent's program that ended by itself: how it ended, and the last that it
//! wrote to its error output.

use super::short;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Child;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// How long the last words of a program that has ended may take to arrive.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// So much of its error output is kept.
const KEPT: usize = 4096;

/// The end of what a program writes to its error output, once that is closed.
pub(super) struct Errors(JoinHandle<String>);

impl Errors {
    pub(super) fn of(child: &mut Child) -> Errors {
        let errors = child.stderr.take();
        Errors(tokio::spawn(async move {
            match errors {
                Some(errors) => end_of(errors).await,
                None => String::new(),
            }
        }))
    }

    /// How the program ended, and its last words. `None`: it has not ended.
    pub(super) async fn how(&mut self, child: &mut Child) -> Option<String> {
        let status = timeout(LAST_WORDS, child.wait()).await.ok()?.ok()?;
        let errors = timeout(LAST_WORDS, &mut self.0).await.ok().and_then(Result::ok).unwrap_or_default();
        let errors = short(last(errors.trim(), 400), 400);
        Some(format!("{status}{}{errors}", if errors.is_empty() { "" } else { ": " }))
    }
}

/// Returns when it has ended, and its last words had time to arrive: what it started can hold its
/// output open for longer.
pub(super) async fn gone(child: &mut Child) {
    let _ = child.wait().await;
    tokio::time::sleep(LAST_WORDS).await;
}

async fn end_of(mut errors: impl AsyncRead + Unpin) -> String {
    let (mut kept, mut piece) = (Vec::with_capacity(2 * KEPT), [0; KEPT]);
    while let Ok(n @ 1..) = errors.read(&mut piece).await {
        kept.extend_from_slice(&piece[..n]);
        kept.drain(..kept.len().saturating_sub(KEPT));
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// The last `max` characters of a text, one at least.
pub(super) fn last(text: &str, max: usize) -> &str {
    let from = text.char_indices().rev().nth(max.saturating_sub(1)).map_or(0, |(at, _)| at);
    &text[from..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn the_end_of_its_errors_is_kept() {
        let (mut write, read) = tokio::io::duplex(64);
        let writes = async move {
            for n in 0..2000 {
                write.write_all(format!("line {n}\n").as_bytes()).await.unwrap();
            }
        };
        let kept = tokio::join!(end_of(read), writes).0;
        assert!(kept.len() == KEPT && kept.ends_with("line 1999\n"), "{} {}", kept.len(), &kept[kept.len() - 40..]);
        assert_eq!((last("größe", 3), last("ab", 3), last("", 3)), ("öße", "ab", ""));
    }
}
