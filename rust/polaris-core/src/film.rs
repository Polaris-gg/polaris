//! A video as a row of pictures, for the background of the window. `ffmpeg` reads it, which has to
//! be on this computer: Polaris brings no decoder of its own.

use crate::platform;
use anyhow::{Result, bail};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::sync::{Mutex, PoisonError};

/// Pictures a second.
pub const RATE: u32 = 24;
/// How wide they are at most, in px: sharp ones, and blurred ones.
const WIDE: [u32; 2] = [1280, 480];
/// What one picture may take, in bytes.
const MOST: usize = 8 << 20;
/// Below this charge a computer that runs on its battery is spared (`LOW_BATTERY_LEVEL`).
const LOW: u8 = 20;

const MISSING: &str = if cfg!(target_os = "macos") {
    "Polaris plays videos with ffmpeg, which is not on this Mac. Get it with “brew install ffmpeg”."
} else if cfg!(windows) {
    "Polaris plays videos with ffmpeg, which is not on this computer. Get it with “winget install ffmpeg” and start Polaris again."
} else {
    "Polaris plays videos with ffmpeg, which is not on this computer. Your system's packages have it."
};

/// One that plays over and over, as fast as its pictures are taken: while nobody takes one,
/// nothing is read. A picture is its light, a byte for each px, and then how blue and how red it
/// is, a byte for each four px (BT.709, 16 to 235): see [`planes`].
pub struct Film {
    pub width: u32,
    pub height: u32,
    /// The one it begins with.
    pub first: Vec<u8>,
    next: Mutex<Receiver<Vec<u8>>>,
    ffmpeg: Mutex<Child>,
}

/// Where the light, the blue and the red of a picture begin, and how wide and high each is.
pub fn planes(width: u32, height: u32) -> [(usize, u32, u32); 3] {
    let (w, h) = (width.div_ceil(2), height.div_ceil(2));
    let light = width as usize * height as usize;
    [(0, width, height), (light, w, h), (light + w as usize * h as usize, w, h)]
}

fn len(width: u32, height: u32) -> usize {
    let [.., (at, w, h)] = planes(width, height);
    at + w as usize * h as usize
}

impl Film {
    /// Waits for the first picture. The softer (`blur` in px of the window), the smaller they are.
    pub fn open(file: &Path, blur: u32) -> Result<Film> {
        // The kind is told, and only files may be opened: a list of addresses with the name of a
        // video is none.
        let kind = if file.extension().is_some_and(|x| x.eq_ignore_ascii_case("webm")) { "webm" } else { "mov" };
        let wide = WIDE[usize::from(blur > 0)];
        let mut looks = format!("fps={RATE},scale=trunc(min({wide}\\,iw)/2)*2:-2:out_color_matrix=bt709:out_range=tv,format=yuv420p");
        if blur > 0 {
            looks += &format!(",gblur=sigma={:.1}", blur as f32 * 0.35);
        }
        let mut ffmpeg = platform::cmd("ffmpeg");
        ffmpeg.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-protocol_whitelist", "file", "-stream_loop", "-1", "-f", kind, "-i"]).arg(file);
        ffmpeg.args(["-map", "0:v:0", "-an", "-sn", "-dn", "-vf", &looks, "-f", "yuv4mpegpipe", "pipe:1"]);
        Film::of(ffmpeg)
    }

