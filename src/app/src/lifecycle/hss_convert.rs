//! Turns the open `.ass` into a `.hss`.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Global, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, accesskit, div, prelude::*, px,
};
use hikari_automation::karaoke_templates::{Mode, decided_mode};
use hikari_document::document_files::{
    ProjectGarbageEdit, apply_project_garbage_edits, edited_keys,
};
use hikari_document::{Command, DocumentId, Selection, SubtitleDocument, WriteOutcome};
use hikari_hss::{SOURCE_STAMP_KEY, TemplaterKind};
use hikari_hss_session::{
    BeforeBlocks, Conversion, HSS_EXTENSION, HssBinding, HssSave, HssSaveRefusal, NameOnDisk,
    NotCarried, convert_to_hss, hss_save_as_path, karaoke_to_blocks, templates_to_blocks,
};
use hikari_node_effects::{FsImageSource, GraphLines};
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::FooterRole;
use hikari_shell::{
    BarCommand, CommandAvailability, CommandRegistry, DialogContent, DialogWindowSpec,
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, InlineBarAction,
    InlineBarSeverity, InlineBarSpec, LogNoticeRequest, LogSeverity, Modality, PushButtonKind,
    SaveAnswer, SaveFileRequest, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle,
    command_window, inline_bar_order, post_notice, register_inline_bar_source, shell_window_handle,
};
use hikari_subtitle::{SavePlace, SubtitleFormat};
use hikari_vcs_panel::{commit_replacement, repository_to_commit};
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use super::ass_conversion::has_extension;
use super::dialog_window::{
    accept, body_text, check_box, close, default_button, footer, handle, open_hosted, palette,
    plain_button, section_label, spoken_text, tr, tr_args, tr_count,
};
use super::hss::{NotSaved, tell_not_saved};
use super::message_box::{DefaultButton, Message, Severity, ask_or};
use super::saving::{ask_for_encoding, confirm_script_info, either, save_to_within};
use crate::automation_plugins::formats::document_format;
use crate::background_save::{
    Awaited, SaveLimits, after_saves, change_format, target_of_now, version_of,
};
use crate::document_commands::{document_to_save, mixes_encodings, window_of};
use crate::drive::ask_drive;

const DIALOG: &str = "convertToHss";
const REPLACE_QUESTION: &str = "convertReplaceQuestion";
const COMMAND: &str = "GLOBAL_CONVERT_TO_HSS";
const ACCEPT_OFFER: &str = "app.hss_convert.accept_offer";
const DISMISS_OFFER: &str = "app.hss_convert.dismiss_offer";
const LIST_HEIGHT: f32 = 132.0;

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum AssSource {
    Disk(PathBuf),
    Mkv { suggested: PathBuf, mkv: PathBuf },
}

impl AssSource {
    fn path(&self) -> &Path {
        match self {
            Self::Disk(path) => path,
            Self::Mkv { suggested, .. } => suggested,
        }
    }

    fn on_disk(&self) -> bool {
        matches!(self, Self::Disk(_))
    }

    fn mkv(&self) -> Option<&Path> {
        match self {
            Self::Disk(_) => None,
            Self::Mkv { mkv, .. } => Some(mkv),
        }
    }
}

fn ass_source(id: DocumentId, cx: &App) -> Option<AssSource> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let parts = workspace.session_entity(id)?.read(cx).parts();
    let is_ass = parts.format == SubtitleFormat::Ass
        && parts.native.is_none()
        && document_format(id, cx).is_none();
    if !is_ass {
        return None;
    }
    if let Some(file) = workspace.destination(id) {
        return Some(AssSource::Disk(file.to_path_buf()));
    }
    let mkv = workspace.track_of(id)?.to_path_buf();
    let suggested = workspace
        .suggested_path(id)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| mkv.with_extension("ass"));
    Some(AssSource::Mkv { suggested, mkv })
}

/// Whether Save as may name a `.hss` for `id`, which then goes through [`convert`].
pub(super) fn can_convert(id: DocumentId, cx: &App) -> bool {
    ass_source(id, cx).is_some()
}

fn availability(cx: &App) -> CommandAvailability {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx)) else {
        return CommandAvailability::Disabled(None);
    };
    let Some(id) = workspace.active_document() else {
        return CommandAvailability::Disabled(None);
    };
    if can_convert(id, cx) {
        return CommandAvailability::Enabled;
    }
    let is_hss = workspace
        .session_entity(id)
        .is_some_and(|session| session.read(cx).parts().native.is_some());
    CommandAvailability::Disabled(Some(if is_hss {
        "hss-convert-is-hss"
    } else if workspace.destination(id).is_none() && workspace.track_of(id).is_none() {
        "main-window-open-a-saved-file-first"
    } else {
        "hss-convert-only-ass"
    }))
}

/// Asks what Convert to .hss asks and turns `id` into the `.hss` at `target`, or beside its `.ass`.
///
/// `done` gets whether the `.hss` was written. The user has already agreed to replace a `target`.
pub(super) fn convert(id: DocumentId, target: Option<PathBuf>, done: SaveAnswer, cx: &mut App) {
    let may_replace = target.as_ref().is_some_and(|target| is_there(target, cx));
    try_out(id, target, may_replace, done, cx);
}

/// Asks once a conversion of the text as it is now has been tried, away from the window's thread.
fn try_out(
    id: DocumentId,
    asked_target: Option<PathBuf>,
    may_replace: bool,
    done: SaveAnswer,
    cx: &mut App,
) {
    if mixes_encodings(id, cx) {
        ask_for_encoding(id, done, cx);
        return;
    }
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id));
    let (Some(source), Some(session)) = (ass_source(id, cx), session) else {
        done(false, cx);
        return;
    };
    let target = asked_target
        .clone()
        .unwrap_or_else(|| source.path().with_extension(HSS_EXTENSION));
    let prepared = session.update(cx, |session, cx| session.prepare_save_with_flush(cx));
    let Ok(prepared) = prepared else {
        tell_not_converted(id, source.path(), cx);
        done(false, cx);
        return;
    };
    let version = version_of(id, cx);
    let document = SubtitleDocument::new(prepared.parts);
    let trial = Trial::new(id, document, source.path(), &target, cx);
    let tried = cx.background_executor().spawn(async move { trial.run() });
    cx.spawn(async move |cx| {
        let tried = tried.await;
        cx.update(|cx| {
            if version_of(id, cx) != version {
                try_out(id, asked_target, may_replace, done, cx);
                return;
            }
            let files = Files {
                source,
                target,
                may_replace,
            };
            tried_to_convert(id, files, tried, done, cx);
        });
    })
    .detach();
}

