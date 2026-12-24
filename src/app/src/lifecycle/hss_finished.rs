//! The finished `.ass` of an open `.hss`: its generated Lines are used again, and the bar over one that was edited.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_document::{Command, ContentId, DocumentId, SubtitleDocument};
use hikari_hss::{HssBlock, HssId};
use hikari_hss_compile::finished_lines;
use hikari_hss_generate::{CacheSetup, FinishedLines};
use hikari_hss_session::{GeneratedEditError, GeneratedView, HssBinding, bake_all};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    BarCommand, CommandRegistry, InlineBarAction, InlineBarSeverity, InlineBarSpec,
    LogNoticeRequest, LogSeverity, PushButtonKind, SettingsHandle, WorkspaceHandle,
    document_settings_window, post_notice,
};
use hikari_tools_ui::hss_export::finished_ass_of;
use hikari_workspace::nearest_project_root;
use serde_json::Value;

use super::dialog_window::{tr, tr_args, tr_count};
use super::generated_lines::{Open, counted, tell_baked, tell_refused};
use super::hss_saved::{ass_beside, let_replace};
use super::message_box::{DefaultButton, Message, Severity, ask};
use crate::background_save::digest;
use crate::document_commands::{document_to_save, window_of};

const BAKE_EDITS: &str = "app.hss.bake_edits";
const MAKE_AGAIN: &str = "app.hss.make_lines_again";
const CLOSE_BAR: &str = "app.hss.close_edited_ass_bar";
const ALWAYS_MAKE_AGAIN: i64 = 1;
const MOST_BYTES_OF_AN_ASS: u64 = 256 << 20;

struct EditedAss {
    ass: PathBuf,
    content: [u8; 20],
    lines: Option<ReadLines>,
    is_closed: bool,
    /// Its edits are in the `.hss`, until the user undoes that.
    is_baked: bool,
}

/// Lines from an `.ass`, with the content of the `.hss` that they were checked against.
struct ReadLines {
    made_from: ContentId,
    lines: Arc<FinishedLines>,
}

#[derive(Default)]
pub(crate) struct FinishedAss {
    lines: HashMap<DocumentId, Arc<FinishedLines>>,
    edited: HashMap<DocumentId, EditedAss>,
    settled: HashMap<DocumentId, (PathBuf, [u8; 20])>,
}

impl Global for FinishedAss {}

/// Where the finished Lines of a `.hss` may be.
pub(crate) struct FinishedFiles {
    hss: PathBuf,
    ass: Vec<PathBuf>,
    made_from: ContentId,
}

pub(crate) struct Found {
    ass: PathBuf,
    content: [u8; 20],
    made_from: ContentId,
    lines: FinishedLines,
}

pub(crate) fn may_use_finished_lines(id: DocumentId, cx: &App) -> bool {
    may_use_finished_lines_in(document_settings_window(id, cx), cx)
}

pub(crate) fn may_use_finished_lines_in(window: WindowId, cx: &App) -> bool {
    let settings = cx.try_global::<SettingsHandle>();
    let choice = settings.map(|settings| {
        let settings = settings.0.read(cx);
        settings.integer(ids::DOCUMENTS_GENERATED_LINES, window)
    });
    choice != Some(ALWAYS_MAKE_AGAIN)
}

/// `None` when the user wants every Line made again.
pub(crate) fn finished_files(id: DocumentId, hss: &Path, cx: &App) -> Option<FinishedFiles> {
    if !may_use_finished_lines(id, cx) {
        return None;
    }
    let mut ass = vec![ass_beside(hss)];
    ass.extend(finished_ass_of(hss, cx).filter(|other| *other != ass[0]));
    Some(FinishedFiles {
        hss: hss.to_path_buf(),
        ass,
        made_from: content_of(id, cx)?,
    })
}

impl FinishedFiles {
    /// Reads the files, so not on the UI thread. One that nobody edited comes first.
    pub(crate) fn read(&self, document: &SubtitleDocument, setup: CacheSetup<'_>) -> Option<Found> {
        let project = nearest_project_root(&self.hss);
        let found = self.ass.iter().filter_map(|ass| {
            let size = fs::metadata(ass).ok()?.len();
            let bytes = (size <= MOST_BYTES_OF_AN_ASS).then(|| fs::read(ass).ok())??;
            let lines = finished_lines(document, &self.hss, project.as_deref(), setup, &bytes)?;
            Some(Found {
                ass: ass.clone(),
                content: digest(&bytes),
                made_from: self.made_from,
                lines,
            })
        });
        let mut found: Vec<Found> = found.collect();
        found.sort_by_key(|found| found.lines.is_edited());
        found.into_iter().next()
    }
}