    fn of(mut ffmpeg: Command) -> Result<Film> {
        let mut child = match ffmpeg.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(child) => child,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!(MISSING),
            Err(e) => return Err(e.into()),
        };
        let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else { bail!("ffmpeg says nothing.") };
        // All it complains about is read, so that it never waits for that. The last line says most.
        let complaints = std::thread::spawn(move || BufReader::new(err).lines().map_while(Result::ok).filter(|line| !line.trim().is_empty()).last());
        let mut out = BufReader::new(out);
        let begun = head(&mut out).and_then(|(width, height)| Some((width, height, picture(&mut out, len(width, height))?)));
        let Some((width, height, first)) = begun else {
            child.kill().ok();
            child.wait().ok();
            match complaints.join().ok().flatten() {
                Some(why) => bail!("That video could not be read. ffmpeg says: {}", why.trim().chars().take(200).collect::<String>()),
                None => bail!("That video could not be read."),
            }
        };
        let (give, next) = sync_channel(1);
        std::thread::spawn(move || {
            while let Some(picture) = picture(&mut out, len(width, height)) {
                if give.send(picture).is_err() {
                    return;
                }
            }
        });
        Ok(Film { width, height, first, next: Mutex::new(next), ffmpeg: Mutex::new(child) })
    }

    /// The next picture, if it is ready. [`TryRecvError::Disconnected`]: there will be none.
    pub fn next(&self) -> Result<Vec<u8>, TryRecvError> {
        self.next.lock().unwrap_or_else(PoisonError::into_inner).try_recv()
    }

    /// Lets go of the file: there are no more pictures.
    pub fn stop(&self) {
        let mut ffmpeg = self.ffmpeg.lock().unwrap_or_else(PoisonError::into_inner);
        ffmpeg.kill().ok();
        ffmpeg.wait().ok();
    }

    /// The first picture in red, green, blue and alpha.
    pub fn still(&self) -> Vec<u8> {
        let [_, (blue, w, _), (red, ..)] = planes(self.width, self.height);
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for (at, light) in self.first[..blue].iter().enumerate() {
            let (x, y) = (at % self.width as usize, at / self.width as usize);
            let color = |from: usize| f32::from(self.first[from + y / 2 * w as usize + x / 2]) - 128.0;
            let (light, b, r) = ((f32::from(*light) - 16.0) * 1.164_384, color(blue), color(red));
            out.extend([light + 1.792_741 * r, light - 0.213_249 * b - 0.532_909 * r, light + 2.112_402 * b].map(|part| part.round() as u8));
            out.push(255);
        }
        out
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.stop();
    }
}

impl std::fmt::Debug for Film {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Film({}x{})", self.width, self.height)
    }
}

/// The size of the pictures, from the line a YUV4MPEG2 stream begins with.
fn head(out: &mut impl BufRead) -> Option<(u32, u32)> {
    let mut line = String::new();
    out.take(1024).read_line(&mut line).ok()?;
    let mut words = line.trim_end().split(' ');
    if words.next() != Some("YUV4MPEG2") {
        return None;
    }
    let (mut width, mut height) = (0, 0);
    for word in words {
        match word.split_at_checked(1) {
            Some(("W", n)) => width = n.parse().ok()?,
            Some(("H", n)) => height = n.parse().ok()?,
            _ => {}
        }
    }
    let fits = (1..=4096).contains(&width) && (1..=4096).contains(&height) && len(width, height) <= MOST;
    fits.then_some((width, height))
}

fn picture(out: &mut impl BufRead, len: usize) -> Option<Vec<u8>> {
    let mut line = vec![];
    out.take(1024).read_until(b'\n', &mut line).ok()?;
    if !line.starts_with(b"FRAME") {
        return None;
    }
    let mut picture = vec![0; len];
    out.read_exact(&mut picture).ok()?;
    Some(picture)
}

/// What the computer has to say about saving.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sparing {
    pub less_motion: bool,
    /// How full the battery is, in percent, while it runs on that.
    pub battery: Option<u8>,
}

impl Sparing {
    /// Asks it, which can take a moment.
    pub fn now() -> Self {
        Sparing { less_motion: platform::less_motion(), battery: platform::on_battery() }
    }