struct Files {
    source: AssSource,
    target: PathBuf,
    may_replace: bool,
}

fn tell_not_converted(id: DocumentId, source: &Path, cx: &mut App) {
    let text = tr(cx, "hss-not-converted");
    tell(id, source, LogSeverity::Error, text, cx);
}

fn tried_to_convert(
    id: DocumentId,
    files: Files,
    tried: Option<Tried>,
    done: SaveAnswer,
    cx: &mut App,
) {
    let Files {
        source,
        target,
        may_replace,
    } = files;
    let Some(tried) = tried else {
        tell_not_converted(id, source.path(), cx);
        done(false, cx);
        return;
    };
    let conversion = tried.conversion;
    let left_paths = match tried.save {
        Ok(save) => left_paths(save),
        Err(refusal) => {
            let why = NotSaved::Refused(refusal);
            tell_not_saved(id, &tried.document, source.path(), &why, cx);
            done(false, cx);
            return;
        }
    };
    let folder = source
        .path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut named = conversion.scripts.clone();
    named.retain(|script| !left_paths.iter().any(|(_, path)| path == script));
    let scripts = ask_drive(
        source.path(),
        move |_| {
            let found = named.into_iter().filter(|path| folder.join(path).is_file());
            found.collect()
        },
        cx,
    );
    let on_disk = source.on_disk();
    let plan = Plan {
        id,
        may_replace,
        target,
        source,
        scripts: scripts.unwrap_or_default(),
        left_paths,
        conversion,
        delete: false,
        commits: on_disk,
        repository: on_disk.then(|| repository_to_commit(id, cx)).flatten(),
    };
    ask_to_convert(plan, done, cx);
}

fn is_there(file: &Path, cx: &mut App) -> bool {
    let is_there = |file: &Path| file.symlink_metadata().is_ok();
    ask_drive(file, is_there, cx).unwrap_or(true)
}

/// A conversion with the save after it, which writes nothing.
struct Trial {
    document: SubtitleDocument,
    source: PathBuf,
    /// Where the paths in the `.hss` start from.
    file: PathBuf,
    edits: Vec<ProjectGarbageEdit>,
}

struct Tried {
    document: SubtitleDocument,
    conversion: Conversion,
    save: Result<HssSave, HssSaveRefusal>,
}

impl Trial {
    fn new(
        id: DocumentId,
        document: SubtitleDocument,
        source: &Path,
        target: &Path,
        cx: &mut App,
    ) -> Self {
        let folder_answers = target.parent() == source.parent()
            || ask_drive(target, |file| file.symlink_metadata().is_ok(), cx).is_some();
        let file = if folder_answers { target } else { source };
        let edits = cx.try_global::<WorkspaceHandle>().map(|ws| {
            let workspace = ws.0.read(cx);
            workspace.project_garbage_to_save(id, file, cx)
        });
        Self {
            document,
            source: source.to_path_buf(),
            file: file.to_path_buf(),
            edits: edits.unwrap_or_default(),
        }
    }

    fn run(self) -> Option<Tried> {
        let mut document = self.document;
        let conversion = convert_to_hss(&document, &self.source).ok()?;
        document.set_native(Some(conversion.native.clone()));
        makers_to_blocks(&mut document, &self.source);
        let placed_media = edited_keys(&self.edits);
        apply_project_garbage_edits(&mut document, self.edits);
        let place = SavePlace {
            file: &self.file,
            placed_media: &placed_media,
        };
        let save = HssBinding::of(&document)?.encode_at(&document, place, &|_, _| NameOnDisk::Free);
        Some(Tried {
            document,
            conversion,
            save,
        })
    }
}

/// Puts what makes Lines in blocks, as ASS import does. `false` when there was nothing.
fn makers_to_blocks(document: &mut SubtitleDocument, source: &Path) -> bool {
    let templater = match decided_mode(document) {
        Some(Mode::KaraOK) => TemplaterKind::Karaok,
        _ => TemplaterKind::Aegisub,
    };
    let images = (!source.as_os_str().is_empty()).then(|| {
        let abs = std::path::absolute(source).ok();
        let folder = abs
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| source.parent())
            .unwrap_or(Path::new("."));
        let project = abs
            .as_deref()
            .and_then(nearest_project_root)
            .or_else(|| nearest_project_root(source));
        FsImageSource::new(folder, project.as_deref())
    });
    let graphs = GraphLines::of(document);
    let karaoke = karaoke_to_blocks(document);
    let templates = templates_to_blocks(document, templater);
    karaoke + templates + graphs.into_blocks_with_images(document, images.as_ref().map(|p| p as _))
        > 0
}

/// The paths that `save` leaves out or that lead nowhere from its folder, each with the text that says so.
fn left_paths(save: HssSave) -> Vec<(&'static str, String)> {
    let local = save.local_paths.into_iter().map(|local| local.path);
    let unreachable = save.moved.map(|moved| moved.unreachable);
    let mut left: Vec<_> = local.map(|path| ("hss-convert-local-path", path)).collect();
    let unreachable = unreachable.into_iter().flatten();
    left.extend(unreachable.map(|path| ("hss-convert-unreachable", path)));
    let mut seen = HashSet::new();
    left.retain(|(_, path)| seen.insert(path.clone()));
    left
}

