use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Context, Global};
use hikari_document::{DocumentId, LineId};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::commit_pending_edits;

use super::{
    BASE_DIALOG_HEIGHT_PX, ExportConsent, ExportDialogEvent, ExportDialogView, ExportLineScope,
    ExportQuestion, ExportQuestionKind, ExportReport, ExportWriteError, RunsOn, file_names,
    kept_file_text, write_export,
};

/// A file format that a plugin writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginExportFormat {
    pub id: String,
    pub name: String,
    pub extension: String,
}

pub struct PluginExport {
    pub format: String,
    pub document: DocumentId,
    pub destination: PathBuf,
    /// The lines to write; `None` writes every line.
    pub lines: Option<BTreeSet<LineId>>,
    /// The frame rate to write with while no video is open.
    pub frame_rate: Option<f64>,
}

pub struct PluginExported {
    pub bytes: Vec<u8>,
    pub lines: usize,
}

/// Gets the file, or the text that says why there is none.
pub type PluginExportDone = Box<dyn FnOnce(Result<PluginExported, String>, &mut App)>;

/// The formats that plugins add to Export as.
pub struct PluginExports {
    pub formats: fn(&App) -> Vec<PluginExportFormat>,
    pub export: fn(PluginExport, PluginExportDone, &mut App),
}

impl Global for PluginExports {}

pub(super) fn plugin_formats(cx: &App) -> Vec<PluginExportFormat> {
    cx.try_global::<PluginExports>()
        .map(|plugins| (plugins.formats)(cx))
        .unwrap_or_default()
}

fn text(key: &str, args: &[(&'static str, String)], cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, FluentValue::from(value.as_str()));
    }
    crate::with_app_i18n(cx, |i18n| i18n.format(key, &fluent))
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

impl ExportDialogView {
    /// Exports through `format`'s plugin, which only it can end: the dialog waits without Stop.
    pub(super) fn export_with_plugin(
        &mut self,
        format: PluginExportFormat,
        consent: ExportConsent,
        cx: &mut Context<Self>,
    ) {
        let nothing = |cx: &App| text("export-there-is-nothing-to-export", &[], cx);
        let mut destination = PathBuf::from(&self.destination);
        if !destination.is_absolute() {
            self.problem = text("export-enter-the-file-s-full", &[], cx);
            return;
        }
        if destination.extension().is_none() {
            destination.set_extension(&format.extension);
        }
        if destination.is_dir() {
            let folder = [("arg1", destination.display().to_string())];
            self.problem = text("export-is-a-folder", &folder, cx);
            return;
        }
        let own = (self.document_id).and_then(|id| self.workspace.read(cx).destination(id));
        if let Some(problem) = kept_file_text(&destination, own, cx) {
            self.problem = problem;
            return;
        }
        self.destination = destination.to_string_lossy().into_owned();
        if destination.exists() && !consent.replace.contains(&destination) {
            self.question = Some(ExportQuestion {
                kind: ExportQuestionKind::ReplaceExisting,
                detail: String::new(),
                replaced: vec![destination],
                consent,
            });
            return;
        }
        let session = self.target_session(cx);
        let (Some(document), Some(session)) = (self.document_id, session) else {
            self.problem = nothing(cx);
            return;
        };
        let Some(export) = cx
            .try_global::<PluginExports>()
            .map(|plugins| plugins.export)
        else {
            self.problem = nothing(cx);
            return;
        };
        commit_pending_edits(cx);
        self.take_shown_lines_while_active(cx);
        let lines = match self.line_scope {
            ExportLineScope::Shown => self.shown_lines.clone(),
            scope => scope.lines(&session, cx),
        };
        let request = PluginExport {
            format: format.id,
            document,
            destination: destination.clone(),
            lines,
            frame_rate: self.parsed_fps(),
        };
        let signals = self.show_running(cx);
        let this = cx.entity();
        cx.default_global::<RunsOn>().0 = Some(this.clone());
        let done = move |exported: Result<PluginExported, String>, cx: &mut App| {
            this.update(cx, |this, cx| {
                let is_this_run = (this.running.as_ref())
                    .is_some_and(|running| Arc::ptr_eq(&running.signals, &signals));
                if is_this_run {
                    this.end_run(cx);
                    this.finish_plugin_export(destination, exported, cx);
                    cx.notify();
                }
            });
        };
        cx.defer(move |cx| export(request, Box::new(done), cx));
    }

    fn finish_plugin_export(
        &mut self,
        destination: PathBuf,
        exported: Result<PluginExported, String>,
        cx: &mut Context<Self>,
    ) {
        let exported = match exported {
            Ok(exported) => exported,
            Err(problem) => {
                self.problem = problem;
                return;
            }
        };
        if let Err(error) = write_export(&destination, &exported.bytes) {
            self.show_write_error(&destination, error, &[], cx);
            return;
        }
        self.save_remembered_choice(cx);
        self.shown_file.clone_from(&destination);
        let mut saved = FluentArgs::new();
        saved.set("arg1", FluentValue::from(name_of(&destination)));
        saved.set("count", FluentValue::from(exported.lines as i64));
        let saved = crate::with_app_i18n(cx, |i18n| {
            i18n.format("export-saved-line-s-nothing-lost", &saved)
        });
        self.report_list.show_from_start();
        self.report = ExportReport {
            summary: text("export-saved-file", &[("arg1", name_of(&destination))], cx),
            nothing_lost_text: saved,
            lines_written: exported.lines,
            nothing_lost: true,
            ..ExportReport::default()
        };
        self.reported = true;
        self.dialog_height_px = BASE_DIALOG_HEIGHT_PX;
        cx.emit(ExportDialogEvent::Exported(destination));
    }

    pub(super) fn show_write_error(
        &mut self,
        destination: &Path,
        error: ExportWriteError,
        written: &[PathBuf],
        cx: &App,
    ) {
        self.write_failed = true;
        self.write_failed_text = error.text(destination, cx);
        if !written.is_empty() {
            let saved = text(
                "export-already-saved",
                &[("files", file_names(written))],
                cx,
            );
            self.write_failed_text = format!("{}\n{saved}", self.write_failed_text);
        }
        self.problem_details = match error {
            ExportWriteError::System(reason) => format!("{}\n{reason}", destination.display()),
            ExportWriteError::Other => destination.display().to_string(),
        };
    }
}