pub(crate) fn lines_of(id: DocumentId, cx: &App) -> Option<Arc<FinishedLines>> {
    let finished = cx.try_global::<FinishedAss>()?;
    finished.lines.get(&id).cloned()
}

pub(crate) fn set_found(id: DocumentId, found: Option<Found>, cx: &mut App) {
    let open = cx.global::<WorkspaceHandle>().0.read(cx).open_documents();
    let open = open.to_vec();
    cx.default_global::<FinishedAss>();
    let bar_changed = cx.update_global::<FinishedAss, _>(|finished, _| {
        finished.lines.retain(|id, _| open.contains(id));
        finished.edited.retain(|id, _| open.contains(id));
        finished.settled.retain(|id, _| open.contains(id));
        let before = finished
            .edited
            .get(&id)
            .map(|e| (e.is_closed, e.is_baked, e.lines.is_some()));
        finished.lines.remove(&id);
        let Some(found) = found else {
            return false;
        };
        let lines = Arc::new(found.lines);
        if lines.is_edited() {
            let is_settled = finished
                .settled
                .get(&id)
                .is_some_and(|(ass, content)| *ass == found.ass && *content == found.content);
            if is_settled {
                return false;
            }
            let same_known = finished
                .edited
                .get(&id)
                .filter(|known| known.ass == found.ass && known.content == found.content);
            if same_known.is_some_and(|known| known.is_baked) {
                return false;
            }
            let is_closed = same_known.is_some_and(|known| known.is_closed);
            let edited = EditedAss {
                ass: found.ass,
                content: found.content,
                lines: Some(ReadLines {
                    made_from: found.made_from,
                    lines: Arc::clone(&lines),
                }),
                is_closed,
                is_baked: false,
            };
            finished.edited.insert(id, edited);
        } else {
            finished.edited.remove(&id);
        }
        finished.lines.insert(id, lines);
        let after = finished
            .edited
            .get(&id)
            .map(|e| (e.is_closed, e.is_baked, e.lines.is_some()));
        before != after
    });
    if bar_changed {
        crate::banners::changed(cx);
    }
}

/// A save found that `ass` was edited, and left it alone.
pub(super) fn found_by_save(id: DocumentId, ass: &Path, content: [u8; 20], cx: &mut App) {
    let is_shown = edited(id, cx).is_some();
    let finished = cx.default_global::<FinishedAss>();
    if let Some(known) = finished.edited.get_mut(&id) {
        known.is_baked &= is_shown;
    }
    let known = finished.edited.get(&id);
    if known.is_none_or(|known| known.content != content || known.ass != ass) {
        let edited = EditedAss {
            ass: ass.to_path_buf(),
            content,
            lines: None,
            is_closed: false,
            is_baked: false,
        };
        finished.edited.insert(id, edited);
    }
}

pub(super) fn replaced_by_save(id: DocumentId, ass: &Path, cx: &mut App) {
    let finished = cx.default_global::<FinishedAss>();
    if finished
        .edited
        .get(&id)
        .is_some_and(|edited| edited.ass == ass)
    {
        finished.edited.remove(&id);
    }
    if finished
        .settled
        .get(&id)
        .is_some_and(|(settled, _)| settled == ass)
    {
        finished.settled.remove(&id);
    }
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// `None` while a Line has typing that isn't in the content yet.
fn content_of(id: DocumentId, cx: &App) -> Option<ContentId> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session(id, cx)?;
    session.draft_line().is_none().then(|| session.content_id())
}

/// The edited Lines, while the `.hss` is what they were made from.
fn lines_to_bake(id: DocumentId, cx: &App) -> Option<Arc<FinishedLines>> {
    let read = known(id, cx)?.lines.as_ref()?;
    (content_of(id, cx) == Some(read.made_from)).then(|| Arc::clone(&read.lines))
}

fn known(id: DocumentId, cx: &App) -> Option<&EditedAss> {
    cx.try_global::<FinishedAss>()?.edited.get(&id)
}

/// The `.ass` whose edits aren't in the `.hss`.
fn edited(id: DocumentId, cx: &App) -> Option<&EditedAss> {
    known(id, cx).filter(|known| !known.is_baked || lines_to_bake(id, cx).is_some())
}

pub(crate) fn bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let edited = edited(id, cx).filter(|edited| !edited.is_closed)?;
    let button = |label, command| InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(command),
    };
    let bake = lines_to_bake(id, cx).is_some();
    let bake = bake.then(|| button("hss-bar-bake-the-edits", BAKE_EDITS));
    let again = button("hss-bar-make-them-again", MAKE_AGAIN);
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity: InlineBarSeverity::Warning,
        icon_role: None,
        text: tr_args(
            cx,
            "hss-bar-ass-was-changed",
            &[("ass", name_of(&edited.ass))],
        )
        .to_string(),
        progress: None,
        actions: bake.into_iter().chain([again]).collect(),
        close: Some(BarCommand::new(CLOSE_BAR)),
    })
}