struct Plan {
    id: DocumentId,
    source: AssSource,
    target: PathBuf,
    may_replace: bool,
    conversion: Conversion,
    scripts: Vec<String>,
    left_paths: Vec<(&'static str, String)>,
    delete: bool,
    commits: bool,
    /// Where both changes can be committed together.
    repository: Option<PathBuf>,
}

struct ConvertDialog {
    default: FocusHandle,
    asked: Option<(Plan, SaveAnswer)>,
    plan: Shown,
}

/// What the dialog says about a [`Plan`].
struct Shown {
    intro: SharedString,
    changes: Vec<SharedString>,
    left_behind: Vec<SharedString>,
    scripts: Vec<SharedString>,
    delete: Option<SharedString>,
    commit: Option<SharedString>,
}

fn commit_message(source: &Path, target: &Path, cx: &App) -> String {
    let names = [("hss", name_of(target)), ("ass", name_of(source))];
    tr_args(cx, "hss-convert-commit-message", &names).to_string()
}

impl Shown {
    fn of(plan: &Plan, cx: &App) -> Self {
        let neighbour = plan.source.mkv().unwrap_or_else(|| plan.source.path());
        let names = [("hss", name_of(&plan.target)), ("ass", name_of(neighbour))];
        let beside = plan.target.parent() == neighbour.parent();
        let intro = if beside {
            "hss-convert-makes-beside"
        } else {
            "hss-convert-makes"
        };
        let counts = [
            ("hss-convert-notes", plan.conversion.notes),
            ("hss-convert-groups", plan.conversion.groups),
            ("hss-convert-readings", plan.conversion.undrawn_readings),
        ];
        let looks = if plan.conversion.undrawn_readings == 0 {
            "hss-convert-looks-same"
        } else {
            "hss-convert-looks-same-otherwise"
        };
        let on_disk = plan.source.on_disk();
        Self {
            intro: format!("{} {}", tr_args(cx, intro, &names), tr(cx, looks)).into(),
            changes: counts
                .into_iter()
                .filter(|(_, count)| *count > 0)
                .map(|(key, count)| {
                    tr_count(cx, key, i64::try_from(count).unwrap_or(i64::MAX), &[])
                })
                .collect(),
            left_behind: plan
                .conversion
                .not_carried
                .iter()
                .map(|left| left_behind(left, cx))
                .chain(
                    plan.left_paths
                        .iter()
                        .map(|(key, path)| tr_args(cx, key, &[("path", path.clone())])),
                )
                .collect(),
            scripts: plan.scripts.iter().map(SharedString::from).collect(),
            delete: on_disk.then(|| {
                tr_args(
                    cx,
                    "hss-convert-delete",
                    &[("ass", name_of(plan.source.path()))],
                )
            }),
            commit: (on_disk && plan.repository.is_some()).then(|| {
                let message = commit_message(plan.source.path(), &plan.target, cx);
                tr_args(cx, "hss-convert-commit", &[("message", message)])
            }),
        }
    }
}

fn left_behind(left: &NotCarried, cx: &App) -> SharedString {
    match left {
        NotCarried::HiddenStyle { name } => {
            tr_args(cx, "hss-convert-hidden-style", &[("name", name.clone())])
        }
        NotCarried::File { name } => tr_args(cx, "hss-convert-file", &[("name", name.clone())]),
        NotCarried::UnusedExtradata => tr(cx, "hss-convert-unused-extradata"),
        NotCarried::Section { header } => {
            tr_args(cx, "hss-convert-section", &[("name", header.clone())])
        }
        NotCarried::ProjectKey { key } => {
            tr_args(cx, "hss-convert-project-key", &[("name", key.clone())])
        }
        NotCarried::HikariSection => tr(cx, "hss-convert-hikari-section"),
        NotCarried::Record { text } => text.clone().into(),
    }
}

fn answer(dialog: &Entity<ConvertDialog>, yes: bool, cx: &mut App) {
    if yes {
        accept(DIALOG, cx);
    }
    let Some((plan, done)) = dialog.update(cx, |dialog, _| dialog.asked.take()) else {
        return;
    };
    cx.defer(move |cx| {
        if yes {
            ask_to_replace(plan, done, cx);
        } else {
            done(false, cx);
        }
    });
}

fn ask_to_convert(plan: Plan, done: SaveAnswer, cx: &mut App) {
    if let Some(open) = handle(DIALOG, cx) {
        let _ = open.update(cx, |_, window, _| window.activate_window());
        done(false, cx);
        return;
    }
    let title = tr(cx, "hss-convert-title");
    let shown = Shown::of(&plan, cx);
    open_hosted(DIALOG, cx, move |_, cx| {
        let default = cx.focus_handle().tab_stop(true);
        let view = cx.new(|_| ConvertDialog {
            default: default.clone(),
            asked: Some((plan, done)),
            plan: shown,
        });
        let on_enter = view.clone();
        let on_reject = view.clone();
        let mut spec = DialogWindowSpec::new(DIALOG, title);
        spec.modality = Modality::Window;
        spec.default_button = Some(default);
        spec.on_enter = Some(Rc::new(move |_, cx| answer(&on_enter, true, cx)));
        spec.on_reject = Some(Rc::new(move |_, cx| answer(&on_reject, false, cx)));
        (view, spec)
    });
}

fn list(id: &'static str, title: SharedString, rows: &[SharedString], cx: &App) -> AnyElement {
    div()
        .id(id)
        .role(accesskit::Role::List)
        .aria_label(title.clone())
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(section_label(title, cx))
        .child(
            div()
                .id((id, 1usize))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .max_h(px(LIST_HEIGHT))
                .overflow_y_scroll()
                .children(rows.iter().enumerate().map(|(at, row)| {
                    div()
                        .id(at)
                        .role(accesskit::Role::ListItem)
                        .aria_label(row.clone())
                        .flex_none()
                        .child(row.clone())
                })),
        )
        .into_any_element()
}

impl Render for ConvertDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let plan = &self.plan;
        let everything = [tr(cx, "hss-convert-everything")];
        let left_behind = if plan.left_behind.is_empty() {
            &everything[..]
        } else {
            &plan.left_behind
        };
        let asked = self.asked.as_ref();
        let (delete, commits) =
            asked.map_or((false, false), |(plan, _)| (plan.delete, plan.commits));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w(px(460.0))
            .child(spoken_text("hss-convert-intro", plan.intro.clone()));
        if !plan.changes.is_empty() {
            let title = tr(cx, "hss-convert-changes");
            body = body.child(list("hss-convert-changes", title, &plan.changes, cx));
        }
        let title = tr(cx, "hss-convert-left-behind");
        body = body.child(list("hss-convert-left-behind", title, left_behind, cx));
        if !plan.scripts.is_empty() {
            let title = tr(cx, "hss-convert-scripts");
            body = body
                .child(list("hss-convert-scripts", title, &plan.scripts, cx))
                .child(
                    div()
                        .text_color(p.muted)
                        .child(tr(cx, "hss-convert-scripts-ask")),
                );
        }
        let toggle = |change: fn(&mut Plan)| {
            let this = cx.entity().downgrade();
            move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |dialog, cx| {
                    if let Some((plan, _)) = &mut dialog.asked {
                        change(plan);
                    }
                    cx.notify();
                });
            }
        };
        if let Some(delete_label) = plan.delete.clone() {
            body = body.child(check_box(
                "hss-convert-delete",
                delete,
                delete_label,
                toggle(|plan| plan.delete = !plan.delete),
            ));
            if let Some(commit) = plan.commit.clone().filter(|_| delete) {
                let on_toggle = toggle(|plan| plan.commits = !plan.commits);
                body = body
                    .child(check_box("hss-convert-commit", commits, commit, on_toggle))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(tr(cx, "hss-convert-commit-only")),
                    );
            }
        }
        body_text(body)
    }
}

