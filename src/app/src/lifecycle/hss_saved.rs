use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gpui::{App, Global, SharedString};
use hikari_ass::load_ass;
use hikari_document::{DocumentId, RecoveryStore, SaveTarget, SubtitleDocument};
use hikari_export::ExportOptions;
use hikari_hss::{
    GeneratorProvider, HssId, SOURCE_STAMP_KEY, decode_generated, has_changed_generated_lines,
};
use hikari_hss_compile::{
    CompileFailure, CompileJob, Compiled, ProblemKind, Target, compile_document,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandRegistry, LogNoticeRequest, LogSeverity, SettingsHandle, ToastButton, ToastHandle,
    ToastLevel, document_settings_window, hss_lua_saved, post_notice,
};
use hikari_tools_ui::{SHOW_PROBLEMS_COMMAND_ID, file_text, problem_text};
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use super::autosave::{keep_replaced_file, replaced_files};
use super::dialog_window::{tr, tr_args};
use crate::background_save::{NotReplaced, Stop, digest, replace};
use crate::document_commands::{save_target_of, window_of};
use crate::line_generators::LineGenerators;

/// `may_tell_players` is for the first save of a file that gets no `.ass` beside it.
pub(crate) fn after_save(id: DocumentId, file: &Path, may_tell_players: bool, cx: &mut App) {
    hss_lua_saved(id, cx);
    if may_tell_players && !setting(ids::WORKSPACE_TOLD_HSS_PLAYERS, WindowId(0), cx) {
        turn_on(ids::WORKSPACE_TOLD_HSS_PLAYERS, cx);
        tell_players(file, cx);
    }
}

fn setting(id: &str, window: WindowId, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|settings| settings.0.read(cx).boolean(id, window))
}

fn turn_on(id: &str, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
        let _ = settings.update(cx, |settings, cx| settings.set(id, true, cx));
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NoAss {
    AnotherFile,
    WasEdited([u8; 20]),
    NotWritten,
    NotCompiled(CompileFailure),
    /// A newer save makes it, or nobody waits for it any more.
    Stopped,
}

/// The user's edits in an ASS are baked or given up, so one save may replace this content of it.
struct Settled {
    content: [u8; 20],
    baked: BTreeSet<HssId>,
}

#[derive(Clone, Default)]
struct WrittenAss {
    ours: Arc<Mutex<HashMap<SaveTarget, [u8; 20]>>>,
    settled: Arc<Mutex<HashMap<SaveTarget, Settled>>>,
}

impl Global for WrittenAss {}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl WrittenAss {
    fn is_ours(&self, target: &Path, bytes: &[u8]) -> bool {
        lock(&self.ours).get(&SaveTarget::of(target)) == Some(&digest(bytes))
    }

    /// The sources whose edits in `bytes` were baked, or `None` when the edits aren't settled.
    fn settled(&self, target: &Path, bytes: &[u8]) -> Option<BTreeSet<HssId>> {
        let settled = lock(&self.settled);
        let settled = settled.get(&SaveTarget::of(target));
        let settled = settled.filter(|settled| settled.content == digest(bytes))?;
        Some(settled.baked.clone())
    }

    fn wrote(&self, target: &Path, bytes: &[u8]) {
        lock(&self.ours).insert(SaveTarget::of(target), digest(bytes));
        lock(&self.settled).remove(&SaveTarget::of(target));
    }
}

/// The user settled the edits in `ass`, so the next save may replace this content of it. After an
/// undo that makes the Lines of a `baked` source again, it may not.
pub(super) fn let_replace(ass: &Path, content: [u8; 20], baked: BTreeSet<HssId>, cx: &mut App) {
    if let Ok(target) = save_target_of(ass) {
        let settled = &cx.default_global::<WrittenAss>().settled;
        lock(settled).insert(SaveTarget::of(&target), Settled { content, baked });
    }
}

pub(crate) struct AssCopy {
    file: PathBuf,
    written: WrittenAss,
    replaced: Option<RecoveryStore>,
    generators: LineGenerators,
}

impl AssCopy {
    pub(crate) fn wanted(id: DocumentId, file: &Path, cx: &mut App) -> Option<Self> {
        let window = document_settings_window(id, cx);
        setting(ids::DOCUMENTS_ALSO_WRITE_ASS, window, cx).then(|| Self {
            file: file.to_path_buf(),
            written: cx.default_global::<WrittenAss>().clone(),
            replaced: replaced_files(cx),
            generators: LineGenerators::of(id, cx),
        })
    }

    pub(crate) fn path(&self) -> PathBuf {
        ass_beside(&self.file)
    }

    pub(crate) fn hss(&self) -> &Path {
        &self.file
    }

    pub(crate) fn write(&self, document: &SubtitleDocument, stop: &Stop) -> Result<(), NoAss> {
        let ass = self.path();
        let before = match fs::read(&ass) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(NoAss::NotWritten),
        };
        if before.as_deref().is_some_and(|bytes| !is_compiled(bytes)) {
            return Err(NoAss::AnotherFile);
        }
        let target = save_target_of(&ass).map_err(|_| NoAss::NotWritten)?;
        let is_ours = |bytes: &[u8]| self.written.is_ours(&target, bytes);
        let edited = before
            .as_deref()
            .filter(|bytes| !is_ours(bytes) && has_changed_generated_lines(bytes));
        let baked = edited.map(|bytes| {
            let baked = self.written.settled(&target, bytes);
            baked.ok_or_else(|| NoAss::WasEdited(digest(bytes)))
        });
        let baked = baked.transpose()?.unwrap_or_default();
        let mut generators = self.generators.clone();
        generators.inputs.stop = stop.into();
        let compiled = generators.run(&self.file, |generators| {
            compile(document, &self.file, &ass, generators)
        });
        if generators.inputs.stop.is_stopped() {
            return Err(NoAss::Stopped);
        }
        let compiled = compiled.map_err(NoAss::NotCompiled)?;
        if let Some(bytes) = edited.filter(|_| !baked.is_empty()) {
            let made = decode_generated(&compiled.bytes).lines;
            if baked.iter().any(|source| made.contains_key(source)) {
                return Err(NoAss::WasEdited(digest(bytes)));
            }
        }
        if before.as_ref() != Some(&compiled.bytes) {
            let kept = before.clone();
            if let Some(before) = kept.filter(|before| !is_ours(before)) {
                let store = self.replaced.as_ref().ok_or(NoAss::NotWritten)?;
                keep_replaced_file(store, &ass, before).map_err(|_| NoAss::NotWritten)?;
            }
            replace(&target, before, &compiled.bytes, stop).map_err(|why| match why {
                NotReplaced::Stopped => NoAss::Stopped,
                NotReplaced::Changed | NotReplaced::Failed(_) => NoAss::NotWritten,
            })?;
        }
        self.written.wrote(&target, &compiled.bytes);
        Ok(())
    }
}

