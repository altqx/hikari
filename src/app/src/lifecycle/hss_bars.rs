//! The bar over a `.hss` that can't be edited or misses an included file, and the ways out of it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_document::{Command, DocumentId, SaveTarget, SubtitleDocument, atomic_write};
use hikari_hss::{HssDiagnostic, HssSeverity, IncludeError, IncludeSpec, ReadOnlyReason};
use hikari_hss_session::{
    ChangedIncludes, FsIncludeResolver, HSS_EXTENSION, HssBinding, IncludeProblem, IncludeSource,
    move_together,
};
use hikari_settings::WindowId;
use hikari_shell::{
    BarCommand, CommandAvailability, CommandError, CommandRegistry, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, InlineBarAction, InlineBarSeverity,
    InlineBarSpec, LogNoticeRequest, LogSeverity, OpenFileRequest, PushButtonKind, SaveAnswer,
    ToastHandle, ToastLevel, WorkspaceHandle, inline_bar_order, post_notice,
    register_inline_bar_source,
};
use hikari_subtitle::LineId;
use hikari_tools_ui::{OpenFoundFile, SHOW_PROBLEMS_COMMAND_ID, file_text};
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use super::dialog_window::{tr, tr_args, tr_count};
use super::hss_finished;
use super::hss_lua_bar::lua_bar;
use super::hss_video;
use super::saving::pick_save_path;
use crate::background_save::is_writing;
use crate::document_commands::{document_to_save, window_of};

const CHECK_FOR_UPDATES: &str = "GLOBAL_CHECK_FOR_UPDATES";
const SAVE_COPY: &str = "app.hss.save_copy";
const FIND_INCLUDE: &str = "app.hss.find_include";
const OPEN_INCLUDE: &str = "app.hss.open_include";
const REMOVE_INCLUDE: &str = "app.hss.remove_include";
const MOVE_TOGETHER: &str = "app.hss.move_together";
const CLOSE_INCLUDE: &str = "app.hss.close_include_bar";

/// The included files whose bar the user closed, by the path in the file.
#[derive(Default)]
struct ClosedIncludeBars(HashMap<DocumentId, HashSet<String>>);

impl Global for ClosedIncludeBars {}

/// Open documents whose included files are being read in the background; `true` asks for one more read after.
#[derive(Default)]
struct IncludeChecks(HashMap<DocumentId, bool>);

impl Global for IncludeChecks {}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn binding(id: DocumentId, cx: &App) -> Option<&HssBinding> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    HssBinding::of(workspace.session(id, cx)?.document())
}

fn title_of(id: DocumentId, cx: &App) -> String {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    match workspace.destination(id) {
        Some(file) => name_of(file),
        None => super::saving::tab_title(id, cx),
    }
}

/// Whether `id` is a `.hss` that no save can write again.
pub(super) fn is_read_only_hss(id: DocumentId, cx: &App) -> bool {
    binding(id, cx).is_some_and(|hss| !hss.read_only().is_empty())
}

fn errors(hss: &HssBinding) -> Vec<&HssDiagnostic> {
    let all = hss.diagnostics().iter();
    all.filter(|it| it.severity == HssSeverity::Error).collect()
}

