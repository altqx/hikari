use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, Global, Subscription, Task,
};
use hikari_document::{
    BackgroundLoadOptions, DocumentId, LineId, Selection, SubtitleDocument, parse_subtitle_file,
};
use hikari_seams::{RowMark, RowMarkKind};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, HotkeyWindow, I18nHandle, LocaleChanged, PickRequest, ProblemsHandle,
    QuickPickItem, SettingsChanged, SettingsHandle, WorkspaceHandle, pick_from,
};
use hikari_vcs::{
    FileVersion, GitEngine, LineField, RowChange, RowChangeKind, VCS_ROW_MARKS_SOURCE, VcsCommit,
    rows_since,
};
use serde_json::Value;

use super::changes::{NEXT_CHANGE, PREVIOUS_CHANGE};
use super::service::{Repository, SourceControl};
use super::text::{tr, tr_args, tr_name};

const COMPARE_WITH: &str = "source_control.compare_rows_with";
const ANY_WINDOW: WindowId = WindowId(0);
const LAST_COMMIT: &str = "HEAD";
const AFTER_AN_EDIT: Duration = Duration::from_millis(300);
const RECENT_COMMITS: usize = 30;

#[derive(Clone)]
pub struct RowMarksHandle(pub Entity<RowMarks>);

impl Global for RowMarksHandle {}

/// A file in one commit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Before {
    root: PathBuf,
    path: String,
    commit: String,
}

impl Before {
    fn read(&self, git: &GitEngine, options: &BackgroundLoadOptions) -> Option<SubtitleDocument> {
        let file = git.file_at(&self.root, &self.commit, &self.path).ok()?;
        let FileVersion::Text(text) = file else {
            return None;
        };
        let loaded = parse_subtitle_file(&text, self.path.as_ref(), options).ok()?;
        Some(SubtitleDocument::new(loaded.document))
    }

    fn holds_hundredths(&self) -> bool {
        let path = self.path.to_lowercase();
        path.ends_with(".ass") || path.ends_with(".ssa")
    }
}

/// Marks the rows of the active document that differ from its last commit, or from another
/// version the user picked for it.
pub struct RowMarks {
    source_control: Entity<SourceControl>,
    /// What documents compare with instead of the last commit: a full ref name or a commit.
    since: HashMap<DocumentId, String>,
    document: Option<DocumentId>,
    /// `None` inside when that commit doesn't have the file as text.
    before: Option<(Before, Option<SubtitleDocument>)>,
    /// What `work` is reading.
    reading: Option<Before>,
    changes: Vec<RowChange>,
    work: Task<()>,
    session: Option<Subscription>,
    _watches: Vec<Subscription>,
}

pub(super) fn setting_is_on(id: &str, cx: &App) -> bool {
    let settings = cx.try_global::<SettingsHandle>();
    settings.is_none_or(|settings| settings.0.read(cx).boolean(id, ANY_WINDOW))
}

/// A ref or commit as the user knows it.
pub(super) fn short_name(revision: &str) -> String {
    let kinds = ["refs/heads/", "refs/remotes/", "refs/tags/"];
    match kinds.iter().find_map(|kind| revision.strip_prefix(kind)) {
        Some(name) => name.to_owned(),
        None => revision.chars().take(7).collect(),
    }
}

fn commit_of(repo: &Repository, revision: &str) -> Option<String> {
    let snapshot = repo.snapshot.as_ref()?;
    if revision == LAST_COMMIT {
        return snapshot.status.branch.oid.clone();
    }
    if let Some(name) = revision.strip_prefix("refs/heads/") {
        let mut branches = snapshot.branches.iter();
        return branches
            .find(|branch| branch.name == name)
            .map(|branch| branch.commit.clone());
    }
    let named = |refs: &[hikari_vcs::VcsRef], name: &str| {
        let found = refs.iter().find(|it| it.name == name);
        found.map(|it| it.commit.clone())
    };
    if let Some(name) = revision.strip_prefix("refs/remotes/") {
        return named(&snapshot.remote_branches, name);
    }
    if let Some(name) = revision.strip_prefix("refs/tags/") {
        return named(&snapshot.tags, name);
    }
    let is_commit = revision.len() >= 40 && revision.bytes().all(|it| it.is_ascii_hexdigit());
    is_commit.then(|| revision.to_owned())
}

