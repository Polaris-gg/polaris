//! What differs between Linux, macOS and Windows: the home folder, finding and
//! starting programs, opening links, native dialogs, fonts and the time zone.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Windows only: a window app must not flash a console for each helper it starts.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// `std::process::Command::new`, without a console window on Windows. The program starts in the home
/// folder, as from a menu: after `polaris .` Polaris's own folder is a project, and the agents'
/// programs load settings and plugins from where they start, which an isolated agent can have written.
pub fn cmd(program: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(program);
    let home = home();
    if home.is_dir() {
        c.current_dir(home);
    }
    if let Some(path) = crate::sandbox::safe_path() {
        c.env("PATH", path);
    }
    #[cfg(windows)]
    {
        std::os::windows::process::CommandExt::creation_flags(&mut c, NO_WINDOW);
        hear_ctrl_c();
    }
    c
}

#[cfg(windows)]
pub(crate) use console::hear_ctrl_c;

/// Windows: asking a program to stop as Ctrl+C does. There is no SIGTERM there, and a program
/// can send Ctrl+C only to the console it is attached to; each program [`cmd`] starts has one
/// of its own, without a window.
#[cfg(windows)]
mod console {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(process: u32) -> i32;
        fn FreeConsole() -> i32;
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
        fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
    }

    /// The programs started from here on hear Ctrl+C. Whether one ignores it is inherited:
    /// started by something that does (a launcher, a shell's background job), Polaris would
    /// hand that on, and a turn could only be killed.
    pub fn hear_ctrl_c() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        // SAFETY: no handler is passed: the call only clears this process's "ignore Ctrl+C" flag.
        ONCE.call_once(|| unsafe {
            SetConsoleCtrlHandler(None, 0);
        });
    }

    /// Sends Ctrl+C to the programs on the console of `process`. The caller leaves its own
    /// console for that and ignores Ctrl+C from then on: only for a process started to do this.
    pub fn send_ctrl_c(process: u32) -> bool {
        // SAFETY: calls into kernel32 that take numbers and no pointers.
        unsafe {
            FreeConsole();
            if AttachConsole(process) == 0 {
                return false;
            }
            SetConsoleCtrlHandler(None, 1);
            let sent = GenerateConsoleCtrlEvent(0, 0) != 0;
            // The console starts a thread in each of its programs to tell them: stay for that.
            std::thread::sleep(std::time::Duration::from_millis(200));
            FreeConsole();
            sent
        }
    }
}

/// Windows: with this argument and a process id the app, started once more, sends that
/// process's console Ctrl+C and leaves (see [`terminate`]).
#[cfg(windows)]
pub const CTRL_C_ARG: &str = "--send-ctrl-c";

/// The app's own program, which [`terminate`] starts with [`CTRL_C_ARG`].
#[cfg(windows)]
static CTRL_C_SENDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The first thing the app does with its arguments. Windows: asked to send Ctrl+C
/// ([`CTRL_C_ARG`] and a process id), it does that and returns the exit code to leave with;
/// otherwise it notes its program, so that a turn can be asked to stop. Nothing elsewhere.
pub fn ctrl_c_helper(args: &[String]) -> Option<i32> {
    #[cfg(windows)]
    {
        if let [flag, process] = args && flag == CTRL_C_ARG {
            return Some(if process.parse().is_ok_and(console::send_ctrl_c) { 0 } else { 1 });
        }
        if let Ok(me) = std::env::current_exe() {
            let _ = CTRL_C_SENDER.set(me);
        }
    }
    let _ = args;
    None
}

/// The same for tokio. The program gets no input unless it is given some: tokio would hand it
/// Polaris's own, and one that reads it would wait for good, or take what is typed in the terminal
/// Polaris was started from.
pub fn acmd(program: impl AsRef<OsStr>) -> tokio::process::Command {
    let mut c = tokio::process::Command::from(cmd(program));
    c.stdin(std::process::Stdio::null());
    c
}

/// What this computer is called, for other devices of the user.
pub fn computer_name() -> String {
    let said = |program: &str, args: &[&str]| cmd(program).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let name = if cfg!(target_os = "macos") {
        said("scutil", &["--get", "ComputerName"])
    } else if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else {
        std::fs::read_to_string("/etc/hostname").ok()
    };
    name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Polaris".into())
}

/// The file in `dir` at a path as git writes it: `/` between the parts, and any bytes on Unix.
pub fn git_path(dir: &Path, path: &[u8]) -> PathBuf {
    #[cfg(unix)]
    return dir.join(<OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path));
    #[cfg(not(unix))]
    dir.join(String::from_utf8_lossy(path).as_ref())
}

/// `$HOME`; on Windows, where it is usually unset, `%USERPROFILE%`.
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Where a path leads, with links followed and each name as the system has it
/// ([`Path::canonicalize`]), and on Windows in the form that everybody there writes.
pub fn real_path(path: &Path) -> std::io::Result<PathBuf> {
    path.canonicalize().map(short_form)
}

/// `\\?\C:\work` as `C:\work`. Windows itself says the long form for a real path, but `cmd`, and so
/// every npm script, refuses to work in a folder of that name, PowerShell shows it in every prompt,
/// and an agent is told it as its own.
pub fn short_form(path: PathBuf) -> PathBuf {
    let short = match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(shared) if shared.starts_with(r"UNC\") => format!(r"\\{}", &shared[4..]),
        Some(disk) if matches!(disk.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic()) => disk.to_owned(),
        _ => return path,
    };
    short.into()
}

/// The Forgejo CLI's (`fj`) sign-ins, where its `directories` crate puts them: the data folder
/// for `forgejo-cli` (`$XDG_DATA_HOME`, else `~/.local/share`, on Linux).
pub fn fj_keys_path() -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        home().join("Library/Application Support/forgejo-cli.forgejo-cli")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData/Roaming")).join("forgejo-cli").join("forgejo-cli").join("data")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(".local/share")).join("forgejo-cli")
    };
    base.join("keys.json")
}

/// The file that starts this app: the AppImage itself when running from one,
/// since the program inside it only exists while it runs.
pub fn this_program() -> Option<PathBuf> {
    program_file(std::env::var_os("APPIMAGE").map(PathBuf::from), std::env::current_exe().ok())
}

fn program_file(appimage: Option<PathBuf>, running: Option<PathBuf>) -> Option<PathBuf> {
    appimage.filter(|p| p.is_file()).or(running)
}

/// The file names a program may have.
pub fn program_names(name: &str) -> Vec<String> {
    if cfg!(windows) && Path::new(name).extension().is_none() {
        // A real executable first: batch shims cannot take every argument.
        ["exe", "cmd", "bat"].iter().map(|e| format!("{name}.{e}")).collect()
    } else {
        vec![name.to_owned()]
    }
}

/// `path` with more folders after it, in this system's `PATH` form.
pub fn join_path(path: &str, more: impl IntoIterator<Item = PathBuf>) -> String {
    let all: Vec<PathBuf> = std::env::split_paths(path).filter(|p| !p.as_os_str().is_empty()).chain(more).collect();
    std::env::join_paths(all).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| path.to_owned())
}

/// Apps started from the Finder get a bare `PATH`: add where Homebrew and
/// friends put `git`, `gh` and the rest. Call before any thread starts.
pub fn repair_path() {
    if cfg!(target_os = "macos") {
        let path = std::env::var("PATH").unwrap_or_default();
        let more = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);
        let more: Vec<_> = more.into_iter().filter(|m| !std::env::split_paths(&path).any(|p| &p == m)).collect();
        // SAFETY: the caller runs this first in `main`.
        unsafe { std::env::set_var("PATH", join_path(&path, more)) };
    }
}

