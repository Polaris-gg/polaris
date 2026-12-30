//! Files that a text names: by a link, or by a path in its inline code. The rules are those of the
//! Electron app (`markdownLinks.ts`), so that a name in the code, a command, a branch or an address
//! on the web is not taken for a file.

use crate::attachment::percent_decode;
use crate::editors::Place;
use crate::{files, platform};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A file as a text names it, and where to go in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub path: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

/// Folders at the root of a system or of a container. What else begins with a slash may be a page
/// of a web app: "/chat/settings".
const ROOTS: [&str; 24] = [
    "Users", "home", "tmp", "var", "etc", "opt", "mnt", "Volumes", "private", "root", "usr", "bin", "sbin", "lib", "lib64", "srv", "dev", "proc", "sys", "run", "boot", "media", "workspace", "workspaces",
];
/// Files that are called that and no more. Any name before a number would also be "port:3000".
const NAMES: [&str; 27] = [
    "Makefile", "makefile", "GNUmakefile", "Dockerfile", "Containerfile", "Justfile", "justfile", "Rakefile", "Gemfile", "Procfile", "Brewfile", "Caddyfile", "Vagrantfile", "Jenkinsfile", "Podfile", "Fastfile", "BUILD",
    "WORKSPACE", "LICENSE", "LICENCE", "COPYING", "NOTICE", "AUTHORS", "CONTRIBUTORS", "CHANGELOG", "README", "CODEOWNERS",
];
/// What the name of a server ends with. The countries also are endings of files (`.pl`, `.pt`),
/// which they rather are with a line behind them.
const DOMAINS: [&str; 25] = ["com", "net", "org", "io", "dev", "app", "ai", "co", "edu", "gov", "mil", "info", "biz", "xyz", "me", "tv", "cc", "gg", "chat", "cloud", "site", "online", "tech", "store", "link"];
const COUNTRIES: [&str; 31] =
    ["uk", "de", "fr", "nl", "se", "no", "fi", "dk", "pl", "ch", "at", "be", "es", "it", "pt", "eu", "us", "ca", "au", "nz", "jp", "kr", "cn", "br", "ru", "mx", "ie", "cz", "tr", "sg", "hk"];

/// How many files and folders are looked at for one that only has its name.
const BUDGET: usize = 60_000;

/// `C:\` or `C:/`, or a folder that another computer shares.
fn windows(path: &str) -> bool {
    path.starts_with(r"\\") || matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// Says itself that it is a path from here.
fn relative(path: &str) -> bool {
    ["~/", "./", "../"].iter().any(|start| path.starts_with(start))
}

fn number(digits: &str) -> Option<usize> {
    let all = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    all.then(|| digits.parse().unwrap_or(usize::MAX))
}

/// "a.rs:12:5" as "a.rs", and the numbers behind it.
fn split(path: &str) -> (&str, Option<(usize, Option<usize>)>) {
    let last = |path| str::rsplit_once(path, ':').and_then(|(before, digits)| Some((before, number(digits)?)));
    match last(path) {
        None => (path, None),
        Some((before, n)) => last(before).map_or((before, Some((n, None))), |(before, line)| (before, Some((line, Some(n))))),
    }
}

/// `#L12` or `#L12C5`, as GitHub names a line.
fn anchor(hash: &str) -> Option<(usize, Option<usize>)> {
    let lower = hash.to_ascii_lowercase();
    let place = lower.strip_prefix("#l")?;
    match place.split_once('c') {
        Some((line, column)) => Some((number(line)?, Some(number(column)?))),
        None => Some((number(place)?, None)),
    }
}

/// What a step says of its files, with those in `folder` named from there: an agent says the whole
/// path, `C:\work\harbor\src\a.ts`. `None`: it names none that is in there. With slashes between the
/// parts, as the Electron app has them (`formatWorkspaceRelativePath`, which puts the folder's own
/// name in front).
pub fn from_folder(said: &str, folder: &Path) -> Option<String> {
    let folder = folder.to_str()?.trim_end_matches(['/', '\\']);
    // A whole drive or system is nobody's project.
    if !folder.contains(['/', '\\']) {
        return None;
    }
    let drive = windows(folder);
    let same = |(a, b): (&u8, &u8)| a == b || drive && (a.eq_ignore_ascii_case(b) || matches!((a, b), (b'/' | b'\\', b'/' | b'\\')));
    let bytes = said.as_bytes();
    let (mut short, mut from, mut at) = (String::new(), 0, 0);
    while let Some(rest) = bytes.get(at..).filter(|rest| rest.len() > folder.len() + 1) {
        let begins = at == 0 || bytes[at - 1].is_ascii() && !bytes[at - 1].is_ascii_alphanumeric() && !b"/\\._-~".contains(&bytes[at - 1]);
        if begins && same((&rest[folder.len()], &b'/')) && rest.iter().zip(folder.as_bytes()).all(same) {
            short.push_str(&said[from..at]);
            from = at + folder.len() + 1;
            at = from;
        } else {
            at += 1;
        }
    }
    if from == 0 {
        return None;
    }
    short.push_str(&said[from..]);
    Some(if drive { short.replace('\\', "/") } else { short })
}

/// The last part of a path.
pub fn name(path: &str) -> &str {
    let whole = path.trim_end_matches(['/', '\\']);
    if whole.is_empty() { path } else { &whole[whole.rfind(['/', '\\']).map_or(0, |at| at + 1)..] }
}

fn has_ending(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, end)| !end.is_empty() && end.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)))
}