/// The edits aren't needed any more: the next save may replace the file.
pub(crate) fn settle(id: DocumentId, baked: BTreeSet<HssId>, cx: &mut App) {
    let settled = cx.update_global::<FinishedAss, _>(|finished, _| {
        finished.lines.remove(&id);
        if baked.is_empty() {
            let edited = finished.edited.remove(&id)?;
            finished
                .settled
                .insert(id, (edited.ass.clone(), edited.content));
            return Some((edited.ass, edited.content));
        }
        let edited = finished.edited.get_mut(&id)?;
        edited.is_baked = true;
        Some((edited.ass.clone(), edited.content))
    });
    if let Some((ass, content)) = settled {
        let_replace(&ass, content, baked, cx);
        crate::generated_lines::make_all_again(id, cx);
    }
}

fn make_again(id: DocumentId, cx: &mut App) {
    let Some(edited) = edited(id, cx) else {
        return;
    };
    let ass = name_of(&edited.ass);
    let message = Message {
        id: "hssMakeLinesAgain",
        severity: Severity::Warning,
        title: tr(cx, "hss-make-the-lines-again"),
        text: tr_args(cx, "hss-changes-in-the-ass-are-lost", &[("ass", ass)]),
        detail: Vec::new(),
        accept: tr(cx, "hss-make-them-again"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Reject,
        destructive: true,
    };
    let answered = move |yes, cx: &mut App| {
        if yes {
            settle(id, BTreeSet::new(), cx);
        }
    };
    ask(message, Box::new(answered), cx);
}

pub(super) fn bake_edits(id: DocumentId, cx: &mut App) {
    let workspace = cx.global::<WorkspaceHandle>().0.clone();
    let lines = lines_to_bake(id, cx);
    let Some((lines, session)) = lines.zip(workspace.read(cx).session_entity(id)) else {
        return;
    };
    let made = lines.output();
    let mut own_sources = BTreeSet::new();
    let mut baked = Err(GeneratedEditError::NothingToBake);
    let mut bake = |document: &mut SubtitleDocument| {
        let view = GeneratedView {
            styles: Arc::new(made.styles.clone()),
            ..GeneratedView::read_back(made.lines.clone())
        };
        baked = bake_all(document, &view);
        if let Some(binding) = HssBinding::of(document) {
            let own = binding.hss().blocks.iter().filter_map(HssBlock::id);
            own_sources = own
                .filter(|id| made.lines.contains_key(*id))
                .cloned()
                .collect();
        }
        baked.is_ok()
    };
    let name = tr(cx, "hss-bar-bake-the-edits").to_string();
    let ran = session.update(cx, |session, cx| {
        let revision = session.session().revision();
        let command = Command::new(name, revision, Default::default(), true, &mut bake);
        session.run(command, cx)
    });
    let ass = edited(id, cx).map(|edited| name_of(&edited.ass));
    let open = Open { id, session };
    match baked {
        Ok(baked) if ran.is_ok() => {
            settle(id, own_sources, cx);
            let left = (baked.left > 0).then(|| {
                let ass = [("ass", ass.unwrap_or_default())];
                tr_count(cx, "hss-edits-left-in-includes", counted(baked.left), &ass)
            });
            tell_baked(&open, &baked, left, cx);
        }
        Err(why @ GeneratedEditError::Included(_)) => tell_refused(&open, &why, cx),
        _ => {
            let title = tr(cx, "hss-edits-not-baked");
            let text = tr(cx, "hss-file-and-ass-are-unchanged");
            let mut notice = LogNoticeRequest::new(LogSeverity::Error, title.to_string(), text);
            notice.window = window_of(id, cx);
            post_notice(cx, notice);
        }
    }
}

fn close_bar(id: DocumentId, cx: &mut App) {
    cx.update_global::<FinishedAss, _>(|finished, _| {
        if let Some(edited) = finished.edited.get_mut(&id) {
            edited.is_closed = true;
        }
    });
    crate::banners::changed(cx);
}

type TabCommand = fn(DocumentId, &mut App);

pub(super) fn register(cx: &mut App) {
    cx.default_global::<FinishedAss>();
    let commands: [(&str, TabCommand); 3] = [
        (BAKE_EDITS, bake_edits),
        (MAKE_AGAIN, make_again),
        (CLOSE_BAR, close_bar),
    ];
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        for (command, run) in commands {
            registry.register_handler(command, move |_, window, cx| {
                let id = document_to_save(window.as_deref(), cx)?;
                run(id, cx);
                Ok(Value::Null)
            });
        }
    });
}