fn start(program: &str, args: &[&OsStr]) {
    if let Ok(mut child) = cmd(program).args(args).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// The openers to try for a path, in order: program and the arguments before
/// the path (`None` marks the D-Bus file-manager call, which takes a URI).
///
/// On Linux `gio open` comes first: `xdg-open` outside a known desktop (Hyprland,
/// Sway, ...) cannot read a quoted `Exec=` line and then hands folders to a web
/// browser. For a folder the file manager's D-Bus service is next, and
/// `xdg-open` is last.
pub fn openers(os: &str, is_dir: bool) -> Vec<(&'static str, Vec<&'static str>)> {
    match os {
        "windows" => vec![("explorer", vec![])],
        "macos" => vec![("open", vec![])],
        _ => {
            let mut v = vec![("gio", vec!["open"])];
            if is_dir {
                v.push((
                    "gdbus",
                    vec![
                        "call",
                        "--session",
                        "--dest",
                        "org.freedesktop.FileManager1",
                        "--object-path",
                        "/org/freedesktop/FileManager1",
                        "--method",
                        "org.freedesktop.FileManager1.ShowFolders",
                    ],
                ));
            }
            v.push(("xdg-open", vec![]));
            v
        }
    }
}

/// The arguments after an opener's own: the path, or for the D-Bus call the
/// folder's `file://` URI as a GVariant string list and an empty startup id.
fn opener_args(program: &str, path: &Path) -> Vec<std::ffi::OsString> {
    if program == "gdbus" {
        // `file_uri` percent-encodes quotes and backslashes, so the literal is safe.
        let uri = file_uri(path);
        vec![format!("['{uri}']").into(), "".into()]
    } else {
        vec![path.as_os_str().to_owned()]
    }
}

/// `file://` URI for an absolute path, with everything but unreserved
/// characters and `/` percent-encoded.
pub fn file_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What the system calls the program that shows folders, for "Open in …".
pub fn file_manager(os: &str) -> &'static str {
    match os {
        "windows" => "File Explorer",
        "macos" => "Finder",
        _ => "Files",
    }
}

