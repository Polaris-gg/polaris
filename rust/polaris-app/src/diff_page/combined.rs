//! How the combined review looks: what changed in several threads, one below the other under their
//! titles, and at the right the threads to pick from. What is in it is `diff_tab/combined.rs`'s
//! business.

use super::*;
use crate::changes::stats;
use crate::diff_tab::combined::{Also, Feature, section};
use iced::widget::column;

/// The menu with the projects.
pub const PROJECTS_W: f32 = 224.0;
/// The list of the threads, and how much room is left beside it at least.
const SIDE_W: f32 = 280.0;
const BESIDE: f32 = 380.0;
/// So many notes stand under a title at the most.
const NOTES: usize = 3;

impl App {
    /// The features there are. A thread may have been deleted since its folder was read.
    fn features(&self) -> impl Iterator<Item = &Feature> {
        self.combined.features.iter().filter(|f| f.thread.as_deref().is_none_or(|id| self.thread(id).is_some()))
    }

    fn in_review(&self) -> impl Iterator<Item = &Feature> {
        self.features().filter(|f| self.combined.has(f))
    }

    /// At the right of the title bar: whose changes, how many, and how they are shown.
    pub(crate) fn combined_controls<'a>(&'a self, t: Tokens) -> El<'a> {
        let on = |msg: CombinedMsg| Msg::Combined(msg);
        let files = self.in_review().any(|f| !f.list.open.is_empty());
        let any = self.in_review().any(|f| f.list.open.contains(&true));
        let totals = self.in_review().filter_map(|f| f.list.shown.as_ref()).fold((0, 0), |(a, r), shown| (a + shown.added, r + shown.removed));
        // The threads come one after the other as the page opens: it turns until all of them are here.
        let reading = self.combined.asked || !self.combined.read;
        let looks = self.look_buttons(t, files.then_some(totals), Some((reading, on(CombinedMsg::Refresh))), files.then(|| (any, on(CombinedMsg::All))));
        let (now, projects) = (self.combined.project.as_ref(), &self.combined.projects);
        let several = projects.len() > 1 || now.is_some_and(|id| !projects.is_empty() && !projects.contains(id));
        let picker = several.then(|| {
            let name = now.and_then(|id| self.project(id)).map_or("All projects", |p| p.name.as_str());
            let button = ui::btn(ellipsize(name, 24)).small().trail("chevron-down").on(Msg::OpenPopup(PopupKind::Combined)).el(t);
            crate::anim::probe(button, |r| Msg::PillAt(PopupKind::Combined, r))
        });
        row![].push(picker).push(looks).spacing(8).align_y(Alignment::Center).into()
    }

    /// The projects that have something to review.
    pub(crate) fn combined_projects<'a>(&'a self, t: Tokens) -> El<'a> {
        let now = self.combined.project.as_ref();
        let pick = |label: &'a str, id: Option<&String>| ui::item(label).selected(now == id).on(Msg::Combined(CombinedMsg::Open(id.cloned()))).el(t);
        let known = self.combined.projects.iter().filter_map(|id| Some(pick(&self.project(id)?.name, Some(id))));
        let list = Column::with_children(std::iter::once(pick("All projects", None)).chain(known));
        ui::menu(t, PROJECTS_W, [container(smooth_fit(t, list, key_of(&"combined-projects"))).max_height(t.s(360.0)).into()])
    }

    pub(crate) fn combined_page<'a>(&'a self, t: Tokens) -> El<'a> {
        let settled = self.combined.settled;
        if self.features().next().is_none() {
            if !self.combined.read {
                return middle(t, if self.combined.slow() { "Loading changes…".into() } else { String::new() }, fade(t.muted_foreground, 0.8), None, false);
            }
            let note = if settled { "None of the threads changed a file in a git repository." } else { "None of the active threads changed a file in a git repository." };
            let more = (!settled).then(|| ui::btn("Look at settled threads too").small().on(Msg::Combined(CombinedMsg::Settled)).el(t));
            return container(ui::empty(t, "git-compare", "Nothing to review", note, more)).center_y(Length::Fill).into();
        }
        let mut list = Column::new().width(Length::Fill);
        let mut show = None;
        let wanted = self.combined.sight.as_ref();
        for (i, feature) in self.in_review().enumerate() {
            let (body, sight) = self.feature_body(t, feature);
            if let Some((n, _, head)) = wanted.filter(|(_, key, _)| *key == feature.key) {
                // The boxes of the list are in turn a heading and what is under it.
                show = if *head {
                    Some(Show { n: *n, at: 2 * i, within: None, to: To::Top, at_once: false })
                } else {
                    sight.map(|(_, at, to, at_once)| Show { n: *n, at: 2 * i + 1, within: Some(at), to, at_once })
                };
            }
            list = list.push(self.feature_head(t, feature, i == 0)).push(body);
        }
        let list: El<'a> = if self.in_review().next().is_none() {
            middle(t, "Pick a thread at the right to see what changed in it.".into(), fade(t.muted_foreground, 0.8), None, false)
        } else {
            crate::anim::smooth_scroll_show(list, key_of(&("combined", &self.combined.project)), thumb(t), show, false)
        };
        let room = self.window.width - if self.sidebar_hidden() { 0.0 } else { SIDEBAR_WIDTH + 1.0 };
        if room < t.s(SIDE_W) + BESIDE {
            return list;
        }
        let line = container(space().width(1)).height(Length::Fill).style(move |_| surface(fade(t.border, 0.6), Color::TRANSPARENT, 0.0));
        row![container(list).width(Length::Fill), line, container(self.feature_list(t)).width(t.s(SIDE_W))].height(Length::Fill).into()
    }

    /// The files of a feature with their lines.
    fn feature_body<'a>(&'a self, t: Tokens, feature: &'a Feature) -> (El<'a>, Option<Sight>) {
        let Some(shown) = &feature.list.shown else { return (space().into(), None) };
        match &shown.answer.files {
            Ok(files) if files.is_empty() => (space().into(), None),
            Ok(_) => {
                let field = feature.agent.clone().map(|thread| Field { thread, section: section().0 });
                let (view, sight) = self.file_list(t, &Of::Feature(feature.key.clone()), &feature.list, shown, field);
                (view.into(), sight)
            }
            Err(Why::Failed(why)) => (container(text(why.as_str()).size(t.s(12.0)).line_height(1.5).color(t.error_text).wrapping(Wrapping::WordOrGlyph)).padding(Padding { top: 0.0, right: 16.0, bottom: 16.0, left: 16.0 }).into(), None),
            // Only a turn asks for a record.
            Err(Why::NoRecord) => (space().into(), None),
        }
    }

    /// What stands over a feature's files: its thread, where they are, and what others changed of them.
    fn feature_head<'a>(&'a self, t: Tokens, feature: &'a Feature, first: bool) -> El<'a> {
        let on = |msg: fn(String) -> CombinedMsg| Msg::Combined(msg(feature.key.clone()));
        let thread = feature.thread.as_deref().and_then(|id| self.thread(id));
        let mut line = row![].spacing(8).align_y(Alignment::Center);
        if let Some(agent) = feature.agent.as_deref().and_then(|id| self.thread(id)) {
            line = line.push(icons::provider_logo(crate::pages::logo_id(agent.provider), t.s(16.0), t));
        }
        line = line.push(fit(self.feature_name(feature), t.s(15.0)).font(uifont::semibold()).color(t.foreground));
        if let Some((word, ink)) = thread.and_then(|th| self.told(th)).map(|status| crate::dashboard::in_words(t, status)) {
            line = line.push(text(word).size(t.s(12.0)).color(ink).wrapping(Wrapping::None));
        }
        let mut right = row![].spacing(6).align_y(Alignment::Center);
        if thread.is_some() {
            let n = self.feature_remarks(feature);
            if n > 0 {
                let label = if n == 1 { "Send comment".into() } else { format!("Send {n} comments") };
                right = right.push(ui::btn(label).small().primary().on(on(CombinedMsg::Send)).el(t));
            }
            right = right.push(ui::btn("Open thread").small().on(on(CombinedMsg::Thread)).el(t));
        }
        let mut words = column![row![container(line).width(Length::Fill).clip(true), right].spacing(12).align_y(Alignment::Center), self.feature_place(t, feature)].spacing(4);
        for also in feature.also.iter().take(NOTES) {
            if let Some(note) = self.also_note(t, also) {
                words = words.push(note);
            }
        }
        let bottom = if feature.list.open.is_empty() { 16.0 } else { 10.0 };
        let head = container(words).padding(Padding { top: 14.0, right: 16.0, bottom, left: 16.0 }).width(Length::Fill);
        if first { head.into() } else { column![ui::line(t), head].into() }
    }

    fn feature_name(&self, feature: &Feature) -> String {
        match feature.thread.as_deref().and_then(|id| self.thread(id)) {
            None => "Other changes".into(),
            Some(thread) if thread.title.is_empty() => "Untitled".into(),
            Some(thread) => thread.title.clone(),
        }
    }

    /// Its project, what is compared, and how much of it there is.
    fn feature_place<'a>(&'a self, t: Tokens, feature: &'a Feature) -> El<'a> {
        let quiet_ink = t.muted_foreground;
        let mut said = vec![];
        if self.combined.project.is_none() || self.combined.projects.len() > 1 {
            said.extend(self.project(&feature.project).map(|p| p.name.clone()));
        }
        let mut line = row![].spacing(8).align_y(Alignment::Center);
        if let Some(shown) = &feature.list.shown {
            let answer = &shown.answer;
            said.push(match (&answer.branches.head, &answer.base) {
                (Some(head), Some(base)) => format!("{head} → {}", review::short(base)),
                (Some(head), None) => head.clone(),
                (None, Some(base)) => format!("HEAD → {}", review::short(base)),
                (None, None) => "Uncommitted".into(),
            });
            if feature.thread.is_none() {
                said.push("not made by one of these threads".into());
            }
            let n = shown.files().len();
            if n > 0 {
                said.push(format!("{} {}", count(n), if n == 1 { "file" } else { "files" }));
                line = line.push(stats(t, shown.added, shown.removed));
            }
        }
        row![fit(said.join(" · "), t.s(12.0)).color(quiet_ink), line].spacing(8).align_y(Alignment::Center).into()
    }

    /// That another feature changed some of its files as well: a click goes there.
    fn also_note<'a>(&'a self, t: Tokens, also: &'a Also) -> Option<El<'a>> {
        let other = ellipsize(&self.feature_name(self.features().find(|f| f.key == also.with)?), 60);
        let are = |files: &[String]| if files.len() == 1 { "is" } else { "are" };
        let mut said = vec![];
        if !also.both.is_empty() {
            said.push(format!("{} {} changed in “{other}” too", in_a_sentence(&also.both), are(&also.both)));
        }
        if !also.later.is_empty() {
            let (names, which) = (in_a_sentence(&also.later), if also.later.len() == 1 { "it" } else { "them" });
            said.push(format!("{names} {} listed under “{other}”, which changed {which} later", are(&also.later)));
        }
        let line = row![icon("git-compare", t.s(14.0), t.warning_text), fit(said.join("; "), t.s(12.0)).color(t.muted_foreground)].spacing(6).align_y(Alignment::Center);
        Some(quiet(container(line).padding([2, 0]), Msg::Combined(CombinedMsg::Go(also.with.clone())), Color::TRANSPARENT, 6.0).into())
    }

    /// The threads with their files, each with a box that puts it into the review.
    fn feature_list<'a>(&'a self, t: Tokens) -> El<'a> {
        let (all, there) = (self.features().count(), self.in_review().count());
        let of = if there == all { all.to_string() } else { format!("{there} of {all}") };
        let head = row![text("Threads").size(t.s(12.0)).font(uifont::medium()).color(t.foreground), space::horizontal(), text(of).size(t.s(12.0)).color(t.muted_foreground)].align_y(Alignment::Center);
        let head = container(head).center_y(t.s(36.0)).padding(Padding { left: 16.0, right: 16.0, ..Padding::ZERO });
        let mut list = Column::new().spacing(2).width(Length::Fill);
        let mut project = None;
        let several = self.combined.project.is_none() && self.combined.projects.len() > 1;
        for feature in self.features() {
            if several && project != Some(&feature.project) {
                let name = self.project(&feature.project).map_or("Project", |p| p.name.as_str());
                let top = if project.is_some() { 8.0 } else { 0.0 };
                list = list.push(container(fit(name, t.s(11.0)).color(t.muted_foreground)).padding(Padding { top, right: 6.0, bottom: 2.0, left: 6.0 }));
                project = Some(&feature.project);
            }
            let on = self.combined.has(feature);
            let msg = |msg: fn(String) -> CombinedMsg| Msg::Combined(msg(feature.key.clone()));
            let tick = quiet(container(ui::tick(t, Some(on))).center(t.s(28.0)), msg(CombinedMsg::Tick), Color::TRANSPARENT, 6.0);
            let name = fit(self.feature_name(feature), t.s(13.0)).color(if on { t.foreground } else { t.muted_foreground }).width(Length::Fill);
            let mut line = row![name].spacing(8).align_y(Alignment::Center);
            // Something was said about its lines and waits to be sent, from its heading.
            let n = self.feature_remarks(feature);
            if n > 0 {
                let said = row![icon("message-circle", t.s(12.0), t.primary_text), text(count(n)).size(t.s(12.0)).color(t.primary_text)].spacing(3).align_y(Alignment::Center);
                line = line.push(said);
            }
            if let Some(shown) = feature.list.shown.as_ref().filter(|shown| !shown.files().is_empty()) {
                line = line.push(stats(t, shown.added, shown.removed));
            }
            let name = quiet(container(line).center_y(t.s(28.0)).padding([0, 6]).width(Length::Fill), msg(CombinedMsg::Go), fade(t.foreground, 0.07), 6.0);
            list = list.push(row![tick, container(name).width(Length::Fill)].align_y(Alignment::Center));
            if let Some(shown) = feature.list.shown.as_ref().filter(|_| on) {
                list = list.push(file_rows(t, &Of::Feature(feature.key.clone()), &feature.list, shown, t.s(22.0)));
            }
        }
        let settled = row![container(ui::tick(t, Some(self.combined.settled))).center(t.s(28.0)), text("Settled threads too").size(t.s(12.0)).color(t.muted_foreground)].align_y(Alignment::Center);
        let settled = quiet(container(settled).width(Length::Fill), Msg::Combined(CombinedMsg::Settled), fade(t.foreground, 0.07), 6.0);
        let body = container(list).padding(Padding { top: 0.0, right: 8.0, bottom: 8.0, left: 8.0 });
        column![
            head,
            crate::panel::scrolled(t, body, key_of(&("combined-threads", &self.combined.project)), false),
            ui::line(t),
            container(settled).padding(8),
        ]
        .into()
    }
}

/// Some files, the first of them by their names.
fn in_a_sentence(paths: &[String]) -> String {
    let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    match paths {
        [] => String::new(),
        [one] => name(one),
        [one, two] => format!("{} and {}", name(one), name(two)),
        [one, rest @ ..] => format!("{} and {} more", name(one), rest.len()),
    }
}
