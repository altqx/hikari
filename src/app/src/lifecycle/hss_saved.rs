//! What follows the save of a `.hss`: its `.ass` for players, or the one notice that they need it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Global, SharedString};
use hikari_ass::load_ass;
use hikari_document::{DocumentId, RecoveryStore, SaveTarget, SubtitleDocument, atomic_write};
use hikari_export::ExportOptions;
use hikari_hss::{NoopGeneratorProvider, SOURCE_STAMP_KEY};
use hikari_hss_compile::{CompileFailure, CompileJob, Compiled, Target, compile_document};
use hikari_hss_session::HssBinding;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandRegistry, LogNoticeRequest, LogSeverity, SettingsHandle, ToastButton, ToastHandle,
    ToastLevel, WorkspaceHandle, document_settings_window, post_notice,
};
use hikari_workspace::nearest_project_root;
use serde_json::Value;

use super::autosave::{keep_replaced_file, replaced_files};
use super::dialog_window::{tr, tr_args};
use crate::document_commands::save_target_of;

/// Call it once `id` was written to `file`; `first_save` when it had no file before.
pub(crate) fn after_save(id: DocumentId, file: &Path, first_save: bool, cx: &mut App) {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id));
    let Some(document) = session.map(|session| session.read(cx).document().clone()) else {
        return;
    };
    if HssBinding::of(&document).is_none() {
        return;
    }
    if setting(
        ids::DOCUMENTS_ALSO_WRITE_ASS,
        document_settings_window(id, cx),
        cx,
    ) {
        let written = AssCopy::new(document, file, cx).write();
        tell_ass(id, file, written, cx);
    } else if first_save && !setting(ids::WORKSPACE_TOLD_HSS_PLAYERS, WindowId(0), cx) {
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
enum NoAss {
    AnotherFile,
    NotWritten,
    GeneratedLines,
    NotCompiled(CompileFailure),
}

type Digest = [u8; 20];

/// What this run wrote last to each `.ass`, so that a file changed since then is kept before it is replaced.
#[derive(Clone, Default)]
struct WrittenAss(Arc<Mutex<HashMap<SaveTarget, Digest>>>);

impl Global for WrittenAss {}

impl WrittenAss {
    fn is(&self, target: &Path, bytes: &[u8]) -> bool {
        let written = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        written.get(&SaveTarget::of(target)) == Some(&digest(bytes))
    }

    fn set(&self, target: &Path, bytes: &[u8]) {
        let mut written = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        written.insert(SaveTarget::of(target), digest(bytes));
    }
}

fn digest(bytes: &[u8]) -> Digest {
    sha1_smol::Sha1::from(bytes).digest().bytes()
}

/// The `.ass` beside a saved `.hss`, ready to be made on any thread.
struct AssCopy {
    document: SubtitleDocument,
    file: PathBuf,
    written: WrittenAss,
    replaced: Option<RecoveryStore>,
}

impl AssCopy {
    fn new(document: SubtitleDocument, file: &Path, cx: &mut App) -> Self {
        Self {
            document,
            file: file.to_path_buf(),
            written: cx.default_global::<WrittenAss>().clone(),
            replaced: replaced_files(cx),
        }
    }

    fn write(&self) -> Result<(), NoAss> {
        let ass = self.file.with_extension("ass");
        let before = match fs::read(&ass) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(NoAss::NotWritten),
        };
        if before.as_deref().is_some_and(|bytes| !is_compiled(bytes)) {
            return Err(NoAss::AnotherFile);
        }
        let compiled = compile(&self.document, &self.file, &ass).map_err(NoAss::NotCompiled)?;
        if !compiled.not_run.is_empty() {
            return Err(NoAss::GeneratedLines);
        }
        let target = save_target_of(&ass).map_err(|_| NoAss::NotWritten)?;
        if before.as_ref() != Some(&compiled.bytes) {
            if let Some(before) = before.filter(|before| !self.written.is(&target, before)) {
                let store = self.replaced.as_ref().ok_or(NoAss::NotWritten)?;
                keep_replaced_file(store, &ass, before).map_err(|_| NoAss::NotWritten)?;
            }
            atomic_write(&target, &compiled.bytes, None).map_err(|_| NoAss::NotWritten)?;
        }
        self.written.set(&target, &compiled.bytes);
        Ok(())
    }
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
            generators: &NoopGeneratorProvider,
        },
    )
}

/// The reason each document's last save made no `.ass`, so that the next saves don't repeat it.
#[derive(Default)]
struct Told(HashMap<DocumentId, SharedString>);

impl Global for Told {}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn tell_ass(id: DocumentId, file: &Path, written: Result<(), NoAss>, cx: &mut App) {
    let Err(why) = written else {
        cx.default_global::<Told>().0.remove(&id);
        return;
    };
    let ass = name_of(&file.with_extension("ass"));
    let (text, details) = match &why {
        NoAss::AnotherFile => (
            tr_args(cx, "hss-ass-is-another-file", &[("ass", ass.clone())]),
            String::new(),
        ),
        NoAss::GeneratedLines => (tr(cx, "hss-ass-has-generated-lines"), String::new()),
        NoAss::NotWritten => (
            tr_args(cx, "hss-ass-not-written", &[("ass", ass.clone())]),
            String::new(),
        ),
        NoAss::NotCompiled(failure) => (compile_problem(failure, &ass, cx), format!("{failure:?}")),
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
    notice.window = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).window_of(id));
    post_notice(cx, notice);
}

fn compile_problem(failure: &CompileFailure, ass: &str, cx: &App) -> SharedString {
    if let CompileFailure::Refused { problems, .. } = failure
        && let Some(problem) = problems.first()
    {
        let place = [
            ("line", problem.line.to_string()),
            ("file", name_of(&problem.file)),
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