fn read_only_bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let hss = binding(id, cx)?;
    let reasons = hss.read_only();
    if reasons.is_empty() {
        return None;
    }
    let is_newer = |reason: &ReadOnlyReason| {
        matches!(
            reason,
            ReadOnlyReason::HigherVersion(_) | ReadOnlyReason::HigherEngine(_)
        )
    };
    let unknown = reasons.iter().find_map(|reason| match reason {
        ReadOnlyReason::UnknownRequiredFeature(name)
        | ReadOnlyReason::UnsupportedTextFormat(name) => Some(name.clone()),
        _ => None,
    });
    let file = ("file", title_of(id, cx));
    let (severity, text, label, command) = if reasons.iter().any(is_newer) {
        let text = tr_args(cx, "hss-bar-newer", &[file]);
        let label = "main-window-check-for-updates-7322f65c";
        (InlineBarSeverity::Warning, text, label, CHECK_FOR_UPDATES)
    } else if let Some(name) = unknown {
        let text = tr_args(cx, "hss-bar-feature", &[file, ("name", name)]);
        let label = "main-window-check-for-updates-7322f65c";
        (InlineBarSeverity::Warning, text, label, CHECK_FOR_UPDATES)
    } else {
        let count = i64::try_from(errors(hss).len().max(1)).unwrap_or(i64::MAX);
        let text = tr_count(cx, "hss-bar-errors", count, &[file]);
        let label = "hss-bar-show-problems";
        (
            InlineBarSeverity::Error,
            text,
            label,
            SHOW_PROBLEMS_COMMAND_ID,
        )
    };
    let can_run = |command| {
        let commands = cx.global::<CommandRegistry>();
        commands.availability(command, cx) == CommandAvailability::Enabled
    };
    let button = |label, command| InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind: PushButtonKind::Normal,
        enabled: can_run(command),
        command: BarCommand::new(command),
    };
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity,
        icon_role: None,
        text: text.to_string(),
        progress: None,
        actions: vec![
            button(label, command),
            button("hss-bar-save-copy", SAVE_COPY),
        ],
        close: None,
    })
}

/// The first included file that couldn't be used and whose bar the user didn't close.
fn include_problem(id: DocumentId, cx: &App) -> Option<&IncludeProblem> {
    let closed = cx.try_global::<ClosedIncludeBars>();
    let closed = closed.and_then(|closed| closed.0.get(&id));
    let mut problems = binding(id, cx)?.include_problems().iter();
    problems.find(|problem| closed.is_none_or(|closed| !closed.contains(&problem.path)))
}

fn include_bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let problem = include_problem(id, cx)?;
    let text = match &problem.error {
        IncludeError::NotFound(file) if *file == problem.path => {
            tr_args(cx, "hss-bar-no-include", &[("file", file.clone())])
        }
        error => {
            let why = file_text(error, cx).to_string();
            let args = [("file", problem.path.clone()), ("why", why)];
            tr_args(cx, "hss-bar-include-unused", &args)
        }
    };
    let command = |command| BarCommand::with_args(command, json!({ "include": problem.path }));
    let button = |label, action| InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: command(action),
    };
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity: InlineBarSeverity::Warning,
        icon_role: None,
        text: text.to_string(),
        progress: None,
        actions: vec![
            button("hss-bar-find-file", FIND_INCLUDE),
            button("hss-bar-remove-include", REMOVE_INCLUDE),
        ],
        close: Some(command(CLOSE_INCLUDE)),
    })
}

fn bars(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let shown = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_in(window));
    let bar = shown.and_then(|id| {
        read_only_bar(id, cx)
            .or_else(|| include_bar(id, cx))
            .or_else(|| hss_finished::bar(id, cx))
            .or_else(|| lua_bar(id, cx))
            .or_else(|| hss_video::bar(id, cx))
    });
    bar.into_iter().collect()
}

/// `file` as an `include:` in a `.hss` in `folder` names it. `None` when no relative path leads there.
fn include_path(folder: &Path, file: &Path) -> Option<String> {
    let (folder, file) = (fs::canonicalize(folder).ok()?, fs::canonicalize(file).ok()?);
    let shared = folder.components().zip(file.components());
    let shared = shared.take_while(|(a, b)| a == b).count();
    if shared == 0 {
        return None;
    }
    let up = folder.components().skip(shared).map(|_| "..".to_owned());
    let down = file.components().skip(shared);
    let down = down.map(|part| part.as_os_str().to_string_lossy().into_owned());
    Some(up.chain(down).collect::<Vec<_>>().join("/"))
}

