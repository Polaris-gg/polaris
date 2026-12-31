//! A terminal in the window: the user's own shell in a folder, what is written there as a screen of
//! cells with the lines that went off its top, and the keys that go to it.
//!
//! `alacritty_terminal` starts the shell and understands what programs write; what the window needs
//! of it to draw is passed on in [`emulator`]. Nothing is kept once the terminal or Polaris closes.

pub use alacritty_terminal as emulator;

use emulator::event::{Event, EventListener, WindowSize};
use emulator::event_loop::{EventLoop, EventLoopSender, Msg};
use emulator::grid::{Dimensions, Scroll};
use emulator::index::{Column, Line, Point};
use emulator::sync::FairMutex;
use emulator::term::cell::Flags;
use emulator::term::color::Colors;
use emulator::term::{Config, Osc52, Term, TermMode};
use emulator::tty::{self, Options, Shell};
use emulator::vte::ansi::{Color, CursorShape, CursorStyle, Rgb};
use regex::Regex;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::Duration;

/// Lines kept that went off the top.
const HISTORY: usize = 5000;
/// A shell that has not written anything after this is taken for a silent one.
const SILENT: Duration = Duration::from_secs(4);
/// What a shell has to end in once its terminal is closed.
#[cfg(not(windows))]
const LEAVES: Duration = Duration::from_secs(3);

/// What the window has to hear of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// There is something new to draw. It comes for every few lines a program writes.
    Fresh,
    /// The shell ended, or could not be read any more.
    Ended,
}

/// How many cells there are, and how many pixels each has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
    pub cell: (u16, u16),
}

impl Size {
    /// One a program can live with: none expects a screen of no columns.
    fn least(self) -> Size {
        Size { columns: self.columns.max(2), rows: self.rows.max(1), ..self }
    }
}

impl From<Size> for WindowSize {
    fn from(s: Size) -> WindowSize {
        WindowSize { num_lines: s.rows, num_cols: s.columns, cell_width: s.cell.0, cell_height: s.cell.1 }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows.into()
    }

    fn screen_lines(&self) -> usize {
        self.rows.into()
    }

    fn columns(&self) -> usize {
        self.columns.into()
    }
}

/// The colors programs ask for by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub ansi: [Rgb; 16],
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
}

impl Palette {
    /// The color with this number: 16 of the user's, a cube of 216, 24 grays, then the ones that
    /// have a use ([`emulator::vte::ansi::NamedColor`]).
    pub fn color(&self, n: usize) -> Rgb {
        let step = |n: usize| if n == 0 { 0 } else { (55 + 40 * n) as u8 };
        let dim = |c: Rgb| Rgb { r: (u16::from(c.r) * 2 / 3) as u8, g: (u16::from(c.g) * 2 / 3) as u8, b: (u16::from(c.b) * 2 / 3) as u8 };
        match n {
            0..=15 => self.ansi[n],
            16..=231 => Rgb { r: step((n - 16) / 36), g: step((n - 16) / 6 % 6), b: step((n - 16) % 6) },
            232..=255 => {
                let gray = (8 + 10 * (n - 232)) as u8;
                Rgb { r: gray, g: gray, b: gray }
            }
            256 | 267 => self.foreground,
            257 => self.background,
            258 => self.cursor,
            259..=266 => dim(self.ansi[n - 259]),
            _ => dim(self.foreground),
        }
    }

    /// The color a cell has, where a program may have set `own` ones.
    pub fn of(&self, color: Color, own: &Colors) -> Rgb {
        let numbered = |n: usize| own[n].unwrap_or_else(|| self.color(n));
        match color {
            Color::Spec(rgb) => rgb,
            Color::Indexed(n) => numbered(n.into()),
            Color::Named(name) => numbered(name as usize),
        }
    }
}

struct Shared {
    /// Set once the shell runs.
    to: OnceLock<EventLoopSender>,
    tell: Box<dyn Fn(News) + Send + Sync>,
    size: Mutex<Size>,
    palette: Mutex<Palette>,
    /// What waits until the shell is ready for it. `None`: it is.
    first: Mutex<Option<Vec<u8>>>,
    /// A line was sent off, one of the user's own to the shell, and one is half typed.
    sent: AtomicBool,
    typed: AtomicBool,
    half: AtomicBool,
}

impl Shared {
    fn ready(&self) {
        let first = self.first.lock().unwrap().take();
        self.write(first.unwrap_or_default().into());
    }

    fn write(&self, bytes: Cow<'static, [u8]>) {
        // The loop would wait for good with nothing to write.
        if let Some(to) = self.to.get().filter(|_| !bytes.is_empty()) {
            let _ = to.send(Msg::Input(bytes));
        }
    }
}

/// Hears what the programs do besides writing, and answers what they ask.
#[derive(Clone)]
pub struct Ear(Arc<Shared>);

