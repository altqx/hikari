use gpui::Context;
use hikari_automation::{AutomationRuns, script_file_name};
use hikari_document::DocumentId;
use hikari_lua_protocol::ScriptState;
use hikari_shell::{CommandCaller, active_settings_window};

use super::{AutomationRuntime, RunOrigin};
use crate::progress::MacroFinishKind;
use crate::repeat::{GivenAnswers, RecordedDialogAnswer};

/// A macro an API caller wants run, by its script's file name and its own name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MacroRequest {
    pub file: String,
    pub macro_name: String,
    pub answers: GivenAnswers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotStarted {
    /// Another macro runs.
    Busy,
    NotFound,
    /// Several loaded scripts have this file name.
    Ambiguous,
    /// The script changed since the user let it run.
    NotApproved,
    NoDocument,
    /// This window doesn't show the script, or the macro can't start on the document.
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroOutcome {
    Applied,
    Refused,
    Failed,
    Cancelled,
    Declined,
    Stopped,
    Lost,
}

impl MacroOutcome {
    /// Its name in the `macro.ran` event.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Refused => "refused",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Declined => "declined",
            Self::Stopped => "stopped",
            Self::Lost => "lost",
        }
    }

    pub(super) const fn of(kind: MacroFinishKind) -> Self {
        use MacroFinishKind as Kind;
        match kind {
            Kind::Applied | Kind::AppliedWithProblems(_) => Self::Applied,
            Kind::Refused | Kind::DocumentClosed | Kind::DocumentReloaded => Self::Refused,
            Kind::Failed => Self::Failed,
            Kind::Cancelled => Self::Cancelled,
            Kind::Declined | Kind::ValidationRefused => Self::Declined,
            Kind::Stopped => Self::Stopped,
            Kind::Lost => Self::Lost,
        }
    }
}

/// How a macro ended, whoever started it.
#[derive(Debug, Clone, PartialEq)]
pub struct FinishedRun {
    /// What [`AutomationRuntime::run_requested`] returned for it.
    pub run: i32,
    pub outcome: MacroOutcome,
    pub message: String,
    /// What the script logged, then `message`.
    pub log: String,
    pub script: String,
    pub macro_name: String,
    pub document: Option<DocumentId>,
    pub dialogs: Vec<RecordedDialogAnswer>,
}

/// Adds as much of `text` to a run's log as still fits.
pub(super) fn add_to_log(log: &mut String, text: &str) {
    let room = AutomationRuns::MAX_CHARS.saturating_sub(log.len());
    log.push_str(&text[..text.floor_char_boundary(room)]);
}

impl AutomationRuntime {
    /// Starts a macro for an API caller. The user is asked nothing about its files, and
    /// [`FinishedRun::run`] is the returned id once it ends.
    pub fn run_requested(
        &mut self,
        request: MacroRequest,
        cx: &mut Context<Self>,
    ) -> Result<i32, NotStarted> {
        let mut named = self
            .scripts
            .iter()
            .filter(|script| script_file_name(&script.path) == request.file);
        let script = named.next().ok_or(NotStarted::NotFound)?;
        if named.next().is_some() {
            return Err(NotStarted::Ambiguous);
        }
        let mut macros = script.info.macros.iter();
        let ordinal = macros
            .position(|entry| entry.name == request.macro_name)
            .ok_or(NotStarted::NotFound)?;
        let path = script.path.clone();
        if script.state == ScriptState::LoadFailed
            || !self.shown_in(&path, active_settings_window(cx))
        {
            return Err(NotStarted::Disabled);
        }
        if !self.may_run_for_api(&path) {
            return Err(NotStarted::NotApproved);
        }
        if self.running() || self.manager.busy() {
            return Err(NotStarted::Busy);
        }
        if super::active_session(cx).is_none() {
            return Err(NotStarted::NoDocument);
        }
        if !self.start(&path, ordinal, RunOrigin::Menu, false, cx) {
            return Err(NotStarted::Disabled);
        }
        let Some(run) = self.run.as_mut() else {
            return Err(NotStarted::Disabled);
        };
        if !request.answers.dialogs.is_empty() {
            run.answers = Some(request.answers);
        }
        let mut scripts: Vec<String> = run.validations.iter().map(|v| v.path.clone()).collect();
        scripts.push(path);
        for script in scripts {
            self.note_caller(&script, CommandCaller::Api);
        }
        Ok(self.progress.run_id())
    }
}
