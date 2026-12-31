//! Gathers the licenses of what is built into Polaris, for Settings → Open-source licenses
//! (`src/licenses.rs` reads them): the crates that Cargo names for this system, with the files that
//! came with each, and what others made in this repository. Most of the texts differ by one line,
//! so every paragraph is written once. A program for Windows also gets its icon and its version
//! (`build/windows.rs`).

#[path = "build/windows.rs"]
mod windows;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What is not a crate: its name, its license, its address, and the files that say so.
const HERE: &[(&str, &str, &str, &[&str])] = &[
    ("T3 Code", "MIT", "https://github.com/pingdotgg/t3code", &["../../LICENSE", "assets/sounds-NOTICE.md"]),
    ("@pierre/theme", "MIT", "https://www.npmjs.com/package/@pierre/theme", &["assets/licenses/pierre-theme.txt"]),
    ("@pierre/trees", "Apache-2.0", "https://www.npmjs.com/package/@pierre/trees", &["assets/files/NOTICE.md", "assets/licenses/pierre-trees.txt"]),
    ("@yogesharc/thinking-orbs", "MIT", "https://github.com/yogesharc/thinking-orbs", &["assets/thinking-orbs-NOTICE.md"]),
    ("border-beam", "MIT", "https://github.com/Jakubantalik/Libraries.dev", &["assets/border-beam-NOTICE.md"]),
    ("bot-avatars", "MIT", "https://www.npmjs.com/package/bot-avatars", &["assets/bots/NOTICE.md"]),
    ("Inter", "OFL-1.1", "https://rsms.me/inter/", &["assets/fonts/Inter-LICENSE.txt"]),
    ("iced (selectable text)", "MIT", "https://github.com/iced-rs/iced", &["assets/iced-NOTICE.md"]),
    ("Lobe Icons", "MIT", "https://github.com/lobehub/lobe-icons", &["assets/models/NOTICE.md", "assets/providers/NOTICE.md", "assets/editors/NOTICE.md"]),
    ("Lucide", "ISC", "https://lucide.dev", &["assets/lucide-NOTICE.md"]),
    ("voice-glow", "MIT", "https://github.com/Jakubantalik/Libraries.dev", &["assets/voice-glow-NOTICE.md"]),
    ("roblox-studio-mcp", "MIT", "https://github.com/Jecobe/roblox-mcp-on-vinegar", &["../polaris-core/assets/roblox/NOTICE.md", "../polaris-core/assets/roblox/LICENSE"]),
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../Cargo.lock");
    let mut list = List::default();
    for (name, license, source, files) in HERE {
        for file in *files {
            println!("cargo:rerun-if-changed={file}");
        }
        let texts: Vec<String> = files.iter().map(|file| std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{file}: {e}"))).collect();
        list.add([name, "", license, source], &texts);
    }
    // Without them the page says that they are missing, and Polaris works all the same.
    match crates() {
        Ok(all) => all.iter().for_each(|c| list.add([&c.name, &c.version, &c.license, &c.source], &texts_of(c, &all))),
        Err(why) => println!("cargo:warning=the list of licenses lacks the crates: {why}"),
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo names it"));
    std::fs::write(out.join("licenses.txt"), list.written()).expect("Cargo made the folder");
    println!("cargo:rerun-if-changed=build/windows.rs");
    println!("cargo:rerun-if-changed=assets/polaris.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        let (ico, file) = (std::fs::read("assets/polaris.ico").expect("the icon is there"), out.join("polaris.res"));
        std::fs::write(&file, windows::resources(&ico, env!("CARGO_PKG_VERSION"))).expect("Cargo made the folder");
        println!("cargo:rustc-link-arg-bins={}", file.display());
    }
}

#[derive(Default)]
struct List {
    paragraphs: Vec<String>,
    /// Each as the numbers of its paragraphs.
    texts: Vec<String>,
    /// Name, version, license, address and the numbers of the texts, with tabs between them.
    entries: Vec<String>,
}

impl List {
    fn add(&mut self, about: [&str; 4], texts: &[String]) {
        fn number(all: &mut Vec<String>, one: String) -> String {
            let at = all.iter().position(|known| *known == one).unwrap_or_else(|| {
                all.push(one);
                all.len() - 1
            });
            at.to_string()
        }
        let mut numbers: Vec<String> = vec![];
        for text in texts {
            let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
            let paragraphs = lines.split(|line| line.is_empty()).filter(|p| !p.is_empty()).map(|p| number(&mut self.paragraphs, p.join("\n")));
            let text = paragraphs.collect::<Vec<_>>().join(" ");
            numbers.push(number(&mut self.texts, text));
        }
        numbers.dedup();
        self.entries.push(format!("{}\t{}", about.join("\t"), numbers.join(" ")));
    }

    fn written(&self) -> String {
        [self.paragraphs.join("\u{1e}"), self.texts.join("\n"), self.entries.join("\n")].join("\u{1d}")
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Crate {
    name: String,
    version: String,
    license: String,
    source: String,
    folder: Option<PathBuf>,
}

/// The crates that are linked into the app on this system.
fn crates() -> Result<BTreeSet<Crate>, String> {
    let set = |name: &str| std::env::var(name).map_err(|_| format!("{name} is not set"));
    let out = Command::new(set("CARGO")?)
        .args(["tree", "--package", "polaris-app", "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}|{l}|{r}"])
        .args(["--locked", "--offline", "--target", &set("TARGET")?])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().replace('\n', " "));
    }
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".cargo"))).unwrap_or_default();
    let shelves: Vec<PathBuf> = folder(&home.join("registry/src"));
    // `winit v0.30.13 (/polaris/rust/vendor/winit)|Apache-2.0|https://…`; one named before has a
    // star at its end.
    let one = |line: &str| -> Option<Crate> {
        let mut parts = line.trim_end_matches(" (*)").split('|');
        let (what, license, source) = (parts.next()?, parts.next()?, parts.next()?);
        let (name, rest) = what.split_once(" v")?;
        let (version, own) = rest.split_once(" (").map_or((rest, None), |(version, own)| (version, Some(PathBuf::from(own.trim_end_matches(')')))));
        let shelved = || shelves.iter().map(|shelf| shelf.join(format!("{name}-{version}"))).find(|dir| dir.is_dir());
        let folder = own.filter(|dir| dir.is_dir()).or_else(shelved);
        Some(Crate { name: name.into(), version: version.into(), license: license.into(), source: source.into(), folder })
    };
    Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(one).filter(|c| !c.name.starts_with("polaris-")).collect())
}

