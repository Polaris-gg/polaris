//! The microphone. What it hears is kept in memory, as [`RATE`] samples a second of one channel,
//! until the recording ends. Each system has a way of its own to it: `waveIn` on Windows, which
//! makes that rate out of whatever the device has, an audio queue on macOS, and on Linux the
//! recorder that comes with the sound server.

use super::{MOST, RATE, loudness};
use std::sync::{Arc, Mutex, MutexGuard};

/// So many samples come at once: a twentieth of a second.
const PIECE: usize = RATE as usize / 20;

/// Why nothing is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deaf {
    /// The system does not let Polaris.
    Denied,
    NoMicrophone,
    Failed,
}

impl Deaf {
    pub fn words(self) -> &'static str {
        match self {
            Deaf::Denied => "Microphone access was denied.",
            Deaf::NoMicrophone => "No microphone was found.",
            Deaf::Failed => "The microphone could not start.",
        }
    }
}

/// What was heard so far.
#[derive(Default)]
struct Heard {
    samples: Vec<i16>,
    /// How loud the last piece of it was.
    level: f32,
}

impl Heard {
    fn take(&mut self, piece: &[i16]) {
        self.level = loudness(piece);
        let room = LONGEST - self.samples.len();
        self.samples.extend(&piece[..piece.len().min(room)]);
    }
}

/// No more than can be sent.
const LONGEST: usize = (MOST - 44) / 2;

type Shared = Arc<Mutex<Heard>>;

fn open(heard: &Shared) -> MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A recording that is being made. Dropped, it ends, and nothing is left of it.
pub struct Ear {
    heard: Shared,
    /// Whatever listens. It stops when it is dropped.
    machine: Option<Box<dyn std::any::Any + Send + Sync>>,
}

impl std::fmt::Debug for Ear {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ear")
    }
}

impl Ear {
    /// Begins to listen. The first time that can take as long as the system asks for leave, and
    /// always a moment: this is nothing for the window's thread.
    pub fn open() -> Result<Ear, Deaf> {
        // A trial has no microphone. (Not in a release.)
        #[cfg(debug_assertions)]
        if let Some(path) = std::env::var_os("POLARIS_VOICE_FROM") {
            let bytes = std::fs::read(path).map_err(|_| Deaf::NoMicrophone)?;
            return Ok(Ear::played(bytes.as_chunks::<2>().0.iter().map(|two| i16::from_le_bytes(*two)).collect()));
        }
        let heard = Shared::default();
        let machine = machine::Machine::start(&heard)?;
        Ok(Ear { heard, machine: Some(Box::new(machine)) })
    }

    /// Hears these samples as if they were spoken now, and then nothing.
    #[cfg(any(debug_assertions, test))]
    fn played(samples: Vec<i16>) -> Ear {
        use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
        use std::thread::JoinHandle;
        use std::time::{Duration, Instant};
        /// Dropped, it ends once it has played what was due by then.
        struct Player(Option<Sender<()>>, Option<JoinHandle<()>>);
        impl Drop for Player {
            fn drop(&mut self) {
                self.0 = None;
                if let Some(thread) = self.1.take() {
                    thread.join().ok();
                }
            }
        }
        const EACH: Duration = Duration::from_millis(50);
        let (heard, begun) = (Shared::default(), Instant::now());
        let (stays, ended) = channel::<()>();
        let thread = std::thread::spawn({
            let heard = heard.clone();
            move || {
                let mut pieces = samples.chunks(PIECE).chain(std::iter::repeat(&[0; PIECE][..]));
                let mut played = 0;
                loop {
                    let goes_on = ended.recv_timeout(EACH) == Err(RecvTimeoutError::Timeout);
                    // By the clock, also when the computer was busy with other things.
                    while played < begun.elapsed().as_millis() / EACH.as_millis() {
                        open(&heard).take(pieces.next().unwrap_or_default());
                        played += 1;
                    }
                    if !goes_on {
                        return;
                    }
                }
            }
        });
        Ear { heard, machine: Some(Box::new(Player(Some(stays), Some(thread)))) }
    }