impl DialogContent for ConvertDialog {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = cx.entity();
        footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "hss-convert-accept",
                    tr(cx, "hss-convert-convert"),
                    &self.default,
                    move |_, _, cx| answer(&view, true, cx),
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                plain_button(
                    "hss-convert-cancel",
                    tr(cx, "documents-cancel"),
                    true,
                    cx,
                    |_, _, cx| close(DIALOG, cx),
                )
                .into_any_element(),
            ),
        ])
    }
}

fn ask_to_replace(plan: Plan, done: SaveAnswer, cx: &mut App) {
    if plan.may_replace || !is_there(&plan.target, cx) {
        write(plan, done, cx);
        return;
    }
    if let Some(open) = handle(REPLACE_QUESTION, cx) {
        let _ = open.update(cx, |_, window, _| window.activate_window());
        done(false, cx);
        return;
    }
    let message = Message {
        id: REPLACE_QUESTION,
        severity: Severity::Warning,
        title: tr(cx, "hss-convert-title"),
        text: tr_args(
            cx,
            "attachments-already-exists-replace-it",
            &[("arg1", name_of(&plan.target))],
        ),
        detail: Vec::new(),
        accept: tr(cx, "attachments-replace"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    let asked = Rc::new(Cell::new(Some((plan, done))));
    let other_name = Rc::clone(&asked);
    ask_or(
        message,
        tr(cx, "hss-convert-other-name"),
        Box::new(move |cx| {
            if let Some((plan, done)) = other_name.take() {
                choose_name(plan, done, cx);
            }
        }),
        Box::new(move |replace, cx| match asked.take() {
            Some((mut plan, done)) if replace => {
                plan.may_replace = true;
                write(plan, done, cx);
            }
            Some((_, done)) => done(false, cx),
            None => {}
        }),
        cx,
    );
}

fn choose_name(mut plan: Plan, done: SaveAnswer, cx: &mut App) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|dialogs| Arc::clone(dialogs.backend()))
    else {
        done(false, cx);
        return;
    };
    let folder = plan.target.parent().map(Path::to_path_buf);
    let request = SaveFileRequest {
        role: FileDialogRole::Subtitles,
        prompt_ftl: "hss-convert-title".into(),
        filters: vec![FileFilter::new(
            "documents-hikarisub-source-hss",
            [HSS_EXTENSION],
        )],
        suggested_name: Some(name_of(&plan.target)),
        default_extension: None,
        initial_dir: None,
    };
    let title = tr(cx, "hss-convert-title");
    backend.save_file(
        request,
        folder.unwrap_or_default(),
        title,
        cx,
        Box::new(move |outcome, cx| {
            let chosen = match outcome {
                FileDialogOutcome::Selected(paths) => paths.into_iter().next(),
                FileDialogOutcome::Cancelled | FileDialogOutcome::Error(_) => None,
            };
            let Some(chosen) = chosen else {
                done(false, cx);
                return;
            };
            let target = hss_save_as_path(&chosen).unwrap_or_else(|_| {
                let mut name = chosen.clone().into_os_string();
                name.push(".");
                name.push(HSS_EXTENSION);
                name.into()
            });
            plan.may_replace = target == chosen && is_there(&target, cx);
            plan.target = target;
            ask_to_replace(plan, done, cx);
        }),
    );
}

fn write(plan: Plan, done: SaveAnswer, cx: &mut App) {
    let id = plan.id;
    let (write, cancelled) = either(move |done, cx| write_now(plan, done, cx), done);
    confirm_script_info(vec![id], write, cancelled, cx);
}