impl RowMarks {
    fn new(source_control: Entity<SourceControl>, cx: &mut Context<Self>) -> Self {
        let mut watches = vec![cx.observe(&source_control, |this, _, cx| this.follow(cx))];
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) {
            watches.push(cx.observe(&workspace, |this, _, cx| this.follow(cx)));
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|it| it.0.clone()) {
            watches.push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| this.publish(cx)));
        }
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|it| it.0.clone()) {
            watches.push(
                cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                    if event.full_reload || event.changed_ids.contains(&ids::SCM_ROW_MARKS) {
                        this.publish(cx);
                    }
                }),
            );
        }
        Self {
            source_control,
            since: HashMap::new(),
            document: None,
            before: None,
            reading: None,
            changes: Vec::new(),
            work: Task::ready(()),
            session: None,
            _watches: watches,
        }
    }

    /// What `document` compares with, when that isn't the last commit.
    pub fn since(&self, document: DocumentId) -> Option<&str> {
        self.since.get(&document).map(String::as_str)
    }

    pub fn set_since(
        &mut self,
        document: DocumentId,
        revision: Option<String>,
        cx: &mut Context<Self>,
    ) {
        match revision.filter(|revision| revision != LAST_COMMIT) {
            Some(revision) => self.since.insert(document, revision),
            None => self.since.remove(&document),
        };
        self.follow(cx);
    }

    fn revision(&self) -> &str {
        let since = self.document.and_then(|document| self.since(document));
        since.unwrap_or(LAST_COMMIT)
    }

    pub(super) fn source_control(&self) -> Entity<SourceControl> {
        self.source_control.clone()
    }

    /// Whether the active document's file is in an open repository.
    pub(super) fn is_in_repository(&self, cx: &App) -> bool {
        let source_control = self.source_control.read(cx);
        let file = self
            .document
            .and_then(|document| source_control.file_of(document));
        file.is_some()
    }

    pub(super) fn active_session(cx: &App) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let document = workspace.active_document()?;
        Some((document, workspace.session_entity(document)?))
    }

    /// The active document's file in the commit it compares with.
    fn wanted(&self, cx: &App) -> Option<Before> {
        let source_control = self.source_control.read(cx);
        let (repo, path) = source_control.file_of(self.document?)?;
        let revision = self.revision();
        let commit = commit_of(repo, revision)?;
        let was_at = repo.staged_from(&path).filter(|_| revision == LAST_COMMIT);
        Some(Before {
            root: repo.root.clone(),
            path: was_at.map_or(path, str::to_owned),
            commit,
        })
    }

    /// Follows the active document, its repository and what it compares with.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let active = Self::active_session(cx);
        let document = active.as_ref().map(|(document, _)| *document);
        if document != self.document {
            self.document = document;
            self.before = None;
            self.reading = None;
            self.show(Vec::new(), cx);
            self.session = active.map(|(_, session)| {
                cx.subscribe(&session, |this, _, event: &DocumentSessionChanged, cx| {
                    if event.diff.document {
                        this.compare(AFTER_AN_EDIT, cx);
                    }
                })
            });
            if let Some(workspace) = cx.try_global::<WorkspaceHandle>() {
                let open = workspace.0.read(cx).open_documents();
                self.since.retain(|document, _| open.contains(document));
            }
        }
        let wanted = self.wanted(cx);
        let known = self.before.as_ref().map(|(before, _)| before);
        if wanted.as_ref() != self.reading.as_ref().or(known) {
            self.compare(Duration::ZERO, cx);
        }
        self.name_since(cx);
    }

    fn compare(&mut self, wait: Duration, cx: &mut Context<Self>) {
        let session = Self::active_session(cx).map(|(_, session)| session);
        let (Some(wanted), Some(session)) = (self.wanted(cx), session) else {
            self.work = Task::ready(());
            self.before = None;
            self.reading = None;
            self.show(Vec::new(), cx);
            return;
        };
        let same = self.before.as_ref().filter(|(before, _)| *before == wanted);
        let known = same.map(|(_, document)| document.clone());
        self.reading = Some(wanted.clone());
        let source_control = self.source_control.read(cx);
        let git = source_control.engine_for(&wanted.root, cx);
        let options = source_control.app().load_options();
        self.work = cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let now = session.read_with(cx, |session, _| session.document().clone());
            let compared = cx.background_spawn(async move {
                let before = known.unwrap_or_else(|| wanted.read(&git, &options));
                let in_hundredths = wanted.holds_hundredths();
                let changes = before
                    .as_ref()
                    .map(|before| rows_since(before, &now, in_hundredths));
                ((wanted, before), changes.unwrap_or_default())
            });
            let (before, changes) = compared.await;
            let _ = this.update(cx, |this, cx| {
                this.before = Some(before);
                this.reading = None;
                this.show(changes, cx);
            });
        });
    }

    fn show(&mut self, changes: Vec<RowChange>, cx: &mut Context<Self>) {
        if self.changes != changes {
            self.changes = changes;
            self.publish(cx);
        }
    }

    fn publish(&self, cx: &mut Context<Self>) {
        let Some(problems) = cx.try_global::<ProblemsHandle>().map(|it| it.0.clone()) else {
            return;
        };
        let name = short_name(self.revision());
        let is_on = setting_is_on(ids::SCM_ROW_MARKS, cx);
        let changes = self.changes.iter().filter(|_| is_on);
        let marks = changes.map(|change| mark(change, &name, cx)).collect();
        problems.update(cx, |problems, cx| {
            problems.replace_row_marks(VCS_ROW_MARKS_SOURCE, marks, cx);
        });
    }

    fn name_since(&self, cx: &mut Context<Self>) {
        let since = self.document.and_then(|document| self.since(document));
        let name = since.map(|revision| short_name(revision).into());
        if let Some(problems) = cx.try_global::<ProblemsHandle>().map(|it| it.0.clone()) {
            problems.update(cx, |problems, cx| problems.set_row_marks_since(name, cx));
        }
    }

    /// Selects the next or previous changed row that the Grid shows, around the ends.
    fn go_to_change(&self, is_next: bool, cx: &mut Context<Self>) {
        let Some((_, session)) = Self::active_session(cx) else {
            return;
        };
        let shown = self.source_control.read(cx).app().shown_lines(cx);
        let found = {
            let session = session.read(cx);
            let active = session.selection().active;
            let document = session.document();
            let rows: HashMap<LineId, usize> = document
                .lines()
                .enumerate()
                .map(|(row, line)| (line.id, row))
                .collect();
            let is_shown = |line: &LineId| shown.as_ref().is_none_or(|shown| shown.contains(line));
            let changed = self.changes.iter().map(|change| change.line);
            let changed = changed.filter(is_shown);
            let changed: Vec<(usize, LineId)> = changed
                .filter_map(|line| Some((*rows.get(&line)?, line)))
                .collect();
            let at = active.and_then(|active| rows.get(&active)).copied();
            next_of(&changed, at, is_next)
        };
        if let Some(line) = found {
            session.update(cx, |session, cx| {
                if session.navigate_to(line, cx) {
                    session.set_selection(Selection::single(line), cx);
                }
            });
        }
    }

    /// Asks what the active document's rows compare with.
    fn pick(&self, cx: &mut Context<Self>) {
        let Some(document) = self.document else {
            return;
        };
        let source_control = self.source_control.read(cx);
        let Some((repo, _)) = source_control.file_of(document) else {
            return;
        };
        let root = repo.root.clone();
        let git = source_control.engine_for(&root, cx);
        let log = cx.background_spawn({
            let root = root.clone();
            async move { git.log(&root, None, RECENT_COMMITS).unwrap_or_default() }
        });
        cx.spawn(async move |this, cx| {
            let commits = log.await;
            let _ = this.update(cx, |this, cx| {
                let items = {
                    let source_control = this.source_control.read(cx);
                    source_control
                        .repository(&root)
                        .map(|repo| versions(repo, &commits, cx))
                };
                let Some(items) = items else {
                    return;
                };
                let request = PickRequest {
                    asker: "compare-rows-with",
                    title: tr(cx, "source-control-compare-rows-with").to_string(),
                    selected: Some(this.since(document).unwrap_or(LAST_COMMIT).to_owned()),
                    items,
                    ..PickRequest::default()
                };
                let this = cx.weak_entity();
                let chosen = move |picked: Option<String>, cx: &mut App| {
                    if let Some(revision) = picked {
                        let _ = this.update(cx, |this, cx| {
                            this.set_since(document, Some(revision), cx);
                        });
                    }
                };
                pick_from(request, chosen, cx);
            });
        })
        .detach();
    }
}

