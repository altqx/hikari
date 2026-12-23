use std::cell::OnceCell;

use hikari_automation::{AutomationRun, AutomationRunLines, AutomationRuns, RunLineLevel};
use hikari_i18n::I18n;

pub const DEFAULT_CARD_DELAY_MS: u64 = 1_000;
pub const MAX_TASK_CHARS: usize = AutomationRuns::MAX_TEXT;

thread_local! {
    static PROGRESS_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

fn tr(id: &str) -> String {
    PROGRESS_I18N.with(|cell| cell.get_or_init(I18n::bundled).get(id).into_owned())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProgressCardState {
    #[default]
    Hidden,
    Notice,
    Running,
    Applied,
    Problems,
    Cancelled,
    Failed,
}

impl ProgressCardState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "",
            Self::Notice => "notice",
            Self::Running => "running",
            Self::Applied => "applied",
            Self::Problems => "problems",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroFinishKind {
    Applied,
    /// Applied, and the karaoke templates have this many problems.
    AppliedWithProblems(usize),
    Cancelled,
    /// The user closed a question the macro needs answered; nothing is said about it.
    Declined,
    Failed,
    /// The document doesn't take the macro's changes.
    Refused,
    /// The user force stopped it.
    Stopped,
    /// The script's helper ended.
    Lost,
    ValidationRefused,
    DocumentClosed,
    DocumentReloaded,
}

/// Manages the Automation progress notice/card lifecycle, macro-own-time delay budget, and run logs.
pub struct AutomationProgressController {
    runs: AutomationRuns,
    card_delay_ms: u64,
    active_run_id: Option<i32>,
    card_run_id: Option<i32>,
    card_state: ProgressCardState,
    card_text: String,
    task: String,
    progress_known: bool,
    progress_percent: f64,
    cancelling: bool,
    macro_elapsed_ms: u64,
    in_dialog: bool,
    macro_started: bool,
    had_output: bool,
    title: String,
    problems: usize,
}

impl Default for AutomationProgressController {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationProgressController {
    pub fn new() -> Self {
        Self {
            runs: AutomationRuns::new(),
            card_delay_ms: DEFAULT_CARD_DELAY_MS,
            active_run_id: None,
            card_run_id: None,
            card_state: ProgressCardState::Hidden,
            card_text: String::new(),
            task: String::new(),
            progress_known: false,
            progress_percent: -1.0,
            cancelling: false,
            macro_elapsed_ms: 0,
            in_dialog: false,
            macro_started: false,
            had_output: false,
            title: String::new(),
            problems: 0,
        }
    }

    pub fn runs(&self) -> &AutomationRuns {
        &self.runs
    }

    pub fn runs_mut(&mut self) -> &mut AutomationRuns {
        &mut self.runs
    }

    pub fn set_card_delay_ms(&mut self, ms: u64) {
        self.card_delay_ms = ms;
    }

    pub fn card_delay_ms(&self) -> u64 {
        self.card_delay_ms
    }

    pub fn running(&self) -> bool {
        self.active_run_id.is_some()
    }

    pub fn run_id(&self) -> i32 {
        self.active_run_id.or(self.card_run_id).unwrap_or(0)
    }

    pub fn card_state(&self) -> ProgressCardState {
        self.card_state
    }

    pub fn card_state_str(&self) -> &'static str {
        self.card_state.as_str()
    }

    pub fn card_text(&self) -> &str {
        &self.card_text
    }

    pub fn task(&self) -> &str {
        &self.task
    }

    pub fn progress_known(&self) -> bool {
        self.progress_known
    }

    pub fn progress_percent(&self) -> f64 {
        self.progress_percent
    }

    pub fn cancelling(&self) -> bool {
        self.cancelling
    }

    pub fn begin_run(&mut self, macro_name: &str, script: &str, document: &str) -> i32 {
        let id = self.runs.begin(macro_name, script, document);
        self.active_run_id = Some(id);
        self.card_run_id = Some(id);
        self.card_state = ProgressCardState::Notice;
        self.card_text.clear();
        self.task.clear();
        self.progress_known = false;
        self.progress_percent = -1.0;
        self.cancelling = false;
        self.macro_elapsed_ms = 0;
        self.in_dialog = false;
        self.macro_started = false;
        self.had_output = false;
        self.title = macro_name.to_owned();
        self.problems = 0;
        id
    }

    /// The macro itself runs now, after loading its document and the validations before it.
    pub fn macro_started(&mut self) {
        self.macro_started = self.running();
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn set_title(&mut self, title: &str) {
        self.title = title.chars().take(MAX_TASK_CHARS).collect();
    }

    pub fn problems(&self) -> usize {
        self.problems
    }

    /// Adds the app's own line to the run's log.
    pub fn note(&mut self, text: &str, level: RunLineLevel) {
        if let Some(id) = self.active_run_id {
            self.runs.note(id, text, level);
        }
    }

    pub fn enter_dialog(&mut self) {
        self.in_dialog = true;
    }

    pub fn leave_dialog(&mut self) {
        self.in_dialog = false;
    }

    /// Advances the macro's own elapsed clock; time spent in dialogs or before the macro starts is excluded.
    pub fn advance_ms(&mut self, delta_ms: u64) {
        if self.active_run_id.is_none() || self.in_dialog || !self.macro_started {
            return;
        }
        self.macro_elapsed_ms = self.macro_elapsed_ms.saturating_add(delta_ms);
        if self.card_state == ProgressCardState::Notice
            && self.macro_elapsed_ms >= self.card_delay_ms
        {
            self.card_state = ProgressCardState::Running;
        }
    }

    pub fn set_task(&mut self, task: &str) {
        let bounded: String = task.chars().take(MAX_TASK_CHARS).collect();
        self.task = bounded.clone();
        if let Some(id) = self.active_run_id {
            self.runs.set_task(id, &bounded);
        }
    }

    pub fn set_progress(&mut self, percent: f64) {
        if !percent.is_finite() {
            return;
        }
        let clamped = percent.clamp(0.0, 100.0);
        self.progress_known = true;
        self.progress_percent = clamped;
        if let Some(id) = self.active_run_id {
            self.runs.set_progress(id, clamped);
        }
    }

    /// Appends macro log output; non-empty output opens the running card immediately.
    pub fn log_output(&mut self, text: &str, level: RunLineLevel) {
        if text.is_empty() {
            return;
        }
        let Some(id) = self.active_run_id else {
            return;
        };
        if self.runs.append(id, text, level).is_some() {
            self.had_output = true;
            if self.card_state == ProgressCardState::Notice {
                self.card_state = ProgressCardState::Running;
            }
        }
    }

    /// Requests cancellation and opens the running card.
    pub fn cancel_run(&mut self) {
        if self.active_run_id.is_none() {
            return;
        }
        self.cancelling = true;
        if self.card_state == ProgressCardState::Notice {
            self.card_state = ProgressCardState::Running;
        }
    }

    pub fn finish_run(&mut self, kind: MacroFinishKind, message: &str) {
        use MacroFinishKind as Kind;
        let Some(id) = self.active_run_id.take() else {
            return;
        };
        self.cancelling = false;
        self.in_dialog = false;
        self.macro_started = false;

        let state = match kind {
            Kind::Applied => ProgressCardState::Applied,
            Kind::AppliedWithProblems(problems) => {
                self.problems = problems;
                ProgressCardState::Problems
            }
            Kind::Cancelled | Kind::Declined => ProgressCardState::Cancelled,
            Kind::Failed
            | Kind::Refused
            | Kind::Stopped
            | Kind::Lost
            | Kind::ValidationRefused
            | Kind::DocumentClosed
            | Kind::DocumentReloaded => ProgressCardState::Failed,
        };
        let said = match kind {
            Kind::Cancelled if message.is_empty() => {
                tr("automation-the-macro-was-cancelled-nothing")
            }
            Kind::ValidationRefused => {
                self.runs.note(id, message, RunLineLevel::HostError);
                tr("automation-its-validation-did-not-let")
            }
            Kind::DocumentClosed => tr("automation-its-document-was-closed-while"),
            Kind::DocumentReloaded => tr("automation-the-subtitles-were-reloaded-while"),
            Kind::Failed | Kind::Refused if message.is_empty() => {
                tr("automation-the-macro-s-changes-could")
            }
            _ => message.to_owned(),
        };
        let level = if state == ProgressCardState::Failed {
            RunLineLevel::HostError
        } else {
            RunLineLevel::HostInfo
        };
        self.runs.note(id, &said, level);
        self.runs.finish(id, state.as_str(), &said);
        let silent = kind == Kind::Declined || (kind == Kind::Applied && !self.had_output);
        self.card_state = if silent {
            ProgressCardState::Hidden
        } else {
            state
        };
        self.card_text = said;
    }

    pub fn dismiss_card(&mut self) {
        if self.active_run_id.is_none() {
            self.card_state = ProgressCardState::Hidden;
            self.card_text.clear();
        }
    }

    pub fn clear_runs(&mut self) -> Vec<i32> {
        let removed = self.runs.clear();
        if let Some(card_id) = self.card_run_id
            && removed.contains(&card_id)
            && self.active_run_id != Some(card_id)
        {
            self.card_run_id = None;
            self.card_state = ProgressCardState::Hidden;
            self.card_text.clear();
        }
        removed
    }

    pub fn run(&self, id: i32) -> Option<&AutomationRun> {
        self.runs.run(id)
    }

    pub fn filtered_lines(
        &self,
        run_id: i32,
        level_limit: i32,
        filter: &str,
    ) -> AutomationRunLines {
        let mut lines = AutomationRunLines::new();
        lines.set_run(&self.runs, run_id);
        lines.set_level_limit(&self.runs, level_limit);
        lines.set_filter_text(&self.runs, filter);
        lines
    }
}