/// The system by its name and version, or nothing where it does not say. Blocking.
pub fn system_name() -> String {
    let said = |program: &str, args: &[&str]| {
        let out = cmd(program).args(args).stdin(std::process::Stdio::null()).output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let name = match std::env::consts::OS {
        // `Microsoft Windows [Version 10.0.26100.1742]`
        "windows" => said("cmd", &["/c", "ver"]).map(|name| name.replace(['[', ']'], "")),
        "macos" => said("sw_vers", &["-productVersion"]).map(|version| format!("macOS {version}")),
        _ => std::fs::read_to_string("/etc/os-release").ok().and_then(|about| Some(about.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="))?.trim_matches('"').to_owned())),
    };
    name.unwrap_or_default()
}

/// Opens a folder or file with whatever the system uses for it, without
/// waiting: the first opener that exists is started.
pub fn open_path(path: &Path) {
    let path = path.to_owned();
    std::thread::spawn(move || {
        let is_dir = path.is_dir();
        for (program, pre) in openers(std::env::consts::OS, is_dir) {
            let mut c = cmd(program);
            c.args(pre).args(opener_args(program, &path));
            c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            if let Ok(mut child) = c.spawn() {
                match child.wait() {
                    Ok(s) if s.success() || cfg!(windows) => return,
                    _ => continue,
                }
            }
        }
    });
}

/// Like `open_path`, but says when nothing could open it. An opener still
/// running after two seconds has started a program and counts as success.
pub async fn open_path_checked(path: PathBuf) -> Result<(), String> {
    let is_dir = path.is_dir();
    let mut last = String::from("no program to open folders was found");
    for (program, pre) in openers(std::env::consts::OS, is_dir) {
        let mut c = acmd(program);
        c.args(&pre).args(opener_args(program, &path)).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
        let Ok(mut child) = c.spawn() else { continue };
        let mut err = child.stderr.take();
        match tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await {
            Err(_) => {
                // Still running: it found something to open with. Let it finish on its own.
                tokio::spawn(async move { child.wait().await });
                return Ok(());
            }
            // Explorer exits 1 even when it opened the folder.
            Ok(Ok(status)) if status.success() || cfg!(windows) => return Ok(()),
            Ok(_) => {
                let mut s = String::new();
                if let Some(e) = err.as_mut() {
                    let _ = tokio::io::AsyncReadExt::read_to_string(e, &mut s).await;
                }
                last = format!("{program}: {}", s.trim().lines().last().unwrap_or("failed"));
            }
        }
    }
    Err(last)
}

/// What shows a file in the system's file manager, picked out in its folder: the program and
/// its arguments. On Linux that is the D-Bus service the file managers share.
fn revealer(os: &str, path: &Path) -> (&'static str, Vec<std::ffi::OsString>) {
    match os {
        // One argument that Explorer takes apart itself: only the path in it is quoted.
        "windows" => ("explorer", vec![format!("/select,\"{}\"", path.to_string_lossy().replace('/', "\\")).into()]),
        "macos" => ("open", vec!["-R".into(), path.as_os_str().to_owned()]),
        _ => {
            let call = ["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1", "--method", "org.freedesktop.FileManager1.ShowItems"];
            ("gdbus", call.into_iter().map(Into::into).chain(opener_args("gdbus", path)).collect())
        }
    }
}

/// Shows a file in the system's file manager. Where none can pick it out, its folder opens.
pub async fn reveal(path: PathBuf) -> Result<(), String> {
    if !path.exists() {
        return Err("it is not there any more".to_owned());
    }
    let (program, args) = revealer(std::env::consts::OS, &path);
    let mut c = cmd(program);
    #[cfg(windows)]
    for a in &args {
        std::os::windows::process::CommandExt::raw_arg(&mut c, a);
    }
    #[cfg(not(windows))]
    c.args(&args);
    let mut c = tokio::process::Command::from(c);
    c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Ok(mut child) = c.spawn() {
        match tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await {
            Err(_) => {
                tokio::spawn(async move { child.wait().await });
                return Ok(());
            }
            // Explorer exits 1 even when it showed the file.
            Ok(Ok(status)) if status.success() || cfg!(windows) => return Ok(()),
            Ok(_) => {}
        }
    }
    match path.parent() {
        Some(folder) => open_path_checked(folder.to_owned()).await,
        None => Err("it is in no folder".to_owned()),
    }
}

/// The programs that put a PNG file into the clipboard as a picture, with their arguments; the
/// first that works will do. The picture is on their input too, and named in `POLARIS_PICTURE`.
fn picture_copiers(os: &str, file: &Path) -> Vec<(&'static str, Vec<std::ffi::OsString>)> {
    let of = |args: &[&str]| args.iter().map(Into::into).collect::<Vec<std::ffi::OsString>>();
    match os {
        "windows" => {
            let script = "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $p = [Drawing.Image]::FromFile($env:POLARIS_PICTURE); [Windows.Forms.Clipboard]::SetImage($p)";
            vec![("powershell", of(&["-NoProfile", "-STA", "-Command", script]))]
        }
        "macos" => {
            let mut args = of(&["-e", "on run argv", "-e", "set the clipboard to (read (POSIX file (item 1 of argv)) as \u{ab}class PNGf\u{bb})", "-e", "end run"]);
            args.push(file.into());
            vec![("osascript", args)]
        }
        _ => vec![("wl-copy", of(&["--type", "image/png"])), ("xclip", of(&["-selection", "clipboard", "-t", "image/png", "-i"]))],
    }
}

/// Puts a PNG file into the clipboard as a picture.
pub async fn copy_picture(file: PathBuf) -> Result<(), String> {
    let mut last = "wl-clipboard or xclip is needed for it".to_owned();
    // With POLARIS_X11, main hides WAYLAND_DISPLAY from the window library and saves it here.
    let wayland = std::env::var_os("POLARIS_WAYLAND_DISPLAY").or_else(|| std::env::var_os("WAYLAND_DISPLAY")).filter(|w| !w.is_empty());
    for (program, args) in picture_copiers(std::env::consts::OS, &file).into_iter().filter(|(p, _)| *p != "wl-copy" || wayland.is_some()) {
        let picture = std::fs::File::open(&file).map_err(|e| e.to_string())?;
        let mut c = acmd(program);
        c.args(args).env("POLARIS_PICTURE", &file).stdin(picture).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        if let Some(w) = &wayland {
            c.env("WAYLAND_DISPLAY", w);
        }
        match c.status().await {
            Ok(status) if status.success() => return Ok(()),
            Ok(_) => last = format!("{program} failed"),
            Err(_) => {}
        }
    }
    Err(last)
}

/// Opens a link. Callers check the scheme first.
pub fn open_url(url: &str) {
    if cfg!(windows) {
        // Not through `cmd /c start`, which would read `&` in the link as a command.
        start("rundll32", &["url.dll,FileProtocolHandler".as_ref(), url.as_ref()]);
    } else {
        let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        start(program, &[url.as_ref()]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    File,
    Files,
    Folder,
}

/// One dialog program to try, with its arguments. `extensions` limits a file
/// dialog and may be empty. Titles and extensions come from Polaris's own code.
pub fn dialogs(os: &str, pick: Pick, title: &str, extensions: &[&str]) -> Vec<(&'static str, Vec<String>)> {
    let patterns: Vec<String> = extensions.iter().map(|e| format!("*.{e}")).collect();
    match os {
        "macos" => {
            let of_type = if extensions.is_empty() { String::new() } else { format!(" of type {{{}}}", extensions.iter().map(|e| format!("\"{e}\"")).collect::<Vec<_>>().join(", ")) };
            let script = match pick {
                Pick::File => format!("POSIX path of (choose file with prompt \"{title}\"{of_type})"),
                Pick::Folder => format!("POSIX path of (choose folder with prompt \"{title}\")"),
                Pick::Files => format!(
                    "set out to \"\"\nrepeat with f in (choose file with prompt \"{title}\"{of_type} with multiple selections allowed)\nset out to out & POSIX path of f & linefeed\nend repeat\nout"
                ),
            };
            vec![("osascript", vec!["-e".into(), script])]
        }
        "windows" => {
            let body = match pick {
                Pick::Folder => format!("$d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = '{title}'; if ($d.ShowDialog() -ne 'OK') {{ exit 1 }}; $d.SelectedPath"),
                Pick::File | Pick::Files => {
                    let filter = if patterns.is_empty() { "All files|*.*".to_owned() } else { format!("Files|{}", patterns.join(";")) };
                    format!(
                        "$d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = '{title}'; $d.Filter = '{filter}'; $d.Multiselect = ${}; if ($d.ShowDialog() -ne 'OK') {{ exit 1 }}; $d.FileNames",
                        pick == Pick::Files
                    )
                }
            };
            let script = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; {body}");
            vec![("powershell", vec!["-NoProfile".into(), "-STA".into(), "-Command".into(), script])]
        }
        _ => {
            let mut kde = vec!["--title".to_owned(), title.to_owned()];
            let mut gtk = vec!["--file-selection".to_owned(), format!("--title={title}")];
            match pick {
                Pick::Folder => {
                    kde.extend(["--getexistingdirectory".into(), ".".into()]);
                    gtk.push("--directory".into());
                }
                Pick::File | Pick::Files => {
                    kde.extend(["--getopenfilename".into(), ".".into()]);
                    if !patterns.is_empty() {
                        let list = patterns.join(" ");
                        kde.push(format!("{list}|Files ({list})"));
                        let upper: Vec<String> = patterns.iter().map(|p| p.to_uppercase()).collect();
                        gtk.push(format!("--file-filter=Files | {list} {}", upper.join(" ")));
                    }
                    if pick == Pick::Files {
                        kde.extend(["--multiple".into(), "--separate-output".into()]);
                        gtk.extend(["--multiple".into(), "--separator=\n".into()]);
                    }
                }
            }
            vec![("kdialog", kde), ("zenity", gtk)]
        }
    }
}

/// Shows the system's dialog; empty when cancelled or none is available.
/// On Linux the xdg portal goes first when the desktop has one.
pub async fn pick(kind: Pick, title: &str, extensions: &[&str]) -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let title = title.to_owned();
        let extensions: Vec<String> = extensions.iter().map(|e| e.to_string()).collect();
        let shown = tokio::task::spawn_blocking(move || {
            let exts: Vec<&str> = extensions.iter().map(String::as_str).collect();
            crate::portal::pick(kind, &title, &exts)
        })
        .await;
        if let Ok(crate::portal::Outcome::Picked(paths)) = shown {
            return paths;
        }
    }
    for (program, args) in dialogs(std::env::consts::OS, kind, title, extensions) {
        let Ok(out) = acmd(program).args(args).output().await else { continue };
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect();
        }
        // Exit 1 is "cancelled"; other codes mean this dialog is broken, try the next.
        if out.status.code() == Some(1) {
            break;
        }
    }
    vec![]
}

/// One "Save as" dialog to try, with its arguments. `name` is the file name it starts with:
/// only letters, digits, dots, dashes, underscores and blanks of it reach the dialog's script.
pub fn save_dialogs(os: &str, title: &str, name: &str) -> Vec<(&'static str, Vec<String>)> {
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ')).collect();
    match os {
        "macos" => vec![("osascript", vec!["-e".into(), format!("POSIX path of (choose file name with prompt \"{title}\" default name \"{name}\")")])],
        "windows" => {
            let kinds = match name.rsplit_once('.') {
                Some((_, ext)) if !ext.is_empty() => format!("{ext} files|*.{ext}|All files|*.*"),
                _ => "All files|*.*".to_owned(),
            };
            let body = format!("$d = New-Object System.Windows.Forms.SaveFileDialog; $d.Title = '{title}'; $d.FileName = '{name}'; $d.Filter = '{kinds}'; if ($d.ShowDialog() -ne 'OK') {{ exit 1 }}; $d.FileName");
            let script = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; {body}");
            vec![("powershell", vec!["-NoProfile".into(), "-STA".into(), "-Command".into(), script])]
        }
        _ => vec![
            ("kdialog", vec!["--title".into(), title.to_owned(), "--getsavefilename".into(), name.clone()]),
            ("zenity", vec!["--file-selection".into(), "--save".into(), "--confirm-overwrite".into(), format!("--title={title}"), format!("--filename={name}")]),
        ],
    }
}

/// How asking where to save a file ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveAs {
    /// The file to write.
    Picked(PathBuf),
    Cancelled,
    /// This system has no dialog to ask with.
    NoDialog,
}

/// Shows the system's "Save as" dialog, starting at the file name `name`.
pub async fn save_as(title: &str, name: &str) -> SaveAs {
    for (program, args) in save_dialogs(std::env::consts::OS, title, name) {
        let Ok(out) = acmd(program).args(args).output().await else { continue };
        if out.status.success() {
            let picked = String::from_utf8_lossy(&out.stdout).lines().map(str::trim).find(|l| !l.is_empty()).map(PathBuf::from);
            return picked.map_or(SaveAs::Cancelled, SaveAs::Picked);
        }
        // Exit 1 is "cancelled"; other codes mean this dialog is broken, try the next.
        if out.status.code() == Some(1) {
            return SaveAs::Cancelled;
        }
    }
    SaveAs::NoDialog
}

/// A file named `name` in `dir` that is not there yet: `plan.md`, then `plan (2).md`, and so on.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let mut at = dir.join(name);
    let mut n = 2;
    while at.exists() {
        at = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    at
}

/// Where a file goes that is saved without asking: the Downloads folder, or the home folder
/// when there is none.
pub fn downloads() -> PathBuf {
    let dir = home().join("Downloads");
    if dir.is_dir() { dir } else { home() }
}

pub fn has_dialog() -> bool {
    #[cfg(target_os = "linux")]
    if crate::portal::available() {
        return true;
    }
    let path = std::env::var("PATH").unwrap_or_default();
    cfg!(any(windows, target_os = "macos")) || ["kdialog", "zenity"].iter().any(|p| crate::sandbox::find_in_path(p, &path).is_some())
}

/// The command that lists installed font families, one per line.
pub fn font_list_command() -> Command {
    if cfg!(windows) {
        let mut c = cmd("powershell");
        c.args(["-NoProfile", "-Command", "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Drawing; (New-Object System.Drawing.Text.InstalledFontCollection).Families.Name"]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = cmd("osascript");
        c.args(["-l", "JavaScript", "-e", "ObjC.import('AppKit'); ObjC.deepUnwrap($.NSFontManager.sharedFontManager.availableFontFamilies).join('\\n')"]);
        c
    } else {
        let mut c = cmd("fc-list");
        c.args([":", "family"]);
        c
    }
}

/// The programs that play a sound file given as their last argument; the first that is installed
/// plays. Windows plays from memory and needs none.
pub fn sound_players(os: &str) -> Vec<(&'static str, Vec<&'static str>)> {
    match os {
        "windows" => vec![],
        "macos" => vec![("afplay", vec![])],
        _ => vec![("pw-play", vec![]), ("paplay", vec![]), ("aplay", vec!["-q"])],
    }
}

/// Plays a short sound, a WAV file's bytes, and does not wait for its end.
#[cfg(windows)]
pub fn play_sound(_name: &str, wav: &'static [u8]) {
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_MEMORY: u32 = 0x0004;
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u8, module: *mut std::ffi::c_void, flags: u32) -> i32;
    }
    // SAFETY: with SND_MEMORY the first argument is the file's bytes and no name. They are
    // static, so they are still there while the sound plays on after the call (SND_ASYNC).
    unsafe {
        PlaySoundW(wav.as_ptr(), std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

/// Plays a short sound, a WAV file's bytes, and does not wait for its end. The players want a
/// file: it is kept as `sounds/<name>.wav` in Polaris's folder.
#[cfg(not(windows))]
pub fn play_sound(name: &str, wav: &'static [u8]) {
    let file = crate::store::home_dir().join("sounds").join(format!("{name}.wav"));
    if std::fs::metadata(&file).map(|m| m.len()).ok() != Some(wav.len() as u64) {
        let written = file.parent().map(std::fs::create_dir_all).and_then(Result::ok).and_then(|_| std::fs::write(&file, wav).ok());
        if written.is_none() {
            return;
        }
    }
    for (program, args) in sound_players(std::env::consts::OS) {
        let started = cmd(program).args(args).arg(&file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        if let Ok(mut player) = started {
            // Its end is waited for, so that it does not stay behind as a zombie.
            std::thread::spawn(move || player.wait());
            return;
        }
    }
}

/// How long ago somebody last touched this computer's keyboard or mouse. `None`: the system does
/// not say. (On Linux each desktop has a way of its own.)
#[cfg(windows)]
pub fn idle() -> Option<std::time::Duration> {
    #[repr(C)]
    struct LastInput {
        size: u32,
        at: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(info: *mut LastInput) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }
    let mut last = LastInput { size: size_of::<LastInput>() as u32, at: 0 };
    // SAFETY: the struct is laid out as the function wants it, and says its own size.
    let now = unsafe { (GetLastInputInfo(&mut last) != 0).then(|| GetTickCount())? };
    // Both count milliseconds, and start again from 0 every 49 days.
    Some(std::time::Duration::from_millis(now.wrapping_sub(last.at).into()))
}

/// How long ago somebody last touched this computer's keyboard or mouse. `None`: the system does
/// not say.
#[cfg(target_os = "macos")]
pub fn idle() -> Option<std::time::Duration> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
    }
    /// The login session's events, of whatever kind.
    const SESSION: i32 = 0;
    const ANY: u32 = u32::MAX;
    // SAFETY: it takes two numbers and gives one back.
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(SESSION, ANY) };
    std::time::Duration::try_from_secs_f64(secs).ok()
}

/// How long ago somebody last touched this computer's keyboard or mouse. `None`: the system does
/// not say. (On Linux each desktop has a way of its own.)
#[cfg(not(any(windows, target_os = "macos")))]
pub fn idle() -> Option<std::time::Duration> {
    None
}

/// How full the battery is, in percent, while the computer runs on it.
#[cfg(windows)]
pub fn on_battery() -> Option<u8> {
    #[repr(C)]
    #[derive(Default)]
    struct PowerStatus {
        plugged_in: u8,
        kind: u8,
        percent: u8,
        saver: u8,
        secs_left: u32,
        secs_full: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(out: *mut PowerStatus) -> i32;
    }
    let mut now = PowerStatus::default();
    // SAFETY: it only fills the struct it is given, laid out as SYSTEM_POWER_STATUS.
    let told = unsafe { GetSystemPowerStatus(&mut now) } != 0;
    (told && now.plugged_in == 0 && now.percent <= 100).then_some(now.percent)
}

/// How full the battery is, in percent, while the computer runs on it.
#[cfg(not(windows))]
pub fn on_battery() -> Option<u8> {
    if cfg!(target_os = "macos") { battery_said(&said("pmset", &["-g", "batt"])?) } else { battery_in(Path::new("/sys/class/power_supply")) }
}

/// What a Mac says of its power: "Now drawing from 'Battery Power'", and "42%; discharging".
#[cfg(any(test, not(windows)))]
fn battery_said(words: &str) -> Option<u8> {
    let (before, _) = words.contains("'Battery Power'").then(|| words.split_once('%'))??;
    before.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The same on Linux, where each battery is a folder. (Those of mice and headsets say "Device".)
#[cfg(any(test, not(windows)))]
fn battery_in(folder: &Path) -> Option<u8> {
    std::fs::read_dir(folder).ok()?.flatten().find_map(|supply| {
        let read = |name: &str| std::fs::read_to_string(supply.path().join(name)).unwrap_or_default().trim().to_owned();
        let runs_on_it = read("type") == "Battery" && read("scope") != "Device" && read("status") == "Discharging";
        runs_on_it.then(|| read("capacity").parse().ok())?
    })
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(action: u32, number: u32, out: *mut std::ffi::c_void, save: u32) -> i32;
}

/// What the main screen has for windows, beside the taskbar or the Dock, in the pixels a window's
/// size is told in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub size: (f32, f32),
    /// Its left and upper edge, where a window has to be told its place to be within it.
    pub corner: Option<(f32, f32)>,
}

/// Asked before there is a window: Windows answers a program in these pixels only until that
/// program has said that it looks after the screen's scale itself, as it does with its first window.
#[cfg(windows)]
pub fn room() -> Option<Room> {
    const SPI_GETWORKAREA: u32 = 0x30;
    let mut edges = [0i32; 4];
    // SAFETY: for this question it writes one RECT, which is four numbers.
    let told = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut edges).cast(), 0) } != 0;
    let [left, top, right, bottom] = edges.map(|n| n as f32);
    (told && right > left && bottom > top).then_some(Room { size: (right - left, bottom - top), corner: Some((left, top)) })
}

