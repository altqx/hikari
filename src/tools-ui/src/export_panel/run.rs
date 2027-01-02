use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::Task;
use hikari_document::SubtitleDocument;
use hikari_export::{ExportFormat, ExportOptions, ExportResult, Srv3StyleOptions, export_document};
use hikari_hss::{has_changed_generated_lines, without_source_stamp};
use hikari_tools::AegisubFrameTimes;
use hikari_tools::export_steps::{
    AvailableStep, ExportFilterRunner, ExportRecipe, ExportStepOutcome, ExportStepsContext,
    run_export_steps,
};

use crate::hss_export::{HssExport, HssNotExported, HssVersion, set_compiled_srv3_options};

use super::{
    ExportConsent, ExportWriteError, WrittenFile, encode_text_for_export, format_takes_encoding,
    keep_step_lines, write_export,
};

pub(super) const PROGRESS_INTERVAL: Duration = Duration::from_millis(300);

#[derive(Clone)]
pub(super) struct StartedStep {
    pub name: String,
    pub step: usize,
    pub count: usize,
}

const PREPARING: u8 = 0;
const STOPPED: u8 = 1;
const WRITING: u8 = 2;

#[derive(Default)]
pub(super) struct RunSignals {
    stop: AtomicBool,
    phase: AtomicU8,
    started: Mutex<Option<StartedStep>>,
}

impl RunSignals {
    pub fn stop_unless_writing(&self) -> bool {
        self.stop.store(true, Ordering::Release);
        self.leave_preparing(STOPPED)
    }

    pub fn stopped(&self) -> bool {
        self.phase.load(Ordering::Acquire) == STOPPED
    }

