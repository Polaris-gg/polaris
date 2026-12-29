//! Several repositories in one project folder, each in a folder of its own: from a list of
//! addresses, from links to whole organizations, or both.
//!
//! An organization's repositories are asked of its own server: GitHub (through `gh` when it is
//! signed in, which also lists private ones), a Forgejo or Gitea server (with `fj`'s sign-in when
//! there is one), GitLab and Bitbucket (public ones). The addresses to clone are put together from
//! the link you gave and the names the server lists, never taken from its answer.

use crate::clone::{clone_url, dir_name, numbered_dest, run_clone};
use crate::{clone::Host, forgejo};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Clones that run at the same time.
const AT_ONCE: usize = 4;
/// Pages of an organization's list that are read at most.
const PAGES: usize = 200;
/// The project's name when only single repositories are listed and none was typed.
const UNNAMED: &str = "repositories";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    GitHub,
    GitLab,
    Bitbucket,
    Forgejo,
    /// A server of someone's own: asked as Forgejo first, then as GitLab.
    Unknown,
}

/// An organization, a GitLab group or a user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Org {
    kind: Kind,
    /// The server, with its port or sub-path.
    host: String,
    /// `http` is used only when the link says so, and never with a sign-in.
    http: bool,
    /// Its name; a GitLab group can be inside others (`group/inner`).
    path: String,
    /// What an address on this server starts with, as the link had it: `https://host/`, `git@host:`.
    prefix: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Repo(String),
    Org(Org),
}

fn kind_of(host: &str, known: &[String]) -> Kind {
    match host {
        "github.com" | "www.github.com" => Kind::GitHub,
        "gitlab.com" => Kind::GitLab,
        "bitbucket.org" => Kind::Bitbucket,
        "codeberg.org" => Kind::Forgejo,
        _ if known.iter().any(|k| k == host) => Kind::Forgejo,
        _ if host.starts_with("gitlab.") => Kind::GitLab,
        _ => Kind::Unknown,
    }
}

/// The organization a path on a server names, or `None` when it is a repository's.
fn org_in(kind: Kind, path: &str) -> Option<(Kind, String)> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let name = match (kind, parts.as_slice()) {
        // A repository right under the server.
        (_, [one]) if one.ends_with(".git") => return None,
        (_, [one]) => (*one).to_owned(),
        (Kind::GitHub, ["orgs", name, ..]) | (Kind::Forgejo, ["org", name, ..]) | (Kind::Bitbucket, [name, "workspace", ..]) => (*name).to_owned(),
        (Kind::GitLab | Kind::Unknown, ["groups", group @ ..]) => {
            let group: Vec<&str> = group.iter().copied().take_while(|p| *p != "-").collect();
            return Some((Kind::GitLab, group.join("/")));
        }
        _ => return None,
    };
    Some((kind, name))
}

/// Reads one entry: a clone address, `owner/repo` or `owner` on GitHub, or the page of an organization.
fn parse_one(entry: &str, known: &[String]) -> Result<Source> {
    // The same checks as a single clone (no options, no odd characters).
    let entry = match clone_url(Host::Url, entry) {
        Ok(url) => url,
        Err(_) if !entry.starts_with('-') && !entry.chars().any(char::is_control) => {
            let first = entry.split('/').next().unwrap_or_default();
            // `codeberg.org/forgejo`; the name of an owner on GitHub has no dot.
            if first.contains('.') { format!("https://{}", entry.trim_end_matches('/')) } else { format!("https://github.com/{}", entry.trim_end_matches('/')) }
        }
        Err(e) => return Err(e),
    };
    let not_one = || format!("“{entry}” is not a repository or an organization");
    let (prefix, host, path, http) = if let Some((scheme, rest)) = entry.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh") {
            return Ok(Source::Repo(entry));
        }
        let (server, _) = rest.split_once('/').with_context(not_one)?;
        let user = server.rfind('@').map_or(0, |at| at + 1);
        let mut host = server[user..].to_ascii_lowercase();
        if scheme == "ssh" {
            // The port is that of SSH, not of the server's pages.
            let name = host.split(':').next().unwrap_or_default().to_owned();
            host = known.iter().find(|k| k.split([':', '/']).next() == Some(name.as_str())).cloned().unwrap_or(name);
        } else if let Some(k) = forgejo::host_of(&rest[user..], known) {
            // With the sub-path the server lives under.
            host = k.clone();
        }
        let start = if scheme == "ssh" { server.len() } else { user + host.len() };
        (format!("{scheme}://{}/", &rest[..start]), host, rest[start..].trim_start_matches('/').to_owned(), scheme == "http")
    } else {
        // git@host:owner/repo
        let (server, path) = entry.split_once(':').with_context(not_one)?;
        let name = server.rsplit('@').next().unwrap_or_default().to_ascii_lowercase();
        let host = known.iter().find(|k| k.split([':', '/']).next() == Some(name.as_str())).cloned().unwrap_or(name);
        (format!("{server}:"), host, path.trim_start_matches('/').to_owned(), false)
    };
    let page = path.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    if page.is_empty() {
        bail!(not_one());
    }
    let Some((kind, name)) = org_in(kind_of(&host, known), page) else {
        // `owner/repo` on GitHub, written out here, gets the ending a single clone gives it.
        return Ok(Source::Repo(entry));
    };
    if host == "dev.azure.com" || host.ends_with(".visualstudio.com") {
        bail!("Azure DevOps does not list repositories without a sign-in. Paste their addresses instead.");
    }
    if name.is_empty() || !name.split('/').all(forgejo::valid) {
        bail!(not_one());
    }
    Ok(Source::Org(Org { kind, host, http, path: name, prefix }))
}

