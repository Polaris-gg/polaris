//! The editors a project can be opened in (the Electron app's `EDITORS`, `resolveEditorCommand`
//! and `ExternalLauncher`): which of them are installed on this computer, and how one is started
//! on a folder.

use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The system's own program for folders: the last of the list, and always there.
pub const FILE_MANAGER: &str = "file-manager";

#[derive(Debug, PartialEq, Eq)]
pub struct Editor {
    pub id: &'static str,
    pub label: &'static str,
    /// Its programs for the command line, the one to try first ahead. None: the file manager.
    commands: &'static [&'static str],
    /// What goes ahead of the folder.
    base_args: &'static [&'static str],
    /// A JetBrains IDE: the Toolbox keeps a script for it, and it lives in a folder named after
    /// it and its version.
    jetbrains: bool,
}

const fn code(id: &'static str, label: &'static str, commands: &'static [&'static str], base_args: &'static [&'static str]) -> Editor {
    Editor { id, label, commands, base_args, jetbrains: false }
}

const fn jetbrains(id: &'static str, label: &'static str, commands: &'static [&'static str]) -> Editor {
    Editor { id, label, commands, base_args: &[], jetbrains: true }
}

/// In the order they are offered, which is also the order of preference while none was used.
pub const EDITORS: &[Editor] = &[
    // A folder must open in the IDE even while Cursor's Agents window is the one in front.
    code("cursor", "Cursor", &["cursor"], &["--classic"]),
    code("trae", "Trae", &["trae"], &[]),
    code("kiro", "Kiro", &["kiro"], &["ide"]),
    code("vscode", "VS Code", &["code"], &[]),
    code("vscode-insiders", "VS Code Insiders", &["code-insiders"], &[]),
    code("vscodium", "VSCodium", &["codium"], &[]),
    code("zed", "Zed", &["zed", "zeditor"], &[]),
    // `agy` is Antigravity's agent for the command line, not the IDE.
    code("antigravity", "Antigravity", &["antigravity-ide", "agy-ide"], &[]),
    jetbrains("idea", "IntelliJ IDEA", &["idea"]),
    jetbrains("aqua", "Aqua", &["aqua"]),
    jetbrains("clion", "CLion", &["clion"]),
    jetbrains("datagrip", "DataGrip", &["datagrip"]),
    jetbrains("dataspell", "DataSpell", &["dataspell"]),
    jetbrains("goland", "GoLand", &["goland"]),
    jetbrains("phpstorm", "PhpStorm", &["phpstorm"]),
    jetbrains("pycharm", "PyCharm", &["pycharm"]),
    jetbrains("rider", "Rider", &["rider"]),
    jetbrains("rubymine", "RubyMine", &["rubymine"]),
    jetbrains("rustrover", "RustRover", &["rustrover"]),
    jetbrains("webstorm", "WebStorm", &["webstorm"]),
    code(FILE_MANAGER, "File Manager", &[], &[]),
];

pub fn by_id(id: &str) -> Option<&'static Editor> {
    EDITORS.iter().find(|e| e.id == id)
}

impl Editor {
    /// Its name on a system: the file manager goes by the system's name for it.
    pub fn label_on(&self, os: &str) -> &'static str {
        if self.id == FILE_MANAGER { crate::platform::file_manager(os) } else { self.label }
    }

    /// The names its folder or its app can have where it installs itself.
    fn install_names(&self) -> Vec<&'static str> {
        match self.id {
            "vscode" => vec!["Visual Studio Code"],
            "vscode-insiders" => vec!["Visual Studio Code - Insiders"],
            // `Antigravity.app` is the Hub, another program.
            "antigravity" => vec!["Antigravity IDE"],
            "idea" => vec!["IntelliJ IDEA", "IntelliJ IDEA CE", "IntelliJ IDEA Ultimate"],
            "pycharm" => vec!["PyCharm", "PyCharm CE"],
            "rider" => vec!["Rider", "JetBrains Rider"],
            _ => vec![self.label],
        }
    }
}