pub(crate) fn ass_beside(hss: &Path) -> PathBuf {
    hss.with_extension("ass")
}

fn is_compiled(ass: &[u8]) -> bool {
    let loaded = load_ass(ass).document;
    SubtitleDocument::new(loaded)
        .script_info(SOURCE_STAMP_KEY.as_bytes())
        .is_some()
}

fn compile(
    document: &SubtitleDocument,
    file: &Path,
    ass: &Path,
    generators: &dyn GeneratorProvider,
) -> Result<Compiled, CompileFailure> {
    compile_document(
        document,
        &CompileJob {
            file,
            project: nearest_project_root(file).as_deref(),
            output: ass,
            target: Target::Ass {
                include_sources: false,
                embed_fonts: true,
            },
            forced_only: false,
            no_sdh: false,
            app_version: &crate::app_version(),
            export: ExportOptions::default(),
            generators,
        },
    )
}

#[derive(Default)]
struct Told(HashMap<DocumentId, SharedString>);

impl Global for Told {}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(crate) fn tell_ass(id: DocumentId, file: &Path, written: Result<(), NoAss>, cx: &mut App) {
    if written == Err(NoAss::Stopped) {
        return;
    }
    let Err(why) = written else {
        cx.default_global::<Told>().0.remove(&id);
        super::hss_finished::replaced_by_save(id, &ass_beside(file), cx);
        return;
    };
    let ass = name_of(&ass_beside(file));
    if let NoAss::WasEdited(content) = &why {
        super::hss_finished::found_by_save(id, &ass_beside(file), *content, cx);
    }
    let (text, details) = match &why {
        NoAss::WasEdited(_) => (
            tr_args(cx, "hss-ass-was-changed", &[("ass", ass.clone())]),
            String::new(),
        ),
        NoAss::AnotherFile => (
            tr_args(cx, "hss-ass-is-another-file", &[("ass", ass.clone())]),
            String::new(),
        ),
        NoAss::NotWritten | NoAss::Stopped => (
            tr_args(cx, "hss-ass-not-written", &[("ass", ass.clone())]),
            String::new(),
        ),
        NoAss::NotCompiled(failure) => {
            eprintln!("making {ass}: {failure:?}");
            (compile_problem(failure, &ass, cx), String::new())
        }
    };
    let told = cx.default_global::<Told>().0.insert(id, text.clone());
    if told.as_ref() == Some(&text) {
        return;
    }
    let title = tr_args(
        cx,
        "hss-saved-without-ass",
        &[("file", name_of(file)), ("ass", ass)],
    );
    let mut notice =
        LogNoticeRequest::new(LogSeverity::Warning, title.to_string(), text).details(details);
    if matches!(why, NoAss::NotCompiled(_)) {
        notice = notice.action(
            "hss-bar-show-problems",
            SHOW_PROBLEMS_COMMAND_ID,
            json!({ "document": id.0 }),
        );
    }
    notice.window = window_of(id, cx);
    post_notice(cx, notice);
}

fn compile_problem(failure: &CompileFailure, ass: &str, cx: &App) -> SharedString {
    if let CompileFailure::Refused { problems, .. } = failure
        && let Some(problem) = problems.first()
    {
        if let ProblemKind::File(error) = &problem.kind {
            return file_text(error, cx);
        }
        let place = [
            ("row", problem.line.to_string()),
            ("file", name_of(&problem.file)),
            ("why", problem_text(&problem.kind, cx).to_string()),
        ];
        return tr_args(cx, "hss-ass-not-made", &place);
    }
    tr_args(cx, "hss-ass-not-written", &[("ass", ass.to_owned())])
}

fn tell_players(file: &Path, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = tr_args(cx, "hss-saved", &[("file", name_of(file))]);
    let text = tr(cx, "hss-players-cant-open-hss");
    let actions = vec![
        ToastButton::new(
            "hss-export-as",
            Some(Arc::new(|cx: &mut App| {
                let _ = CommandRegistry::dispatch_global(
                    "GLOBAL_EXPORT_SUBS_AS",
                    &Value::Null,
                    None,
                    cx,
                );
            })),
        ),
        ToastButton::new(
            "hss-always-write-an-ass",
            Some(Arc::new(|cx: &mut App| {
                turn_on(ids::DOCUMENTS_ALSO_WRITE_ASS, cx);
            })),
        ),
    ];
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Info, title, text, actions, cx);
    });
}