fn find_include(id: DocumentId, include: String, cx: &mut App) {
    let backend = cx.try_global::<FileDialogService>();
    let Some(backend) = backend.map(|dialogs| Arc::clone(dialogs.backend())) else {
        return;
    };
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let folder = workspace.destination(id).and_then(Path::parent);
    let folder = folder.map(Path::to_path_buf).unwrap_or_default();
    let request = OpenFileRequest {
        role: FileDialogRole::Subtitles,
        prompt_ftl: "hss-bar-find-file".into(),
        filters: vec![FileFilter::new(
            "documents-hikarisub-source-hss",
            [HSS_EXTENSION],
        )],
        multiple: false,
        initial_dir: None,
    };
    let title = tr(cx, "hss-bar-find-file");
    let chosen = move |outcome, cx: &mut App| {
        if let FileDialogOutcome::Selected(files) = outcome
            && let Some(file) = files.into_iter().next()
        {
            change_include(id, include, Some(file), cx);
        }
    };
    backend.open_files(request, folder, title, cx, Box::new(chosen));
}

/// Makes the entry `include` of `id` name `file`, or takes it out, in one undo step.
fn change_include(id: DocumentId, include: String, file: Option<PathBuf>, cx: &mut App) {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let (Some(hss), Some(session)) = (
        workspace.destination(id).map(Path::to_path_buf),
        workspace.session_entity(id),
    ) else {
        return;
    };
    let document = session.read(cx).document().clone();
    let revision = session.read(cx).session().revision();
    let step = match file {
        Some(_) => "hss-step-find-include",
        None => "hss-step-remove-include",
    };
    let step = tr(cx, step).to_string();
    let read = cx.background_executor().spawn(async move {
        let folder = hss.parent().unwrap_or(Path::new(""));
        let path = match &file {
            Some(file) => Some(include_path(folder, file).ok_or(NotChanged::Outside)?),
            None => None,
        };
        let resolver = FsIncludeResolver::new(&hss, nearest_project_root(&hss).as_deref());
        let source = IncludeSource {
            root_path: &name_of(&hss),
            resolver: &resolver,
            unsaved: false,
            folder: Some(folder),
        };
        let change = |includes: &mut Vec<IncludeSpec>| {
            let at = includes.iter().position(|it| it.path == include);
            match (at, &path) {
                (Some(at), Some(path)) => includes[at].path.clone_from(path),
                (Some(at), None) => drop(includes.remove(at)),
                (None, _) => {}
            }
        };
        let changed = ChangedIncludes::read(&document, change, &source).ok_or(NotChanged::Stale)?;
        let failed = |it: &&IncludeProblem| Some(&it.path) == path.as_ref();
        match changed.problems().iter().find(failed).map(|it| &it.error) {
            None => Ok(changed),
            Some(IncludeError::OutsideProject(_)) => Err(NotChanged::Outside),
            Some(error) => Err(NotChanged::Unusable(error.clone())),
        }
    });
    cx.spawn(async move |cx| {
        let read = read.await;
        cx.update(|cx| {
            let applied = read.and_then(|changed| {
                let apply = move |document: &mut SubtitleDocument| changed.apply(document);
                let command =
                    Command::new(step.as_bytes(), revision, BTreeSet::new(), false, apply);
                let ran = session.update(cx, |session, cx| session.run(command, cx));
                ran.map_err(|_| NotChanged::Stale)
            });
            if let Err(why) = applied {
                tell_not_changed(id, &why, cx);
            }
        });
    })
    .detach();
}