/// The folders programs install themselves to, as the environment names them.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub home: Option<PathBuf>,
    /// Windows: `%LOCALAPPDATA%`.
    pub local_app_data: Option<PathBuf>,
    /// Windows: `%ProgramFiles%`, `%ProgramFiles(x86)%` and `%ProgramW6432%`.
    pub program_files: Vec<PathBuf>,
    /// Linux: `$XDG_DATA_HOME`.
    pub data_home: Option<PathBuf>,
}

impl Places {
    pub fn here() -> Self {
        let folder = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        Places {
            home: Some(crate::platform::home()),
            local_app_data: folder("LOCALAPPDATA"),
            program_files: ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|name| folder(name)).collect(),
            data_home: folder("XDG_DATA_HOME"),
        }
    }
}

fn under(root: &Path, parts: &[&str]) -> PathBuf {
    parts.iter().fold(root.to_owned(), |path, part| path.join(part))
}

/// Where `editor` puts its program when it is not on `PATH`, most likely first (the Electron
/// app's `resolveEditorCommand`). `list` names what a folder holds: a JetBrains IDE's folder
/// carries its version in its name.
fn candidates(editor: &Editor, os: &str, places: &Places, list: &dyn Fn(&Path) -> Vec<String>) -> Vec<PathBuf> {
    let Some(command) = editor.commands.first().copied() else { return vec![] };
    let names = editor.install_names();
    let mut found = Vec::new();
    match os {
        "macos" => {
            let roots = places.home.iter().map(|home| home.join("Applications")).chain([PathBuf::from("/Applications")]);
            for root in roots {
                for name in &names {
                    let contents = under(&root, &[&format!("{name}.app"), "Contents"]);
                    if editor.jetbrains || editor.id == "zed" {
                        found.push(under(&contents, &["MacOS", if editor.id == "zed" { "cli" } else { command }]));
                    } else {
                        found.push(under(&contents, &["Resources", "app", "bin", command]));
                        found.push(under(&contents, &["Resources", "app", "bin", "code"]));
                    }
                }
            }
            if let (Some(home), true) = (&places.home, editor.jetbrains) {
                found.push(under(home, &["Library", "Application Support", "JetBrains", "Toolbox", "scripts", command]));
            }
        }
        "windows" => {
            let roots: Vec<PathBuf> = places.local_app_data.iter().map(|local| local.join("Programs")).chain(places.program_files.iter().cloned()).collect();
            if editor.jetbrains {
                if let Some(local) = &places.local_app_data {
                    found.push(under(local, &["JetBrains", "Toolbox", "scripts", &format!("{command}.cmd")]));
                }
                for folder in roots.iter().flat_map(|root| [root.clone(), root.join("JetBrains")]) {
                    for entry in list(&folder) {
                        if names.iter().any(|name| entry == *name || entry.starts_with(&format!("{name} "))) {
                            found.push(under(&folder, &[&entry, "bin", &format!("{command}64.exe")]));
                            found.push(under(&folder, &[&entry, "bin", &format!("{command}.exe")]));
                        }
                    }
                }
            } else {
                let name = match editor.id {
                    "vscode" => "Microsoft VS Code",
                    "vscode-insiders" => "Microsoft VS Code Insiders",
                    _ => editor.label,
                };
                for root in &roots {
                    found.push(under(root, &[name, "resources", "app", "bin", &format!("{command}.cmd")]));
                    found.push(under(root, &[name, "resources", "app", "bin", "code.cmd"]));
                    found.push(under(root, &[name, "bin", &format!("{command}.cmd")]));
                    found.push(under(root, &[name, "bin", "code.cmd"]));
                    if editor.id == "zed" {
                        found.push(under(root, &[name, "bin", "zed.exe"]));
                        found.push(under(root, &[name, "zed.exe"]));
                    }
                }
            }
        }
        _ => {
            let mut folders: Vec<PathBuf> = places.home.iter().map(|home| under(home, &[".local", "bin"])).collect();
            folders.extend(["/usr/local/bin", "/usr/bin", "/snap/bin"].map(PathBuf::from));
            if editor.jetbrains {
                let data = places.data_home.clone().or_else(|| places.home.as_ref().map(|home| under(home, &[".local", "share"])));
                folders.extend(data.map(|data| under(&data, &["JetBrains", "Toolbox", "scripts"])));
            }
            for folder in folders {
                found.extend(editor.commands.iter().map(|name| folder.join(name)));
            }
        }
    }
    found
}