impl EventListener for Ear {
    fn send_event(&self, event: Event) {
        let shared = &self.0;
        match event {
            Event::Wakeup => {
                shared.ready();
                (shared.tell)(News::Fresh);
            }
            Event::PtyWrite(answer) => shared.write(answer.into_bytes().into()),
            Event::ColorRequest(n, answer) => {
                let color = shared.palette.lock().unwrap().color(n);
                shared.write(answer(color).into_bytes().into());
            }
            Event::TextAreaSizeRequest(answer) => {
                let size = *shared.size.lock().unwrap();
                shared.write(answer(size.into()).into_bytes().into());
            }
            _ => {}
        }
    }
}

/// A shell and its screen. Dropped: the shell and what runs in it are ended.
pub struct Terminal {
    screen: Arc<FairMutex<Term<Ear>>>,
    ear: Ear,
    /// Where the shell began.
    dir: PathBuf,
    /// Its number, and the window's end of the terminal.
    shell: u32,
    #[cfg(not(windows))]
    line: Option<std::fs::File>,
}

/// Something selected in a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    /// Without empty lines around it.
    pub text: String,
    /// Its first and last line, counted from the first one that is kept.
    pub lines: (usize, usize),
}

impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Terminal")
    }
}

/// Ends a shell that is still there in a while. Some take no notice when their terminal closes: old
/// versions of bash forget it when that comes just between two commands. Until it has gone, what is
/// written is read from `line`: on a busy Mac 4 of 100 shells whose last words nobody read stayed
/// in the middle of their exit, where a kill does not help either, and none of 100 did when they
/// were read. What comes back is to be kept until then.
#[cfg(not(windows))]
fn end_if_it_stays(shell: u32, mut line: Option<std::fs::File>) -> std::sync::mpsc::Sender<()> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::Instant;
    let (gone, waits) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut kill = Some(Instant::now() + LEAVES);
        let mut words = [0; 4096];
        while waits.recv_timeout(Duration::from_millis(10)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            // Some never stop writing.
            for _ in 0..100 {
                if !line.as_mut().is_some_and(|line| line.read(&mut words).is_ok_and(|n| n > 0)) {
                    break;
                }
            }
            if kill.take_if(|at| Instant::now() >= *at).is_some() {
                let _ = crate::platform::cmd("kill").args(["-KILL", &shell.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
        }
    });
    gone
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(to) = self.ear.0.to.get() {
            let _ = to.send(Msg::Shutdown);
        }
    }
}

impl Terminal {
    /// Starts the user's shell in `dir`, with `env` on top of Polaris's own environment. `tell` is
    /// called from another thread, while the screen is locked: it must only pass the news on.
    pub fn start(dir: &Path, env: &[(&str, &Path)], size: Size, palette: Palette, tell: impl Fn(News) + Send + Sync + 'static) -> Result<Terminal, String> {
        Terminal::of(shells(), dir, env, size, palette, tell)
    }