/// Reads the included files of `id` in the background and updates the open tab when their contents or problems differ.
pub(crate) fn check_changed_includes(id: DocumentId, cx: &mut App) {
    let Some((hss, document, expected)) = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
        let ws = ws.0.read(cx);
        let file = ws.destination(id)?.to_path_buf();
        let document = ws.session(id, cx)?.document().clone();
        let binding = HssBinding::of(&document)?;
        if binding.hss().is_read_only() || binding.hss().header.includes.is_empty() {
            return None;
        }
        let includes = binding.hss().header.includes.clone();
        Some((file, document, includes))
    }) else {
        return;
    };
    let checks = cx.default_global::<IncludeChecks>();
    if let Some(again) = checks.0.get_mut(&id) {
        *again = true;
        return;
    }
    checks.0.insert(id, false);
    let hss_path = hss.clone();
    let read = cx.background_executor().spawn(async move {
        let folder = hss_path.parent().unwrap_or(Path::new(""));
        let resolver =
            FsIncludeResolver::new(&hss_path, nearest_project_root(&hss_path).as_deref());
        let source = IncludeSource {
            root_path: &name_of(&hss_path),
            resolver: &resolver,
            unsaved: false,
            folder: Some(folder),
        };
        ChangedIncludes::read(&document, |_| {}, &source)
            .filter(|changed| changed.differs(&document))
    });
    cx.spawn(async move |cx| {
        let changed = read.await;
        cx.update(|cx| {
            let again = cx
                .default_global::<IncludeChecks>()
                .0
                .remove(&id)
                .unwrap_or(false);
            if let Some(changed) = changed {
                apply_refreshed_includes(id, &hss, &expected, changed, cx);
            }
            if again {
                check_changed_includes(id, cx);
            }
        });
    })
    .detach();
}

/// Refreshes any other open `.hss` tab whose included files may have been written by saving `saved`.
pub(crate) fn refresh_includes_after_save(saved: DocumentId, cx: &mut App) {
    let Some(open) = cx
        .try_global::<WorkspaceHandle>()
        .map(|ws| ws.0.read(cx).open_documents().to_vec())
    else {
        return;
    };
    for id in open {
        if id != saved {
            check_changed_includes(id, cx);
        }
    }
}

fn apply_refreshed_includes(
    id: DocumentId,
    file: &Path,
    expected: &[IncludeSpec],
    changed: ChangedIncludes,
    cx: &mut App,
) {
    let Some(session) = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
        let ws = ws.0.read(cx);
        (ws.destination(id) == Some(file))
            .then(|| ws.session_entity(id))
            .flatten()
    }) else {
        return;
    };
    let applied = session.update(cx, |session, cx| {
        let matches = HssBinding::of(session.document()).is_some_and(|binding| {
            binding.hss().header.includes == expected && changed.differs(session.document())
        });
        if !matches {
            return false;
        }
        session.update_session(cx, |session| {
            session.amend_documents(|doc| {
                let same = HssBinding::of(doc).is_some_and(|binding| {
                    binding.hss().header.includes == expected && changed.differs(doc)
                });
                same && changed.clone().apply(doc)
            })
        })
    });
    if !applied {
        return;
    }
    if cx.has_global::<ClosedIncludeBars>() {
        let problems: HashSet<String> = binding(id, cx)
            .map(|hss| {
                hss.include_problems()
                    .iter()
                    .map(|problem| problem.path.clone())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(closed) = cx.global_mut::<ClosedIncludeBars>().0.get_mut(&id) {
            closed.retain(|path| problems.contains(path));
        }
    }
    crate::banners::changed(cx);
}

enum NotChanged {
    Stale,
    Outside,
    Unusable(IncludeError),
}

fn tell_not_changed(id: DocumentId, why: &NotChanged, cx: &mut App) {
    let why = match why {
        NotChanged::Stale => tr(cx, "hss-include-stale"),
        NotChanged::Outside => tr(cx, "hss-include-must-be-inside"),
        NotChanged::Unusable(error) => file_text(error, cx),
    };
    let text = tr_args(cx, "hss-include-not-changed", &[("why", why.to_string())]);
    let mut notice = LogNoticeRequest::new(LogSeverity::Error, title_of(id, cx), text);
    notice.window = window_of(id, cx);
    post_notice(cx, notice);
}

/// Writes the file as it was read to a place the user chooses. The tab stays as it is.
pub(super) fn save_copy(id: DocumentId, done: SaveAnswer, cx: &mut App) {
    let picked = move |copy: Option<PathBuf>, cx: &mut App| match copy {
        Some(copy) => write_copy(id, copy, done, cx),
        None => done(false, cx),
    };
    pick_save_path(id, Box::new(picked), cx);
}

fn write_copy(id: DocumentId, copy: PathBuf, done: SaveAnswer, cx: &mut App) {
    let Some(bytes) = binding(id, cx).map(|hss| hss.hss().source.clone()) else {
        done(false, cx);
        return;
    };
    let is_being_written = is_writing(&copy, cx);
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let open = workspace.open_documents().iter();
    let open: Vec<PathBuf> = open
        .filter_map(|id| workspace.destination(*id).map(Path::to_path_buf))
        .collect();
    let target = copy.clone();
    let written = cx.background_executor().spawn(async move {
        let place = SaveTarget::of(&target);
        if is_being_written || open.iter().any(|file| SaveTarget::of(file) == place) {
            return Err("hss-copy-over-open");
        }
        atomic_write(&target, &bytes, None)
            .map(|_| ())
            .map_err(|_| "hss-copy-not-written")
    });
    cx.spawn(async move |cx| {
        let written = written.await;
        cx.update(|cx| {
            match written {
                Ok(()) => tell_copied(id, &copy, cx),
                Err(why) => {
                    let text = tr(cx, why);
                    let mut notice =
                        LogNoticeRequest::new(LogSeverity::Error, name_of(&copy), text);
                    notice.window = window_of(id, cx);
                    post_notice(cx, notice);
                }
            }
            done(written.is_ok(), cx);
        });
    })
    .detach();
}

fn tell_copied(id: DocumentId, copy: &Path, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = tr_args(cx, "hss-copy-saved", &[("file", name_of(copy))]);
    let text = tr_args(cx, "hss-copy-stays-open", &[("file", title_of(id, cx))]);
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Success, title, text, Vec::new(), cx);
    });
}

