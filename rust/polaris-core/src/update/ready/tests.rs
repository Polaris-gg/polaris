use super::*;
use std::io::Write;
use std::net::TcpListener;

const OURS: &str = "1111111111111111111111111111111111111111";
const THEIRS: &str = "2222222222222222222222222222222222222222";

fn build(commit: &str) -> Build {
    Build { commit: Some(commit.into()), ..Build::default() }
}

#[test]
fn a_package_says_what_it_came_from() {
    assert_eq!(line_of("rust-v0.2.0"), Some(Line::Releases));
    assert_eq!(line_of("rust-latest"), Some(Line::Newest));
    assert_eq!(line_of(""), None, "built on this computer, or for a pull request");
}

#[test]
fn a_higher_number_is_newer() {
    let release = |tag: &str| format!(r#"{{"tag_name":"{tag}","html_url":"https://here/{tag}","body":"","assets":[]}}"#);
    let read = |tag: &str, version: &str| read(&release(tag), Line::Releases, "x.zip", &build(OURS), version);
    let next = read("rust-v0.10.0", "0.9.9").unwrap();
    assert_eq!((next.name.as_str(), next.newer, next.page.as_str()), ("0.10.0", true, "https://here/rust-v0.10.0"));
    assert_eq!(next.package, None, "nothing in it for this computer");
    assert!(!read("rust-v0.2.0", "0.2.0").unwrap().newer);
    assert!(!read("rust-v0.2.0", "0.3.0").unwrap().newer, "a build of `main` can be ahead of the last release");
    assert!(read("rust-latest", "0.1.0").is_err());
}

#[test]
fn another_commit_is_newer() {
    let body = format!("Built from [`2222222`](https://github.com/polaris-gg/polaris/commit/{THEIRS}) of main.");
    let json = serde_json::json!({
        "tag_name": "rust-latest", "html_url": "https://here", "body": body,
        "assets": [
            {"name": "x.zip.sha256", "size": 3, "digest": "sha256:00", "browser_download_url": "https://files/x.zip.sha256"},
            {"name": "x.zip", "size": 7, "digest": "sha256:ABC", "browser_download_url": "https://files/x.zip"},
            {"name": "unnamed.zip", "size": 7, "digest": null, "browser_download_url": "https://files/unnamed.zip"},
        ],
    })
    .to_string();
    let read = |package: &str, commit: &str| read(&json, Line::Newest, package, &build(commit), "0.2.0").unwrap();
    let next = read("x.zip", OURS);
    assert_eq!((next.name.as_str(), next.newer), (THEIRS, true));
    assert_eq!(next.page, format!("https://github.com/polaris-gg/polaris/compare/{OURS}...{THEIRS}"));
    assert_eq!(next.package, Some(Package { name: "x.zip".into(), size: 7, url: "https://files/x.zip".into(), sha256: "abc".into() }));
    let same = read("x.zip", THEIRS);
    assert_eq!((same.newer, same.page.as_str()), (false, "https://here"));
    assert_eq!(read("unnamed.zip", OURS).package, None, "without a checksum it is not taken");
}

/// The variables of another AppImage, whose terminal Polaris was started from, are not ours.
#[test]
fn only_its_own_appimage_is_replaced() {
    let of = |exe: &str, dir: &str| Form::of(exe.into(), Some("/home/me/Some.AppImage".into()), Some(dir.into()));
    assert_eq!(of("/tmp/.mount_a/usr/bin/polaris", "/tmp/.mount_a"), Form::AppImage("/home/me/Some.AppImage".into()));
    assert_eq!(of("/home/me/.local/bin/polaris", "/tmp/.mount_a"), Form::Program("/home/me/.local/bin/polaris".into()));
    let app = Form::of("/Applications/Polaris.app/Contents/MacOS/polaris".into(), None, None);
    assert_eq!(app, Form::App("/Applications/Polaris.app".into()));
    assert_eq!(inside(&app, app.place()), Path::new("/Applications/Polaris.app/Contents/MacOS/polaris"));
}

/// A folder of files as GitHub hands them out, and what is asked for.
fn serve(files: PathBuf) -> Hub {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", door.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut caller in door.incoming().flatten() {
            let mut asked = [0; 4096];
            let n = caller.read(&mut asked).unwrap_or(0);
            let head = String::from_utf8_lossy(&asked[..n]).into_owned();
            let name = head.split(' ').nth(1).unwrap_or_default().trim_start_matches('/').to_owned();
            let (code, body) = std::fs::read(files.join(name)).map_or(("404 Not Found", vec![]), |b| ("200 OK", b));
            let _ = write!(caller, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = caller.write_all(&body);
        }
    });
    Hub { releases: at, over: "=http" }
}

fn run(tool: &str, args: &[&str], dir: &Path) {
    let out = std::process::Command::new(tool).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "{tool}: {}", String::from_utf8_lossy(&out.stderr));
}

