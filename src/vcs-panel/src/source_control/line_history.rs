use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::{FutureExt as _, select_biased};
use gpui::{App, AppContext as _, AsyncApp, BorrowAppContext as _, Entity, SharedString, Task};
use hikari_document::LineId;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, HotkeyWindow, PickRequest,
    QuickPickItem, command_window, pick_from,
};
use hikari_vcs::{
    Compared, HistoryEnd, LineChange, LineHistory, LineHistoryEntry, VcsCommit, VcsFailure,
};
use serde_json::Value;

use super::changes::{ShownFile, show_changes_at};
use super::flow::show_failure;
use super::panel::age;
use super::row_marks::{RowMarks, RowMarksHandle, field_name, setting_is_on, short_name};
use super::service::SourceControl;
use super::text::{tr, tr_args, tr_name};
use crate::pull_requests::main_remote;

const LINE_HISTORY: &str = "source_control.line_history";
const MOST_CHANGES: usize = 50;
const LONGEST_LOOK: Duration = Duration::from_secs(5);

struct Asked {
    source_control: Entity<SourceControl>,
    root: PathBuf,
    history: Task<Result<LineHistory, VcsFailure>>,
}

fn ask(line: Option<LineId>, most_changes: usize, cx: &App) -> Option<Asked> {
    let source_control = cx
        .try_global::<RowMarksHandle>()?
        .0
        .read(cx)
        .source_control();
    let (document, session) = RowMarks::active_session(cx)?;
    let session = session.read(cx);
    let line = line.or(session.selection().active)?;
    let row = session.document().lines().position(|it| it.id == line)?;
    let shown = session.document().clone();
    let (repo, path) = source_control.read(cx).file_of(document)?;
    let root = repo.root.clone();
    let git = source_control.read(cx).engine_for(&root, cx);
    let history = cx.background_spawn({
        let root = root.clone();
        async move { git.line_history_of_document(&root, &path, &shown, row, most_changes) }
    });
    Some(Asked {
        source_control,
        root,
        history,
    })
}

fn who_and_when(commit: &VcsCommit, cx: &App) -> String {
    format!("{} · {}", commit.author, age(commit.time, cx))
}

/// Says who last changed `line` of the active document, for a tooltip.
pub fn last_change_of_line(line: LineId, cx: &mut App) -> Task<Option<SharedString>> {
    let is_on = setting_is_on(ids::SCM_LINE_HISTORY_HOVER, cx);
    let Some(asked) = is_on.then(|| ask(Some(line), 1, cx)).flatten() else {
        return Task::ready(None);
    };
    cx.spawn(async move |cx| {
        let history = asked.history.await.ok()?;
        cx.update(|cx| {
            if history.uncommitted {
                return Some(tr(cx, "source-control-not-committed-yet"));
            }
            let commit = &history.entries.first()?.commit;
            let (who, hash) = (who_and_when(commit, cx), short_name(&commit.commit));
            Some(format!("{who}\n{} · {hash}", commit.summary).into())
        })
    })
}

fn show_history(window: Option<WindowId>, cx: &mut App) {
    let Some(asked) = ask(None, MOST_CHANGES, cx) else {
        return;
    };
    cx.spawn(async move |cx| {
        let history = match asked.history.await {
            Ok(history) => history,
            Err(failure) => {
                cx.update(|cx| {
                    show_failure("source-control-line-history-failed", &failure, cx);
                });
                return;
            }
        };
        let verified = verified_commits(&asked.source_control, &asked.root, &history, cx).await;
        cx.update(|cx| {
            pick_version(
                history,
                verified,
                asked.source_control,
                asked.root,
                window,
                cx,
            );
        });
    })
    .detach();
}

async fn verified_commits(
    source_control: &Entity<SourceControl>,
    root: &Path,
    history: &LineHistory,
    cx: &mut AsyncApp,
) -> HashSet<String> {
    if history.entries.is_empty() {
        return HashSet::new();
    }
    let Some((git, hosts, remote_url)) = cx.update(|cx| {
        let source = source_control.read(cx);
        let hosts = source.hosts()?;
        let snapshot = source.repository(root)?.snapshot.as_ref()?;
        let remote = main_remote(snapshot)?;
        Some((source.engine_for(root, cx), hosts, remote.fetch_url.clone()))
    }) else {
        return HashSet::new();
    };
    if hosts.find(&remote_url).and_then(|(_, site)| site).is_none() {
        return HashSet::new();
    }
    let commits: Vec<String> = history
        .entries
        .iter()
        .map(|entry| entry.commit.commit.clone())
        .collect();
    let root = root.to_path_buf();
    let looking = cx.background_spawn(async move {
        let signed = git.signed_commits(&root, &commits).unwrap_or_default();
        if signed.is_empty() {
            return HashSet::new();
        }
        hosts.verified_commits(&remote_url, &signed)
    });
    let mut looking = looking.fuse();
    let mut too_long = cx.background_executor().timer(LONGEST_LOOK).fuse();
    select_biased! {
        found = looking => found,
        () = too_long => HashSet::new(),
    }
}