    /// Why a video holds still, if it does (`videoPlayback`): it plays only while somebody can see
    /// it, and costs nothing they wanted to save.
    pub fn rests(self, focused: bool) -> Option<&'static str> {
        if self.less_motion {
            Some("Paused because this computer is set to less motion.")
        } else if !focused {
            Some("Paused while the window is in the background.")
        } else if self.battery.is_some_and(|percent| percent < LOW) {
            Some("Paused to save battery.")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// ffmpeg, as far as this script plays it.
    fn played(script: &str) -> Result<Film> {
        let mut sh = Command::new("sh");
        sh.args(["-c", script]);
        Film::of(sh)
    }

    fn no_sh() -> bool {
        cfg!(windows) && std::env::var_os("POLARIS_TEST_SH").is_none()
    }

    fn next(film: &Film) -> Option<Vec<u8>> {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            match film.next() {
                Ok(picture) => return Some(picture),
                Err(TryRecvError::Disconnected) => return None,
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < until, "no picture comes");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    #[test]
    fn its_pictures_come_one_by_one() {
        if no_sh() {
            return;
        }
        // 3 x 2 px: six bytes of light, two of blue, two of red.
        let film = played(r"printf 'YUV4MPEG2 W3 H2 F24:1 Ip A1:1 C420mpeg2 XYSCSS=420MPEG2\nFRAME\nabcdefuuvvFRAME Ip\nABCDEFUUVVFRAME\n123456xxyy'").unwrap();
        assert_eq!((film.width, film.height, film.first.as_slice()), (3, 2, &b"abcdefuuvv"[..]));
        assert_eq!(planes(3, 2), [(0, 3, 2), (6, 2, 1), (8, 2, 1)]);
        assert_eq!(next(&film).as_deref(), Some(&b"ABCDEFUUVV"[..]));
        assert_eq!(next(&film).as_deref(), Some(&b"123456xxyy"[..]));
        assert_eq!(next(&film), None, "it is over");
    }

    #[test]
    fn it_ends_when_nobody_looks() {
        if no_sh() {
            return;
        }
        let film = played(r"printf 'YUV4MPEG2 W2 H2 F24:1\n'; while printf 'FRAME\nabcdef'; do :; done").unwrap();
        assert!(next(&film).is_some());
        film.stop();
        assert!(film.ffmpeg.lock().unwrap().try_wait().unwrap().is_some());
        // What was read before is still there.
        while next(&film).is_some() {}
    }

    #[test]
    fn it_says_why_it_shows_nothing() {
        let gone = Film::of(Command::new("polaris-has-no-such-program")).unwrap_err().to_string();
        assert!(gone.contains("ffmpeg, which is not on this"), "{gone}");
        if no_sh() {
            return;
        }
        let why = |script: &str| played(script).unwrap_err().to_string();
        assert_eq!(why("echo first >&2; echo 'Invalid data found when processing input' >&2; echo >&2; exit 1"), "That video could not be read. ffmpeg says: Invalid data found when processing input");
        assert_eq!(why("true"), "That video could not be read.");
        assert_eq!(why("printf 'RIFF W2 H2\\nFRAME\\nabcdef'"), "That video could not be read.");
        assert_eq!(why("printf 'YUV4MPEG2 W2 H2 F24:1\\nFRAME\\nabc'"), "That video could not be read.", "half a picture is none");
        assert_eq!(why("printf 'YUV4MPEG2 W4096 H4096 F24:1\\nFRAME\\nabc'"), "That video could not be read.", "nobody asked for one so large");
    }

    #[test]
    fn its_first_picture_has_the_right_colors() {
        if no_sh() {
            return;
        }
        // Black, white; and a red of 63, 102, 240 in both rows of the other two.
        let film = played(r"printf 'YUV4MPEG2 W4 H2 F24:1\nFRAME\n\020\353\077\077\020\353\077\077\200\146\200\360'").unwrap();
        let still = film.still();
        assert_eq!(still.len(), 4 * 2 * 4);
        assert_eq!((&still[..8], &still[8..12]), (&[0, 0, 0, 255, 255, 255, 255, 255][..], &[255, 1, 0, 255][..]));
        assert_eq!(still[..16], still[16..]);
    }

    #[test]
    fn it_holds_still_when_it_should() {
        let on = |less_motion, battery| Sparing { less_motion, battery };
        assert_eq!(on(false, None).rests(true), None);
        assert_eq!(on(false, Some(20)).rests(true), None);
        assert_eq!(on(false, Some(19)).rests(true), Some("Paused to save battery."));
        assert_eq!(on(false, None).rests(false), Some("Paused while the window is in the background."));
        assert_eq!(on(true, Some(5)).rests(false), Some("Paused because this computer is set to less motion."));
        // This computer answers, whatever it says.
        assert!(Sparing::now().battery.is_none_or(|percent| percent <= 100));
    }
}