fn next_of(changed: &[(usize, LineId)], at: Option<usize>, is_next: bool) -> Option<LineId> {
    let found = if is_next {
        let later = changed.iter().find(|(row, _)| Some(*row) > at);
        later.or(changed.first())
    } else {
        let earlier = changed
            .iter()
            .rfind(|(row, _)| at.is_some_and(|at| *row < at));
        earlier.or(changed.last())
    };
    found.map(|(_, line)| *line)
}

fn versions(repo: &Repository, commits: &[VcsCommit], cx: &App) -> Vec<QuickPickItem> {
    let mut items = vec![QuickPickItem::new(
        LAST_COMMIT,
        tr(cx, "source-control-last-commit"),
    )];
    let Some(snapshot) = &repo.snapshot else {
        return items;
    };
    let mut group = |title: &str, icon: &str, rows: Vec<(String, String)>| {
        if rows.is_empty() {
            return;
        }
        items.push(QuickPickItem::separator(tr(cx, title)));
        items.extend(rows.into_iter().map(|(id, name)| QuickPickItem {
            icon: icon.to_owned(),
            ..QuickPickItem::new(id, name)
        }));
    };
    let named = |kind: &str, name: &str| (format!("{kind}{name}"), name.to_owned());
    let branches = snapshot.branches.iter();
    let branches = branches.map(|branch| named("refs/heads/", &branch.name));
    group("source-control-branches", "branch", branches.collect());
    let remote = snapshot.remote_branches.iter();
    let remote = remote.map(|branch| named("refs/remotes/", &branch.name));
    group("source-control-remote-branches", "branch", remote.collect());
    let tags = snapshot.tags.iter();
    let tags = tags.map(|tag| named("refs/tags/", &tag.name));
    group("source-control-tags", "checkpoint", tags.collect());
    let commits = commits.iter();
    let commits = commits.map(|it| {
        let name = format!("{} · {}", it.summary, short_name(&it.commit));
        (it.commit.clone(), name)
    });
    group("source-control-recent-commits", "commit", commits.collect());
    items
}