/// Makes a program that says its version (or cannot start), and the package of it for this system.
fn pack(dir: &Path, form: &Form, good: bool) {
    let inner = match form {
        // As `packaging/macos.sh` calls it. The copy in use may have another name.
        Form::App(_) => "Polaris Rust.app/Contents/MacOS/polaris",
        Form::Program(_) if cfg!(windows) => "Polaris/polaris.exe",
        _ => "polaris-rust",
    };
    let program = dir.join(inner);
    std::fs::create_dir_all(program.parent().unwrap()).unwrap();
    if cfg!(windows) {
        // Some small program that knows `--version`.
        let system = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32");
        if good { std::fs::copy(system.join("curl.exe"), &program).map(drop) } else { std::fs::write(&program, "no program") }.unwrap();
    } else {
        std::fs::write(&program, format!("#!/bin/sh\n[ \"$1\" = --version ] || exit 9\necho no such library >&2\nexit {}\n", if good { 0 } else { 127 })).unwrap();
        run("chmod", &["755", inner], dir);
    }
    let name = form.package();
    match form {
        Form::AppImage(_) => drop(std::fs::copy(&program, dir.join(name)).unwrap()),
        Form::App(_) => run("/usr/bin/ditto", &["-c", "-k", "--keepParent", "Polaris Rust.app", &name], dir),
        Form::Program(_) if cfg!(windows) => {
            let tar = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32").join("tar.exe");
            run(&tar.to_string_lossy(), &["-a", "-cf", &name, "Polaris"], dir);
        }
        Form::Program(_) => run("tar", &["-czf", &name, "polaris-rust"], dir),
    }
}

/// The whole way, over a small server: asked, downloaded, checked, unpacked, tried and put in.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_is_replaced_with_what_lies_ready() {
    let root = std::env::temp_dir().join(format!("polaris-ready-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut forms = vec![];
    if cfg!(target_os = "macos") {
        forms.push(Form::App(home.join("Polaris.app")));
    } else {
        forms.push(Form::Program(home.join(if cfg!(windows) { "polaris.exe" } else { "polaris" })));
    }
    if cfg!(target_os = "linux") {
        forms.push(Form::AppImage(home.join("Polaris.AppImage")));
    }
    for (n, form) in forms.iter().enumerate() {
        let program = inside(form, form.place());
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "the old one").unwrap();
        for (good, right) in [(false, true), (true, false), (true, true)] {
            let files = root.join(format!("{n}-{good}-{right}"));
            std::fs::create_dir_all(&files).unwrap();
            pack(&files, form, good);
            let name = form.package();
            let size = std::fs::metadata(files.join(&name)).unwrap().len();
            let sum = if right { sum_of(&files.join(&name)).unwrap() } else { "0".repeat(64) };
            let hub = serve(files.clone());
            let release = serde_json::json!({
                "tag_name": "rust-v9.0.0", "html_url": "https://here", "body": "",
                "assets": [{"name": name, "size": size, "digest": format!("sha256:{sum}"), "browser_download_url": format!("{}/{name}", hub.releases)}],
            });
            std::fs::write(files.join("latest"), release.to_string()).unwrap();

            let ready = look_at(&hub, Line::Releases, form, &build(OURS), "0.2.0").await.unwrap();
            assert!(ready.newer && ready.obstacle.is_none(), "{ready:?}");
            let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
            let done = put(&hub, form, &ready.package.unwrap(), &root.join("work"), &tell).await;
            assert!(!root.join("work").exists(), "nothing of the download stays");
            if good && right {
                assert_eq!(done.unwrap(), program);
                starts(&program).await.unwrap();
                drop(tell);
                let mut last = None;
                while let Some(step) = told.recv().await {
                    last = Some(step);
                }
                assert_eq!(last, Some(Step::Placing));
            } else {
                let why = done.unwrap_err().to_string();
                assert!(why.contains(if right { "does not run on this computer" } else { "checksums differ" }), "{why}");
                assert_eq!(std::fs::read_to_string(&program).unwrap(), "the old one");
            }
        }
        assert!(!form.place().with_extension("update").exists());
        #[cfg(target_os = "macos")]
        guarded(form.place(), &root.join("guarded.app")).await;
    }
    let gone = look_at(&serve(root.join("nothing")), Line::Newest, &forms[0], &build(OURS), "0.2.0").await;
    assert_eq!(gone.unwrap_err().to_string(), "GitHub answered 404");
    std::fs::remove_dir_all(&root).unwrap();
}

/// The checksum of "abc", as it is written everywhere.
#[test]
fn the_checksum_is_the_usual_one() {
    let file = std::env::temp_dir().join(format!("polaris-sum-{}", std::process::id()));
    std::fs::write(&file, "abc").unwrap();
    assert_eq!(sum_of(&file).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    std::fs::remove_file(&file).unwrap();
}

/// An app that macOS lets nobody move: the words say where to allow it, and no copy stays beside it.
#[cfg(target_os = "macos")]
async fn guarded(app: &Path, new: &Path) {
    let run = |program: &str, what: &std::ffi::OsStr, on: &Path| assert!(std::process::Command::new(program).arg(what).arg(on).status().unwrap().success());
    run("/usr/bin/ditto", app.as_os_str(), new);
    run("/usr/bin/chflags", "uchg".as_ref(), app);
    let why = swap(new, app).await.unwrap_err().to_string();
    run("/usr/bin/chflags", "nouchg".as_ref(), app);
    assert!(why.contains("App Management"), "{why}");
    let beside = std::fs::read_dir(app.parent().unwrap()).unwrap().count();
    assert_eq!((app.exists(), beside), (true, 1));
}