    /// Says how loud it is, from 0 to 1, whenever it is asked.
    pub fn level(&self) -> impl Fn() -> f32 + Send + Sync + use<> {
        let heard = self.heard.clone();
        move || open(&heard).level
    }

    /// There is no room for more.
    pub fn full(&self) -> bool {
        open(&self.heard).samples.len() == LONGEST
    }

    /// Ends the recording and hands it over.
    pub fn close(mut self) -> Vec<i16> {
        // What is still on its way comes along.
        self.machine = None;
        std::mem::take(&mut open(&self.heard).samples)
    }
}

#[cfg(windows)]
mod machine {
    use super::{Deaf, PIECE, RATE, Shared, open};
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::{HSTRING, w};

    /// `WAVEFORMATEX`
    #[repr(C)]
    struct Format {
        kind: u16,
        channels: u16,
        rate: u32,
        bytes_a_second: u32,
        bytes_a_sample: u16,
        bits: u16,
        more: u16,
    }

    /// `WAVEHDR`: a piece of memory that the system fills.
    #[repr(C)]
    struct Head {
        data: *mut i16,
        room: u32,
        recorded: AtomicU32,
        user: usize,
        flags: AtomicU32,
        loops: u32,
        next: *mut Head,
        reserved: usize,
    }

    const DONE: u32 = 1;
    /// Whatever microphone the user picked in the system's settings.
    const ANY: u32 = u32::MAX;
    const NO_DEVICE: [u32; 2] = [2, 6];
    const SIZE: u32 = size_of::<Head>() as u32;
    /// So many pieces are on their way: enough for a machine that is busy for half a second.
    const PIECES: usize = 10;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveInGetNumDevs() -> u32;
        fn waveInOpen(wave: *mut *mut c_void, device: u32, format: *const Format, callback: usize, instance: usize, flags: u32) -> u32;
        fn waveInPrepareHeader(wave: *mut c_void, head: *mut Head, size: u32) -> u32;
        fn waveInUnprepareHeader(wave: *mut c_void, head: *mut Head, size: u32) -> u32;
        fn waveInAddBuffer(wave: *mut c_void, head: *mut Head, size: u32) -> u32;
        fn waveInStart(wave: *mut c_void) -> u32;
        fn waveInReset(wave: *mut c_void) -> u32;
        fn waveInClose(wave: *mut c_void) -> u32;
    }

    /// The thread that empties the pieces.
    pub(super) struct Machine {
        ended: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Machine {
        pub(super) fn start(heard: &Shared) -> Result<Machine, Deaf> {
            if denied() {
                return Err(Deaf::Denied);
            }
            // SAFETY: it only counts them.
            if unsafe { waveInGetNumDevs() } == 0 {
                return Err(Deaf::NoMicrophone);
            }
            let (tell, told) = channel();
            let ended = Arc::new(AtomicBool::new(false));
            let thread = std::thread::spawn({
                let (heard, ended) = (heard.clone(), ended.clone());
                move || listen(&heard, &ended, &tell)
            });
            let machine = Machine { ended, thread: Some(thread) };
            told.recv().unwrap_or(Err(Deaf::Failed)).map(|()| machine)
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            self.ended.store(true, Ordering::Release);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// The user said in the system's settings that programs like this one may not hear.
    fn denied() -> bool {
        const PLACE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
        let says_no = |root: HKEY, place: &str| {
            let mut said = [0u16; 8];
            let mut size = size_of_val(&said) as u32;
            // SAFETY: at most `size` bytes are written to `said`.
            let got = unsafe { RegGetValueW(root, &HSTRING::from(place), w!("Value"), RRF_RT_REG_SZ, None, Some(said.as_mut_ptr().cast()), Some(&mut size)) };
            got.is_ok() && String::from_utf16_lossy(&said).trim_end_matches('\0').eq_ignore_ascii_case("Deny")
        };
        // For all of the computer, for this user, and for programs that are not from the store.
        says_no(HKEY_LOCAL_MACHINE, PLACE) || says_no(HKEY_CURRENT_USER, PLACE) || says_no(HKEY_CURRENT_USER, &format!(r"{PLACE}\NonPackaged"))
    }

    fn listen(heard: &Shared, ended: &AtomicBool, tell: &Sender<Result<(), Deaf>>) {
        let format = Format { kind: 1, channels: 1, rate: RATE, bytes_a_second: RATE * 2, bytes_a_sample: 2, bits: 16, more: 0 };
        let mut wave = std::ptr::null_mut();
        // SAFETY: both live until the call is over, and nobody is to be called back.
        match unsafe { waveInOpen(&mut wave, ANY, &format, 0, 0, 0) } {
            0 => {}
            why => {
                let _ = tell.send(Err(if NO_DEVICE.contains(&why) { Deaf::NoMicrophone } else { Deaf::Failed }));
                return;
            }
        }
        let mut pieces = vec![[0i16; PIECE]; PIECES];
        let head = |piece: &mut [i16; PIECE]| Head { data: piece.as_mut_ptr(), room: (PIECE * 2) as u32, recorded: AtomicU32::new(0), user: 0, flags: AtomicU32::new(0), loops: 0, next: std::ptr::null_mut(), reserved: 0 };
        let mut held: Vec<Head> = pieces.iter_mut().map(head).collect();
        let heads = held.as_mut_ptr();
        // SAFETY (here and below): heads and pieces stay where they are until the system let go of
        // them (`waveInReset`, `waveInUnprepareHeader`), and a piece is only read while it is done.
        let mut good = (0..PIECES).all(|n| unsafe { waveInPrepareHeader(wave, heads.add(n), SIZE) == 0 && waveInAddBuffer(wave, heads.add(n), SIZE) == 0 });
        good = good && unsafe { waveInStart(wave) } == 0;
        let _ = tell.send(if good { Ok(()) } else { Err(Deaf::Failed) });
        let hear = |n: usize| {
            let head = unsafe { &*heads.add(n) };
            if head.flags.load(Ordering::Acquire) & DONE == 0 {
                return false;
            }
            let samples = head.recorded.load(Ordering::Acquire) as usize / 2;
            open(heard).take(unsafe { std::slice::from_raw_parts(head.data, samples.min(PIECE)) });
            head.recorded.store(0, Ordering::Release);
            true
        };
        // They come back in the order in which they were given.
        let mut next = 0;
        while good && !ended.load(Ordering::Acquire) {
            while hear(next) {
                unsafe {
                    (*heads.add(next)).flags.fetch_and(!DONE, Ordering::AcqRel);
                    waveInAddBuffer(wave, heads.add(next), SIZE);
                }
                next = (next + 1) % PIECES;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // All of them come back, also the one that was being filled.
        unsafe { waveInReset(wave) };
        for n in (0..PIECES).map(|n| (next + n) % PIECES) {
            if good {
                hear(n);
            }
            unsafe { waveInUnprepareHeader(wave, heads.add(n), SIZE) };
        }
        unsafe { waveInClose(wave) };
    }
}

#[cfg(target_os = "macos")]
mod machine {
    use super::{Deaf, Heard, PIECE, RATE, Shared};
    use std::ffi::{c_char, c_void};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// `AudioStreamBasicDescription`
    #[repr(C)]
    struct Format {
        rate: f64,
        kind: u32,
        flags: u32,
        bytes_a_packet: u32,
        frames_a_packet: u32,
        bytes_a_frame: u32,
        channels: u32,
        bits: u32,
        reserved: u32,
    }

    /// `AudioQueueBuffer`
    #[repr(C)]
    struct Buffer {
        room: u32,
        data: *const i16,
        size: u32,
        user: *mut c_void,
        packet_room: u32,
        packets: *mut c_void,
        packet_count: u32,
    }

    type Call = extern "C" fn(*const c_void, *mut c_void, *mut Buffer, *const c_void, u32, *const c_void);

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioQueueNewInput(format: *const Format, call: Call, user: *const c_void, run_loop: *mut c_void, mode: *const c_void, flags: u32, queue: *mut *mut c_void) -> i32;
        fn AudioQueueAllocateBuffer(queue: *mut c_void, size: u32, buffer: *mut *mut Buffer) -> i32;
        fn AudioQueueEnqueueBuffer(queue: *mut c_void, buffer: *mut Buffer, packets: u32, descriptions: *const c_void) -> i32;
        fn AudioQueueStart(queue: *mut c_void, at: *const c_void) -> i32;
        fn AudioQueueStop(queue: *mut c_void, at_once: u8) -> i32;
        fn AudioQueueDispose(queue: *mut c_void, at_once: u8) -> i32;
    }

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {
        static AVMediaTypeAudio: *const c_void;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *const c_void;
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend(to: *const c_void, what: *const c_void, about: *const c_void) -> isize;
    }

    /// The user was not asked yet, may not decide, said no, or yes (`AVAuthorizationStatus`).
    const UNASKED: isize = 0;
    const ALLOWED: isize = 3;

    /// So long the user may think about it.
    const ASKED: Duration = Duration::from_secs(120);

    /// Whether the user lets Polaris hear.
    fn leave() -> isize {
        // SAFETY: a class of the system is asked something that takes one object and gives a number.
        unsafe {
            let device = objc_getClass(c"AVCaptureDevice".as_ptr());
            if device.is_null() { ALLOWED } else { objc_msgSend(device, sel_registerName(c"authorizationStatusForMediaType:".as_ptr()), AVMediaTypeAudio) }
        }
    }

    /// A queue that listens. Its thread belongs to the system.
    pub(super) struct Machine {
        queue: *mut c_void,
        heard: *const Mutex<Heard>,
    }

    // SAFETY: the functions of a queue may be called from any thread.
    unsafe impl Send for Machine {}
    unsafe impl Sync for Machine {}

    impl Machine {
        pub(super) fn start(heard: &Shared) -> Result<Machine, Deaf> {
            if leave() == UNASKED {
                // Whoever listens is asked about. What it hears until then is nothing.
                let _asks = Machine::listen(&Shared::default())?;
                let since = Instant::now();
                while leave() == UNASKED && since.elapsed() < ASKED {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            if leave() != ALLOWED { Err(Deaf::Denied) } else { Machine::listen(heard) }
        }

        fn listen(heard: &Shared) -> Result<Machine, Deaf> {
            // Whole numbers with a sign, one after the other.
            let format = Format { rate: f64::from(RATE), kind: u32::from_be_bytes(*b"lpcm"), flags: 4 | 8, bytes_a_packet: 2, frames_a_packet: 1, bytes_a_frame: 2, channels: 1, bits: 16, reserved: 0 };
            let heard = Arc::into_raw(heard.clone());
            let mut queue = std::ptr::null_mut();
            // SAFETY: the format lives until the call is over, `heard` until the queue is gone.
            if unsafe { AudioQueueNewInput(&format, hear, heard.cast(), std::ptr::null_mut(), std::ptr::null(), 0, &mut queue) } != 0 {
                drop(unsafe { Arc::from_raw(heard) });
                return Err(Deaf::NoMicrophone);
            }
            let machine = Machine { queue, heard };
            for _ in 0..4 {
                let mut buffer = std::ptr::null_mut();
                // SAFETY: the queue is there, and frees its buffers itself.
                if unsafe { AudioQueueAllocateBuffer(queue, (PIECE * 2) as u32, &mut buffer) != 0 || AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null()) != 0 } {
                    return Err(Deaf::Failed);
                }
            }
            if unsafe { AudioQueueStart(queue, std::ptr::null()) } != 0 { Err(Deaf::NoMicrophone) } else { Ok(machine) }
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            // SAFETY: after both nobody calls `hear` any more.
            unsafe {
                AudioQueueStop(self.queue, 1);
                AudioQueueDispose(self.queue, 1);
                drop(Arc::from_raw(self.heard));
            }
        }
    }

    extern "C" fn hear(heard: *const c_void, queue: *mut c_void, buffer: *mut Buffer, _: *const c_void, _: u32, _: *const c_void) {
        // SAFETY: the system hands over a buffer it filled, and `heard` is there as long as the queue.
        unsafe {
            let samples = std::slice::from_raw_parts((*buffer).data, (*buffer).size as usize / 2);
            (*heard.cast::<Mutex<Heard>>()).lock().unwrap_or_else(std::sync::PoisonError::into_inner).take(samples);
            AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod machine {
    use super::{Deaf, PIECE, Shared, open};
    use std::io::{ErrorKind, Read};
    use std::process::{Child, Stdio};
    use std::sync::mpsc::channel;
    use std::thread::JoinHandle;
    use std::time::Duration;

    /// The recorders of PulseAudio (which PipeWire speaks, too), of ALSA and of PipeWire. Each writes plain
    /// samples to its output.
    const RECORDERS: [(&str, &[&str]); 3] = [
        ("parec", &["--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=50", "--client-name=Polaris"]),
        ("arecord", &["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1", "-"]),
        ("pw-record", &["--rate", "16000", "--channels", "1", "--format", "s16", "-"]),
    ];

    /// One that has nothing to listen to says so and ends sooner than that.
    const SURE: Duration = Duration::from_millis(1500);

    /// A recorder that runs, and the thread that reads what it hears.
    pub(super) struct Machine {
        child: Child,
        thread: Option<JoinHandle<()>>,
    }

    impl Machine {
        pub(super) fn start(heard: &Shared) -> Result<Machine, Deaf> {
            let mut why = Deaf::Failed;
            for (program, args) in RECORDERS {
                match Machine::listen(program, args, heard) {
                    Ok(Some(machine)) => return Ok(machine),
                    // It is there, and hears nothing.
                    Ok(None) => why = Deaf::NoMicrophone,
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(_) => why = Deaf::Failed,
                }
            }
            Err(why)
        }

        fn listen(program: &str, args: &[&str], heard: &Shared) -> std::io::Result<Option<Machine>> {
            let mut child = crate::platform::cmd(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
            let mut out = child.stdout.take().ok_or(ErrorKind::BrokenPipe)?;
            let (tell, told) = channel();
            let heard = heard.clone();
            let thread = std::thread::spawn(move || {
                let mut bytes = [0; PIECE * 2];
                let mut held = 0;
                while let Ok(more @ 1..) = out.read(&mut bytes[held..]) {
                    held += more;
                    let samples: Vec<i16> = bytes[..held].as_chunks::<2>().0.iter().map(|two| i16::from_le_bytes(*two)).collect();
                    let _ = tell.send(());
                    open(&heard).take(&samples);
                    // (Half a sample waits for its other half.)
                    let whole = samples.len() * 2;
                    bytes.copy_within(whole..held, 0);
                    held -= whole;
                }
            });
            let mut machine = Machine { child, thread: Some(thread) };
            let hears = told.recv_timeout(SURE).is_ok() || matches!(machine.child.try_wait(), Ok(None));
            Ok(hears.then_some(machine))
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            // What it has heard by now is read to its end.
            #[allow(unused_must_use)]
            {
                self.child.kill();
                self.child.wait();
                self.thread.take().map(JoinHandle::join);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn what_is_heard_is_handed_over_and_ends_with_the_ear() {
        let loud: Vec<i16> = (0..RATE as i32 * 10).map(|n| ((n % 40 - 20) * 300) as i16).collect();
        let ear = Ear::played(loud.clone());
        let since = Instant::now();
        let level = ear.level();
        while level() == 0.0 && since.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(level() > 0.3 && !ear.full());
        let heard = ear.close();
        assert!(!heard.is_empty() && heard.len().is_multiple_of(PIECE));
        assert_eq!(heard[..PIECE], loud[..PIECE]);

        let mut full = Heard { samples: vec![0; LONGEST - 3], level: 0.0 };
        full.take(&[1; 5]);
        assert_eq!((full.samples.len(), full.samples.last()), (LONGEST, Some(&1)));
        full.take(&[1; 5]);
        assert_eq!(full.samples.len(), LONGEST);
    }

    /// A machine without a microphone says so, one that has one hears it. Neither hangs.
    #[cfg_attr(target_os = "macos", ignore = "the system would ask whoever sits there for leave")]
    #[test]
    fn a_real_microphone_opens_or_says_why_not() {
        match Ear::open() {
            Ok(ear) => {
                std::thread::sleep(Duration::from_millis(400));
                eprintln!("it heard {} samples", ear.close().len());
            }
            Err(why) => eprintln!("{}", why.words()),
        }
    }
}