    fn leave_preparing(&self, next: u8) -> bool {
        self.phase
            .compare_exchange(PREPARING, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn started(&self) -> Option<StartedStep> {
        self.started
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn start(&self, step: StartedStep) {
        *self.started.lock().unwrap_or_else(PoisonError::into_inner) = Some(step);
    }
}

pub(super) struct RunningExport {
    pub signals: Arc<RunSignals>,
    pub progress_shown: bool,
    pub _progress: Task<()>,
}

pub(super) struct ExportJob {
    pub document: SubtitleDocument,
    pub hss: Option<HssExport>,
    pub versions: Vec<HssVersion>,
    pub destination: PathBuf,
    pub format: ExportFormat,
    pub encoding: &'static str,
    pub options: ExportOptions,
    pub recipe: ExportRecipe,
    pub available: Vec<AvailableStep>,
    pub frame_times: Option<AegisubFrameTimes>,
    pub filters: Option<Arc<dyn ExportFilterRunner>>,
    pub srv3_changed: Option<Vec<Srv3StyleOptions>>,
    pub consent: ExportConsent,
    pub mux: bool,
}

pub(super) enum ExportOutcome {
    NotCompiled(HssNotExported),
    StepsFailed(Vec<ExportStepOutcome>),
    Stopped,
    Refused(String),
    Unencodable(Vec<char>),
    AskReplace(Vec<PathBuf>),
    WriteFailed {
        file: PathBuf,
        error: ExportWriteError,
        written: Vec<WrittenFile>,
    },
    Written(Vec<WrittenExport>),
}

pub(super) struct WrittenExport {
    pub file: PathBuf,
    pub document: SubtitleDocument,
    pub result: ExportResult,
    pub steps: Vec<ExportStepOutcome>,
    pub is_finished_ass: bool,
    /// How the file was left, once it is written.
    pub written: Option<WrittenFile>,
}

struct Made {
    export: WrittenExport,
    bytes: Vec<u8>,
    unencodable: Vec<char>,
}

impl ExportJob {
    pub fn files(&self) -> impl Iterator<Item = PathBuf> {
        let versions = self.versions.iter();
        versions.map(|version| version.file(&self.destination))
    }

    fn start_document(
        &self,
        version: HssVersion,
    ) -> Result<(SubtitleDocument, ExportOptions), HssNotExported> {
        let Some(hss) = &self.hss else {
            return Ok((self.document.clone(), self.options.clone()));
        };
        let (mut document, options) = hss.as_version(version).compile(
            &self.document,
            &version.file(&self.destination),
            self.format,
            &self.options,
        )?;
        set_compiled_srv3_options(&mut document, self.srv3_changed.as_ref())?;
        Ok((document, options))
    }

    pub fn run(&self, signals: &RunSignals) -> ExportOutcome {
        let versions = self.versions.iter();
        let made: Result<Vec<Made>, ExportOutcome> = versions
            .map(|version| self.make(*version, signals))
            .collect();
        let made = match made {
            Ok(made) => made,
            Err(outcome) => return outcome,
        };
        let unencodable: BTreeSet<char> = made
            .iter()
            .flat_map(|it| &it.unencodable)
            .copied()
            .collect();
        if !unencodable.is_empty() && !self.consent.write_unencodable {
            return ExportOutcome::Unencodable(unencodable.into_iter().collect());
        }
        let replaced: Vec<PathBuf> = (self.files())
            .filter(|file| self.consent.must_ask_about(file))
            .collect();
        if !replaced.is_empty() {
            return ExportOutcome::AskReplace(replaced);
        }
        if !signals.leave_preparing(WRITING) {
            return ExportOutcome::Stopped;
        }
        let mut written: Vec<WrittenExport> = Vec::new();
        for Made {
            mut export, bytes, ..
        } in made
        {
            if let Err(error) = write_export(&export.file, &bytes) {
                return ExportOutcome::WriteFailed {
                    file: export.file,
                    error,
                    written: written.into_iter().filter_map(|it| it.written).collect(),
                };
            }
            export.written = WrittenFile::now(&export.file);
            written.push(export);
        }
        ExportOutcome::Written(written)
    }

    fn make(&self, version: HssVersion, signals: &RunSignals) -> Result<Made, ExportOutcome> {
        let (mut document, mut options) = self
            .start_document(version)
            .map_err(ExportOutcome::NotCompiled)?;
        let mut steps = Vec::new();
        if self.recipe.steps.iter().any(|step| step.on) {
            let mut started = |index: usize, count: usize, name: &str| {
                signals.start(StartedStep {
                    name: name.to_owned(),
                    step: index + 1,
                    count,
                });
            };
            let context = ExportStepsContext {
                timecodes: self.frame_times.clone(),
                filters: self.filters.as_deref(),
                started: Some(&mut started),
            };
            let before = document.clone();
            let ran = run_export_steps(
                document,
                &self.recipe,
                &self.available,
                context,
                &signals.stop,
            );
            if ran.failed {
                return Err(ExportOutcome::StepsFailed(ran.steps));
            }
            if ran.stopped {
                return Err(ExportOutcome::Stopped);
            }
            steps = ran.steps;
            keep_step_lines(&mut options.lines, &before, &ran.document);
            document = ran.document;
        }

        let mut result = export_document(&document, self.format, &options);
        if !result.refusal.is_empty() {
            return Err(ExportOutcome::Refused(result.refusal));
        }
        let mut bytes = std::mem::take(&mut result.bytes);
        let is_ass_of_hss = self.hss.is_some() && self.format == ExportFormat::Ass;
        let is_changed = is_ass_of_hss && has_changed_generated_lines(&bytes);
        if is_changed {
            bytes = without_source_stamp(&bytes);
        }
        let mut unencodable = Vec::new();
        if format_takes_encoding(self.format) {
            let encoded = encode_text_for_export(&bytes, self.encoding);
            (bytes, unencodable) = (encoded.bytes, encoded.unencodable);
        }
        Ok(Made {
            export: WrittenExport {
                file: version.file(&self.destination),
                document,
                result,
                steps,
                is_finished_ass: is_ass_of_hss && !is_changed && version == HssVersion::Everything,
                written: None,
            },
            bytes,
            unencodable,
        })
    }
}