fn folder(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    all.sort();
    all
}

/// The license files in a crate's folder.
fn files_of(c: &Crate) -> Vec<String> {
    let tells = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        path.is_file() && ["license", "licence", "copying", "notice", "copyright", "unlicense"].iter().any(|word| name.starts_with(word))
    };
    let files = c.folder.iter().flat_map(|dir| folder(dir)).filter(tells);
    files.filter_map(|path| std::fs::read(path).ok()).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).collect()
}

/// What a crate is under: by its own files, else by those of another one from the same repository
/// (`iced_core` has none, `iced` has), else by what it says of itself.
fn texts_of(c: &Crate, all: &BTreeSet<Crate>) -> Vec<String> {
    let own = files_of(c);
    if !own.is_empty() {
        return own;
    }
    let kin = all.iter().filter(|other| !c.source.is_empty() && other.source == c.source && other.license == c.license);
    if let Some(texts) = kin.map(files_of).find(|texts| !texts.is_empty()) {
        return texts;
    }
    let manifest = c.folder.iter().filter_map(|dir| std::fs::read_to_string(dir.join("Cargo.toml")).ok()).next().unwrap_or_default();
    let authors = manifest.split_once("authors = [").and_then(|(_, rest)| rest.split_once(']')).map_or("", |(authors, _)| authors);
    let authors: Vec<&str> = authors.split('"').skip(1).step_by(2).collect();
    let authors = if authors.is_empty() { format!("the authors of {}", c.name) } else { authors.join(", ") };
    let about = format!("{} comes without a license file. It says that it is under {}.", c.name, c.license);
    let mit = include_str!("../../LICENSE").split_once("\n\n").and_then(|(_, rest)| rest.split_once("\n\n")).filter(|_| c.license.contains("MIT"));
    vec![match mit {
        Some((_, permission)) => format!("{about}\n\nCopyright (c) {authors}\n\n{permission}"),
        None => format!("{about}\n\nCopyright (c) {authors}\n\nThe text: https://spdx.org/licenses/"),
    }]
}
