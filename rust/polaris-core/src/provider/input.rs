//! The way into an agent's program that is spoken to line by line.

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

/// What is said is written in order, on the side: the program is heard while something long goes
/// in, and no line stays half written when a turn is stopped. Dropped, it is closed once
/// everything is written.
pub(super) struct Input {
    lines: UnboundedSender<String>,
    written: JoinHandle<std::io::Result<()>>,
}

impl Input {
    pub(super) fn new(mut to: impl AsyncWrite + Unpin + Send + 'static) -> Input {
        let (lines, mut next) = tokio::sync::mpsc::unbounded_channel::<String>();
        let written = tokio::spawn(async move {
            while let Some(line) = next.recv().await {
                to.write_all(line.as_bytes()).await?;
                to.flush().await?;
            }
            Ok(())
        });
        Input { lines, written }
    }

    /// That a program does not listen any more is no news here: how it ended is told.
    pub(super) fn say(&self, line: String) {
        let _ = self.lines.send(line);
    }

    /// Nothing follows what was said. Whether all of it could be written is known when that is over.
    pub(super) fn close(self) -> JoinHandle<std::io::Result<()>> {
        self.written
    }
}
