use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::TcpListener;

fn folder() -> PathBuf {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("polaris-voice-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A server that answers the next request with this, and says what it was asked: the lines of the
/// head, and the rest.
async fn server(answer: &'static str) -> (u16, tokio::task::JoinHandle<(Vec<String>, Vec<u8>)>) {
    let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = server.local_addr().unwrap().port();
    let asked = tokio::spawn(async move {
        let (line, _) = server.accept().await.unwrap();
        let mut line = BufReader::new(line);
        let mut head = vec![];
        loop {
            let mut words = String::new();
            line.read_line(&mut words).await.unwrap();
            if words.trim().is_empty() {
                break;
            }
            head.push(words.trim().to_owned());
        }
        let long = head.iter().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok()).unwrap();
        let mut body = vec![0; long];
        line.read_exact(&mut body).await.unwrap();
        line.write_all(answer.as_bytes()).await.unwrap();
        line.shutdown().await.unwrap();
        (head, body)
    });
    (port, asked)
}

fn in_it(body: &[u8], words: &str) -> bool {
    body.windows(words.len()).any(|part| part == words.as_bytes())
}

#[tokio::test]
async fn a_recording_goes_to_the_server_and_comes_back_as_words() {
    let dir = folder();
    let (port, asked) = server("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"text\": \"  Rename the \\\"tide\\\" table.\\n\"}").await;
    let voice = Voice { on: true, server: format!(" http://127.0.0.1:{port}/v1/ "), language: "en".into(), ..Voice::default() };
    let samples: Vec<i16> = (0..8000).map(|n| (n % 100) * 90).collect();
    assert_eq!(write_down(&voice, "sk-\"quoted\\key", &samples, &dir).await.unwrap(), "Rename the \"tide\" table.");
    let (head, body) = asked.await.unwrap();
    assert_eq!(head[0], "POST /v1/audio/transcriptions HTTP/1.1");
    assert!(head.contains(&"Authorization: Bearer sk-\"quoted\\key".to_owned()), "{head:?}");
    assert!(!head.iter().any(|line| line.to_ascii_lowercase().starts_with("expect")), "{head:?}");
    for part in ["name=\"file\"; filename=\"clip.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF", "name=\"response_format\"\r\n\r\njson\r\n", "name=\"model\"\r\n\r\nwhisper-1\r\n", "name=\"language\"\r\n\r\nen\r\n"] {
        assert!(in_it(&body, part), "{part} in {}", String::from_utf8_lossy(&body[..600]));
    }
    let wave = wave(&samples);
    assert!(body.windows(wave.len()).any(|part| part == wave));
    // Nothing is left of it.
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn clide_is_asked_on_this_computer_and_needs_no_model() {
    let dir = folder();
    let (port, asked) = server("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"text\": \"yes\"}").await;
    let voice = Voice { clide: true, port, server: "http://elsewhere".into(), model: "large".into(), ..Voice::default() };
    assert_eq!(write_down(&voice, "", &[1; 8000], &dir).await.unwrap(), "yes");
    let (head, body) = asked.await.unwrap();
    assert!(!head.iter().any(|line| line.to_ascii_lowercase().starts_with("authorization")), "{head:?}");
    assert!(!in_it(&body, "\"model\"") && !in_it(&body, "\"language\""));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn what_goes_wrong_is_said() {
    let dir = folder();
    let said = async |voice: &Voice, key: &str, samples: &[i16]| write_down(voice, key, samples, &dir).await.unwrap_err().to_string();
    let at = |port: u16| Voice { server: format!("http://127.0.0.1:{port}/v1"), ..Voice::default() };
    for (answer, words) in [
        ("HTTP/1.1 401 No\r\nConnection: close\r\n\r\n{\"error\": {\"message\": \"Incorrect API key\"}}", "Incorrect API key"),
        ("HTTP/1.1 500 No\r\nConnection: close\r\n\r\n<html>", "The transcription server answered 500."),
        ("HTTP/1.1 404 No\r\nConnection: close\r\n\r\n", "The transcription server answered 404."),
        ("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"words\": 1}", "The transcription server sent no text."),
    ] {
        let (port, _asked) = server(answer).await;
        assert_eq!(said(&at(port), "", &[1; 8000]).await, words);
    }
    // Nobody is there.
    let port = {
        let gone = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        gone.local_addr().unwrap().port()
    };
    assert_eq!(said(&at(port), "", &[1; 8000]).await, "The transcription server is not reachable.");
    assert_eq!(said(&Voice { clide: true, port, ..Voice::default() }, "", &[1; 8000]).await, "Clide is not running, or its Local API is off.");
    assert_eq!(said(&at(port), "", &[]).await, "Nothing was recorded.");
    assert!(said(&at(port), "sk\nurl = \"http://elsewhere\"", &[1; 8000]).await.starts_with("The key for it has signs in it"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_recording_is_only_sent_to_an_address_of_the_web() {
    let at = |server: &str| Voice { server: server.into(), ..Voice::default() }.address().ok();
    for (server, address) in [
        ("http://localhost:8080/v1", "http://localhost:8080/v1/audio/transcriptions"),
        ("HTTPS://api.example.com/v1/?key=1#top", "https://api.example.com/v1/audio/transcriptions"),
        ("http://[::1]:8080", "http://[::1]:8080/audio/transcriptions"),
    ] {
        assert_eq!(at(server).as_deref(), Some(address));
    }
    for server in ["", "localhost:8080", "file:///etc/passwd", "ftp://example.com", "http://", "http:///v1", "http://me:secret@example.com/v1", "http://example.com/a b", "http://example.com/{a,b}", "http://example.com/\"\nurl = \"x"] {
        assert_eq!(at(server), None, "{server}");
    }
    assert_eq!(Voice { clide: true, ..Voice::default() }.address().unwrap_err().to_string(), "Set Clide's Local API port in Settings.");
}

#[test]
fn keys_have_a_file_of_their_own_and_are_not_shown() {
    let dir = folder().join("new");
    assert_eq!(Keys::read(&dir), Keys::default());
    let keys = Keys { clide: "clide_1".into(), server: "sk-2".into() };
    keys.write(&dir).unwrap();
    assert_eq!(Keys::read(&dir), keys);
    assert_eq!(format!("{keys:?}"), "Keys { clide: true, server: true }");
    assert_eq!((keys.of(&Voice { clide: true, ..Voice::default() }), keys.of(&Voice::default())), ("clide_1", "sk-2"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.join(KEYS)).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // Without keys there is no file, and that is no fault.
    Keys::default().write(&dir).unwrap();
    assert!(!dir.join(KEYS).exists());
    Keys::default().write(&dir).unwrap();
    std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
}

#[test]
fn recordings_of_a_polaris_that_is_gone_are_removed() {
    let dir = folder();
    for name in ["voice-clip-12-0.wav", "voice-clip-12-1.wav", KEYS, "rust-state.json"] {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    forget(&dir);
    let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["rust-state.json", KEYS]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_wave_says_what_is_in_it() {
    let file = wave(&[1, -2]);
    assert_eq!(file.len(), 48);
    let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
    assert_eq!((&file[..4], number(4), &file[8..16], &file[36..40], number(40)), (&b"RIFF"[..], 40, &b"WAVEfmt "[..], &b"data"[..], 4));
    assert_eq!((number(24), number(28)), (RATE, RATE * 2));
    assert_eq!(file[44..], [1, 0, 0xfe, 0xff]);
}

#[test]
fn loud_is_what_an_ear_calls_so() {
    assert_eq!(loudness(&[]), 0.0);
    assert_eq!(loudness(&[0; 100]), 0.0);
    assert_eq!(loudness(&[i16::MIN; 100]), 1.0);
    // Somebody who speaks as one does.
    assert!((loudness(&[1638, -1638]) - 0.25).abs() < 0.01);
    assert!(is_slip(&[0; 4799]) && !is_slip(&[0; 4800]));
}