/// A Mac puts a new window into the middle by itself, but not beside the Dock.
#[cfg(target_os = "macos")]
pub fn room() -> Option<Room> {
    let main = objc2_foundation::MainThreadMarker::new()?;
    let free = objc2_app_kit::NSScreen::mainScreen(main)?.visibleFrame().size;
    Some(Room { size: (free.width as f32, free.height as f32), corner: None })
}

/// The desktops on Linux see to it themselves.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn room() -> Option<Room> {
    None
}

/// Whether the system is set to less motion.
#[cfg(windows)]
pub fn less_motion() -> bool {
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    let mut moves: i32 = 1;
    // SAFETY: for this question it writes one BOOL.
    let told = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut moves).cast(), 0) } != 0;
    told && moves == 0
}

/// Whether the system is set to less motion. (Of the desktops on Linux only GNOME is asked.)
#[cfg(not(windows))]
pub fn less_motion() -> bool {
    if cfg!(target_os = "macos") {
        said("defaults", &["read", "com.apple.universalaccess", "reduceMotion"]).is_some_and(|words| words.trim() == "1")
    } else {
        said("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]).is_some_and(|words| words.trim() == "false")
    }
}

#[cfg(not(windows))]
fn said(program: &str, args: &[&str]) -> Option<String> {
    let out = cmd(program).args(args).stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Local time minus UTC, in seconds.
#[cfg(windows)]
pub fn local_offset() -> i64 {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        weekday: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(out: *mut SystemTime);
        fn GetSystemTime(out: *mut SystemTime);
    }
    let (mut local, mut utc) = (SystemTime::default(), SystemTime::default());
    // SAFETY: both only fill the struct they are given, laid out as SYSTEMTIME.
    unsafe {
        GetSystemTime(&mut utc);
        GetLocalTime(&mut local);
    }
    let seconds = |t: &SystemTime| i64::from(t.hour) * 3600 + i64::from(t.minute) * 60;
    let mut diff = seconds(&local) - seconds(&utc);
    // The two can fall on different days; offsets run from -12 to +14 hours.
    if local.day != utc.day {
        let local_is_later = (local.year, local.month, local.day) > (utc.year, utc.month, utc.day);
        diff += if local_is_later { 86_400 } else { -86_400 };
    }
    diff
}

#[cfg(not(windows))]
pub fn local_offset() -> i64 {
    cmd("date").arg("+%z").output().ok().and_then(|o| crate::settle::parse_offset(String::from_utf8_lossy(&o.stdout).trim())).unwrap_or(0)
}

/// Whether this computer shows the time of day with all twenty-four hours.
#[cfg(windows)]
pub(crate) fn shows_24_hours() -> bool {
    /// The user's short format for a time, such as `h:mm tt` (`LOCALE_SSHORTTIME`).
    const SHORT_TIME: u32 = 0x79;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocaleInfoEx(locale: *const u16, what: u32, out: *mut u16, room: i32) -> i32;
    }
    let mut format = [0u16; 80];
    // SAFETY: no name stands for the user's own locale, and it writes no more than there is room.
    unsafe { GetLocaleInfoEx(std::ptr::null(), SHORT_TIME, format.as_mut_ptr(), format.len() as i32) };
    format.contains(&u16::from(b'H'))
}