fn write_now(plan: Plan, done: SaveAnswer, cx: &mut App) {
    let id = plan.id;
    let found = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
        let session = ws.0.read(cx).session_entity(id)?;
        Some((ws.0.clone(), session))
    });
    let Some((workspace, session)) =
        found.filter(|_| ass_source(id, cx) == Some(plan.source.clone()))
    else {
        tell_not_converted(id, plan.source.path(), cx);
        done(false, cx);
        return;
    };
    let on_disk = plan.source.on_disk();
    let names = [
        ("hss", name_of(&plan.target)),
        ("ass", name_of(plan.source.path())),
    ];
    if on_disk && target_of_now(plan.source.path(), cx) == target_of_now(&plan.target, cx) {
        let text = tr_args(cx, "hss-convert-same-file", &names);
        tell(id, plan.source.path(), LogSeverity::Error, text, cx);
        done(false, cx);
        return;
    }
    let known = on_disk
        .then(|| workspace.read(cx).known_bytes(id).map(<[u8]>::to_vec))
        .flatten();
    let source = plan.source.path().to_path_buf();
    let with_blocks = session.update(cx, |session, cx| {
        session.set_native(Some(&plan.conversion.native), cx);
        session.update_session(cx, |session| {
            let before = session.document().clone();
            let chosen = session.selection().active;
            let source_for_cmd = source.clone();
            let command = Command::new(
                "Convert to .hss",
                session.revision(),
                BTreeSet::new(),
                false,
                move |document| makers_to_blocks(document, &source_for_cmd),
            );
            session.run(command).ok()?;
            let blocks = BeforeBlocks::new(before, session.document().clone());
            let line = chosen.and_then(|line| blocks.line_for(line));
            if line != chosen
                && let Some(line) = line
            {
                session.set_selection(Selection::single(line));
            }
            Some((session.revision(), blocks))
        })
    });
    let delete = on_disk && plan.delete;
    let limits = SaveLimits {
        only_new_file: !plan.may_replace,
        no_ass_copy: delete,
    };
    let repository = plan.repository.filter(|_| delete && plan.commits);
    let target = plan.target;
    let hss = target.clone();
    let written: SaveAnswer = Box::new(move |saved, cx| {
        let status = workspace.read(cx).last_save(id);
        let is_safe = status.and_then(|save| save.outcome) == Some(WriteOutcome::Written);
        if saved && delete && is_safe {
            let old = OldAss {
                id,
                ass: source,
                hss,
                known,
                repository,
            };
            old.delete(cx);
        } else if saved {
            tell_converted(&hss, on_disk.then_some(source.as_path()), cx);
            if delete {
                let text = tr_args(cx, "hss-convert-not-confirmed", &names);
                tell_not_deleted(id, &source, text, repository.is_some(), cx);
            }
        } else {
            let undo = move |cx: &mut App| {
                let file = workspace.read(cx).destination(id);
                if !file.is_some_and(|file| has_extension(file, HSS_EXTENSION)) {
                    let take_away = |cx: &mut App| {
                        session.update(cx, |session, cx| {
                            session.update_session(cx, |session| {
                                let Some((revision, blocks)) = &with_blocks else {
                                    session.set_native(None);
                                    return;
                                };
                                if *revision == session.revision() && session.draft_line().is_none()
                                {
                                    session.undo();
                                }
                                blocks.take_back(session);
                            });
                        })
                    };
                    change_format(id, take_away, cx);
                }
            };
            after_saves(Awaited::Of(vec![id]), undo, cx);
        }
        done(saved, cx);
    });
    save_to_within(id, Some(target), limits, written, cx);
}

enum NotDeleted {
    Changed,
    Failed,
}

/// Moves the `.ass` to the trash while it still holds what the tab read from it or saved to it.
fn trash_ass(ass: &Path, known: Option<&[u8]>) -> Result<(), NotDeleted> {
    let held = fs::read(ass).map_err(|_| NotDeleted::Failed)?;
    if known != Some(held.as_slice()) {
        return Err(NotDeleted::Changed);
    }
    trash::delete(ass).map_err(|_| NotDeleted::Failed)
}

/// The `.ass` that the user wants deleted now that `hss` is written.
struct OldAss {
    id: DocumentId,
    ass: PathBuf,
    hss: PathBuf,
    known: Option<Vec<u8>>,
    repository: Option<PathBuf>,
}

impl OldAss {
    fn delete(self, cx: &mut App) {
        let (file, known) = (self.ass.clone(), self.known.clone());
        let deleted = cx
            .background_executor()
            .spawn(async move { trash_ass(&file, known.as_deref()) });
        cx.spawn(async move |cx| {
            let deleted = deleted.await;
            cx.update(|cx| self.tell(deleted, cx));
        })
        .detach();
    }

    fn tell(self, deleted: Result<(), NotDeleted>, cx: &mut App) {
        let why = match deleted {
            Ok(()) => {
                tell_converted(&self.hss, None, cx);
                if let Some(repository) = self.repository {
                    let message = commit_message(&self.ass, &self.hss, cx);
                    commit_replacement(repository, self.ass, self.hss, message, cx);
                }
                return;
            }
            Err(NotDeleted::Changed) => "hss-convert-ass-changed",
            Err(NotDeleted::Failed) => "hss-convert-ass-not-deleted",
        };
        tell_converted(&self.hss, Some(&self.ass), cx);
        let text = tr_args(cx, why, &[("ass", name_of(&self.ass))]);
        tell_not_deleted(self.id, &self.ass, text, self.repository.is_some(), cx);
    }
}

fn tell_not_deleted(id: DocumentId, ass: &Path, why: SharedString, commits: bool, cx: &mut App) {
    let text = if commits {
        format!("{why} {}", tr(cx, "hss-convert-not-committed")).into()
    } else {
        why
    };
    tell(id, ass, LogSeverity::Warning, text, cx);
}

fn tell_converted(hss: &Path, kept: Option<&Path>, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = tr_args(cx, "hss-converted", &[("hss", name_of(hss))]);
    let text = kept.map_or_else(SharedString::default, |ass| {
        tr_args(cx, "hss-convert-ass-stays", &[("ass", name_of(ass))])
    });
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Success, title, text, Vec::new(), cx);
    });
}

fn tell(id: DocumentId, file: &Path, severity: LogSeverity, text: SharedString, cx: &mut App) {
    let mut notice = LogNoticeRequest::new(severity, name_of(file), text);
    notice.window = window_of(id, cx);
    post_notice(cx, notice);
}

fn was_offered(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_none_or(|settings| {
        let settings = settings.0.read(cx);
        settings.boolean(ids::WORKSPACE_OFFERED_HSS, WindowId(0))
    })
}

fn end_offer(cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
        let _ = settings.update(cx, |settings, cx| {
            settings.set(ids::WORKSPACE_OFFERED_HSS, true, cx)
        });
    }
}