fn include_in(args: &Value) -> Result<String, CommandError> {
    let include = args.get("include").and_then(Value::as_str);
    include
        .map(str::to_owned)
        .ok_or_else(|| CommandError::InvalidArgs("include".into()))
}

fn move_group_together(id: DocumentId, args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let header = args.get("line").and_then(Value::as_u64);
    let header = header.ok_or_else(|| CommandError::InvalidArgs("line".into()))?;
    let step = tr(cx, "hss-move-together").to_string();
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    if let Some(session) = workspace.session_entity(id) {
        session.update(cx, |session, cx| {
            let _ =
                session.update_session(cx, |session| move_together(session, &step, LineId(header)));
        });
    }
    Ok(Value::Null)
}

fn open_include(id: DocumentId, args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let path = {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let Some(folder) = workspace.destination(id).and_then(Path::parent) else {
            return Ok(Value::Null);
        };
        let Some(session) = workspace.session(id, cx) else {
            return Ok(Value::Null);
        };
        let line = args
            .get("line")
            .and_then(Value::as_u64)
            .map(LineId)
            .or_else(|| session.selection().active);
        let Some(file) =
            line.and_then(|line| HssBinding::of(session.document())?.included_file(line))
        else {
            return Ok(Value::Null);
        };
        file.split('/')
            .fold(folder.to_path_buf(), |path, part| path.join(part))
    };
    let window = window_of(id, cx).unwrap_or(WindowId(0));
    if let Some(open) = cx.try_global::<OpenFoundFile>().map(|open| open.0) {
        open(path, window, Box::new(|_, _| {}), cx);
    }
    Ok(Value::Null)
}