/// A part of a path, or words with single blanks between them.
fn plain(part: &str) -> bool {
    !part.is_empty() && !part.starts_with(' ') && !part.ends_with(' ') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b))
}

/// The name of a server, or the number of a version.
fn server(name: &str, with_line: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    if name.starts_with('.') {
        return false;
    }
    let parts: Vec<&str> = lower.split('.').collect();
    let last = parts[parts.len() - 1];
    lower == "localhost" || (parts.len() > 1 && (parts.iter().all(|part| number(part).is_some()) || DOMAINS.contains(&last) || (!with_line && COUNTRIES.contains(&last))))
}

/// "glm-5.3", "Qwen2.5-Coder": the last dot is one within a number.
fn versioned(name: &str) -> bool {
    let digit = |b: Option<u8>| b.is_some_and(|b| b.is_ascii_digit());
    name.rsplit_once('.').is_some_and(|(before, after)| digit(before.bytes().last()) && digit(after.bytes().next()))
}

/// Whether where a link leads to is a file, and no page or prose. `written`: with what is behind it.
fn looks_like_one(path: &str, written: &str) -> bool {
    if windows(path) || relative(path) {
        return true;
    }
    if let Some(inside) = written.strip_prefix('/') {
        let rooted = inside.split_once('/').is_some_and(|(root, _)| ROOTS.contains(&root));
        let last = &written[written.rfind('/').map_or(0, |at| at + 1)..];
        return rooted || split(written).1.is_some() || NAMES.contains(&last) || has_ending(last);
    }
    let parts: Vec<&str> = path.split('/').collect();
    NAMES.contains(&path) || (parts.iter().all(|part| plain(part)) && (parts.len() > 1 || path.rsplit_once('.').is_some_and(|(before, _)| !before.is_empty() && has_ending(path))))
}

/// The file that a link leads to, if it leads to one on this computer.
pub fn of_link(target: &str) -> Option<Named> {
    let target = target.trim();
    let target = target.strip_prefix('<').and_then(|inside| inside.strip_suffix('>')).unwrap_or(target);
    if target.starts_with('#') || target.starts_with("//") {
        return None;
    }
    let url = target.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("file:"));
    // A file URL without a server, or with this one.
    let source = if url { target[5..].strip_prefix("//").map_or(&target[5..], |rest| rest.strip_prefix("localhost").unwrap_or(rest)) } else { target };
    if url && !source.starts_with('/') {
        return None;
    }
    let (before, hash) = source.split_at(source.find('#').unwrap_or(source.len()));
    let written = percent_decode(before.split('?').next().unwrap_or(before).trim());
    // In a URL the drive is behind a slash: "/C:/pictures/a.png".
    let written = written.strip_prefix('/').filter(|rest| windows(rest)).unwrap_or(&written);
    // Another scheme, unless it is the number of a line: "Makefile:12".
    let elsewhere = |(scheme, rest): (&str, &str)| {
        let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic()) && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b));
        named && (rest.starts_with("//") || !rest.split(':').all(|part| number(part).is_some()) || rest.split(':').count() > 2)
    };
    if written.is_empty() || written.contains(char::is_control) || (!windows(written) && written.split_once(':').is_some_and(elsewhere)) {
        return None;
    }
    let (path, place) = split(written);
    let (line, column) = place.or_else(|| anchor(&percent_decode(hash))).map_or((None, None), |(line, column)| (Some(line), column));
    let some = |n: Option<usize>| n.filter(|n| *n > 0);
    looks_like_one(path, written).then(|| Named { path: path.to_owned(), line: some(line), column: some(column) })
}