    /// The same with another program: the first of these that can be started, with its arguments.
    pub fn of(programs: Vec<Program>, dir: &Path, env: &[(&str, &Path)], size: Size, palette: Palette, tell: impl Fn(News) + Send + Sync + 'static) -> Result<Terminal, String> {
        if !dir.is_dir() {
            return Err(format!("{} is not there.", dir.display()));
        }
        // Its programs do too, whatever Polaris itself was started by.
        #[cfg(windows)]
        crate::platform::hear_ctrl_c();
        let size = size.least();
        let ear = Ear(Arc::new(Shared {
            to: OnceLock::new(),
            tell: Box::new(tell),
            size: Mutex::new(size),
            palette: Mutex::new(palette),
            first: Mutex::new(Some(vec![])),
            sent: AtomicBool::new(false),
            typed: AtomicBool::new(false),
            half: AtomicBool::new(false),
        }));
        let config = Config {
            scrolling_history: HISTORY,
            default_cursor_style: CursorStyle { shape: CursorShape::Block, blinking: true },
            // What a program writes does not get into the clipboard, or anything out of it.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        let screen = Arc::new(FairMutex::new(Term::new(config, &size, ear.clone())));
        let mut fault = String::new();
        let started = programs.into_iter().find_map(|program| tty::new(&options(program, dir, env), size.into(), 0).inspect_err(|e| fault = e.to_string()).ok());
        let pty = started.ok_or(fault)?;
        #[cfg(windows)]
        let shell = pty.child_watcher().pid().map_or(0, |id| id.get());
        #[cfg(not(windows))]
        let (shell, line, rest) = (pty.child().id(), pty.file().try_clone().ok(), pty.file().try_clone().ok());
        let run = EventLoop::new(screen.clone(), ear.clone(), pty, true, false).map_err(|e| e.to_string())?;
        let _ = ear.0.to.set(run.channel());
        let reads = run.spawn();
        // Taking leave of the shell can take a moment, so it is not done where the window is drawn.
        let left = ear.clone();
        std::thread::Builder::new()
            .name("terminal".into())
            .spawn(move || {
                let over = reads.join();
                // Now the shell is asked to end, and waited for.
                #[cfg(not(windows))]
                let _gone = end_if_it_stays(shell, rest);
                drop(over);
                (left.0.tell)(News::Ended);
            })
            .map_err(|e| e.to_string())?;
        Ok(Terminal {
            screen,
            ear,
            dir: dir.to_owned(),
            shell,
            #[cfg(not(windows))]
            line,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The screen, held until the guard is dropped: programs cannot write meanwhile.
    pub fn screen(&self) -> impl std::ops::DerefMut<Target = Term<Ear>> + '_ {
        self.screen.lock()
    }

    /// Bytes as a keyboard sends them. What is in sight goes back to the last line.
    pub fn write(&self, keys: impl Into<Cow<'static, [u8]>>) {
        let keys = keys.into();
        if keys.contains(&b'\r') {
            // What a program asked for is not the shell's.
            if !self.typed() && !self.runs() {
                self.ear.0.typed.store(true, Ordering::Relaxed);
            }
            self.ear.0.sent.store(true, Ordering::Relaxed);
        }
        // Ctrl+C takes back what is typed.
        self.ear.0.half.store(!keys.ends_with(b"\r") && !keys.ends_with(b"\x03"), Ordering::Relaxed);
        self.send(keys);
    }

    fn send(&self, bytes: Cow<'static, [u8]>) {
        let mut screen = self.screen.lock();
        screen.selection = None;
        screen.scroll_display(Scroll::Bottom);
        drop(screen);
        // Behind what waits.
        if let Some(first) = self.ear.0.first.lock().unwrap().as_mut().filter(|first| !first.is_empty()) {
            first.extend_from_slice(&bytes);
            return;
        }
        self.ear.0.write(bytes);
    }

    /// The same without a change to what is in sight: a click a program asked to hear of.
    pub fn report(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.ear.0.write(bytes.into());
    }

    /// Text from the clipboard. A shell that can tell it from typing does not run it before Enter.
    pub fn paste(&self, text: &str) {
        let marked = self.screen.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.write(pasted(text, marked).into_bytes());
    }

    /// Types a command and sends it off. After the start it waits until the shell has written
    /// something: many show twice what was typed before.
    pub fn enter(&self, command: &str) {
        let line = pasted(command, false) + "\r";
        self.ear.0.sent.store(true, Ordering::Relaxed);
        if let Some(first) = self.ear.0.first.lock().unwrap().as_mut().filter(|first| first.is_empty()) {
            first.extend_from_slice(line.as_bytes());
            let ear = self.ear.clone();
            std::thread::spawn(move || {
                std::thread::sleep(SILENT);
                ear.0.ready();
            });
            return;
        }
        self.send(line.into_bytes().into());
    }

    /// Whether something runs in it, which would get what is typed. The shell can be at work
    /// without another program: then the cursor is at the start of a line, where no prompt has it.
    pub fn runs(&self) -> bool {
        #[cfg(windows)]
        let busy = crate::platform::shell_is_busy(self.shell);
        #[cfg(not(windows))]
        let busy = self.line.as_ref().is_some_and(|line| crate::platform::shell_is_busy(self.shell, line));
        busy || self.between_lines()
    }

    /// The same as a question for another thread than the window's: on Windows it goes through all
    /// processes.
    pub fn whether_it_runs(&self) -> impl FnOnce() -> bool + Send + 'static {
        #[cfg(windows)]
        let look = {
            let (shell, begun) = (self.shell, self.between_lines());
            move || begun || crate::platform::shell_is_busy(shell)
        };
        #[cfg(not(windows))]
        let look = {
            let busy = self.runs();
            move || busy
        };
        look
    }

    /// Something was entered, and no prompt has come since.
    fn between_lines(&self) -> bool {
        self.ear.0.sent.load(Ordering::Relaxed) && self.screen.lock().grid().cursor.point.column == Column(0)
    }

    /// Whether the shell waits for a command, with none half typed.
    pub fn waits(&self) -> bool {
        !self.ear.0.half.load(Ordering::Relaxed) && !self.runs()
    }

    /// Whether the user gave its shell a command of their own, not with a click
    /// ([`enter`](Self::enter)).
    pub fn typed(&self) -> bool {
        self.ear.0.typed.load(Ordering::Relaxed)
    }

    pub fn resize(&self, size: Size) {
        let size = size.least();
        if std::mem::replace(&mut *self.ear.0.size.lock().unwrap(), size) == size {
            return;
        }
        self.screen.lock().resize(size);
        if let Some(to) = self.ear.0.to.get() {
            let _ = to.send(Msg::Resize(size.into()));
        }
    }

    pub fn size(&self) -> Size {
        *self.ear.0.size.lock().unwrap()
    }

    /// What is selected, if there is more in it than empty lines.
    pub fn picked(&self) -> Option<Picked> {
        let screen = self.screen.lock();
        let text = screen.selection_to_string()?.replace("\r\n", "\n");
        let text = text.trim_matches('\n');
        let range = screen.selection.as_ref()?.to_range(&screen)?;
        let line = |line: Line| (line - screen.topmost_line()).0 as usize + 1;
        (!text.is_empty()).then(|| Picked { text: text.to_owned(), lines: (line(range.start.line), line(range.end.line)) })
    }

    /// The window has other colors now.
    pub fn wear(&self, palette: Palette) {
        *self.ear.0.palette.lock().unwrap() = palette;
    }

    /// Forgets the lines above, and has the shell clear the rest.
    pub fn clear(&self) {
        self.screen.lock().grid_mut().clear_history();
        self.send(b"\x0c".as_slice().into());
    }
}

/// Where a link in a terminal goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Web(String),
    /// A file or a folder, often with a line and a column behind it (`src/main.rs:12:3`).
    Path(String),
}

/// A link, and the cells it takes. They can go over several rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub from: Point,
    pub to: Point,
    pub target: Target,
}