fn is_made_from_hss(id: DocumentId, cx: &App) -> bool {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id));
    session.is_some_and(|session| {
        let document = session.read(cx).document();
        document.script_info(SOURCE_STAMP_KEY.as_bytes()).is_some()
    })
}

#[derive(Default)]
struct DismissedMkvOffers(HashSet<DocumentId>);

impl Global for DismissedMkvOffers {}

fn is_mkv_offer_dismissed(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<DismissedMkvOffers>()
        .is_some_and(|dismissed| dismissed.0.contains(&id))
}

fn dismiss_mkv_offer(id: DocumentId, cx: &mut App) {
    let open: HashSet<DocumentId> = cx
        .try_global::<WorkspaceHandle>()
        .map(|ws| ws.0.read(cx).open_documents().iter().copied().collect())
        .unwrap_or_default();
    let dismissed = &mut cx.default_global::<DismissedMkvOffers>().0;
    dismissed.retain(|existing| open.contains(existing));
    dismissed.insert(id);
}

fn refresh_shell_window(shell: WindowId, current: Option<&mut Window>, cx: &mut App) {
    let handle = shell_window_handle(shell, cx);
    if let Some(window) = current
        && handle.is_none_or(|handle| handle.window_id() == window.window_handle().window_id())
    {
        window.refresh();
        return;
    }
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.refresh());
    }
}

fn offer_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some(id) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_in(window))
    else {
        return Vec::new();
    };
    let Some(source) = ass_source(id, cx) else {
        return Vec::new();
    };
    let text = match &source {
        AssSource::Disk(_) => {
            if was_offered(cx) || is_made_from_hss(id, cx) {
                return Vec::new();
            }
            tr(cx, "hss-offer").to_string()
        }
        AssSource::Mkv { mkv, .. } => {
            if is_mkv_offer_dismissed(id, cx) {
                return Vec::new();
            }
            tr_args(cx, "hss-offer-mkv", &[("mkv", name_of(mkv))]).to_string()
        }
    };
    let button = |label, command| InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(command),
    };
    vec![InlineBarSpec {
        key: "hss-offer-bar".into(),
        severity: InlineBarSeverity::Info,
        icon_role: Some("convert-to-hss".into()),
        text,
        progress: None,
        actions: vec![
            button("hss-offer-convert", ACCEPT_OFFER),
            button("hss-offer-not-now", DISMISS_OFFER),
        ],
        close: Some(BarCommand::new(DISMISS_OFFER)),
    }]
}