pub(super) fn register(cx: &mut App) {
    hss_video::register(cx);
    super::hss_lua_bar::register(cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(SAVE_COPY, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            save_copy(id, Box::new(|_, _| {}), cx);
            Ok(json!({ "picker": true }))
        });
        reg.register_handler(FIND_INCLUDE, |args, window, cx| {
            find_include(
                document_to_save(window.as_deref(), cx)?,
                include_in(args)?,
                cx,
            );
            Ok(json!({ "picker": true }))
        });
        reg.register_handler(OPEN_INCLUDE, |args, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            open_include(id, args, cx)
        });
        reg.register_handler(REMOVE_INCLUDE, |args, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            change_include(id, include_in(args)?, None, cx);
            Ok(Value::Null)
        });
        reg.register_handler(MOVE_TOGETHER, |args, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            move_group_together(id, args, cx)
        });
        reg.register_handler(CLOSE_INCLUDE, |args, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            let include = include_in(args)?;
            let closed = cx.default_global::<ClosedIncludeBars>();
            closed.0.entry(id).or_default().insert(include);
            crate::banners::changed(cx);
            Ok(Value::Null)
        });
    });
    hss_finished::register(cx);
    register_inline_bar_source(inline_bar_order::HSS_FILE, bars, cx);
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_document::CommandRefusal;

    use super::*;
    use crate::background_open::tests::{load_in_background, wait_for_files};
    use crate::background_save::tests::Desk;

    const GOOD: &str =
        "HikariSub Source 1\n\n@aaaaaaaa 0:01.000 0:02.000\nstyle: Default\n> Mine\n";

    fn edit(id: DocumentId, desk: &Desk, cx: &mut App) -> Result<(), CommandRefusal> {
        let session = desk.workspace.read(cx).session_entity(id).unwrap();
        session.update(cx, |session, cx| {
            session.update_session(cx, |session| session.set_read_only(false));
            let revision = session.session().revision();
            let clear = |doc: &mut SubtitleDocument| {
                doc.remove_lines_if(|_| true);
                true
            };
            session.run(
                Command::new("Edit", revision, BTreeSet::new(), true, clear),
                cx,
            )
        })
    }

    fn shown(id: DocumentId, cx: &App) -> Option<(String, Vec<String>)> {
        let bar = read_only_bar(id, cx)?;
        let commands = bar.actions.into_iter().map(|action| action.command.id);
        Some((bar.text, commands.collect()))
    }

    #[gpui::test]
    fn a_hss_that_cannot_be_written_again_refuses_edits_until_it_is_mended(
        cx: &mut TestAppContext,
    ) {
        let conflict = GOOD.replace(
            "> Mine\n",
            "<<<<<<< ours\n> Mine\n=======\n> Theirs\n>>>>>>> theirs\n",
        );
        let (desk, id, other) = cx.update(|cx| {
            let desk = Desk::new("read-only-hss", cx);
            load_in_background(1, cx);
            let open = |name: &str, text: &str, cx: &mut App| {
                let file = desk.folder.join(name);
                fs::write(&file, text).unwrap();
                let args = json!({ "file": file });
                CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
                desk.workspace.read(cx).active_document().unwrap()
            };
            let newer = open("newer.hss", &GOOD.replace("Source 1", "Source 99"), cx);
            let (text, commands) = shown(newer, cx).unwrap();
            assert!(text.contains("newer HikariSub"), "{text}");
            assert_eq!(commands, [CHECK_FOR_UPDATES, SAVE_COPY]);

            let other = open("other.hss", GOOD, cx);
            assert_eq!(shown(other, cx), None);
            let id = open("ep04.hss", &conflict, cx);
            let (text, commands) = shown(id, cx).unwrap();
            assert!(text.contains("ep04.hss has"), "{text}");
            assert_eq!(commands, [SHOW_PROBLEMS_COMMAND_ID, SAVE_COPY]);
            assert_eq!(edit(id, &desk, cx), Err(CommandRefusal::ReadOnly));
            assert!(!desk.is_dirty(id, cx));

            for (name, saves) in [
                ("copy.hss", true),
                ("other.hss", false),
                ("ep04.hss", false),
            ] {
                let saved = move |saved, _: &mut App| assert_eq!(saved, saves, "{name}");
                write_copy(id, desk.folder.join(name), Box::new(saved), cx);
            }
            (desk, id, other)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(desk.text("copy.hss"), conflict);
            assert_eq!(desk.text("other.hss"), GOOD);
            assert_eq!(edit(other, &desk, cx), Ok(()));

            fs::write(desk.folder.join("ep04.hss"), GOOD).unwrap();
            crate::file_bars::check_external_change(cx);
        });
        wait_for_files(cx);
        cx.update(|cx| {
            assert_eq!(shown(id, cx), None);
            assert_eq!(edit(id, &desk, cx), Ok(()));
        });
    }

    #[gpui::test]
    fn a_missing_included_file_can_be_found_or_taken_out(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("include-bar", cx);
            fs::create_dir(desk.folder.join("songs")).unwrap();
            let op = "HikariSub Source 1\n\n[style Song]\nfont: 40 Arial\n\n@bbbbbbbb 0:01.000 0:02.000\nstyle: Song\n> La\n";
            fs::write(desk.folder.join("songs/op.hss"), op).unwrap();
            let file = desk.folder.join("ep04.hss");
            fs::write(&file, GOOD.replace("\n\n@", "\ninclude: op.hss\ninclude: ed.hss\n\n@")).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            desk.type_text(id, "Yours", cx);
            assert!(include_bar(id, cx).unwrap().text.contains("op.hss"));
            let found = desk.folder.join("songs/op.hss");
            change_include(id, "op.hss".into(), Some(found), cx);
            (desk, id)
        });
        let texts = |cx: &App| -> Vec<String> {
            let workspace = desk.workspace.read(cx);
            let lines = workspace.session(id, cx).unwrap().document().lines();
            lines
                .map(|line| String::from_utf8_lossy(&line.text).into_owned())
                .collect()
        };
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(texts(cx), ["La", "Yours"]);
            assert!(include_bar(id, cx).unwrap().text.contains("ed.hss"));
            change_include(id, "ed.hss".into(), None, cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(include_bar(id, cx), None);
            let _ = desk.start.send(());
            desk.save(id, "saved", None, cx);
            crate::background_save::drain(cx);
            assert_eq!(desk.answers.take(), [("saved", true)]);
            let saved = desk.text("ep04.hss");
            assert!(saved.contains("include: songs/op.hss\n"), "{saved}");
            assert!(
                saved.contains("> Yours") && !saved.contains("ed.hss"),
                "{saved}"
            );
            assert!(!saved.contains("> La"), "{saved}");

            let session = desk.workspace.read(cx).session_entity(id).unwrap();
            session.update(cx, |session, cx| {
                session.update_session(cx, |session| session.undo());
                session.update_session(cx, |session| session.undo());
            });
            assert_eq!(texts(cx), ["Yours"]);
        });
    }

    #[gpui::test]
    fn open_include_opens_the_file_of_an_included_line(cx: &mut TestAppContext) {
        let (desk, included, target) = cx.update(|cx| {
            let desk = Desk::new("open-include", cx);
            load_in_background(1, cx);
            fs::create_dir(desk.folder.join("songs")).unwrap();
            let target = desk.folder.join("songs").join("op.hss");
            let op = "HikariSub Source 1\n\n@bbbbbbbb 0:01.000 0:02.000\nstyle: Default\n> La\n";
            fs::write(&target, op).unwrap();
            let file = desk.folder.join("ep04.hss");
            fs::write(&file, GOOD.replace("\n\n@", "\ninclude: songs/op.hss\n\n@")).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            let lines: Vec<LineId> = desk
                .workspace
                .read(cx)
                .session(id, cx)
                .unwrap()
                .document()
                .lines()
                .map(|line| line.id)
                .collect();
            assert_eq!(lines.len(), 2);
            CommandRegistry::dispatch_global(
                OPEN_INCLUDE,
                &json!({ "line": lines[1].0 }),
                None,
                cx,
            )
            .unwrap();
            (desk, lines[0], target)
        });
        wait_for_files(cx);
        cx.update(|cx| {
            assert_eq!(desk.workspace.read(cx).open_documents().len(), 1);
            CommandRegistry::dispatch_global(
                OPEN_INCLUDE,
                &json!({ "line": included.0 }),
                None,
                cx,
            )
            .unwrap();
        });
        wait_for_files(cx);
        cx.update(|cx| {
            let ws = desk.workspace.read(cx);
            assert_eq!(ws.open_documents().len(), 2);
            let active = ws.active_document().unwrap();
            assert_eq!(ws.destination(active), Some(target.as_path()));
        });
    }

    #[gpui::test]
    fn an_open_hss_refreshes_when_an_included_file_changes_in_another_tab_or_outside(
        cx: &mut TestAppContext,
    ) {
        use hikari_subtitle::{Line, Record, SectionKind, SharedLine};

        let op_v1 = "HikariSub Source 1\n\n[style Song]\nfont: 40 Arial\n\n@bbbbbbbb 0:01.000 0:02.000\nstyle: Song\n> La\n";
        let (desk, op_id, inc_id) = cx.update(|cx| {
            let desk = Desk::new("changed-include", cx);
            let _ = desk.start.send(());
            let op = desk.folder.join("op.hss");
            let inc = desk.folder.join("inc.hss");
            fs::write(&op, op_v1).unwrap();
            fs::write(&inc, GOOD.replace("\n\n@", "\ninclude: op.hss\n\n@")).unwrap();
            let open = |file: &Path, cx: &mut App| {
                let args = json!({ "file": file });
                CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
                desk.workspace.read(cx).active_document().unwrap()
            };
            let op_id = open(&op, cx);
            let inc_id = open(&inc, cx);
            desk.type_text(op_id, "From tab", cx);
            desk.save(op_id, "save-op", None, cx);
            crate::background_save::drain(cx);
            (desk, op_id, inc_id)
        });
        let texts = |cx: &App| -> Vec<String> {
            let ws = desk.workspace.read(cx);
            ws.session(inc_id, cx)
                .unwrap()
                .document()
                .lines()
                .map(|line| String::from_utf8_lossy(&line.text).into_owned())
                .collect()
        };
        let song_size = |cx: &App| -> String {
            let ws = desk.workspace.read(cx);
            let doc = ws.session(inc_id, cx).unwrap().document();
            doc.parts()
                .sections
                .iter()
                .filter(|s| matches!(s.kind, SectionKind::Styles | SectionKind::SsaStyles))
                .flat_map(|s| s.records.iter())
                .find_map(|r| match r {
                    Record::Style(s) if s.name == b"Song" => {
                        Some(String::from_utf8_lossy(&s.fields[2]).into_owned())
                    }
                    _ => None,
                })
                .unwrap()
        };
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(texts(cx), ["From tab", "Mine"]);
            assert!(!desk.is_dirty(inc_id, cx));
            assert!(!desk.is_dirty(op_id, cx));

            let session = desk.workspace.read(cx).session_entity(inc_id).unwrap();
            session.update(cx, |session, cx| {
                let revision = session.session().revision();
                let edit = |doc: &mut SubtitleDocument| {
                    let mut line = Line::clone(doc.lines().last().unwrap());
                    line.text = b"Mine edited".to_vec();
                    doc.replace_line(SharedLine::new(line))
                };
                let cmd = Command::new("Edit", revision, BTreeSet::new(), true, edit);
                session.run(cmd, cx).unwrap();
            });
            fs::write(
                desk.folder.join("op.hss"),
                op_v1
                    .replace("font: 40", "font: 60")
                    .replace("> La", "> Outside"),
            )
            .unwrap();
            crate::file_bars::check_external_change(cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(texts(cx), ["Outside", "Mine edited"]);
            assert_eq!(song_size(cx), "60");
            assert!(desk.is_dirty(inc_id, cx));

            let session = desk.workspace.read(cx).session_entity(inc_id).unwrap();
            session.update(cx, |session, cx| {
                session.update_session(cx, |session| session.undo());
            });
            assert_eq!(texts(cx), ["Outside", "Mine"]);
            assert!(!desk.is_dirty(inc_id, cx));

            fs::remove_file(desk.folder.join("op.hss")).unwrap();
            crate::file_bars::check_external_change(cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(texts(cx), ["Mine"]);
            assert!(include_bar(inc_id, cx).unwrap().text.contains("op.hss"));
        });
    }
}
