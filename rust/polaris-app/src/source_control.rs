//! Settings → Source Control: the page, and the look at what the remote has new that happens by
//! itself.

use crate::app::{App, Flag, Msg, Page};
use crate::settings_view::{card, copy_button, setting_row, small_button, sw};
use crate::theme::Tokens;
use crate::ui;
use crate::uifont::{self, text};
use crate::view::{El, ghost_pick};
use iced::widget::{Column, column, container, text_editor};
use iced::{Length, Task};
use polaris_core::pulls::Method;
use polaris_core::source_control::{self as rules, SourceControl, Tool, Tools};
use polaris_core::writing::Style;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// A remote that did not answer, or wants a sign-in, is left alone for a while.
const REFUSED: Duration = Duration::from_secs(900);

#[derive(Clone, Debug)]
pub enum SourceMsg {
    Look,
    Looked(Tools),
    Set(SourceControl),
    Words(text_editor::Action),
    /// The remote of a project's folder was asked: whether it had something new.
    Fetched(String, PathBuf, Result<bool, String>),
}

#[derive(Default)]
pub struct Source {
    tools: Option<Tools>,
    looking: bool,
    /// The user's own words for the writing style, in their field.
    words: text_editor::Content,
    /// When a folder's remote was asked last, and whether it answered.
    asked: HashMap<PathBuf, (Instant, bool)>,
    asking: bool,
}

/// How often the remote is asked.
#[derive(Clone, Copy, PartialEq)]
struct Every(u32);

impl std::fmt::Display for Every {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("Never"),
            60 => f.write_str("Every minute"),
            s if s % 60 == 0 => write!(f, "Every {} minutes", s / 60),
            s => write!(f, "Every {s} seconds"),
        }
    }
}

/// A choice with the word for it.
#[derive(Clone, Copy, PartialEq)]
struct Named<T>(T, &'static str);

impl<T> std::fmt::Display for Named<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.1)
    }
}

const STYLES: [Named<Style>; 3] = [Named(Style::Repository, "Repository conventions"), Named(Style::Conventional, "Conventional Commits"), Named(Style::Custom, "Custom instructions")];
const MERGES: [Named<Option<Method>>; 4] = [Named(None, "Automatic"), Named(Some(Method::Merge), "Merge commit"), Named(Some(Method::Squash), "Squash"), Named(Some(Method::Rebase), "Rebase")];

impl App {
    pub(crate) fn source_update(&mut self, msg: SourceMsg) -> Task<Msg> {
        match msg {
            SourceMsg::Look if !self.source.looking => {
                self.source.looking = true;
                self.source.words = text_editor::Content::with_text(&self.settings().source_control.writing.words);
                return Task::perform(rules::look(), |tools| Msg::Source(SourceMsg::Looked(tools)));
            }
            SourceMsg::Look => {}
            SourceMsg::Looked(tools) => (self.source.tools, self.source.looking) = (Some(tools), false),
            SourceMsg::Set(set) => {
                self.store.state.settings.source_control = set;
                self.persist();
            }
            SourceMsg::Words(action) => {
                let edits = action.is_edit();
                self.source.words.perform(action);
                if edits {
                    self.store.state.settings.source_control.writing.words = self.source.words.text();
                    self.save_soon = true;
                }
            }
            SourceMsg::Fetched(project, dir, new) => {
                self.source.asking = false;
                self.source.asked.insert(dir, (Instant::now(), new.is_ok()));
                if new == Ok(true) && let Some(p) = self.project(&project) {
                    return self.panel_load(p);
                }
            }
        }
        Task::none()
    }

    /// Every few seconds: what the open thread's branch has new on the remote shows on the card
    /// without anybody having asked ("Pull").
    pub(crate) fn fetch_beat(&mut self) -> Task<Msg> {
        let every = Duration::from_secs(self.settings().source_control.fetch.into());
        if every.is_zero() || self.source.asking || !self.focused || self.page != Page::Chat {
            return Task::none();
        }
        let Some(p) = self.active_project_id().and_then(|id| self.project(&id)).filter(|p| p.remote.is_none() && !p.isolated) else { return Task::none() };
        let dir = self.checkout_path(p).clone();
        let rest = |(at, well): &(Instant, bool)| at.elapsed() < if *well { every } else { every.max(REFUSED) };
        if self.source.asked.get(&dir).is_some_and(rest) || self.shipping(&dir) || self.standing(p).is_none_or(|s| s.remote.is_none()) {
            return Task::none();
        }
        let id = p.id.clone();
        self.source.asking = true;
        let look = { let dir = dir.clone(); async move { polaris_core::ship::fetch(&dir).await.map_err(|e| format!("{e:#}")) } };
        Task::perform(look, move |new| Msg::Source(SourceMsg::Fetched(id.clone(), dir.clone(), new)))
    }