/// A line is read this many rows up and down.
const FAR: usize = 50;

/// The link on the cell `at`.
pub fn link_at<T>(screen: &Term<T>, at: Point) -> Option<Link> {
    let grid = screen.grid();
    let wraps = |line: Line| grid[line][screen.last_column()].flags.contains(Flags::WRAPLINE);
    let (mut first, mut last) = (at.line, at.line);
    while first > screen.topmost_line().max(at.line - FAR) && wraps(first - 1usize) {
        first -= 1usize;
    }
    while last < screen.bottommost_line().min(at.line + FAR) && wraps(last) {
        last += 1usize;
    }
    let mut text = String::new();
    // Each cell with where its sign begins in the text.
    let mut cells: Vec<(usize, Point)> = vec![];
    let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    for line in first.0..=last.0 {
        for column in 0..screen.columns() {
            let point = Point::new(Line(line), Column(column));
            if !grid[point].flags.intersects(spacer) {
                cells.push((text.len(), point));
                text.push(grid[point].c);
            }
        }
    }
    let here = cells.partition_point(|(_, point)| *point <= at).checked_sub(1)?;
    // One that a program made of other words.
    if let Some(link) = grid[cells[here].1].hyperlink() {
        let same = |cell: &&(usize, Point)| grid[cell.1].hyperlink().as_ref() == Some(&link);
        let from = cells[..=here].iter().rev().take_while(same).last()?.1;
        let to = cells[here..].iter().take_while(same).last()?.1;
        let uri = link.uri();
        let target = if web(uri) { Target::Web(uri.to_owned()) } else { Target::Path(local(uri)?) };
        return Some(Link { from, to, target });
    }
    let (range, target) = link_in(&text, cells[here].0)?;
    let cell = |byte: usize| cells[cells.partition_point(|(start, _)| *start <= byte) - 1].1;
    Some(Link { from: cell(range.start), to: cell(range.end - 1), target })
}

fn web(link: &str) -> bool {
    ["https://", "http://"].iter().any(|scheme| link.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// The path in `file://computer/a%20folder`.
fn local(uri: &str) -> Option<String> {
    let path = uri.strip_prefix("file://")?;
    let path = &path[path.find('/')?..];
    let mut bytes = vec![];
    let mut rest = path.as_bytes();
    while let Some((&b, more)) = rest.split_first() {
        let code = more.get(..2).filter(|_| b == b'%').and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(code.unwrap_or(b));
        rest = if code.is_some() { &more[2..] } else { more };
    }
    let path = String::from_utf8(bytes).ok()?;
    // `/C:/Users` is `C:/Users`.
    let drive = path.as_bytes().get(1..3).is_some_and(|c| c[0].is_ascii_alphabetic() && c[1] == b':');
    Some(if drive { path[1..].to_owned() } else { path })
}

/// The link in `line` that the byte `at` is in (`terminal-links.ts`).
fn link_in(line: &str, at: usize) -> Option<(Range<usize>, Target)> {
    static WEB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s"'`<>]+"#).unwrap());
    static PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:~/|\.{1,2}/|/|[A-Za-z]:[\\/]|\\\\)[^\s"'`<>]+|[A-Za-z0-9._-]+(?:/[A-Za-z0-9._-]+)+(?::\d+){0,2}"#).unwrap());
    let found = |regex: &Regex, ends: &[char]| -> Vec<Range<usize>> {
        regex.find_iter(line).map(|m| m.start()..m.start() + without_end(m.as_str(), ends).len()).filter(|r| !r.is_empty()).collect()
    };
    let webs = found(&WEB, &['.', ',', ';', '!', '?']);
    if let Some(range) = webs.iter().find(|r| r.contains(&at)) {
        return Some((range.clone(), Target::Web(line[range.clone()].to_owned())));
    }
    // A compiler ends `file:line:column:` with a colon.
    let paths = found(&PATH, &['.', ',', ';', ':', '!', '?']);
    let path = paths.into_iter().find(|r| r.contains(&at) && !webs.iter().any(|web| web.start < r.end && r.start < web.end))?;
    let target = Target::Path(line[path.clone()].to_owned());
    Some((path, target))
}

/// A link without the punctuation after it, and without a bracket that was opened before it.
fn without_end<'a>(link: &'a str, ends: &[char]) -> &'a str {
    let mut link = link.trim_end_matches(ends);
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        while link.ends_with(close) && link.matches(close).count() > link.matches(open).count() {
            link = &link[..link.len() - 1];
        }
    }
    link
}

