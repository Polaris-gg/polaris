//! What Clide does by itself (`ClideEventWatcher.ts`): the composer glows as well while somebody
//! dictates with the keys of that app. It tells of it on a line that stays open.

use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

/// So long it waits before it tries again, twice as long each time.
const SOON: Duration = Duration::from_secs(1);
const LATE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dictation {
    /// It does nothing, or cannot be reached.
    Rests,
    Listens,
    Writes,
    /// How loud it is while it listens, from 0 to 1.
    Level(f32),
    /// It does not know this token. Nobody asks again with it.
    Refused,
}

/// Tells what Clide does, for as long as somebody wants to hear it (`tell` says so). It waits for
/// one that is not running.
pub async fn follow(port: u16, key: &str, mut tell: impl FnMut(Dictation) -> bool) {
    // It goes into a line of the request.
    if !key.chars().all(|c| c.is_ascii_graphic()) {
        tell(Dictation::Refused);
        return;
    }
    let mut wait = SOON;
    loop {
        match listen(port, key, &mut tell, &mut wait).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(_) if !tell(Dictation::Rests) => return,
            Err(_) => {}
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LATE);
    }
}

/// Whether to ask again when the line is cut.
async fn listen(port: u16, key: &str, tell: &mut impl FnMut(Dictation) -> bool, wait: &mut Duration) -> std::io::Result<bool> {
    let mut line = TcpStream::connect(("127.0.0.1", port)).await?;
    // (One that speaks 1.0 is answered as it comes, not in pieces with their lengths between them.)
    let asked = format!("GET /v1/events HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\nAccept: text/event-stream\r\n\r\n");
    line.write_all(asked.as_bytes()).await?;
    let mut lines = BufReader::new(line).lines();
    let first = lines.next_line().await?.unwrap_or_default();
    match first.split(' ').nth(1) {
        Some("401" | "403") => {
            tell(Dictation::Refused);
            return Ok(false);
        }
        Some(code) if code.starts_with('2') => *wait = SOON,
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    }
    let mut event = String::new();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim_end();
        if let Some(name) = line.strip_prefix("event:") {
            event = name.trim().to_owned();
        } else if let Some(data) = line.strip_prefix("data:")
            && let Some(news) = read(&event, data)
            && !tell(news)
        {
            return Ok(false);
        } else if line.is_empty() {
            event.clear();
        }
    }
    Ok(tell(Dictation::Rests))
}

fn read(event: &str, data: &str) -> Option<Dictation> {
    let data: serde_json::Value = serde_json::from_str(data.trim()).ok()?;
    match event {
        "level" => Some(Dictation::Level(data["level"].as_f64()?.clamp(0.0, 1.0) as f32)),
        "state" => Some(match data["state"].as_str()? {
            "recording" => Dictation::Listens,
            "transcribing" => Dictation::Writes,
            _ => Dictation::Rests,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn what_clide_does_is_told_until_it_refuses() {
        let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = server.local_addr().unwrap().port();
        let clide = tokio::spawn(async move {
            let mut asked = vec![];
            for answer in [
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n1c\r\n: ping\n\nevent: state\ndata: {\"state\":\"recording\"}\n\n\r\n1a\r\nevent: level\ndata: {\"level\":1.5}\n\n\r\nevent: transcript\ndata: {\"text\":\"secret\"}\n\nevent: state\ndata: {\"state\":\"transcribing\"}\n\n",
                "HTTP/1.1 401 Unauthorized\r\n\r\n",
            ] {
                let (line, _) = server.accept().await.unwrap();
                let mut line = BufReader::new(line);
                loop {
                    let mut words = String::new();
                    line.read_line(&mut words).await.unwrap();
                    if words.trim().is_empty() {
                        break;
                    }
                    asked.push(words.trim().to_owned());
                }
                line.write_all(answer.as_bytes()).await.unwrap();
                line.shutdown().await.unwrap();
            }
            asked
        });
        let told = Arc::new(Mutex::new(vec![]));
        follow(port, "clide_1", |news| {
            told.lock().unwrap().push(news);
            true
        })
        .await;
        assert_eq!(*told.lock().unwrap(), [Dictation::Listens, Dictation::Level(1.0), Dictation::Writes, Dictation::Rests, Dictation::Refused]);
        follow(port, "clide_1\r\nX: 1", |news| {
            told.lock().unwrap().push(news);
            true
        })
        .await;
        assert_eq!(told.lock().unwrap().len(), 6, "a token with a line break in it is none, and nobody is asked");
        let asked = clide.await.unwrap();
        assert_eq!(asked[0], "GET /v1/events HTTP/1.0");
        assert!(asked.contains(&"Authorization: Bearer clide_1".to_owned()));
    }
}
