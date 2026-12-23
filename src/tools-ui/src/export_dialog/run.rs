use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::Task;
use hikari_document::SubtitleDocument;
use hikari_export::{ExportFormat, ExportOptions, ExportResult, Srv3StyleOptions, export_document};
use hikari_tools::AegisubFrameTimes;
use hikari_tools::export_steps::{
    AvailableStep, ExportFilterRunner, ExportRecipe, ExportStepOutcome, ExportStepState,
    ExportStepsContext, run_export_steps,
};

use crate::hss_export::{HssExport, HssNotExported, set_compiled_srv3_options};

use super::{
    ExportConsent, ExportWriteError, encode_text_for_export, format_takes_encoding,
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
    /// Whether the run ends here; false once it writes its file.
    pub fn stop(&self) -> bool {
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

/// Everything an export reads, taken when it starts.
pub(super) struct ExportJob {
    pub document: SubtitleDocument,
    pub hss: Option<HssExport>,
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
    AskReplace,
    WriteFailed(ExportWriteError),
    Written(Box<WrittenExport>),
}

pub(super) struct WrittenExport {
    pub document: SubtitleDocument,
    pub result: ExportResult,
    pub ran_before: Vec<String>,
}

impl ExportJob {
    fn start_document(&self) -> Result<(SubtitleDocument, ExportOptions), HssNotExported> {
        let Some(hss) = &self.hss else {
            return Ok((self.document.clone(), self.options.clone()));
        };
        let (mut document, options) = hss.compile(
            &self.document,
            &self.destination,
            self.format,
            &self.options,
        )?;
        set_compiled_srv3_options(&mut document, self.srv3_changed.as_ref())?;
        Ok((document, options))
    }

    pub fn run(&self, signals: &RunSignals) -> ExportOutcome {
        let (mut document, mut options) = match self.start_document() {
            Ok(start) => start,
            Err(why) => return ExportOutcome::NotCompiled(why),
        };
        let mut ran_before = Vec::new();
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
                return ExportOutcome::StepsFailed(ran.steps);
            }
            if ran.stopped {
                return ExportOutcome::Stopped;
            }
            ran_before = ran
                .steps
                .into_iter()
                .filter(|step| step.state == ExportStepState::Done)
                .map(|step| step.name)
                .collect();
            keep_step_lines(&mut options.lines, &before, &ran.document);
            document = ran.document;
        }

        let mut result = export_document(&document, self.format, &options);
        if !result.refusal.is_empty() {
            return ExportOutcome::Refused(result.refusal);
        }
        let mut bytes = std::mem::take(&mut result.bytes);
        if format_takes_encoding(self.format) {
            let encoded = encode_text_for_export(&bytes, self.encoding);
            if !encoded.unencodable.is_empty() && !self.consent.write_unencodable {
                return ExportOutcome::Unencodable(encoded.unencodable);
            }
            bytes = encoded.bytes;
        }
        if self.destination.exists() && self.consent.replace.as_ref() != Some(&self.destination) {
            return ExportOutcome::AskReplace;
        }
        if !signals.leave_preparing(WRITING) {
            return ExportOutcome::Stopped;
        }
        if let Err(error) = write_export(&self.destination, &bytes) {
            return ExportOutcome::WriteFailed(error);
        }
        ExportOutcome::Written(Box::new(WrittenExport {
            document,
            result,
            ran_before,
        }))
    }
}