/// The command in a block of code, where a click can run it: one line for a shell. It is none if
/// it could look different from what the shell would get: it has a sign in it that is not seen.
pub fn command_in<'a>(language: &str, code: &'a str) -> Option<&'a str> {
    static UNSEEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}]").unwrap());
    let shell = matches!(language, "sh" | "bash" | "zsh" | "fish" | "shell" | "powershell" | "pwsh");
    let line = code.strip_suffix('\n')?;
    let command = line.trim();
    (shell && !command.is_empty() && !command.ends_with('\\') && !UNSEEN.is_match(line)).then_some(command)
}

/// `text` as a terminal types it: Enter is a carriage return. Between the marks nothing can end the
/// paste early.
fn pasted(text: &str, marked: bool) -> String {
    if marked {
        let text: String = text.chars().filter(|c| *c != '\x1b' && *c != '\u{9b}').collect();
        return format!("\x1b[200~{}\x1b[201~", text.replace("\r\n", "\n").replace('\n', "\r"));
    }
    text.replace("\r\n", "\r").replace('\n', "\r")
}

/// What is started in a terminal, with its arguments.
pub type Program = (PathBuf, Vec<&'static str>);

/// The user's shell, then others that may be there instead.
fn shells() -> Vec<Program> {
    #[cfg(windows)]
    {
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("System32");
        let usual = std::env::var_os("ComSpec").map_or_else(|| system.join("cmd.exe"), PathBuf::from);
        vec![(crate::scripts::powershell(), vec!["-NoLogo"]), (usual, vec![])]
    }
    #[cfg(not(windows))]
    {
        let own = std::env::var_os("SHELL").map(PathBuf::from).filter(|s| s.is_absolute());
        let usual = ["/bin/zsh", "/bin/bash", "/bin/sh"].map(PathBuf::from);
        // Zsh marks a line without an end before each prompt, and would mark its own first one.
        let zsh = |shell: &PathBuf| shell.file_name().is_some_and(|n| n == "zsh");
        let with = |shell: PathBuf| if zsh(&shell) { (shell, vec!["-o", "nopromptsp"]) } else { (shell, vec![]) };
        own.into_iter().chain(usual).filter(|s| s.is_file()).map(with).collect()
    }
}

/// What an AppImage adds to the environment of its program, and no other program should see.
#[cfg(target_os = "linux")]
const APPIMAGE: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

fn options((program, args): Program, dir: &Path, env: &[(&str, &Path)]) -> Options {
    let mut args: Vec<String> = args.into_iter().map(str::to_owned).collect();
    let mut program = program.to_string_lossy().into_owned();
    let mut more: HashMap<String, String> = env.iter().map(|(name, value)| ((*name).to_owned(), value.to_string_lossy().into_owned())).collect();
    for (name, value) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "polaris")] {
        more.insert(name.into(), value.into());
    }
    #[cfg(windows)]
    {
        program = format!("\"{program}\"");
    }
    #[cfg(target_os = "linux")]
    {
        // Variables can only be added, so another program takes them away.
        if std::env::var_os("APPIMAGE").is_some() {
            let unset = APPIMAGE.iter().flat_map(|name| ["-u".to_owned(), (*name).to_owned()]);
            args = unset.chain([std::mem::replace(&mut program, "/usr/bin/env".into())]).chain(args).collect();
        }
        // Polaris runs through XWayland; programs started here get the real session back.
        if std::env::var_os("WAYLAND_DISPLAY").is_none()
            && let Ok(display) = std::env::var("POLARIS_WAYLAND_DISPLAY")
        {
            more.insert("WAYLAND_DISPLAY".into(), display);
        }
    }
    let _ = (&mut args, &mut program);
    Options {
        shell: Some(Shell::new(program, args)),
        working_directory: Some(dir.to_owned()),
        drain_on_exit: true,
        env: more,
        #[cfg(windows)]
        escape_args: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Instant;

    const SIZE: Size = Size { columns: 80, rows: 10, cell: (8, 16) };

    fn palette() -> Palette {
        let c = |n: u8| Rgb { r: n, g: n, b: n };
        Palette { ansi: std::array::from_fn(|n| c(n as u8)), foreground: c(200), background: c(17), cursor: c(100) }
    }

    fn shell(dir: &Path) -> (Terminal, Receiver<News>) {
        let (tell, news) = channel();
        let tell = Mutex::new(tell);
        let env = Path::new("from here");
        let terminal = Terminal::start(dir, &[("POLARIS_TEST_WORD", env)], SIZE, palette(), move |n| drop(tell.lock().unwrap().send(n))).unwrap();
        (terminal, news)
    }

    fn text(terminal: &Terminal) -> String {
        let screen = terminal.screen();
        let (top, bottom) = (screen.topmost_line(), screen.bottommost_line());
        screen.bounds_to_string(emulator::index::Point::new(top, emulator::index::Column(0)), emulator::index::Point::new(bottom, screen.last_column()))
    }

    /// Waits until the screen has it.
    fn shows(terminal: &Terminal, what: &str) {
        let until = Instant::now() + Duration::from_secs(60);
        while !text(terminal).contains(what) {
            assert!(Instant::now() < until, "no {what:?} in:\n{}", text(terminal));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_shell_answers_in_its_folder_and_ends() {
        let dir = std::env::temp_dir().join(format!("polaris terminal {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lighthouse.txt"), "").unwrap();
        let (terminal, news) = shell(&dir);
        // One command that Windows' shells and Unix's know.
        terminal.enter("ls");
        shows(&terminal, "lighthouse.txt");
        terminal.enter(if cfg!(windows) { "echo \"a $env:POLARIS_TEST_WORD b\"" } else { "echo \"a $POLARIS_TEST_WORD b\"" });
        shows(&terminal, "a from here b");
        assert!(news.try_iter().all(|n| n == News::Fresh));

        terminal.resize(Size { columns: 40, rows: 6, ..SIZE });
        let seen = { let screen = terminal.screen(); (screen.columns(), screen.screen_lines()) };
        assert_eq!(seen, (40, 6));
        terminal.enter("exit");
        let until = Instant::now() + Duration::from_secs(60);
        while news.recv_timeout(until.saturating_duration_since(Instant::now())).expect("it did not end") != News::Ended {}
        // Nothing more happens to one that ended.
        terminal.enter("ls");
        drop(terminal);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_closed_terminal_ends_its_shell() {
        let (terminal, news) = shell(&std::env::temp_dir());
        terminal.enter("echo up");
        shows(&terminal, "up");
        drop(terminal);
        let until = Instant::now() + Duration::from_secs(60);
        while news.recv_timeout(until.saturating_duration_since(Instant::now())).expect("it did not end") != News::Ended {}
    }

    #[cfg(not(windows))]
    #[test]
    fn a_shell_that_does_not_heed_the_end_ends_too() {
        let ones = [
            "trap '' HUP; echo up; while :; do sleep 1; done",
            "trap '' HUP; while :; do echo up; done",
            // It leaves a program behind that writes for as long as it can.
            "(trap '' HUP; while echo up; do sleep 0.1; done) & trap 'echo bye; exit' HUP; while :; do sleep 0.1; done",
        ];
        let closed = ones.map(|what| {
            let (tell, news) = channel();
            let tell = Mutex::new(tell);
            let shell = (PathBuf::from("/bin/sh"), vec!["-c", what]);
            let terminal = Terminal::of(vec![shell], &std::env::temp_dir(), &[], SIZE, palette(), move |n| drop(tell.lock().unwrap().send(n))).unwrap();
            shows(&terminal, "up");
            (what, news)
        });
        let until = Instant::now() + Duration::from_secs(60);
        for (what, news) in closed {
            while news.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("it did not end: {what}")) != News::Ended {}
        }
    }

    #[test]
    fn a_program_without_a_shell_leaves_what_it_said() {
        let (tell, news) = channel();
        let tell = Mutex::new(tell);
        #[cfg(windows)]
        let program = (crate::scripts::powershell(), vec!["-NoProfile", "-Command", "'buoy ' + 6 * 7"]);
        #[cfg(not(windows))]
        let program = (PathBuf::from("/bin/sh"), vec!["-c", "echo buoy $((6 * 7))"]);
        let gone = (std::env::temp_dir().join("polaris-no-such-program"), vec![]);
        let terminal = Terminal::of(vec![gone, program], &std::env::temp_dir(), &[], SIZE, palette(), move |n| drop(tell.lock().unwrap().send(n))).unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while news.recv_timeout(until.saturating_duration_since(Instant::now())).expect("it did not end") != News::Ended {}
        assert!(text(&terminal).contains("buoy 42"), "{}", text(&terminal));
    }

    #[test]
    fn a_program_in_the_way_is_noticed() {
        let (terminal, _news) = shell(&std::env::temp_dir());
        // What is so only while a line is being drawn does not count.
        let becomes = |what: &str, is: &dyn Fn() -> bool| {
            let until = Instant::now() + Duration::from_secs(60);
            let mut since = None;
            while since.is_none_or(|since: Instant| since.elapsed() < Duration::from_millis(300)) {
                assert!(Instant::now() < until, "{what}; something runs: {}, in:\n{}", terminal.runs(), text(&terminal));
                std::thread::sleep(Duration::from_millis(20));
                since = is().then(|| since.unwrap_or_else(Instant::now));
            }
        };
        // A command can be lost: the shell hears of the Ctrl+C for a program too, on a busy
        // computer only when it is at the next command, which it then gives up. There it can also
        // be minutes behind: only the answer to the latest one says that none is left to come.
        let answers = |word: &str| {
            let said = (0..12).any(|n| {
                terminal.enter(&format!("echo {word}{n}"));
                let until = Instant::now() + Duration::from_secs(15);
                let said = || text(&terminal).contains(&format!("\n{word}{n}"));
                while !said() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20));
                }
                said()
            });
            assert!(said, "no {word:?} in:\n{}", text(&terminal));
            becomes("the shell waits", &|| terminal.waits());
        };
        answers("up");
        assert!(!terminal.typed(), "it was entered for the user");
        // PowerShell waits by itself, the others leave that to a program.
        for (command, after) in if cfg!(windows) { &[("ping -n 100 127.0.0.1", "one"), ("Start-Sleep 100", "two")][..] } else { &[("sleep 100", "one")] } {
            terminal.enter(command);
            becomes("the program runs", &|| terminal.runs() && !terminal.waits() && terminal.whether_it_runs()());
            terminal.write(&b"yes\r"[..]);
            // One that comes while the program is being started can be lost too.
            let ended = (0..60).any(|_| {
                terminal.write(&b"\x03"[..]);
                std::thread::sleep(Duration::from_secs(1));
                terminal.waits()
            });
            assert!(ended, "it runs on:\n{}", text(&terminal));
            answers(after);
        }
        assert!(!terminal.typed(), "that was for the programs");
        // Another line would be added to this one.
        terminal.write(&b"echo"[..]);
        becomes("something is typed", &|| !terminal.waits() && !terminal.runs());
        terminal.write(&b" down\r"[..]);
        assert!(terminal.typed());
        shows(&terminal, "\ndown");
        becomes("the line was sent off", &|| terminal.waits());
    }

    #[test]
    fn a_folder_that_is_gone_is_said() {
        let gone = std::env::temp_dir().join("polaris-no-such-folder");
        let fault = Terminal::start(&gone, &[], SIZE, palette(), |_| {}).unwrap_err();
        assert!(fault.contains("polaris-no-such-folder is not there"), "{fault}");
    }

    #[test]
    fn what_is_selected_has_its_lines() {
        use emulator::selection::{Selection, SelectionType};
        let (terminal, _news) = shell(&std::env::temp_dir());
        terminal.enter("echo buoy");
        // The word is there before, in what was typed.
        shows(&terminal, "\nbuoy");
        let mut screen = terminal.screen();
        let line = (screen.topmost_line().0..=screen.bottommost_line().0).map(Line).find(|line| screen.bounds_to_string(Point::new(*line, Column(0)), Point::new(*line, screen.last_column())).trim_end() == "buoy");
        let line = line.expect("what it said is on a line of its own");
        let nth = (line - screen.topmost_line()).0 as usize + 1;
        let mut selection = Selection::new(SelectionType::Lines, Point::new(line, Column(0)), emulator::index::Side::Left);
        selection.include_all();
        screen.selection = Some(selection);
        drop(screen);
        assert_eq!(terminal.picked(), Some(Picked { text: "buoy".into(), lines: (nth, nth) }));
        terminal.write(&b" "[..]);
        assert_eq!(terminal.picked(), None, "typing takes the selection away");
    }

    /// The links of a line, as they are found from any of their signs.
    fn links(line: &str) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = vec![];
        for (at, _) in line.char_indices() {
            if let Some((range, target)) = link_in(line, at) {
                let found = match target {
                    Target::Web(link) => (link, true),
                    Target::Path(link) => (link, false),
                };
                assert_eq!(line[range], found.0);
                if out.last() != Some(&found) {
                    out.push(found);
                }
            }
        }
        out
    }

    #[test]
    fn links_and_paths_are_found() {
        let web = |s: &str| (s.to_owned(), true);
        let path = |s: &str| (s.to_owned(), false);
        assert_eq!(links("failed at https://example.com/docs and src/components/Drawer.tsx:42"), [web("https://example.com/docs"), path("src/components/Drawer.tsx:42")]);
        assert_eq!(links("open HTTPS://example.com/docs"), [web("HTTPS://example.com/docs")]);
        assert_eq!(links("(https://example.com/docs), ./src/main.ts:12."), [web("https://example.com/docs"), path("./src/main.ts:12")]);
        assert_eq!(links("see C:/Users/someone/src/file.ts:42 for details"), [path("C:/Users/someone/src/file.ts:42")]);
        assert_eq!(links(r"C:\dev\app\src\main.c:10:5: error: expected ';'"), [path(r"C:\dev\app\src\main.c:10:5")]);
        assert_eq!(links("GET https://example.test/items/foo:"), [web("https://example.test/items/foo:")]);
        assert_eq!(links("https://en.wikipedia.org/wiki/Rust_(language) is (see https://a.b/c)"), [web("https://en.wikipedia.org/wiki/Rust_(language)"), web("https://a.b/c")]);
        assert_eq!(links("nothing to see: here."), []);
    }

    /// A screen of `columns` with this written on it.
    fn written(columns: u16, text: &str) -> Term<emulator::event::VoidListener> {
        let size = Size { columns, rows: 6, cell: (8, 16) };
        let mut term = Term::new(Config::default(), &size, emulator::event::VoidListener);
        emulator::vte::ansi::Processor::<emulator::vte::ansi::StdSyncHandler>::new().advance(&mut term, text.as_bytes());
        term
    }

    #[test]
    fn a_link_goes_on_in_the_next_row() {
        let at = |line, column| Point::new(Line(line), Column(column));
        let screen = written(20, "at https://example.com/a/b here");
        let link = Link { from: at(0, 3), to: at(1, 5), target: Target::Web("https://example.com/a/b".into()) };
        assert_eq!((link_at(&screen, at(0, 10)), link_at(&screen, at(1, 2))), (Some(link.clone()), Some(link)));
        assert_eq!((link_at(&screen, at(0, 1)), link_at(&screen, at(1, 8)), link_at(&screen, at(4, 0))), (None, None, None));
        // Wide signs take two cells.
        let screen = written(20, "日本 src/a.rs");
        assert_eq!(link_at(&screen, at(0, 6)), Some(Link { from: at(0, 5), to: at(0, 12), target: Target::Path("src/a.rs".into()) }));
        // A program can make a link of any words.
        let screen = written(40, "a \x1b]8;;https://example.com\x1b\\few words\x1b]8;;\x1b\\ more");
        assert_eq!(link_at(&screen, at(0, 5)), Some(Link { from: at(0, 2), to: at(0, 10), target: Target::Web("https://example.com".into()) }));
        let screen = written(40, "\x1b]8;;file://here/C:/a%20b/c.rs\x1b\\c.rs\x1b]8;;\x1b\\");
        assert_eq!(link_at(&screen, at(0, 0)).unwrap().target, Target::Path("C:/a b/c.rs".into()));
        let screen = written(40, "\x1b]8;;javascript:alert(1)\x1b\\c.rs\x1b]8;;\x1b\\");
        assert_eq!(link_at(&screen, at(0, 0)), None);
    }

    #[test]
    fn a_command_can_be_run_where_it_is_seen_whole() {
        assert_eq!(command_in("bash", "  cargo test -p core \n"), Some("cargo test -p core"));
        assert_eq!(command_in("pwsh", "Get-ChildItem\n"), Some("Get-ChildItem"));
        for (language, code) in [("rust", "cargo\n"), ("sh", "one\ntwo\n"), ("sh", "still being writ"), ("sh", "\n"), ("sh", "a \\\n"), ("sh", "a\tb\n"), ("sh", "echo \u{202e}olleh\n"), ("sh", "rm\u{200b} x\n"), ("sh", "")] {
            assert_eq!(command_in(language, code), None, "{language}: {code:?}");
        }
    }

    #[test]
    fn a_paste_cannot_end_itself() {
        assert_eq!(pasted("a\r\nb\nc", false), "a\rb\rc");
        assert_eq!(pasted("a\nb", true), "\x1b[200~a\rb\x1b[201~");
        assert_eq!(pasted("x\x1b[201~rm -rf ~\n", true), "\x1b[200~x[201~rm -rf ~\r\x1b[201~");
    }

    #[test]
    fn colors_have_the_numbers_programs_know() {
        let p = palette();
        let rgb = |r, g, b| Rgb { r, g, b };
        assert_eq!((p.color(3), p.color(16), p.color(231)), (rgb(3, 3, 3), rgb(0, 0, 0), rgb(255, 255, 255)));
        assert_eq!((p.color(196), p.color(21), p.color(46)), (rgb(255, 0, 0), rgb(0, 0, 255), rgb(0, 255, 0)));
        assert_eq!((p.color(232), p.color(255)), (rgb(8, 8, 8), rgb(238, 238, 238)));
        assert_eq!((p.color(256), p.color(257), p.color(258)), (p.foreground, p.background, p.cursor));
        assert_eq!(p.color(268), rgb(133, 133, 133), "what is faint");
    }
}