/// The file that a piece of inline code names. It has to look more like one than a link has to, as
/// most inline code is something else: it says itself that it is a path, or has an ending or a
/// line.
pub fn of_code(code: &str) -> Option<Named> {
    let code = code.trim();
    if code.is_empty() || code.contains(|c: char| c.is_whitespace() || c == '`') {
        return None;
    }
    let path = if windows(code) { code.to_owned() } else { code.replace('\\', "/") };
    let (bare, place) = split(&path);
    if place.is_none() && !path.contains(['/', '\\']) {
        return None;
    }
    if !(windows(&path) || relative(&path) || path.starts_with('/')) {
        let name = name(bare);
        if server(bare.split('/').next().unwrap_or(bare), place.is_some()) || versioned(name) || (place.is_none() && !has_ending(name)) {
            return None;
        }
    }
    of_link(&path)
}

impl Named {
    /// Where it is, for a text about the files in `folder`. `None`: it is not there, or it is on
    /// another computer, which is not asked.
    pub fn find(&self, folder: &Path) -> Option<PathBuf> {
        let path = match self.path.strip_prefix("~/") {
            Some(rest) => platform::home().join(rest),
            None => folder.join(&self.path),
        };
        (files::here(&path, Some(folder)) && path.exists()).then_some(path)
    }

    /// Where it is, looked for in more places: beside the text, in the `project`, and, where only a
    /// name is given, anywhere in the project.
    pub fn look_for(&self, folder: &Path, project: &Path) -> Option<PathBuf> {
        let anywhere = || if self.path.contains(['/', '\\']) { None } else { files::by_name(project, &self.path, BUDGET) };
        self.find(folder).or_else(|| self.find(project)).or_else(anywhere)
    }

    pub fn place(&self) -> Option<Place> {
        self.line.map(|line| (line, self.column))
    }

    /// "src/queue.ts:12:5"
    pub fn written(&self) -> String {
        [self.line, self.column].into_iter().flatten().fold(self.path.clone(), |path, n| format!("{path}:{n}"))
    }

    /// "queue.ts · L12:C5"; `more`: what tells it from another file of the same name.
    pub fn label(&self, more: &str) -> String {
        let mut out = name(&self.path).to_owned();
        if !more.is_empty() {
            out = format!("{out} · {more}");
        }
        if let Some(line) = self.line {
            out.push_str(&format!(" · L{line}"));
            if let Some(column) = self.column {
                out.push_str(&format!(":C{column}"));
            }
        }
        out
    }

    /// Whether the words of a link to it say no more than the link does.
    pub fn is_named(&self, label: &str) -> bool {
        let slashed = |path: &str| {
            let path = path.replace('\\', "/");
            let path = path.strip_prefix("./").unwrap_or(&path).trim_end_matches('/').to_owned();
            if windows(&self.path) { path.to_lowercase() } else { path }
        };
        let (label, place) = split(label.trim());
        let (label, path) = (slashed(label), slashed(&self.path));
        let same_place = place.is_none_or(|(line, column)| self.line == Some(line) && (column.is_none() || self.column == column));
        same_place && (label.is_empty() || path == label || path.ends_with(&format!("/{label}")))
    }
}