#[cfg(target_os = "macos")]
pub(crate) fn shows_24_hours() -> bool {
    use objc2_foundation::{NSDateFormatter, NSLocale, NSString};
    // "j" stands for the hour as the user has it.
    // SAFETY: both only read the user's settings.
    let format = unsafe { NSDateFormatter::dateFormatFromTemplate_options_locale(&NSString::from_str("j"), 0, Some(&NSLocale::currentLocale())) };
    format.is_some_and(|format| format.to_string().contains(['H', 'k']))
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn shows_24_hours() -> bool {
    let format = cmd("locale").arg("t_fmt").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    ["%T", "%R", "%H", "%k"].iter().any(|hours| format.contains(hours))
}

/// Whether a shell in a terminal runs a program, which then gets what is typed. `line`: the
/// window's end of the terminal.
#[cfg(not(windows))]
pub fn shell_is_busy(shell: u32, line: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn tcgetpgrp(line: std::ffi::c_int) -> std::ffi::c_int;
    }
    // SAFETY: it takes a number, that of a file which is open meanwhile.
    let front = unsafe { tcgetpgrp(line.as_raw_fd()) };
    // Such a shell gives everything it runs a group of its own.
    front > 0 && front as u32 != shell
}

/// The same on Windows, where a shell has nothing but the programs it started.
#[cfg(windows)]
pub fn shell_is_busy(shell: u32) -> bool {
    !programs_of(shell, began(shell)).is_empty()
}

/// The programs that `parent` started, which began at `since`. Windows gives the number of a
/// process that is gone to a later one: a program that names it as its parent, but is older, was
/// started by the one before.
#[cfg(windows)]
fn programs_of(parent: u32, since: Option<u64>) -> Vec<u32> {
    let named = processes().into_iter().filter(|p| p.parent == parent).map(|p| p.id);
    named.filter(|&id| began(id).is_some_and(|at| since.is_none_or(|since| at >= since))).collect()
}

/// When a process began, in the system's own count. `None`: it is gone, or over: one that is over
/// stays in the list of processes while something still holds on to it, for minutes on a busy
/// computer.
#[cfg(windows)]
fn began(process: u32) -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, process: u32) -> isize;
        fn GetExitCodeProcess(process: isize, code: *mut u32) -> i32;
        fn GetProcessTimes(process: isize, began: *mut u64, ended: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    /// `PROCESS_QUERY_LIMITED_INFORMATION`, which any program of the user's may have.
    const ASK: u32 = 0x1000;
    /// `STILL_ACTIVE`, the code of a process that is not over.
    const RUNS: u32 = 259;
    let mut code = 0;
    let (mut at, mut ended, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: the process is open until it is closed here, and the calls only fill the number
    // and the four counts, each a `FILETIME` of eight bytes.
    unsafe {
        let open = OpenProcess(ASK, 0, process);
        if open == 0 {
            return None;
        }
        let runs = GetExitCodeProcess(open, &mut code) != 0 && code == RUNS;
        let known = GetProcessTimes(open, &mut at, &mut ended, &mut kernel, &mut user) != 0;
        CloseHandle(open);
        (runs && known).then_some(at)
    }
}

#[cfg(windows)]
pub(crate) struct Process {
    pub(crate) id: u32,
    pub(crate) parent: u32,
    pub(crate) name: String,
}

/// Every process there is.
#[cfg(windows)]
pub(crate) fn processes() -> Vec<Process> {
    /// `PROCESSENTRY32W`.
    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        id: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        name: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(what: u32, process: u32) -> isize;
        fn Process32FirstW(list: isize, entry: *mut Entry) -> i32;
        fn Process32NextW(list: isize, entry: *mut Entry) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const PROCESSES: u32 = 0x2;
    const NONE: isize = -1;
    let mut entry = Entry { size: size_of::<Entry>() as u32, usage: 0, id: 0, heap: 0, module: 0, threads: 0, parent: 0, priority: 0, flags: 0, name: [0; 260] };
    let mut all = Vec::new();
    // SAFETY: the list is open until it is closed here, and the calls only fill the struct they
    // are given, whose size is in it.
    unsafe {
        let list = CreateToolhelp32Snapshot(PROCESSES, 0);
        if list == NONE {
            return all;
        }
        let mut more = Process32FirstW(list, &mut entry) != 0;
        while more {
            let end = entry.name.iter().position(|&c| c == 0).unwrap_or(entry.name.len());
            all.push(Process { id: entry.id, parent: entry.parent, name: String::from_utf16_lossy(&entry.name[..end]) });
            more = Process32NextW(list, &mut entry) != 0;
        }
        CloseHandle(list);
    }
    all
}

/// Has a browser that is about to start talk over two pipes besides the usual three: its files 3
/// and 4. Both are to be dropped here once it runs.
#[cfg(unix)]
pub fn browser_pipes(c: &mut Command, hears: &std::io::PipeReader, says: &std::io::PipeWriter) -> std::io::Result<()> {
    use std::ffi::c_int;
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn fcntl(file: c_int, what: c_int, ...) -> c_int;
        fn dup2(file: c_int, to: c_int) -> c_int;
    }
    const F_DUPFD: c_int = 0;
    let (hears, says) = (hears.as_raw_fd(), says.as_raw_fd());
    let done = |n: c_int| if n < 0 { Err(std::io::Error::last_os_error()) } else { Ok(n) };
    // SAFETY: between fork and exec only these calls are made, which may be made there; they
    // take numbers. Both files are put out of the way first: they may be 3 or 4 themselves.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(c, move || {
            let (hears, says) = (done(fcntl(hears, F_DUPFD, 10))?, done(fcntl(says, F_DUPFD, 10))?);
            done(dup2(hears, 3))?;
            done(dup2(says, 4))?;
            Ok(())
        });
    }
    c.arg("--remote-debugging-pipe");
    Ok(())
}