/// Reads what was typed: entries on lines of their own, or with spaces or commas between them.
pub fn parse(text: &str) -> Result<Vec<Source>> {
    parse_with(text, &forgejo::known_hosts())
}

fn parse_with(text: &str, known: &[String]) -> Result<Vec<Source>> {
    let all = text.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(|s| parse_one(s, known)).collect::<Result<Vec<_>>>()?;
    if all.is_empty() {
        bail!("Enter repositories or an organization");
    }
    Ok(all)
}

/// The project's name when none is typed: that of the first organization.
pub fn default_name(sources: &[Source]) -> String {
    let org = sources.iter().find_map(|s| match s {
        Source::Org(o) => o.path.rsplit('/').next(),
        Source::Repo(_) => None,
    });
    org.unwrap_or(UNNAMED).to_owned()
}

/// How an organization's server is asked.
enum Via {
    Gh,
    Fj,
    Open,
}

/// One answer of the server's API, or why there is none.
async fn ask(org: &Org, via: &Via, path: &str) -> Result<Value> {
    let text = match via {
        Via::Gh => {
            let run = crate::platform::acmd("gh")
                .args(["api", "--hostname", "github.com", path])
                .env("GH_PROMPT_DISABLED", "1")
                .stdin(Stdio::null())
                .stderr(Stdio::piped())
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .output();
            let out = tokio::time::timeout(Duration::from_secs(60), run).await.context("gh took too long")?.context("could not start gh")?;
            if !out.status.success() {
                bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
            }
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
        Via::Fj => forgejo::call(&org.host, "GET", path, None).await?,
        Via::Open => {
            let scheme = if org.http { "http" } else { "https" };
            let url = match org.kind {
                Kind::GitHub => format!("https://api.github.com/{path}"),
                Kind::Bitbucket => format!("https://api.bitbucket.org/2.0/{path}"),
                Kind::GitLab => format!("{scheme}://{}/api/v4/{path}", org.host),
                Kind::Forgejo | Kind::Unknown => format!("{scheme}://{}/api/v1/{path}", org.host),
            };
            let schemes = if org.http { "=http,https" } else { "=https" };
            let out = crate::platform::acmd("curl")
                // `-q` first: ignore ~/.curlrc. An organization that was renamed answers with a redirect.
                .args(["-q", "-sS", "-g", "-L", "--max-redirs", "5", "-m", "60", "--proto", schemes, "-H", "Accept: application/json", "-w", "\n%{http_code}", "--url", &url])
                .stdin(Stdio::null())
                .kill_on_drop(true)
                .output()
                .await
                .context("curl is needed to list an organization's repositories and was not found")?;
            if !out.status.success() {
                bail!("Could not reach {} ({})", org.host, String::from_utf8_lossy(&out.stderr).trim());
            }
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let (body, code) = text.rsplit_once('\n').unwrap_or((&text, ""));
            match (code.trim(), org.kind) {
                ("200", _) => body.to_owned(),
                ("403" | "429", Kind::GitHub) => bail!("GitHub answers no more questions for now. Sign in with gh auth login, or try again in an hour."),
                ("404", _) => bail!("{}: “{}” was not found, or is private", org.host, org.path),
                ("401" | "403", Kind::Forgejo) => bail!("{} wants a sign-in. Run: fj -H {} auth login", org.host, org.host),
                (code, _) => bail!("{} answered {code}", org.host),
            }
        }
    };
    serde_json::from_str(&text).with_context(|| format!("Unexpected answer from {}", org.host))
}

/// `owner/name` of each repository on a page of a list; `None` when it is no such list.
fn names(kind: Kind, page: &Value) -> Option<Vec<String>> {
    let (list, key) = match kind {
        Kind::Bitbucket => (&page["values"], "full_name"),
        Kind::GitLab => (page, "path_with_namespace"),
        _ => (page, "full_name"),
    };
    Some(list.as_array()?.iter().filter_map(|r| r[key].as_str()).map(str::to_owned).collect())
}

/// Every page of a list, until one is empty: a server may give fewer per page than it was asked for.
async fn pages(org: &Org, via: &Via, path: &str) -> Result<Vec<String>> {
    let mut all: Vec<String> = vec![];
    let mut seen = HashSet::new();
    for page in 1..=PAGES {
        let size = match org.kind {
            Kind::Bitbucket => "pagelen=100",
            Kind::Forgejo | Kind::Unknown => "limit=50",
            _ => "per_page=100",
        };
        let join = if path.contains('?') { '&' } else { '?' };
        let answer = ask(org, via, &format!("{path}{join}{size}&page={page}")).await?;
        let found = names(org.kind, &answer).with_context(|| format!("Unexpected answer from {}", org.host))?;
        let before = all.len();
        // A server that ignores `page` gives the same again.
        all.extend(found.into_iter().filter(|n| seen.insert(n.clone())));
        if all.len() == before {
            break;
        }
    }
    Ok(all)
}

/// The first of these lists that the server has, else why the last one failed.
async fn first(org: &Org, via: &Via, lists: &[String]) -> Result<Vec<String>> {
    let mut why = anyhow::anyhow!("nothing to ask {}", org.host);
    for list in lists {
        match pages(org, via, list).await {
            Ok(found) => return Ok(found),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// `owner/name` of every repository in an organization.
async fn list(org: &Org) -> Result<Vec<String>> {
    let name = &org.path;
    let either = [format!("orgs/{name}/repos"), format!("users/{name}/repos")];
    match org.kind {
        Kind::GitHub => {
            if crate::sandbox::find_in_path("gh", &std::env::var("PATH").unwrap_or_default()).is_some() {
                if let Ok(found) = pages(org, &Via::Gh, &either[0]).await {
                    return Ok(found);
                }
                // Your own account: with the private ones, which the list of a user leaves out.
                let me = ask(org, &Via::Gh, "user").await.ok();
                if me.is_some_and(|m| m["login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(name)))
                    && let Ok(found) = pages(org, &Via::Gh, "user/repos?affiliation=owner").await
                {
                    return Ok(found);
                }
                if let Ok(found) = pages(org, &Via::Gh, &either[1]).await {
                    return Ok(found);
                }
            }
            // The list of a user is there for an organization too.
            pages(org, &Via::Open, &either[1]).await
        }
        Kind::GitLab => {
            let id = name.replace('/', "%2F");
            first(org, &Via::Open, &[format!("groups/{id}/projects?include_subgroups=true&with_shared=false"), format!("users/{id}/projects")]).await
        }
        Kind::Bitbucket => pages(org, &Via::Open, &format!("repositories/{name}")).await,
        Kind::Forgejo => {
            if !org.http && forgejo::known_hosts().contains(&org.host) {
                let signed = first(org, &Via::Fj, &either).await;
                // A sign-in that no longer works does not keep public ones away.
                return match signed {
                    Ok(found) => Ok(found),
                    Err(e) => first(org, &Via::Open, &either).await.map_err(|_| e),
                };
            }
            first(org, &Via::Open, &either).await
        }
        Kind::Unknown => {
            let why = match first(org, &Via::Open, &either).await {
                Ok(found) => return Ok(found),
                Err(e) => e,
            };
            let as_gitlab = Org { kind: Kind::GitLab, ..org.clone() };
            Box::pin(list(&as_gitlab)).await.map_err(|_| why)
        }
    }
}

/// How far it is. `total` is 0 while organizations are asked what they have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
}

#[derive(Clone, Debug)]
pub struct Made {
    pub folder: PathBuf,
    pub cloned: usize,
    /// The repositories that are not there, and why.
    pub failed: Vec<(String, String)>,
    pub stopped: bool,
}

/// The folder for a repository: its name; when that is taken, with its owner's in front, then numbered.
/// Upper and lower case count as the same, as they do on macOS and Windows.
fn folder_for(url: &str, taken: &mut HashSet<String>) -> Option<String> {
    let name = dir_name(url);
    let bad = |n: &str| matches!(n, "" | "." | "..") || n.eq_ignore_ascii_case(".git") || n.contains(['/', '\\', ':']) || n.chars().any(char::is_control);
    if bad(&name) {
        return None;
    }
    let owner = url.trim_end_matches('/').rsplit(['/', ':']).nth(1).filter(|o| !bad(o));
    let with_owner = owner.map(|o| format!("{o}-{name}"));
    let numbered = (2u32..).map(|n| format!("{name}-{n}"));
    std::iter::once(name.clone()).chain(with_owner).chain(numbered).find(|n| taken.insert(n.to_lowercase()))
}

/// One repository: with git's own sign-in first, then, when it has none that works, with that of
/// `gh` or `fj` for their servers. Your own credential helpers are left out then, so none saves it.
async fn clone_one(url: &str, dest: &Path) -> Result<()> {
    match run_clone(url, dest, &[], &[]).await {
        Err(e) if crate::pulls::needs_sign_in(&e.to_string()) => {}
        done => return done,
    }
    // Servers do not tell a private repository from one that is not there.
    let refused = anyhow::anyhow!("not found, or git is not signed in for it");
    if url.starts_with("https://github.com/") {
        let options = ["-c", "credential.helper=", "-c", "credential.https://github.com.helper=!gh auth git-credential"].map(str::to_owned);
        return run_clone(url, dest, &options, &[]).await.map_err(|_| refused);
    }
    let Some((host, _)) = forgejo::remote_repo(url, &forgejo::known_hosts()).filter(|_| url.starts_with("https://")) else { return Err(refused) };
    let Ok(token) = forgejo::working_token(&host).await else { return Err(refused) };
    run_clone(url, dest, &forgejo::git_sign_in(&host), &[(forgejo::GIT_TOKEN_ENV, &token)]).await
}

async fn until(stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Clones everything `text` names into `<parent>/<name>-#<n>/<repository>`. What cannot be cloned is
/// told in [`Made`] and the rest stays; when nothing can, no folder is left. Setting `stop` ends it
/// and keeps the repositories that are complete.
pub async fn clone_many(text: &str, name: &str, parent: &Path, stop: Arc<AtomicBool>, tell: impl Fn(Progress)) -> Result<Made> {
    let sources = parse(text)?;
    tell(Progress::default());
    let mut urls: Vec<String> = vec![];
    for source in &sources {
        match source {
            Source::Repo(url) => urls.push(url.clone()),
            Source::Org(org) => {
                let found = tokio::select! {
                    found = list(org) => found?,
                    _ = until(&stop) => bail!("Stopped"),
                };
                let safe = |n: &String| n.contains('/') && n.split('/').all(forgejo::valid);
                let before = urls.len();
                urls.extend(found.iter().filter(|n| safe(n)).map(|n| format!("{}{n}.git", org.prefix)));
                if urls.len() == before {
                    bail!("{} has no repositories that you can see on {}", org.path, org.host);
                }
            }
        }
    }
    let mut seen = HashSet::new();
    urls.retain(|u| seen.insert(u.trim_end_matches('/').trim_end_matches(".git").to_lowercase()));

    let name = if name.trim().is_empty() { default_name(&sources) } else { name.to_owned() };
    std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let folder = numbered_dest(parent, &name)?;
    std::fs::create_dir(&folder).with_context(|| format!("cannot create {}", folder.display()))?;

    let mut made = Made { folder: folder.clone(), cloned: 0, failed: vec![], stopped: false };
    let total = urls.len();
    tell(Progress { done: 0, total });
    let mut taken = HashSet::new();
    let mut waiting = urls.into_iter();
    let mut running = tokio::task::JoinSet::new();
    loop {
        while running.len() < AT_ONCE && !stop.load(Ordering::Relaxed) {
            let Some(url) = waiting.next() else { break };
            let Some(sub) = folder_for(&url, &mut taken) else {
                made.failed.push((url, "Cannot tell a folder name from that URL".into()));
                continue;
            };
            let (dest, stop) = (folder.join(&sub), stop.clone());
            running.spawn(async move {
                let done = tokio::select! {
                    done = clone_one(&url, &dest) => Some(done),
                    _ = until(&stop) => None,
                };
                if done.is_none() {
                    // Git was killed half-way; what it started may take a moment to leave.
                    for _ in 0..10 {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        if std::fs::remove_dir_all(&dest).is_ok() || !dest.exists() {
                            break;
                        }
                    }
                }
                (sub, done)
            });
        }
        let Some(one) = running.join_next().await else { break };
        match one? {
            (_, Some(Ok(()))) => made.cloned += 1,
            (sub, Some(Err(e))) => made.failed.push((sub, format!("{e:#}"))),
            (_, None) => {}
        }
        tell(Progress { done: made.cloned + made.failed.len(), total });
    }
    made.stopped = made.cloned + made.failed.len() < total;
    if made.cloned == 0 {
        // Only when it is empty.
        let _ = std::fs::remove_dir(&folder);
        match made.failed.first() {
            Some((sub, why)) if !made.stopped => bail!("Nothing could be cloned. {sub}: {why}"),
            _ => bail!("Stopped"),
        }
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn one(s: &str) -> Result<Source> {
        parse_one(s, &["git.example.com".into(), "example.org/git".into()])
    }

    fn org(s: &str) -> (Kind, String, String, String) {
        match one(s).unwrap() {
            Source::Org(o) => (o.kind, o.host, o.path, o.prefix),
            Source::Repo(r) => panic!("{s} was read as the repository {r}"),
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("polaris-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn links_to_organizations() {
        let is = |kind, host: &str, path: &str, prefix: &str| (kind, host.to_owned(), path.to_owned(), prefix.to_owned());
        let github = is(Kind::GitHub, "github.com", "polaris-gg", "https://github.com/");
        for s in ["https://github.com/polaris-gg", "https://github.com/polaris-gg/", "polaris-gg", "github.com/polaris-gg", "https://github.com/orgs/polaris-gg/repositories", "https://github.com/polaris-gg?tab=repositories"] {
            assert_eq!(org(s), github, "{s}");
        }
        assert_eq!(org("https://codeberg.org/forgejo"), is(Kind::Forgejo, "codeberg.org", "forgejo", "https://codeberg.org/"));
        assert_eq!(org("https://git.example.com/org/team/members"), is(Kind::Forgejo, "git.example.com", "team", "https://git.example.com/"));
        assert_eq!(org("https://example.org/git/team"), is(Kind::Forgejo, "example.org/git", "team", "https://example.org/git/"));
        assert_eq!(org("ssh://git@git.example.com:2222/team"), is(Kind::Forgejo, "git.example.com", "team", "ssh://git@git.example.com:2222/"));
        assert_eq!(org("git@github.com:polaris-gg"), is(Kind::GitHub, "github.com", "polaris-gg", "git@github.com:"));
        assert_eq!(org("https://gitlab.com/groups/a/b/-/shared"), is(Kind::GitLab, "gitlab.com", "a/b", "https://gitlab.com/"));
        assert_eq!(org("http://box:3000/team"), is(Kind::Unknown, "box:3000", "team", "http://box:3000/"));
    }

    #[test]
    fn single_repositories_and_what_is_neither() {
        let repo = |s: &str| assert_eq!(one(s).unwrap(), Source::Repo(s.to_owned()));
        for s in ["https://github.com/o/r", "git@host:o/r.git", "https://host/r.git", "https://gitlab.com/a/b/c", "file:///srv/r.git"] {
            repo(s);
        }
        assert_eq!(one("o/r").unwrap(), Source::Repo("https://github.com/o/r".into()));
        for s in ["--upload-pack=x", "https://github.com/", "https://dev.azure.com/org", "https://host/..", "https://host/a%2Fb"] {
            assert!(one(s).is_err(), "{s}");
        }
        let many = parse_with("o/r, polaris-gg\n\n https://codeberg.org/forgejo", &[]).unwrap();
        assert_eq!(many.len(), 3);
        assert_eq!(default_name(&many), "polaris-gg");
        assert_eq!(default_name(&many[..1]), UNNAMED);
        assert!(parse_with(" \n", &[]).is_err());
    }

    #[test]
    fn each_repository_has_a_folder_of_its_own() {
        let mut taken = HashSet::new();
        let mut f = |u: &str| folder_for(u, &mut taken);
        assert_eq!(f("https://h/a/Site.git").as_deref(), Some("Site"));
        assert_eq!(f("https://h/b/site.git").as_deref(), Some("b-site"));
        assert_eq!(f("https://k/b/site.git").as_deref(), Some("site-2"));
        assert_eq!(f("https://h/a/.github.git").as_deref(), Some(".github"));
        assert_eq!(f("https://h/a/..").as_deref(), None);
        assert_eq!(f("https://h/a/.git.git").as_deref(), None);
    }

    #[test]
    fn lists_are_read() {
        assert_eq!(names(Kind::GitLab, &serde_json::json!([{"path_with_namespace": "a/b/c"}])).unwrap(), ["a/b/c"]);
        assert_eq!(names(Kind::Bitbucket, &serde_json::json!({"values": [{"full_name": "a/b"}]})).unwrap(), ["a/b"]);
        assert!(names(Kind::GitHub, &serde_json::json!({"message": "no"})).is_none());
    }

    /// A server that is asked for an organization, says it is a user, and gives two pages.
    #[tokio::test]
    async fn a_server_of_your_own_is_asked_page_by_page() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let mut asked = [0u8; 2048];
                let n = stream.read(&mut asked).unwrap();
                let asked = String::from_utf8_lossy(&asked[..n]).into_owned();
                let (code, body) = match asked.split(' ').nth(1).unwrap_or_default() {
                    "/api/v1/users/team/repos?limit=50&page=1" => ("200 OK", r#"[{"full_name":"team/a"},{"full_name":"team/b"}]"#),
                    "/api/v1/users/team/repos?limit=50&page=2" => ("200 OK", r#"[{"full_name":"team/c"}]"#),
                    "/api/v1/users/team/repos?limit=50&page=3" => ("200 OK", "[]"),
                    _ => ("404 Not Found", "{}"),
                };
                let _ = write!(stream, "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let read = |name: &str| match parse_one(&format!("http://127.0.0.1:{port}/{name}"), &[]).unwrap() {
            Source::Org(o) => o,
            Source::Repo(r) => panic!("{r}"),
        };
        assert_eq!(list(&read("team")).await.unwrap(), ["team/a", "team/b", "team/c"]);
        assert!(list(&read("nobody")).await.unwrap_err().to_string().contains("not found"));
    }

    #[tokio::test]
    async fn repositories_land_side_by_side() {
        let dir = temp("many");
        for r in ["x/one", "y/one", "x/two"] {
            assert!(crate::platform::cmd("git").args(["init", "-q", "--bare"]).arg(dir.join(r)).status().unwrap().success());
        }
        let at = |r: &str| format!("file://{}/{r}", dir.display().to_string().replace('\\', "/"));
        let out = dir.join("projects");
        let steps = std::sync::Mutex::new(vec![]);
        // The same one twice counts once, and one that is not there does not stop the others.
        let text = [at("x/one"), at("y/one"), at("x/two"), at("x/two"), at("x/gone")].join("\n");
        let made = clone_many(&text, "all", &out, Arc::default(), |p| steps.lock().unwrap().push(p)).await.unwrap();
        assert_eq!((made.folder.clone(), made.cloned, made.stopped), (out.join("all-#1"), 3, false));
        assert_eq!(made.failed.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["gone"]);
        for sub in ["one", "y-one", "two"] {
            assert!(made.folder.join(sub).join(".git").exists(), "{sub}");
        }
        assert_eq!(steps.lock().unwrap().last(), Some(&Progress { done: 4, total: 4 }));

        // Nothing there, or stopped before the first: no folder is left.
        assert!(clone_many(&at("x/gone"), "none", &out, Arc::default(), |_| ()).await.is_err());
        assert!(clone_many(&at("x/one"), "none", &out, Arc::new(AtomicBool::new(true)), |_| ()).await.is_err());
        assert!(!out.join("none-#1").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn stopping_keeps_what_is_complete() {
        let dir = temp("many-stop");
        assert!(crate::platform::cmd("git").args(["init", "-q", "--bare"]).arg(dir.join("done")).status().unwrap().success());
        // A server that takes the call and never answers.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let text = format!("file://{}/done http://{}/o/slow.git", dir.display().to_string().replace('\\', "/"), silent.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let made = clone_many(&text, "part", &dir, stop.clone(), |p| {
            if p.done == 1 {
                stop.store(true, Ordering::Relaxed);
            }
        });
        let made = tokio::time::timeout(Duration::from_secs(20), made).await.expect("it stops").unwrap();
        assert_eq!((made.cloned, made.failed.len(), made.stopped), (1, 0, true));
        assert!(made.folder.join("done/.git").exists() && !made.folder.join("slow").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