/// What tells the files of a text that have the same name apart: the folders each is in, two of
/// them or as many as it takes. A file whose name is its own is not in there.
pub fn apart<'a>(paths: impl IntoIterator<Item = &'a str>) -> HashMap<String, String> {
    let mut named: HashMap<&str, Vec<Vec<&str>>> = HashMap::new();
    let mut whole: HashMap<Vec<&str>, &str> = HashMap::new();
    for path in paths {
        let mut parts: Vec<&str> = path.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
        if whole.insert(parts.clone(), path).is_none()
            && let Some(name) = parts.pop()
        {
            named.entry(name).or_default().push(parts);
        }
    }
    let end = |folders: &[&str], n: usize| folders[folders.len().saturating_sub(n)..].join("/");
    let mut out = HashMap::new();
    for (name, all) in named.into_iter().filter(|(_, all)| all.len() > 1) {
        for (i, folders) in all.iter().enumerate().filter(|(_, folders)| !folders.is_empty()) {
            let own = |n: &usize| all.iter().enumerate().all(|(k, other)| k == i || end(other, *n) != end(folders, *n));
            let n = (1..folders.len()).find(own).unwrap_or(folders.len());
            let key: Vec<&str> = folders.iter().copied().chain([name]).collect();
            out.insert(whole[&key].to_owned(), end(folders, n.max(2)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(target: &str) -> Option<String> {
        of_link(target).map(|file| file.path)
    }

    fn at(path: &str, line: usize, column: impl Into<Option<usize>>) -> Option<Named> {
        Some(Named { path: path.into(), line: Some(line), column: column.into() })
    }

    #[test]
    fn a_step_names_its_files_from_the_folder_on() {
        let short = |said: &str, folder: &str| from_folder(said, Path::new(folder));
        let harbor = r"C:\work\harbor";
        for said in [r"C:\work\harbor\src\a.ts", "C:/work/harbor/src/a.ts", r"c:\Work\Harbor\src/a.ts"] {
            assert_eq!(short(said, harbor).as_deref(), Some("src/a.ts"), "{said}");
            assert_eq!(short(said, r"C:\work\harbor\").as_deref(), Some("src/a.ts"), "{said}");
        }
        assert_eq!(short(r"C:\work\harbor\a.ts:12, C:\work\harbor\b ü.ts", harbor).as_deref(), Some("a.ts:12, b ü.ts"));
        assert_eq!(short("/home/ann/harbor/src/a.ts", "/home/ann/harbor").as_deref(), Some("src/a.ts"));
        assert_eq!(short("`/home/ann/harbor/ü/a.ts`", "/home/ann/harbor/ü").as_deref(), Some("`a.ts`"));
        // Another folder, the folder itself, one that only begins like it, and a whole system.
        for said in [r"C:\work\other\a.ts", harbor, r"C:\work\harbor\", r"C:\work\harbor-api\a.ts", r"D:\C:\work\harbor\a.ts", "src/a.ts", ""] {
            assert_eq!(short(said, harbor), None, "{said}");
        }
        assert_eq!(short("/home/ann/Harbor/a.ts", "/home/ann/harbor"), None);
        assert_eq!(short("/etc/hosts", "/"), None);
        assert_eq!(short(r"C:\a.ts", r"C:\"), None);
    }

    // Mostly the Electron app's own cases (`markdownLinks.test.ts`, `markdown-links.test.ts`).
    #[test]
    fn links_lead_to_files() {
        for (target, path) in [
            ("/Users/julius/project/AGENTS.md", "/Users/julius/project/AGENTS.md"),
            ("/usr/local/bin/tool", "/usr/local/bin/tool"),
            ("/workspace/Makefile", "/workspace/Makefile"),
            ("/tmp/favicons/", "/tmp/favicons/"),
            (r"C:\Users\mike\project\src\main.ts", r"C:\Users\mike\project\src\main.ts"),
            ("C:%5Crepo%5Cimage.png", r"C:\repo\image.png"),
            (r"\\server\share\image.png", r"\\server\share\image.png"),
            ("/D:/Programme/t3code/OpenInPicker.tsx", "D:/Programme/t3code/OpenInPicker.tsx"),
            ("</D:/Programme/t3code/ChatMarkdown.tsx:1>", "D:/Programme/t3code/ChatMarkdown.tsx"),
            ("file:///Users/julius/project/file%2520name.md", "/Users/julius/project/file%20name.md"),
            ("file:///c%3A/Users/x/shot.png", "c:/Users/x/shot.png"),
            ("file://localhost/home/me/notes.md", "/home/me/notes.md"),
            ("apps/mobile/src/index.ts:10", "apps/mobile/src/index.ts"),
            ("docs/My%20Folder/checklist.xml", "docs/My Folder/checklist.xml"),
            ("Updated%20cutover%20checklist.md", "Updated cutover checklist.md"),
            ("./scripts/deploy", "./scripts/deploy"),
            ("~/notes/today.md", "~/notes/today.md"),
            ("AGENTS.md", "AGENTS.md"),
            ("script.ts:10", "script.ts"),
            ("Makefile", "Makefile"),
            ("/srv/app/Makefile", "/srv/app/Makefile"),
            ("/tmp/clip%23one.mp4#t=2", "/tmp/clip#one.mp4"),
            ("docs/a.md?raw=true", "docs/a.md"),
        ] {
            assert_eq!(link(target).as_deref(), Some(path), "{target}");
        }
        for target in [
            "", "#anchor", "//cdn.example.com/clip.mp4", "https://example.com/docs", "mailto:someone@example.com", "javascript:alert(1)", "/chat/settings", "/chat/settings#L3", "/app#L1", "readme", "TODO:12", "a b", "/tmp/a%0Ab.md",
            // On another computer.
            "file://server/share/workspace-image.svg", "file:notes.md",
        ] {
            assert_eq!(link(target), None, "{target}");
        }
    }

    #[test]
    fn links_lead_to_lines() {
        assert_eq!(of_link("Dockerfile:8"), at("Dockerfile", 8, None));
        assert_eq!(of_link("src/main.ts:12:5"), at("src/main.ts", 12, 5));
        assert_eq!(of_link("src/main.ts#L18C2"), at("src/main.ts", 18, 2));
        assert_eq!(of_link("src/main.ts:3#L18C2"), at("src/main.ts", 3, None), "what is behind the name comes first");
        assert_eq!(of_link("/Users/julius/project/src/main.ts#L42"), at("/Users/julius/project/src/main.ts", 42, None));
        assert_eq!(of_link("file:///D:/t3code/OpenInPicker.tsx#L69"), at("D:/t3code/OpenInPicker.tsx", 69, None));
        for target in ["src/main.ts", "src/main.ts:0", "src/main.ts#section", "src/main.ts#Lx"] {
            assert_eq!(of_link(target), Some(Named { path: "src/main.ts".into(), line: None, column: None }), "{target}");
        }
    }

    #[test]
    fn inline_code_names_a_file_only_when_it_looks_like_one() {
        for (code, path) in [
            (r"src\main.ts", "src/main.ts"),
            (r"C:\Users\demo\image.png", r"C:\Users\demo\image.png"),
            ("conf.d/nginx.conf", "conf.d/nginx.conf"),
            ("script.pl:10", "script.pl"),
            ("Makefile:12", "Makefile"),
            ("Makefile.in:12", "Makefile.in"),
            ("/usr/local/bin/tool", "/usr/local/bin/tool"),
            (" src/main.ts ", "src/main.ts"),
            ("share/man/ls.1", "share/man/ls.1"),
            ("usr/lib/libfoo.so.1", "usr/lib/libfoo.so.1"),
            ("vendor/jquery-3.6.0.min.js", "vendor/jquery-3.6.0.min.js"),
            ("./models/glm-5.3", "./models/glm-5.3"),
            (".github/workflows/ci.yml", ".github/workflows/ci.yml"),
        ] {
            assert_eq!(of_code(code).map(|file| file.path).as_deref(), Some(path), "{code}");
        }
        for code in [
            "", "node.meta", "AGENTS.md", "Recorded evidence here: /tmp/image.png", "origin/main", "127.0.0.1:3000", "localhost:3000", "example.com/index.html", "example.pl/index.html", "example.com:8080", "10.0.0.1:80:1", "z-ai/glm-5.3",
            "z-ai/glm-5.3:12", "python/3.12", "Qwen/Qwen2.5-Coder", "meta-llama/Llama-3.1-8B", "/chat/settings", "error:1", "TODO:12", "exit:0", "port:3000", "http:80", "https://example.com/a.ts", "a && b", "git push", "std::fs", "npm/run",
        ] {
            assert_eq!(of_code(code), None, "{code}");
        }
    }

    #[test]
    fn a_link_may_say_no_more_than_where_it_leads() {
        for (label, target, same) in [
            ("validates the input", "/repo/src/example.ts:12", false),
            ("read src/example.ts", "/repo/src/example.ts:12", false),
            ("example.ts?why this matters", "/repo/src/example.ts", false),
            ("example.ts", "/repo/src/example.ts:12", true),
            ("example.ts:12", "/repo/src/example.ts:12", true),
            ("example.ts:99", "/repo/src/example.ts:12", false),
            ("example.ts:12:2", "/repo/src/example.ts:12:2", true),
            ("example.ts:12:3", "/repo/src/example.ts:12:2", false),
            ("example.ts:12", "/repo/src/example.ts", false),
            ("./src/example.ts", "/repo/src/example.ts", true),
            ("/repo/src/example.ts", "/repo/src/example.ts", true),
            ("src/", "/home/me/project/src/", true),
            ("EXAMPLE.TS", "C:/repo/src/example.ts:12", true),
            ("EXAMPLE.TS", "/repo/src/example.ts:12", false),
            ("file name.ts", "file:///repo/file%20name.ts", true),
            ("", "/repo/src/example.ts", true),
        ] {
            assert_eq!(of_link(target).unwrap().is_named(label), same, "{label} for {target}");
        }
    }

    #[test]
    fn a_file_goes_by_its_name_and_what_tells_it_apart() {
        for (path, named) in [("/tmp/favicons/", "favicons"), (r"C:\Users\kelchm\.claude\", ".claude"), ("AGENTS.md", "AGENTS.md"), ("/", "/")] {
            assert_eq!(name(path), named);
        }
        assert_eq!(of_link("src/queue.ts:12:5").unwrap().label(""), "queue.ts · L12:C5");
        assert_eq!(of_link("src/queue.ts").unwrap().label("web/src"), "queue.ts · web/src");
        let files = ["src/api/index.ts", "src/web/index.ts", "a/x/y/z/mod.rs", "b/x/y/z/mod.rs", "src/queue.ts", "index.ts"];
        let apart = apart(files);
        let of = |path: &str| apart.get(path).map(String::as_str);
        assert_eq!([of(files[0]), of(files[1]), of(files[4]), of(files[5])], [Some("src/api"), Some("src/web"), None, None]);
        assert_eq!([of(files[2]), of(files[3])], [Some("a/x/y/z"), Some("b/x/y/z")], "as many as it takes");
        assert!(super::apart(["src/a.rs", "src/a.rs", r"src\a.rs"]).is_empty(), "one file, named three times");
    }

    #[test]
    fn a_named_file_is_looked_for_where_the_text_is_from() {
        let dir = std::env::temp_dir().join(format!("polaris-named-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "").unwrap();
        let find = |target: &str| of_link(target).unwrap().find(&dir);
        assert_eq!(find("src/a.rs:4"), Some(dir.join("src/a.rs")));
        assert_eq!(find(&dir.join("src/a.rs").to_string_lossy()), Some(dir.join("src/a.rs")));
        assert_eq!((find("src/b.rs"), find("~/polaris-no-such-file.md"), find(r"\\server\share\a.png")), (None, None, None));
        // Beside a text in "docs" it is not, but in the project, and by its name anywhere in it.
        std::fs::create_dir_all(dir.join("docs/more")).unwrap();
        for file in ["docs/more/b.rs", "docs/b.rs", "src/More.md", "docs/more/more.md"] {
            std::fs::write(dir.join(file), "").unwrap();
        }
        let look = |target: &str| of_link(target).unwrap().look_for(&dir.join("docs"), &dir).map(|path| path.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"));
        assert_eq!(look("src/a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(look("a.rs:3").as_deref(), Some("src/a.rs"));
        assert_eq!(look("b.rs").as_deref(), Some("docs/b.rs"), "the nearest");
        assert_eq!((look("A.RS").as_deref(), look("MORE.md"), look("x/a.rs")), (Some("src/a.rs"), None, None), "two that only differ in case are neither");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