pub(super) fn register(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            convert(id, None, Box::new(|_, _| {}), cx);
            Ok(json!({ "question": true }))
        });
        reg.set_availability(COMMAND, availability);
        reg.register_handler(ACCEPT_OFFER, |_, window, cx| {
            let is_mkv = command_window(window.as_deref(), cx)
                .and_then(|shell| {
                    cx.try_global::<WorkspaceHandle>()
                        .and_then(|ws| ws.0.read(cx).active_in(shell))
                })
                .and_then(|id| ass_source(id, cx))
                .is_some_and(|source| !source.on_disk());
            if !is_mkv {
                end_offer(cx);
            }
            CommandRegistry::dispatch_global(COMMAND, &Value::Null, window, cx)
        });
        reg.register_handler(DISMISS_OFFER, |_, window, cx| {
            let shell = command_window(window.as_deref(), cx);
            let active = shell.and_then(|shell| {
                cx.try_global::<WorkspaceHandle>()
                    .and_then(|ws| ws.0.read(cx).active_in(shell))
            });
            if let Some(id) = active
                && ass_source(id, cx).is_some_and(|source| !source.on_disk())
            {
                dismiss_mkv_offer(id, cx);
                if let Some(shell) = shell {
                    refresh_shell_window(shell, window, cx);
                }
            } else {
                end_offer(cx);
            }
            Ok(Value::Null)
        });
    });
    register_inline_bar_source(inline_bar_order::HSS_OFFER, offer_bar, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_save::drain;
    use crate::background_save::tests::{
        Desk, close_tab, give_up_and_wait, hang_next_save, hold_saves,
    };
    use gpui::TestAppContext;
    use hikari_ass::load_subtitle;
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, inline_bars};

    const ASS: &str = "[Script Info]\n; signs by Mika\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n";

    fn plan(id: DocumentId, target: PathBuf, cx: &App) -> Plan {
        let source = ass_source(id, cx).unwrap();
        let session = cx.global::<WorkspaceHandle>().0.read(cx);
        let document = session.session(id, cx).unwrap().document();
        Plan {
            id,
            may_replace: true,
            conversion: convert_to_hss(document, source.path()).unwrap(),
            source,
            target,
            scripts: Vec::new(),
            left_paths: Vec::new(),
            delete: false,
            commits: false,
            repository: None,
        }
    }

    #[gpui::test]
    fn converting_keeps_the_ass_and_a_failed_one_leaves_the_tab_an_ass(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("convert", cx);
            let _ = desk.start.send(());
            let ass = desk.folder.join("ep04.ass");
            fs::write(&ass, ASS).unwrap();
            let args = json!({ "file": ass });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            desk.type_text(id, "Two", cx);
            let run = |target: &str, cx: &mut App| {
                let plan = plan(id, desk.folder.join(target), cx);
                let saved = Rc::new(Cell::new(None));
                let answer = Rc::clone(&saved);
                write(plan, Box::new(move |ok, _| answer.set(Some(ok))), cx);
                drain(cx);
                saved.get()
            };

            fs::create_dir(desk.folder.join("taken.hss")).unwrap();
            assert_eq!(run("taken.hss", cx), Some(false));
            assert_eq!(desk.file(id, cx).as_deref(), Some(ass.as_path()));
            assert!(can_convert(id, cx) && desk.is_dirty(id, cx));

            let blocked = plan(id, desk.folder.join("taken.hss"), cx);
            let go_on = hold_saves(cx);
            write(blocked, Box::new(|_, _| {}), cx);
            desk.save(id, "while converting", None, cx);
            go_on.send(()).unwrap();
            drain(cx);
            assert_eq!(
                desk.answers.borrow().as_slice(),
                [("while converting", false)]
            );
            assert!(can_convert(id, cx));

            let mut new = plan(id, desk.folder.join("theirs.hss"), cx);
            new.may_replace = false;
            fs::write(desk.folder.join("theirs.hss"), "theirs").unwrap();
            write(new, Box::new(|saved, _| assert!(!saved)), cx);
            drain(cx);
            assert_eq!(desk.text("theirs.hss"), "theirs");
            assert!(can_convert(id, cx));

            let mut new = plan(id, desk.folder.join("theirs.hss"), cx);
            new.may_replace = false;
            let go_on = hold_saves(cx);
            write(new, Box::new(|saved, _| assert!(!saved)), cx);
            desk.save(id, "waiting", None, cx);
            go_on.send(()).unwrap();
            drain(cx);
            assert_eq!(desk.text("theirs.hss"), "theirs");

            let other = desk.folder.join("other.ass");
            let go_on = hold_saves(cx);
            desk.save(id, "moving", Some("other.ass"), cx);
            let failing = plan(id, desk.folder.join("taken.hss"), cx);
            write(failing, Box::new(|saved, _| assert!(!saved)), cx);
            go_on.send(()).unwrap();
            drain(cx);
            assert_eq!(desk.file(id, cx), Some(other));
            assert!(can_convert(id, cx));

            assert_eq!(run("ep04.hss", cx), Some(true));
            assert_eq!(desk.file(id, cx), Some(desk.folder.join("ep04.hss")));
            assert!(!can_convert(id, cx) && !desk.is_dirty(id, cx));
            assert!(desk.text("ep04.hss").contains("> Two"));
            assert_eq!(desk.text("ep04.ass"), ASS);

            desk.type_text(id, "Three", cx);
            desk.save(id, "after", None, cx);
            drain(cx);
            assert!(desk.text("ep04.hss").contains("> Three"));
        });
    }

    #[gpui::test]
    fn a_failed_conversion_gives_back_the_templates_also_after_an_edit(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("convert-templates", cx);
            let _ = desk.start.send(());
            let ass = desk.folder.join("song.ass");
            let template = "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\an5}";
            fs::write(&ass, format!("{ASS}{template}\n")).unwrap();
            let args = json!({ "file": ass });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            fs::create_dir(desk.folder.join("taken.hss")).unwrap();

            let failing = plan(id, desk.folder.join("taken.hss"), cx);
            let go_on = hold_saves(cx);
            write(failing, Box::new(|saved, _| assert!(!saved)), cx);
            desk.type_text(id, "Edited meanwhile", cx);
            go_on.send(()).unwrap();
            drain(cx);
            assert!(can_convert(id, cx));
            desk.save(id, "after", None, cx);
            drain(cx);
            let saved = desk.text("song.ass");
            assert!(
                saved.contains(template) && saved.contains(",,Edited meanwhile"),
                "{saved}"
            );
        });
    }

    #[gpui::test]
    fn a_tab_whose_conversion_hangs_closes_without_asking_again(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let mut desk = Desk::new("convert-hangs", cx);
            hang_next_save(&mut desk, cx);
            crate::lifecycle::install_autosave(&desk.folder.join("user"), cx);
            let ass = desk.folder.join("ep04.ass");
            fs::write(&ass, ASS).unwrap();
            let args = json!({ "file": ass });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            desk.type_text(id, "Two", cx);
            let hangs = plan(id, desk.folder.join("ep04.hss"), cx);
            write(hangs, Box::new(|saved, _| assert!(!saved)), cx);
            assert_eq!(close_tab(cx)["unsaved"], 0);
            (desk, id)
        });
        give_up_and_wait(&[id], cx);
        cx.update(|cx| {
            assert!(desk.workspace.read(cx).session(id, cx).is_none());
            let kept = crate::lifecycle::autosaved_texts(cx);
            assert_eq!(kept.len(), 1);
            assert!(kept[0].contains("Two"));
            desk.start.send(()).unwrap();
        });
    }

    #[test]
    fn an_ass_changed_elsewhere_is_never_deleted() {
        let ass = std::env::temp_dir().join(format!("hk-convert-{}.ass", std::process::id()));
        fs::write(&ass, b"theirs").unwrap();
        for known in [None, Some(b"mine".as_slice())] {
            assert!(matches!(trash_ass(&ass, known), Err(NotDeleted::Changed)));
        }
        assert_eq!(fs::read(&ass).unwrap(), b"theirs");
        fs::remove_file(&ass).unwrap();
    }

    fn open_mkv_track(
        desk: &Desk,
        mkv_name: &str,
        suggested_name: &str,
        bytes: &[u8],
        ext: &str,
        cx: &mut App,
    ) -> DocumentId {
        let loaded = load_subtitle(bytes, ext).expect("loads subtitle");
        let document = SubtitleDocument::new(loaded.document);
        desk.workspace.update(cx, |ws, cx| {
            let id = ws.create_unsaved(document, cx);
            ws.suggest_path(id, desk.folder.join(suggested_name), cx);
            ws.set_track_of(id, desk.folder.join(mkv_name), cx);
            id
        })
    }

    #[gpui::test]
    fn mkv_imported_ass_shows_per_tab_offer_bar_without_touching_offered_hss(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let desk = Desk::new("mkv-offer", cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings.clone()));

            let disk_ass = desk.folder.join("disk.ass");
            fs::write(&disk_ass, ASS).unwrap();
            CommandRegistry::dispatch_global(
                "document.open_sync",
                &json!({ "file": disk_ass }),
                None,
                cx,
            )
            .unwrap();
            let disk_id = desk.workspace.read(cx).active_document().unwrap();

            let srt = b"1\n00:00:01,000 --> 00:00:02,000\nHello\n";
            let srt_id = open_mkv_track(&desk, "ep03.mkv", "ep03.srt", srt, "srt", cx);
            let mkv1_id = open_mkv_track(&desk, "ep01.mkv", "ep01.ass", ASS.as_bytes(), "ass", cx);
            let mkv2_id = open_mkv_track(&desk, "ep02.mkv", "ep02.ass", ASS.as_bytes(), "ass", cx);

            settings.update(cx, |s, cx| {
                s.set(ids::WORKSPACE_OFFERED_HSS, true, cx).unwrap();
            });

            let offer = |cx: &App| {
                inline_bars(WindowId(0), cx)
                    .into_iter()
                    .find(|bar| bar.key == "hss-offer-bar")
            };

            desk.workspace
                .update(cx, |ws, cx| assert!(ws.set_active(disk_id, cx)));
            assert!(offer(cx).is_none());

            desk.workspace
                .update(cx, |ws, cx| assert!(ws.set_active(srt_id, cx)));
            assert!(!can_convert(srt_id, cx));
            assert_eq!(
                availability(cx),
                CommandAvailability::Disabled(Some("hss-convert-only-ass"))
            );
            assert!(offer(cx).is_none());

            desk.workspace
                .update(cx, |ws, cx| assert!(ws.set_active(mkv1_id, cx)));
            assert!(can_convert(mkv1_id, cx));
            assert_eq!(availability(cx), CommandAvailability::Enabled);
            let bar = offer(cx).expect("offer bar for MKV ASS even when offeredHss is true");
            assert!(bar.text.contains("ep01.mkv"), "{}", bar.text);

            settings.update(cx, |s, cx| {
                s.set(ids::WORKSPACE_OFFERED_HSS, false, cx).unwrap();
            });
            CommandRegistry::dispatch_global(DISMISS_OFFER, &Value::Null, None, cx).unwrap();
            assert!(offer(cx).is_none());
            assert!(!was_offered(cx));

            desk.workspace
                .update(cx, |ws, cx| assert!(ws.set_active(mkv2_id, cx)));
            let bar2 = offer(cx).expect("other MKV tab still shows offer");
            assert!(bar2.text.contains("ep02.mkv"), "{}", bar2.text);

            desk.workspace
                .update(cx, |ws, cx| assert!(ws.set_active(disk_id, cx)));
            let disk_bar = offer(cx).expect("disk ASS offer unaffected by MKV dismissal");
            assert!(!disk_bar.text.contains(".mkv"), "{}", disk_bar.text);

            desk.workspace
                .update(cx, |ws, cx| assert!(ws.close(mkv1_id, cx)));
            desk.workspace
                .update(cx, |ws, cx| assert!(ws.set_active(mkv2_id, cx)));
            CommandRegistry::dispatch_global(DISMISS_OFFER, &Value::Null, None, cx).unwrap();
            let dismissed = &cx.global::<DismissedMkvOffers>().0;
            assert!(dismissed.contains(&mkv2_id));
            assert!(!dismissed.contains(&mkv1_id));
        });
    }

    #[gpui::test]
    fn converting_mkv_imported_ass_writes_hss_omits_delete_and_rolls_back_on_failure(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let desk = Desk::new("mkv-convert", cx);
            let _ = desk.start.send(());
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));

            let template = "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\an5}";
            let ass_bytes = format!("{ASS}{template}\n");
            let id = open_mkv_track(
                &desk,
                "ep05.mkv",
                "ep05.ass",
                ass_bytes.as_bytes(),
                "ass",
                cx,
            );
            let unrelated_ass = desk.folder.join("ep05.ass");
            fs::write(&unrelated_ass, "unrelated ass on disk").unwrap();

            let default_plan = plan(id, desk.folder.join("ep05.hss"), cx);
            let shown_beside = Shown::of(&default_plan, cx);
            assert!(
                shown_beside.intro.contains("ep05.hss") && shown_beside.intro.contains("ep05.mkv"),
                "{}",
                shown_beside.intro
            );
            assert!(shown_beside.delete.is_none());
            assert!(shown_beside.commit.is_none());

            let elsewhere = desk.folder.join("other").join("ep05.hss");
            let elsewhere_plan = plan(id, elsewhere, cx);
            let shown_elsewhere = Shown::of(&elsewhere_plan, cx);
            assert!(
                shown_elsewhere.intro.contains("ep05.hss")
                    && !shown_elsewhere.intro.contains("ep05.mkv"),
                "{}",
                shown_elsewhere.intro
            );

            fs::create_dir(desk.folder.join("taken.hss")).unwrap();
            let failed = Rc::new(Cell::new(None));
            let failed_answer = Rc::clone(&failed);
            write(
                plan(id, desk.folder.join("taken.hss"), cx),
                Box::new(move |ok, _| failed_answer.set(Some(ok))),
                cx,
            );
            drain(cx);
            assert_eq!(failed.get(), Some(false));
            assert_eq!(desk.file(id, cx), None);
            assert!(can_convert(id, cx));
            let restored = desk.workspace.read(cx).session(id, cx).unwrap().document();
            assert!(restored.parts().native.is_none());
            assert!(
                restored
                    .lines()
                    .any(|line| line.effect == b"template syl" && line.text == br"{\an5}")
            );

            desk.type_text(id, "Two", cx);
            let mut convert_plan = plan(id, desk.folder.join("ep05.hss"), cx);
            convert_plan.delete = true;
            let saved = Rc::new(Cell::new(None));
            let saved_answer = Rc::clone(&saved);
            write(
                convert_plan,
                Box::new(move |ok, _| saved_answer.set(Some(ok))),
                cx,
            );
            drain(cx);
            assert_eq!(saved.get(), Some(true));
            assert_eq!(desk.file(id, cx), Some(desk.folder.join("ep05.hss")));
            assert!(!can_convert(id, cx) && !desk.is_dirty(id, cx));
            let hss = desk.text("ep05.hss");
            assert!(hss.starts_with("HikariSub Source 1"), "{hss}");
            assert!(hss.contains("> Two") && hss.contains("[template"), "{hss}");
            assert_eq!(desk.text("ep05.ass"), "unrelated ass on disk");
            assert!(
                inline_bars(WindowId(0), cx)
                    .into_iter()
                    .all(|bar| bar.key != "hss-offer-bar")
            );
        });
    }
}