fn pick_version(
    history: LineHistory,
    verified: HashSet<String>,
    source_control: Entity<SourceControl>,
    root: PathBuf,
    window: Option<WindowId>,
    cx: &mut App,
) {
    let badge = tr(cx, "source-control-pr-verified");
    let entries = history.entries.iter().enumerate();
    let mut items: Vec<QuickPickItem> = entries
        .map(|(index, entry)| QuickPickItem {
            icon: "git-commit".to_owned(),
            description: who_and_when(&entry.commit, cx),
            detail: what_changed(entry, cx),
            trailing: if verified.contains(&entry.commit.commit) {
                badge.to_string()
            } else {
                String::new()
            },
            ..QuickPickItem::new(index.to_string(), entry.commit.summary.clone())
        })
        .collect();
    if history.uncommitted {
        let title = tr(cx, "source-control-not-committed-yet");
        items.insert(0, QuickPickItem::separator(title));
    }
    let end = match history.end {
        HistoryEnd::FileCreated => None,
        HistoryEnd::NotFoundBefore if history.entries.is_empty() => None,
        HistoryEnd::NotFoundBefore => Some("source-control-line-not-found-before"),
        HistoryEnd::MoreBefore => Some("source-control-line-more-before"),
        HistoryEnd::ShallowClone => Some("source-control-line-shallow-clone"),
    };
    items.extend(end.map(|end| QuickPickItem::separator(tr(cx, end))));
    let request = PickRequest {
        asker: "line-history",
        title: tr(cx, "source-control-line-history").to_string(),
        items,
        ..PickRequest::default()
    };
    let chosen = move |picked: Option<String>, cx: &mut App| {
        let entry = picked.and_then(|id| history.entries.get(id.parse::<usize>().ok()?));
        let (Some(entry), Some(window)) = (entry, window) else {
            return;
        };
        let file = ShownFile {
            root,
            path: entry.path.clone(),
            old_path: entry.path_before.clone(),
            compared: Compared::Commit(entry.commit.commit.clone()),
            is_stashed: false,
        };
        show_changes_at(&source_control, file, Some(entry.line), window, cx);
    };
    pick_from(request, chosen, cx);
}

fn what_changed(entry: &LineHistoryEntry, cx: &App) -> String {
    if let Some(path) = entry.converted_from() {
        return tr_name(cx, "source-control-line-converted-from", path).to_string();
    }
    let mut fields: Vec<String> = match &entry.change {
        LineChange::Added => return tr(cx, "source-control-line-added").to_string(),
        LineChange::Ass(fields) => {
            let names = fields.iter().map(|field| tr(cx, field_name(*field)));
            names.map(String::from).collect()
        }
        LineChange::Hss(fields) => {
            let names = fields.iter().map(|field| match field.name.as_str() {
                ">" => tr(cx, "source-control-column-text").to_string(),
                name => name.to_owned(),
            });
            names.collect()
        }
    };
    fields.dedup();
    let before = entry.before.as_ref().map(|line| line.text.as_str());
    if before.is_some_and(|before| before != entry.after.text) {
        let values = [
            ("fields", fields.join(", ").into()),
            ("old", before.unwrap_or_default().into()),
            ("new", entry.after.text.as_str().into()),
        ];
        return tr_args(cx, "source-control-line-changed-text", values).to_string();
    }
    fields.join(", ")
}

pub fn install_line_history(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        if registry.descriptor(LINE_HISTORY).is_none() {
            let command = CommandDescriptor::custom(LINE_HISTORY, HotkeyWindow::Grid);
            registry.register(command);
        }
        registry.register_handler(LINE_HISTORY, |_, window, cx| {
            show_history(command_window(window.as_deref(), cx), cx);
            Ok(Value::Null)
        });
        registry.set_availability(LINE_HISTORY, |cx| {
            let marks = cx.try_global::<RowMarksHandle>();
            match marks.is_some_and(|marks| marks.0.read(cx).is_in_repository(cx)) {
                true => CommandAvailability::Enabled,
                false => CommandAvailability::Disabled(None),
            }
        });
    });
}