    pub(crate) fn source_page<'a>(&'a self, t: Tokens) -> Column<'a, Msg> {
        let now = &self.settings().source_control;
        fn set<'a, T: 'a>(now: &SourceControl, change: impl Fn(&mut SourceControl, T) + 'a) -> impl Fn(T) -> Msg + 'a {
            let now = now.clone();
            move |to| {
                let mut all = now.clone();
                change(&mut all, to);
                Msg::Source(SourceMsg::Set(all))
            }
        }
        let quiet = |words: String| -> El<'a> { text(words).size(t.s(12.0)).color(t.muted_foreground).into() };

        let none = Tools::default();
        let (tools, known) = (self.source.tools.as_ref().unwrap_or(&none), self.source.tools.is_some());
        let version = |tool: &Tool| tool.version.clone().map_or(if known { "Not installed" } else { "Looking…" }.to_owned(), |v| format!("Version {v}"));
        let server = |name: &str, tool: &Tool, needs: &str, sign_in: &'static str| -> El<'a> {
            let (words, control): (String, El<'a>) = match &tool.version {
                None if known => (format!("Not installed. Polaris uses it for pull requests on {needs}."), quiet(String::new())),
                None => ("Looking…".into(), quiet(String::new())),
                Some(v) if tool.accounts.is_empty() => (format!("Version {v}. Nobody is signed in: run {sign_in} in a terminal, then look again."), copy_button(t, "Copy command", sign_in.into(), self.copied.as_deref())),
                Some(v) => (format!("Version {v}"), quiet(format!("Signed in as {}", tool.accounts.join(", ")))),
            };
            setting_row(t, name, &words, control)
        };
        let again = small_button(t, if self.source.looking { "Looking…" } else { "Look again" }, Msg::Source(SourceMsg::Look), false);

        let mut times = vec![0, 30, 60, 300, 900];
        if !times.contains(&now.fetch) {
            times.push(now.fetch);
            times.sort_unstable();
        }
        let style = STYLES.into_iter().find(|s| s.0 == now.writing.style);
        let about = match now.writing.style {
            Style::Repository => "Like the repository's latest commits, and by its AGENTS.md and CLAUDE.md.",
            Style::Conventional => "Commit messages begin with a type: feat, fix, docs and so on.",
            Style::Custom => "By your own instructions, in every project.",
        };
        let mut writing = vec![setting_row(t, "Writing style", about, ghost_pick(t, STYLES.to_vec(), style, set(now, |all, s: Named<Style>| all.writing.style = s.0)).into())];
        if now.writing.style == Style::Custom {
            writing.push(container(self.words_field(t)).padding([12, 16]).width(Length::Fill).into());
        }
        writing.push(setting_row(t, "Follow pull request templates", "Descriptions keep to the repository's template, if it has one.", sw(t, now.writing.templates, set(now, |all, on| all.writing.templates = on))));

        let prefix = crate::fields::input("none", &now.prefix, set(now, |all, typed: String| all.prefix = typed), |i| i.font(uifont::code_font()).size(t.s(13.0)).padding([6, 10]).width(t.s(180.0)).style(move |_, s| ui::field_style(t, s)));
        let named = [rules::prefix_of(&now.prefix), "fix-the-login".to_owned()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        let merge = MERGES.into_iter().find(|m| m.0 == now.merge);
        column![
            ui::group(t, "Version control", Some(again), ui::rows(t, vec![
                setting_row(t, "Git", &version(&tools.git), quiet(String::new())),
                server("GitHub CLI", &tools.gh, "GitHub", "gh auth login"),
                server("Forgejo CLI", &tools.fj, "Forgejo and Gitea servers", "fj auth login"),
            ])),
            card(t, Some("Branches"), vec![
                setting_row(t, "Look for new commits", "Asks the remote of the thread on screen what is new, so that Pull shows by itself.", ghost_pick(t, times.into_iter().map(Every).collect::<Vec<_>>(), Some(Every(now.fetch)), set(now, |all, every: Every| all.fetch = every.0)).into()),
                setting_row(t, "Branch prefix", &format!("New worktrees get a branch such as {named}."), prefix),
                setting_row(t, "Merge pull requests with", "Where the repository allows more than one way. Automatic takes a merge commit first, then squash.", ghost_pick(t, MERGES.to_vec(), merge, set(now, |all, m: Named<Option<Method>>| all.merge = m.0)).into()),
                setting_row(t, "Project panel", "Shows branch and uncommitted changes (from the local git CLI) at the top right of a thread.", sw(t, self.settings().show_right_panel, |_| Msg::Toggle(Flag::RightPanel))),
            ]),
            card(t, Some("Text written by agents"), writing),
        ]
    }

    fn words_field<'a>(&'a self, t: Tokens) -> El<'a> {
        let act = |a| Msg::Source(SourceMsg::Words(a));
        let words = &self.source.words;
        let field = text_editor(words).font(uifont::current()).size(t.s(13.0)).placeholder("Keep titles concise. Use short bullet points in descriptions.").min_height(t.s(72.0)).padding([t.s(8.0), t.s(10.0)]).on_action(act).style(move |_, s| ui::editor_style(t, s));
        crate::fields::editor(field, "writing-words", words, act)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::model::ProviderKind;
    use std::path::Path;

    #[test]
    fn what_the_remote_has_new_shows_by_itself() {
        crate::alone::run_with_git("source_control::tests::in_the_app");
    }

    #[ignore = "what_the_remote_has_new_shows_by_itself runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let git = |at: &Path, args: &[&str]| assert!(polaris_core::platform::cmd("git").arg("-C").arg(at).args(["-c", "user.name=T", "-c", "user.email=t@example.com"]).args(args).status().unwrap().success(), "{args:?}");
        // Somebody else's copy, from which there is always something new.
        let other = dir.join("other");
        let news = |words: &str| {
            git(&other, &["commit", "-q", "--allow-empty", "-m", words]);
            git(&other, &["push", "-q", "origin", "HEAD:main"]);
        };
        git(&dir, &["init", "-q", "--bare", "-b", "main", "server.git"]);
        git(&dir, &["clone", "-q", "server.git", "other"]);
        news("first");
        git(&dir, &["clone", "-q", "server.git", "harbor"]);

        let (mut app, _) = App::new();
        app.window = iced::Size::new(1200.0, 800.0);
        let project = app.store.add_project(&dir.join("harbor")).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        app.page = Page::Chat;
        drop(app.update(Msg::SelectThread(id.clone())));
        let task = app.panel_load(app.project(&project).unwrap());
        crate::alone::see_through(&mut app, task).await;
        let behind = async |app: &mut App| {
            let task = app.fetch_beat();
            crate::alone::see_through(app, task).await;
            app.standing(app.project(&project).unwrap()).unwrap().behind
        };
        news("second");
        app.focused = false;
        assert_eq!(behind(&mut app).await, 0, "nobody is there");
        app.focused = true;
        assert_eq!(behind(&mut app).await, 1);
        news("third");
        assert_eq!(behind(&mut app).await, 1, "it was asked just now");
        app.source.asked.clear();
        let set = |change: fn(&mut SourceControl)| {
            let mut all = SourceControl::default();
            change(&mut all);
            Msg::Source(SourceMsg::Set(all))
        };
        drop(app.update(set(|all| all.fetch = 0)));
        assert_eq!(behind(&mut app).await, 1, "it is turned off");
        drop(app.update(set(|all| all.prefix = "Ann Lee".into())));
        assert_eq!(behind(&mut app).await, 2);
        // One that does not answer is known as such.
        std::fs::rename(dir.join("server.git"), dir.join("away.git")).unwrap();
        app.source.asked.clear();
        assert_eq!(behind(&mut app).await, 2);
        assert!(app.source.asked.len() == 1 && app.source.asked.values().all(|(_, well)| !well) && !app.source.asking);

        let task = app.update(Msg::CreateWorktree(id.clone()));
        crate::alone::see_through(&mut app, task).await;
        let made = app.thread(&id).unwrap().worktree.clone().unwrap().branch;
        assert!(made.starts_with("Ann-Lee/"), "{made}");
    }
}