/// The same on Windows, where the browser is told which handles it has.
#[cfg(windows)]
pub fn browser_pipes(c: &mut Command, hears: &std::io::PipeReader, says: &std::io::PipeWriter) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetHandleInformation(handle: *mut std::ffi::c_void, which: u32, flags: u32) -> i32;
    }
    const INHERIT: u32 = 1;
    let (hears, says) = (hears.as_raw_handle(), says.as_raw_handle());
    for handle in [hears, says] {
        // SAFETY: the handle is open, its owner is borrowed.
        if unsafe { SetHandleInformation(handle.cast(), INHERIT, INHERIT) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    c.arg("--remote-debugging-pipe").arg(format!("--remote-debugging-io-pipes={},{}", hears as usize, says as usize));
    Ok(())
}

/// Who waits for connections from this computer, as far as this program may know.
#[cfg(target_os = "linux")]
pub fn listeners() -> Vec<crate::ports::Listener> {
    let read = |list: &str| crate::ports::of_proc(&std::fs::read_to_string(list).unwrap_or_default());
    let all: Vec<_> = read("/proc/net/tcp").into_iter().chain(read("/proc/net/tcp6")).collect();
    // Whose socket it is: that of the process with a file that is a link to it.
    let mut owners = std::collections::HashMap::new();
    let numbered = |dir: &std::path::Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    for process in numbered(std::path::Path::new("/proc")) {
        let Some(id) = process.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        for file in numbered(&process.path().join("fd")) {
            let link = std::fs::read_link(file.path()).unwrap_or_default();
            if let Some(socket) = link.to_str().and_then(|l| l.strip_prefix("socket:[")?.strip_suffix(']')?.parse::<u64>().ok()) {
                owners.entry(socket).or_insert(id);
            }
        }
    }
    let name = |id: u32| std::fs::read_to_string(format!("/proc/{id}/comm")).ok().map(|n| n.trim().to_owned());
    all.into_iter()
        .filter_map(|(address, port, socket)| {
            let process = owners.get(&socket).copied();
            crate::ports::Listener::new(address, port, process, process.and_then(name))
        })
        .collect()
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn listeners() -> Vec<crate::ports::Listener> {
    let said = cmd("lsof").args(["-iTCP", "-sTCP:LISTEN", "-P", "-n", "-F", "pcn"]).stdin(std::process::Stdio::null()).output();
    said.map(|o| crate::ports::of_lsof(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

#[cfg(windows)]
pub fn listeners() -> Vec<crate::ports::Listener> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    #[link(name = "iphlpapi")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(table: *mut u32, size: *mut u32, sorted: i32, family: u32, class: i32, reserved: u32) -> u32;
    }
    /// `TCP_TABLE_OWNER_PID_LISTENER`.
    const LISTENERS: i32 = 3;
    const TOO_SMALL: u32 = 122;
    // A table: how many rows, then the rows, all of them of whole numbers.
    let table = |family: u32| {
        let mut table = vec![0u32; 1 << 12];
        loop {
            let mut size = (table.len() * 4) as u32;
            // SAFETY: it writes no more than `size` bytes into the table and says what it needs.
            match unsafe { GetExtendedTcpTable(table.as_mut_ptr(), &mut size, 0, family, LISTENERS, 0) } {
                0 => return table,
                TOO_SMALL if size as usize > table.len() * 4 => table.resize(size as usize / 4 + 64, 0),
                _ => return vec![0],
            }
        }
    };
    let names: std::collections::HashMap<u32, String> = processes().into_iter().map(|p| (p.id, p.name)).collect();
    let mut all = Vec::new();
    let mut add = |address: IpAddr, port: u32, process: u32| {
        let name = names.get(&process).map(|n| n.strip_suffix(".exe").unwrap_or(n).to_owned());
        all.extend(crate::ports::Listener::new(address, u16::from_be(port as u16), Some(process), name));
    };
    // State, own address, own port, other address, other port, process.
    let four = table(2);
    for row in four[1..].as_chunks::<6>().0.iter().take(four[0] as usize) {
        add(Ipv4Addr::from(row[1].to_ne_bytes()).into(), row[2], row[5]);
    }
    // Own address (4), its scope, own port, other address (4), its scope, other port, state, process.
    let six = table(23);
    for row in six[1..].as_chunks::<14>().0.iter().take(six[0] as usize) {
        let mut address = [0; 16];
        for (to, from) in address.chunks_mut(4).zip(row) {
            to.copy_from_slice(&from.to_ne_bytes());
        }
        add(Ipv6Addr::from(address).into(), row[5], row[13]);
    }
    all
}

/// The flag for the folder, for terminals whose windows are opened by an already running process
/// (which would use its own folder); the others start where they are run.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn terminal_dir_flag(name: &str) -> Option<&'static str> {
    match name.rsplit('/').next().unwrap_or(name) {
        "gnome-terminal" | "ghostty" => Some("--working-directory="),
        _ => None,
    }
}

/// Launch an interactive terminal without interpolating a path into shell code.
pub fn open_terminal(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let result = cmd("open").args(["-a", "Terminal"]).arg(dir).spawn();
    #[cfg(windows)]
    let result = cmd("wt.exe").arg("-d").arg(dir).spawn();
    #[cfg(not(any(windows, target_os = "macos")))]
    let result = {
        let path = std::env::var("PATH").unwrap_or_default();
        let has = |t: &str| crate::sandbox::find_in_path(t, &path).is_some() || Path::new(t).is_file();
        let name = crate::setup::choose_terminal(std::env::var("TERMINAL").ok().as_deref(), has)
            .map(|(name, _)| name)
            .or_else(|| has("x-terminal-emulator").then(|| "x-terminal-emulator".to_owned()))
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no terminal found. Set $TERMINAL to yours"))?;
        let mut c = cmd(&name);
        c.current_dir(dir);
        if let Some(flag) = terminal_dir_flag(&name) {
            let mut arg = std::ffi::OsString::from(flag);
            arg.push(dir);
            c.arg(arg);
        }
        // Polaris runs through XWayland; give the terminal the real session back.
        if std::env::var_os("WAYLAND_DISPLAY").is_none()
            && let Some(d) = std::env::var_os("POLARIS_WAYLAND_DISPLAY")
        {
            c.env("WAYLAND_DISPLAY", d);
        }
        c.spawn()
    };
    let mut child = result?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

/// Ends this process at once. Nothing is run any more, neither of its own nor of a library's.
#[cfg(windows)]
pub fn end_now(code: u8) -> ! {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn TerminateProcess(process: isize, code: u32) -> i32;
    }
    // SAFETY: the handle is this process's own, which needs no closing.
    unsafe { TerminateProcess(GetCurrentProcess(), code.into()) };
    std::process::abort()
}

/// Ends this process at once. Nothing is run any more, neither of its own nor of a library's.
#[cfg(unix)]
pub fn end_now(code: u8) -> ! {
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    // SAFETY: it takes a number and does not come back.
    unsafe { _exit(code.into()) }
}

/// Stops an agent process the way Ctrl+C would, so it can save its state, then kills it
/// if it is still running after `grace`. Returns at once; the waiting happens on a thread, and
/// what comes back is ready once the process has gone.
/// A sandboxed agent runs under bubblewrap, which would kill it outright on SIGTERM, so
/// the signal goes to the program bubblewrap started instead. Windows has no SIGTERM: there
/// the app starts itself once more to send the process's console Ctrl+C ([`ctrl_c_helper`]),
/// and where no app told its program (a test, an example) the process is killed right away.
pub fn terminate(mut child: tokio::process::Child, grace: std::time::Duration) -> tokio::sync::oneshot::Receiver<()> {
    let (here, gone) = tokio::sync::oneshot::channel();
    if !matches!(child.try_wait(), Ok(None)) {
        return gone;
    }
    #[cfg(unix)]
    let asked = child.id().is_some_and(|pid| {
        let targets = signal_targets(pid, &|p| {
            let comm = std::fs::read_to_string(format!("/proc/{p}/comm")).unwrap_or_default();
            let kids = std::fs::read_dir(format!("/proc/{p}/task")).into_iter().flatten().flatten()
                .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
                .flat_map(|s| s.split_whitespace().filter_map(|n| n.parse().ok()).collect::<Vec<u32>>())
                .collect();
            (comm.trim() == "bwrap", kids)
        });
        !targets.is_empty()
            && cmd("kill").arg("-TERM").args(targets.iter().map(u32::to_string))
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
                .status().is_ok_and(|s| s.success())
    });
    // Started before this returns: when the app is closing, a thread would not live to do it.
    #[cfg(windows)]
    let asked = child.id().zip(CTRL_C_SENDER.get()).and_then(|(pid, me)| {
        cmd(me).arg(CTRL_C_ARG).arg(pid.to_string())
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .spawn().ok()
    });
    std::thread::spawn(move || {
        #[cfg(windows)]
        let asked = asked.is_some_and(|mut asked| asked.wait().is_ok_and(|s| s.success()));
        if !(asked && over_within(&mut child, grace)) {
            kill(&mut child);
            over_within(&mut child, std::time::Duration::from_secs(1));
        }
        drop(here);
    });
    gone
}

/// Kills a program. Windows runs an agent from npm as a script, which has started the agent
/// itself: that would stay, and goes with it.
fn kill(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let _ = cmd("taskkill").args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.start_kill();
}

/// Waits on this thread until a program is over, `limit` at most.
fn over_within(child: &mut tokio::process::Child, limit: std::time::Duration) -> bool {
    let until = std::time::Instant::now() + limit;
    while matches!(child.try_wait(), Ok(None)) {
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    true
}

/// The processes to send SIGTERM: `pid` itself, or, while it is bubblewrap, what it started.
/// `inspect` gives a process's (is bubblewrap, children).
#[cfg_attr(not(unix), allow(dead_code))]
fn signal_targets(pid: u32, inspect: &dyn Fn(u32) -> (bool, Vec<u32>)) -> Vec<u32> {
    let mut level = vec![pid];
    for _ in 0..4 {
        let mut next = vec![];
        let mut wrapped = false;
        for &p in &level {
            let (bwrap, kids) = inspect(p);
            if bwrap {
                wrapped = true;
                next.extend(kids);
            } else {
                next.push(p);
            }
        }
        if !wrapped {
            return level;
        }
        level = next;
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_battery_counts_only_while_the_computer_runs_on_it() {
        let mac = |from: &str, left: &str| battery_said(&format!("Now drawing from '{from}'\n -InternalBattery-0 (id=21561443)\t{left} present: true\n"));
        assert_eq!(mac("Battery Power", "18%; discharging; 2:10 remaining"), Some(18));
        assert_eq!(mac("AC Power", "18%; charging; 1:02 remaining"), None);
        assert_eq!(battery_said("Now drawing from 'AC Power'\n"), None, "one that has none");

        let supplies = std::env::temp_dir().join(format!("polaris-power-{}", std::process::id()));
        let supply = |name: &str, says: &[(&str, &str)]| {
            std::fs::create_dir_all(supplies.join(name)).unwrap();
            for (file, words) in says {
                std::fs::write(supplies.join(name).join(file), format!("{words}\n")).unwrap();
            }
        };
        assert_eq!(battery_in(&supplies), None);
        supply("AC", &[("type", "Mains"), ("online", "0")]);
        supply("hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging"), ("capacity", "5")]);
        supply("BAT0", &[("type", "Battery"), ("status", "Charging"), ("capacity", "17")]);
        assert_eq!(battery_in(&supplies), None, "a mouse is none, and this one is being charged");
        supply("BAT0", &[("status", "Discharging")]);
        assert_eq!(battery_in(&supplies), Some(17));
        std::fs::remove_dir_all(&supplies).unwrap();
    }

    #[test]
    fn a_folder_of_windows_is_written_as_everybody_does() {
        let short = |path: &str| short_form(path.into()).into_os_string().into_string().unwrap();
        assert_eq!(short(r"\\?\C:\work\harbor"), r"C:\work\harbor");
        assert_eq!(short(r"\\?\d:\"), r"d:\");
        assert_eq!(short(r"\\?\UNC\server\share\harbor"), r"\\server\share\harbor");
        for path in [r"C:\work", r"\\server\share", r"\\.\pipe\polaris", r"\\?\Volume{4c1b}\work", r"\\?\pipe\polaris", "/home/ann/harbor", "harbor", ""] {
            assert_eq!(short(path), path);
        }
        // It is the same folder.
        let here = std::env::temp_dir();
        let real = real_path(&here).unwrap();
        assert!(!real.to_string_lossy().starts_with(r"\\?\"), "{}", real.display());
        assert_eq!(real.canonicalize().unwrap(), here.canonicalize().unwrap());
        assert!(real_path(&here.join("polaris-is-not-there")).is_err());
    }

    #[test]
    fn the_file_manager_has_the_systems_name() {
        assert_eq!([file_manager("windows"), file_manager("macos"), file_manager("linux")], ["File Explorer", "Finder", "Files"]);
    }

    /// An agent from npm is such a script.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_script_ends_with_the_program_that_it_runs() {
        let script = acmd("cmd").args(["/c", "ping -n 60 127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let id = script.id().unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let ping = loop {
            if let Some(ping) = processes().iter().find(|p| p.parent == id && p.name.eq_ignore_ascii_case("ping.exe")) {
                break ping.id;
            }
            assert!(std::time::Instant::now() < until, "it runs nothing");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        let _ = terminate(script, std::time::Duration::ZERO).await;
        assert_eq!((began(id), began(ping)), (None, None));
    }

    #[cfg(windows)]
    #[test]
    fn a_program_from_before_a_shell_is_not_its_own() {
        let mut child = cmd("ping").args(["-n", "100", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (us, its) = (std::process::id(), child.id());
        assert!(began(its) >= began(us) && began(us).is_some());
        assert!(programs_of(us, began(us)).contains(&its));
        // The number of what started it may be a later program's by now.
        assert!(!programs_of(us, began(its).map(|at| at + 1)).contains(&its));
        child.kill().unwrap();
        child.wait().unwrap();
        // It is held here, and over all the same.
        assert_eq!(began(its), None);
        assert!(!programs_of(us, began(us)).contains(&its));
    }

    #[test]
    fn programs_do_not_start_in_the_folder_polaris_was_started_in() {
        assert_eq!(cmd("git").get_current_dir(), Some(home().as_path()));
        assert_eq!(acmd("git").as_std().get_current_dir(), Some(home().as_path()));
    }

    #[tokio::test]
    async fn a_program_does_not_read_polariss_own_input() {
        // The test starts itself again, with an input that does not end.
        const ALONE: &str = "POLARIS_INPUT_TEST";
        if std::env::var_os(ALONE).is_some() {
            let reads = if cfg!(windows) { "sort" } else { "cat" };
            let got = tokio::time::timeout(std::time::Duration::from_secs(10), acmd(reads).output()).await;
            assert!(got.expect("it waits for input").unwrap().stdout.is_empty());
            return;
        }
        let mut alone = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "platform::tests::a_program_does_not_read_polariss_own_input"])
            .env(ALONE, "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let input = alone.stdin.take();
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(40);
        while alone.try_wait().unwrap().is_none() && std::time::Instant::now() < limit {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let left = alone.try_wait().unwrap();
        // What still reads the input ends with it.
        drop(input);
        let _ = alone.wait();
        assert!(left.is_some_and(|code| code.success()), "a started program reads Polaris's own input");
    }

    #[test]
    fn linux_folders_never_go_to_xdg_open_first() {
        let dir = openers("linux", true);
        let names: Vec<_> = dir.iter().map(|(p, _)| *p).collect();
        assert_eq!(names, ["gio", "gdbus", "xdg-open"]);
        assert!(dir[1].1.contains(&"org.freedesktop.FileManager1.ShowFolders"));
        let file: Vec<_> = openers("linux", false).iter().map(|(p, _)| *p).collect();
        assert_eq!(file, ["gio", "xdg-open"]);
        assert_eq!(openers("macos", true)[0].0, "open");
        assert_eq!(openers("windows", true)[0].0, "explorer");
    }

    #[test]
    fn a_picture_is_copied_as_one() {
        let on = |os: &str| picture_copiers(os, Path::new("/a b/page.png")).into_iter().map(|(p, args)| (p, args.last().unwrap().to_string_lossy().into_owned())).collect::<Vec<_>>();
        assert_eq!(on("linux"), [("wl-copy", "image/png".to_owned()), ("xclip", "-i".to_owned())]);
        // AppleScript gets the file as an argument, not in its text.
        assert_eq!(on("macos"), [("osascript", "/a b/page.png".to_owned())]);
        assert!(matches!(&on("windows")[..], [("powershell", script)] if script.contains("$env:POLARIS_PICTURE")));
    }

    #[test]
    fn a_file_is_picked_out_in_its_folder() {
        let on = |os: &str, path: &str| {
            let (program, args) = revealer(os, Path::new(path));
            (program, args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>())
        };
        // Paths come from git with `/`, which Explorer does not take.
        assert_eq!(on("windows", "C:\\my work\\app/src/main.rs"), ("explorer", vec!["/select,\"C:\\my work\\app\\src\\main.rs\"".to_owned()]));
        assert_eq!(on("macos", "/work/my app/a.rs"), ("open", vec!["-R".to_owned(), "/work/my app/a.rs".to_owned()]));
        let (program, args) = on("linux", "/work/it's/a b.rs");
        assert_eq!(program, "gdbus");
        assert_eq!(args[args.len() - 3..], ["org.freedesktop.FileManager1.ShowItems", "['file:///work/it%27s/a%20b.rs']", ""]);
    }

    #[test]
    fn sigterm_skips_bubblewrap_to_reach_the_agent() {
        // 10 = outer bwrap, 11 = bwrap's pid 1, 12 = the agent, 13 = a tool the agent runs.
        let tree = |p: u32| match p {
            10 => (true, vec![11]),
            11 => (true, vec![12]),
            12 => (false, vec![13]),
            _ => (false, vec![]),
        };
        assert_eq!(signal_targets(10, &tree), [12]);
        assert_eq!(signal_targets(12, &tree), [12]);
        // bubblewrap that has not started its program yet: nothing to signal, so kill.
        assert!(signal_targets(10, &|p| (true, if p == 10 { vec![11] } else { vec![] })).is_empty());
    }

    /// The two other parts in the test below, which starts this test program again for them
    /// (`POLARIS_TEST_PART`): a program that waits, and the one that sends it Ctrl+C. Run as
    /// a test it does nothing.
    #[cfg(windows)]
    #[test]
    fn a_part_in_the_ctrl_c_test() {
        match std::env::var("POLARIS_TEST_PART").as_deref() {
            Ok("wait") => std::thread::sleep(std::time::Duration::from_secs(30)),
            Ok(process) => std::process::exit(if process.parse().is_ok_and(console::send_ctrl_c) { 0 } else { 1 }),
            Err(_) => {}
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_program_with_a_console_of_its_own_is_stopped_by_ctrl_c() {
        let part = |part: &str| {
            let mut c = cmd(std::env::current_exe().unwrap());
            c.args(["--exact", "platform::tests::a_part_in_the_ctrl_c_test"]).env("POLARIS_TEST_PART", part)
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            c
        };
        let mut waiting = part("wait").spawn().unwrap();
        // Time to start: the console is its own from the first moment, the default handler is not.
        std::thread::sleep(std::time::Duration::from_millis(700));
        let asked = std::time::Instant::now();
        assert!(part(&waiting.id().to_string()).status().unwrap().success(), "Ctrl+C could not be sent");
        // 0xC000013A is how Windows ends a program at Ctrl+C; a kill would leave 1, the full wait 0.
        assert_eq!(waiting.wait().unwrap().code(), Some(0xC000_013A_u32 as i32));
        assert!(asked.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn terminals_that_share_a_process_are_told_the_folder() {
        assert_eq!(terminal_dir_flag("/usr/bin/ghostty"), Some("--working-directory="));
        assert_eq!(terminal_dir_flag("gnome-terminal"), Some("--working-directory="));
        assert_eq!(terminal_dir_flag("kitty"), None);
    }

    #[test]
    fn file_uris_are_percent_encoded() {
        assert_eq!(file_uri(Path::new("/home/a b/it's#1")), "file:///home/a%20b/it%27s%231");
        let args = opener_args("gdbus", Path::new("/tmp/x'y"));
        assert_eq!(args[0], "['file:///tmp/x%27y']");
        assert_eq!(opener_args("gio", Path::new("/tmp/x"))[0], "/tmp/x");
    }

    #[test]
    fn every_system_has_a_dialog() {
        let mac = dialogs("macos", Pick::File, "Choose", &["png"]);
        assert_eq!(mac[0].0, "osascript");
        assert!(mac[0].1[1].contains(r#"of type {"png"}"#));
        let win = dialogs("windows", Pick::Files, "Choose", &["ttf", "otf"]);
        assert!(win[0].1[3].contains("*.ttf;*.otf") && win[0].1[3].contains("$d.Multiselect = $true"));
        let linux = dialogs("linux", Pick::Folder, "Choose", &[]);
        assert_eq!((linux[0].0, linux[1].0), ("kdialog", "zenity"));
        assert!(linux[1].1.contains(&"--directory".to_owned()));
    }

    #[test]
    fn every_system_asks_where_to_save() {
        let mac = save_dialogs("macos", "Save plan", "sync-offline-edits.md");
        assert_eq!(mac[0].1[1], r#"POSIX path of (choose file name with prompt "Save plan" default name "sync-offline-edits.md")"#);
        let win = save_dialogs("windows", "Save plan", "plan.md");
        assert!(win[0].1[3].contains("$d.FileName = 'plan.md'") && win[0].1[3].contains("$d.Filter = 'md files|*.md|All files|*.*'"));
        let linux = save_dialogs("linux", "Save plan", "plan.md");
        assert_eq!((linux[0].0, linux[1].0), ("kdialog", "zenity"));
        assert!(linux[0].1.ends_with(&["--getsavefilename".to_owned(), "plan.md".to_owned()]));
        assert!(linux[1].1.contains(&"--save".to_owned()) && linux[1].1.contains(&"--filename=plan.md".to_owned()));
        // A name can not end the script's text and go on as a command.
        let odd = save_dialogs("windows", "Save plan", "a'; rm -r x; '.md");
        assert!(odd[0].1[3].contains("$d.FileName = 'a rm -r x .md'"));
        assert!(save_dialogs("macos", "Save plan", "a\" & (do shell script \"x\") & \"")[0].1[1].contains(r#"default name "a  do shell script x  ")"#));
    }

    #[test]
    fn a_saved_file_takes_no_other_files_place() {
        let dir = std::env::temp_dir().join(format!("polaris-free-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "plan.md"), dir.join("plan.md"));
        std::fs::write(dir.join("plan.md"), "").unwrap();
        assert_eq!(free_name(&dir, "plan.md"), dir.join("plan (2).md"));
        std::fs::write(dir.join("plan (2).md"), "").unwrap();
        assert_eq!(free_name(&dir, "plan.md"), dir.join("plan (3).md"));
        assert_eq!(free_name(&dir, "notes"), dir.join("notes"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_appimage_starts_itself() {
        let image = std::env::current_exe().unwrap();
        let inside = PathBuf::from("/tmp/.mount_x/usr/bin/polaris");
        assert_eq!(program_file(Some(image.clone()), Some(inside.clone())), Some(image));
        assert_eq!(program_file(Some("/no/such/file".into()), Some(inside.clone())), Some(inside));
    }

    #[test]
    fn paths_join_in_the_systems_form() {
        let joined = join_path("", [PathBuf::from("a"), PathBuf::from("b")]);
        assert_eq!(std::env::split_paths(&joined).count(), 2);
        assert!(local_offset().abs() <= 14 * 3600);
    }
}