/// How the computer is asked what it has: tests ask a made-up one.
struct Host<'a> {
    os: &'a str,
    places: Places,
    /// A program by its name, on `PATH` and where installers put programs.
    named: &'a dyn Fn(&str) -> Option<PathBuf>,
    is_file: &'a dyn Fn(&Path) -> bool,
    list: &'a dyn Fn(&Path) -> Vec<String>,
}

/// The program that starts `editor`, and what goes ahead of the folder.
fn resolve(editor: &Editor, host: &Host) -> Option<(PathBuf, Vec<&'static str>)> {
    if let Some(program) = editor.commands.iter().find_map(|name| (host.named)(name)) {
        return Some((program, editor.base_args.to_vec()));
    }
    let program = candidates(editor, host.os, &host.places, host.list).into_iter().find(|path| (host.is_file)(path))?;
    // Kiro's program in its own folder is the IDE itself: it takes the folder at once.
    let own = editor.id == "kiro" && matches!(host.os, "macos" | "windows");
    Some((program, if own { vec![] } else { editor.base_args.to_vec() }))
}

fn command(editor: &Editor) -> Option<(PathBuf, Vec<&'static str>)> {
    let list = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    resolve(editor, &Host { os: std::env::consts::OS, places: Places::here(), named: &crate::provider::locate_name, is_file: &|path| path.is_file(), list: &list })
}

/// The editors found on this computer, in the list's order. Looks through `PATH` and the
/// install folders: call it off the window's thread.
pub fn installed() -> Vec<&'static str> {
    EDITORS.iter().filter(|e| e.id == FILE_MANAGER || command(e).is_some()).map(|e| e.id).collect()
}

/// The editor "Open in" goes to: the one used last while it is still there, else the first
/// that is (the Electron app's `usePreferredEditor`).
pub fn preferred<'a>(last: Option<&str>, installed: &[&'a str]) -> Option<&'a str> {
    installed.iter().copied().find(|id| Some(*id) == last).or_else(|| installed.first().copied())
}

/// A line in a file, and maybe a column of it.
pub type Place = (usize, Option<usize>);

/// What says to an editor which file to open and where to go in it (`resolveEditorArgs` in the
/// Electron app's `externalLauncher.ts`).
fn aimed(editor: &Editor, path: &Path, place: Option<Place>) -> Vec<OsString> {
    let Some((line, column)) = place else { return vec![path.into()] };
    if editor.jetbrains {
        let column = column.map(|column| ["--column".into(), column.to_string().into()]);
        return ["--line".into(), line.to_string().into()].into_iter().chain(column.into_iter().flatten()).chain([path.into()]).collect();
    }
    let mut there = path.as_os_str().to_owned();
    for n in [Some(line), column].into_iter().flatten() {
        there.push(format!(":{n}"));
    }
    if editor.id == "zed" { vec![there] } else { vec!["--goto".into(), there] }
}