fn mark(change: &RowChange, since: &str, cx: &App) -> RowMark {
    let removed = |count: usize| {
        let values = [("count", count.into()), ("name", since.into())];
        tr_args(cx, "source-control-removed-since", values)
    };
    let (kind, note) = match &change.kind {
        RowChangeKind::Added => (
            RowMarkKind::Added,
            tr_name(cx, "source-control-added-since", since),
        ),
        RowChangeKind::Changed(fields) => {
            let names = fields.iter().map(|field| tr(cx, field_name(*field)));
            let mut names: Vec<String> = names.map(String::from).collect();
            names.dedup();
            let fields = names.join(", ");
            let values = [("name", since.into()), ("fields", fields.into())];
            let note = tr_args(cx, "source-control-changed-since", values);
            (RowMarkKind::Changed, note)
        }
        RowChangeKind::RemovedAbove(count) => (RowMarkKind::RemovedAbove, removed(*count)),
        RowChangeKind::RemovedBelow(count) => (RowMarkKind::RemovedBelow, removed(*count)),
    };
    RowMark {
        line: change.line,
        kind,
        note: note.to_string(),
        command_id: None,
    }
}

pub(super) fn field_name(field: LineField) -> &'static str {
    match field {
        LineField::Comment => "source-control-field-comment",
        LineField::Layer => "source-control-column-layer",
        LineField::Start => "source-control-column-start",
        LineField::End => "source-control-column-end",
        LineField::Style => "source-control-column-style",
        LineField::Actor => "source-control-column-actor",
        LineField::MarginL | LineField::MarginR | LineField::MarginV => {
            "source-control-column-margins"
        }
        LineField::Effect => "source-control-column-effect",
        LineField::Text => "source-control-column-text",
    }
}

type CanRun = fn(&RowMarks, &App) -> bool;

/// Marks changed rows in the Grid from now on, and registers the commands for them.
pub fn install_row_marks(source_control: &Entity<SourceControl>, cx: &mut App) {
    let marks = cx.new(|cx| RowMarks::new(source_control.clone(), cx));
    marks.update(cx, |marks, cx| marks.follow(cx));
    cx.set_global(RowMarksHandle(marks));
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        let commands: [(_, CanRun); 3] = [
            (COMPARE_WITH, |it, cx| it.wanted(cx).is_some()),
            (NEXT_CHANGE, |it, _| !it.changes.is_empty()),
            (PREVIOUS_CHANGE, |it, _| !it.changes.is_empty()),
        ];
        for (id, can_run) in commands {
            if registry.descriptor(id).is_none() {
                registry.register(CommandDescriptor::custom(id, HotkeyWindow::Global));
            }
            registry.register_handler(id, move |args, _, cx| {
                let with = args.get("with").and_then(Value::as_str).map(str::to_owned);
                let marks = cx.global::<RowMarksHandle>().0.clone();
                marks.update(cx, |it, cx| match (id, it.document, with) {
                    (COMPARE_WITH, Some(document), Some(with)) => {
                        it.set_since(document, Some(with), cx);
                    }
                    (COMPARE_WITH, _, _) => it.pick(cx),
                    _ => it.go_to_change(id == NEXT_CHANGE, cx),
                });
                Ok(Value::Null)
            });
            registry.set_availability(id, move |cx| {
                let marks = cx.try_global::<RowMarksHandle>();
                match marks.is_some_and(|marks| can_run(marks.0.read(cx), cx)) {
                    true => CommandAvailability::Enabled,
                    false => CommandAvailability::Disabled(None),
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_through_the_changes_wraps_around_both_ends() {
        let changed = [
            (2, LineId(20)),
            (5, LineId(50)),
            (5, LineId(50)),
            (9, LineId(90)),
        ];
        let to = |at, is_next| next_of(&changed, at, is_next).map(|line| line.0);
        assert_eq!(to(None, true), Some(20));
        assert_eq!(to(Some(5), true), Some(90));
        assert_eq!(to(Some(9), true), Some(20));
        assert_eq!(to(Some(5), false), Some(20));
        assert_eq!(to(Some(2), false), Some(90));
        assert_eq!(next_of(&[], Some(1), true), None);
    }
}