/// Starts `id` on a folder or a file and lets it go. Not for the file manager, which the system
/// opens (`platform::open_path_checked`).
pub fn open(id: &str, path: &Path, place: Option<Place>) -> Result<()> {
    let editor = by_id(id).filter(|e| e.id != FILE_MANAGER).with_context(|| format!("No editor is known as {id}."))?;
    let (program, args) = command(editor).with_context(|| format!("{} was not found on this computer.", editor.label))?;
    let mut start = crate::platform::cmd(&program);
    start.args(args).args(aimed(editor, path, place)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Polaris runs through XWayland; the editor gets the real session back.
    if std::env::var_os("WAYLAND_DISPLAY").is_none()
        && let Some(display) = std::env::var_os("POLARIS_WAYLAND_DISPLAY")
    {
        start.env("WAYLAND_DISPLAY", display);
    }
    let mut child = start.spawn().with_context(|| format!("Could not start {}", editor.label))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places() -> Places {
        Places { home: Some("home".into()), local_app_data: Some("local".into()), program_files: vec!["pf".into(), "pf86".into()], data_home: None }
    }

    fn nothing(_: &Path) -> Vec<String> {
        vec![]
    }

    fn at(parts: &[&str]) -> PathBuf {
        under(Path::new(parts[0]), &parts[1..])
    }

    #[test]
    fn the_list_is_the_electron_apps_and_ends_with_the_file_manager() {
        let ids: Vec<&str> = EDITORS.iter().map(|e| e.id).collect();
        assert_eq!(&ids[..8], ["cursor", "trae", "kiro", "vscode", "vscode-insiders", "vscodium", "zed", "antigravity"]);
        assert_eq!(ids.len(), 21);
        assert_eq!(ids.last(), Some(&FILE_MANAGER));
        let mut once = ids.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), ids.len(), "an id twice");
        // Every editor but the file manager has a program to start.
        assert!(EDITORS.iter().all(|e| (e.id == FILE_MANAGER) == e.commands.is_empty()));
        assert_eq!(by_id(FILE_MANAGER).unwrap().label_on("windows"), crate::platform::file_manager("windows"));
        assert_eq!(by_id("zed").unwrap().label_on("windows"), "Zed");
    }

    #[test]
    fn only_an_editor_of_the_list_is_started() {
        let dir = std::env::temp_dir();
        assert!(open("no such editor", &dir, None).unwrap_err().to_string().contains("No editor is known"));
        // The file manager is the system's to start (`platform::open_path`).
        assert!(open(FILE_MANAGER, &dir, None).is_err());
    }

    #[test]
    fn each_editor_is_told_the_line_its_own_way() {
        let args = |id: &str, place: Option<Place>| aimed(by_id(id).unwrap(), Path::new("a.rs"), place).into_iter().map(|a| a.into_string().unwrap()).collect::<Vec<_>>().join(" ");
        assert_eq!(args("vscode", None), "a.rs");
        assert_eq!(args("vscode", Some((12, None))), "--goto a.rs:12");
        assert_eq!(args("cursor", Some((12, Some(5)))), "--goto a.rs:12:5");
        assert_eq!(args("zed", Some((12, Some(5)))), "a.rs:12:5");
        assert_eq!(args("idea", Some((12, Some(5)))), "--line 12 --column 5 a.rs");
        assert_eq!(args("idea", Some((12, None))), "--line 12 a.rs");
    }

    #[test]
    fn the_editor_used_last_is_preferred_while_it_is_installed() {
        let found = ["vscode", "zed", FILE_MANAGER];
        assert_eq!(preferred(Some("zed"), &found), Some("zed"));
        // Never used one, or the one used is gone: the first that is there.
        assert_eq!(preferred(None, &found), Some("vscode"));
        assert_eq!(preferred(Some("cursor"), &found), Some("vscode"));
        assert_eq!(preferred(Some("cursor"), &[FILE_MANAGER]), Some(FILE_MANAGER));
        assert_eq!(preferred(Some("zed"), &[]), None);
    }

    #[test]
    fn an_editor_is_looked_for_where_it_installs_itself() {
        let (vscode, zed, idea) = (by_id("vscode").unwrap(), by_id("zed").unwrap(), by_id("idea").unwrap());
        // Windows: under the user's programs and the system's, by Microsoft's folder name.
        let on_windows = candidates(vscode, "windows", &places(), &nothing);
        assert_eq!(on_windows[0], at(&["local", "Programs", "Microsoft VS Code", "resources", "app", "bin", "code.cmd"]));
        assert!(on_windows.contains(&at(&["pf", "Microsoft VS Code", "bin", "code.cmd"])));
        assert!(candidates(zed, "windows", &places(), &nothing).contains(&at(&["pf86", "Zed", "bin", "zed.exe"])));
        // A JetBrains IDE: the Toolbox's script, then a folder with its version in the name.
        let listed = |folder: &Path| if folder == at(&["pf", "JetBrains"]) { vec!["IntelliJ IDEA 2026.1".to_owned(), "IntelliJ IDEArium".to_owned(), "PyCharm 2026.1".to_owned()] } else { vec![] };
        let ideas = candidates(idea, "windows", &places(), &listed);
        assert_eq!(ideas, [
            at(&["local", "JetBrains", "Toolbox", "scripts", "idea.cmd"]),
            at(&["pf", "JetBrains", "IntelliJ IDEA 2026.1", "bin", "idea64.exe"]),
            at(&["pf", "JetBrains", "IntelliJ IDEA 2026.1", "bin", "idea.exe"]),
        ]);
        // macOS: inside the app, the user's own apps first.
        let on_mac = candidates(vscode, "macos", &places(), &nothing);
        assert_eq!(on_mac[0], at(&["home", "Applications", "Visual Studio Code.app", "Contents", "Resources", "app", "bin", "code"]));
        assert!(on_mac.contains(&at(&["/Applications", "Visual Studio Code.app", "Contents", "Resources", "app", "bin", "code"])));
        assert!(candidates(zed, "macos", &places(), &nothing).contains(&at(&["/Applications", "Zed.app", "Contents", "MacOS", "cli"])));
        let mac_ideas = candidates(idea, "macos", &places(), &nothing);
        assert!(mac_ideas.contains(&at(&["/Applications", "IntelliJ IDEA CE.app", "Contents", "MacOS", "idea"])));
        assert_eq!(mac_ideas.last(), Some(&at(&["home", "Library", "Application Support", "JetBrains", "Toolbox", "scripts", "idea"])));
        // Linux: the usual folders for programs, under each of its names.
        let on_linux = candidates(zed, "linux", &places(), &nothing);
        assert_eq!(on_linux[..2], [at(&["home", ".local", "bin", "zed"]), at(&["home", ".local", "bin", "zeditor"])]);
        assert!(on_linux.contains(&at(&["/snap/bin", "zed"])));
        assert_eq!(candidates(idea, "linux", &places(), &nothing).last(), Some(&at(&["home", ".local", "share", "JetBrains", "Toolbox", "scripts", "idea"])));
        // The file manager is no program of this list.
        assert!(candidates(by_id(FILE_MANAGER).unwrap(), "linux", &places(), &nothing).is_empty());
    }

    /// What a made-up computer starts `editor` with.
    fn started(editor: &Editor, os: &str, named: fn(&str) -> Option<PathBuf>, is_file: fn(&Path) -> bool) -> Option<(PathBuf, Vec<&'static str>)> {
        resolve(editor, &Host { os, places: places(), named: &named, is_file: &is_file, list: &nothing })
    }

    #[test]
    fn a_program_on_the_path_comes_before_an_install_folder() {
        let (cursor, kiro) = (by_id("cursor").unwrap(), by_id("kiro").unwrap());
        fn nowhere(_: &str) -> Option<PathBuf> {
            None
        }
        fn on_path(name: &str) -> Option<PathBuf> {
            (name == "cursor" || name == "kiro").then(|| PathBuf::from("bin").join(name))
        }
        fn no_file(_: &Path) -> bool {
            false
        }
        fn kiro_folder(path: &Path) -> bool {
            path.ends_with(under(Path::new("Kiro"), &["bin", "kiro.cmd"]))
        }
        // On the path: with what goes ahead of the folder.
        assert_eq!(started(cursor, "linux", on_path, no_file), Some((at(&["bin", "cursor"]), vec!["--classic"])));
        assert_eq!(started(kiro, "macos", on_path, kiro_folder), Some((at(&["bin", "kiro"]), vec!["ide"])));
        // In its own folder only: Kiro's program there is the IDE and takes no `ide`.
        assert_eq!(started(kiro, "windows", nowhere, kiro_folder), Some((at(&["local", "Programs", "Kiro", "bin", "kiro.cmd"]), vec![])));
        // Nowhere: not installed.
        assert_eq!(started(cursor, "windows", nowhere, no_file), None);
    }
}
