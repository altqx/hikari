use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{App, Context, Entity};
use hikari_automation::{
    AutomationManager, MacroApplyFailure, RunLineLevel, RunOutcome, ScriptHostState,
    apply_macro_result, dependency_validations, macro_snapshot_of, read_karaoke_report,
    script_file_name, set_staged_script_resolution, snapshot_for_macro,
};
use hikari_document::CommandRefusal;
use hikari_lua_protocol::MacroResult;
use hikari_shell::{CommandCaller, DocumentSessionEntity, I18nHandle, WorkspaceHandle};

use super::requested::{FinishedRun, MacroOutcome, add_to_log};
use super::services::{show_status, status_shown};
use super::{
    ActiveRun, AutomationRuntime, AutomationRuntimeEvent, MacroNotice, RunOrigin,
    active_project_root, active_session, document_title, limit_megabytes, megabytes, tr, tr_args,
};
use crate::karaoke_report;
use crate::progress::MacroFinishKind;

const REPORT_SHOWN_FOR: Duration = Duration::from_secs(10);

fn refusal_text(failure: &MacroApplyFailure) -> &'static str {
    match failure.refusal {
        Some(CommandRefusal::StaleRevision) => "automation-the-document-changed-while-the",
        Some(CommandRefusal::Protected) => "automation-the-protected-reference-can-t",
        _ => "automation-the-macro-s-changes-could",
    }
}

fn set_locked(session: &Entity<DocumentSessionEntity>, locked: bool, cx: &mut App) {
    session.update(cx, |entity, cx| {
        entity.update_session(cx, |session| session.set_read_only(locked));
        cx.notify();
    });
}

/// Starts the next validation of `run`, or the macro itself once every one has agreed.
fn start_step(manager: &AutomationManager, run: &mut ActiveRun) -> bool {
    while let Some(validation) = run.validations.get(run.step) {
        let ready = manager
            .host(&validation.path)
            .is_some_and(|host| host.state() == ScriptHostState::Ready);
        if ready {
            run.active = validation.path.clone();
            return manager.validate(&validation.path, validation.ordinal, &run.snapshot);
        }
        run.step += 1;
    }
    run.active = run.path.clone();
    i32::try_from(run.ordinal)
        .is_ok_and(|ordinal| manager.run(&run.path, ordinal, &run.snapshot, true))
}

impl AutomationRuntime {
    pub(super) fn start(
        &mut self,
        path: &str,
        ordinal: usize,
        origin: RunOrigin,
        replaying: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.running() || self.manager.busy() {
            return false;
        }
        let Some(macro_name) = self.macro_name(path, ordinal) else {
            return false;
        };
        let caller = CommandCaller::current(cx);
        let Some(session) = active_session(cx) else {
            self.last_message = tr(cx, "automation-open-a-document-to-run");
            cx.emit(AutomationRuntimeEvent::Changed);
            return false;
        };
        hikari_shell::commit_pending_edits(cx);
        let snapshot = session.update(cx, |entity, cx| {
            entity.update_session(cx, snapshot_for_macro)
        });
        let Ok(snapshot) = snapshot else {
            self.last_message = tr(cx, "automation-the-line-being-edited-can");
            cx.emit(AutomationRuntimeEvent::Changed);
            return false;
        };
        let mut run = ActiveRun {
            serial: session.read(cx).session().serial(),
            session: session.downgrade(),
            snapshot,
            path: path.to_owned(),
            ordinal,
            macro_name,
            origin,
            document: cx
                .try_global::<WorkspaceHandle>()
                .and_then(|workspace| workspace.0.read(cx).active_document()),
            log: String::new(),
            answers: None,
            project_root: active_project_root(cx),
            dialogs: Arc::new(Mutex::new(Vec::new())),
            replaying,
            replay_changed: false,
            cancelled_at_dialog: Arc::new(AtomicBool::new(false)),
            validations: dependency_validations(&self.manager.scripts(), path),
            step: 0,
            active: path.to_owned(),
            resolution: None,
            declined: false,
        };
        set_locked(&session, true, cx);
        for validation in &run.validations {
            self.note_caller(&validation.path, caller);
        }
        self.note_caller(path, caller);
        if !start_step(&self.manager, &mut run) {
            set_locked(&session, false, cx);
            self.report_too_large(&run, cx);
            return false;
        }
        let document = document_title(&session, cx);
        self.progress
            .begin_run(&run.macro_name, script_file_name(path), &document);
        self.last_message.clear();
        self.last_macro = Some((path.to_owned(), ordinal));
        self.run = Some(run);
        self.start_card_clock(cx);
        self.refresh(cx);
        true
    }

    fn report_too_large(&mut self, run: &ActiveRun, cx: &mut Context<Self>) -> bool {
        let host = self.manager.host(&run.active);
        let Some(size) = host.and_then(|host| host.refused_size()) else {
            return false;
        };
        self.last_message = tr_args(
            cx,
            "automation-can-t-run-on-this-44f0c9a8",
            &[
                ("arg1", run.macro_name.clone()),
                ("arg2", megabytes(size)),
                ("arg3", limit_megabytes()),
            ],
        );
        cx.emit(AutomationRuntimeEvent::Notice(MacroNotice {
            error: true,
            title: tr(cx, run.origin.notice_title()),
            text: self.last_message.clone(),
            details: Some(tr(cx, "automation-run-the-macro-on-a")),
            edit: None,
        }));
        true
    }

    pub fn force_stop_offered(&self) -> bool {
        if let Some(task) = &self.task {
            return task.host().force_stop_available();
        }
        self.run
            .as_ref()
            .and_then(|run| self.manager.host(&run.active))
            .is_some_and(|host| host.force_stop_available())
    }

    pub fn force_stop_run(&mut self) -> bool {
        if let Some(task) = &self.task {
            return task.host().force_stop();
        }
        self.run
            .as_ref()
            .is_some_and(|run| self.manager.force_stop(&run.active))
    }

    pub(super) fn release_document(&mut self, cx: &mut Context<Self>) {
        let session = self.run.take().and_then(|run| run.session.upgrade());
        if let Some(session) = session {
            set_locked(&session, false, cx);
        }
    }

    pub(super) fn step_finished(
        &mut self,
        outcome: RunOutcome,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let Some(mut run) = self.run.take() else {
            return;
        };
        let mut outcome = outcome;
        if outcome == RunOutcome::Ok && run.step < run.validations.len() {
            if let Some(resolution) = run.resolution {
                set_staged_script_resolution(&mut run.snapshot.info, resolution);
            }
            run.step += 1;
            if start_step(&self.manager, &mut run) {
                self.run = Some(run);
                return;
            }
            outcome = if self.report_too_large(&run, cx) {
                RunOutcome::Failed
            } else {
                RunOutcome::HelperLost
            };
        }
        self.finish(run, outcome, message, cx);
    }

    fn finish(
        &mut self,
        mut run: ActiveRun,
        outcome: RunOutcome,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.card_tick = None;
        self.close_dialog(cx);
        self.withdraw_services(cx);
        let session = run.session.upgrade();
        if let Some(session) = &session {
            set_locked(session, false, cx);
        }
        let (kind, text) = match outcome {
            RunOutcome::Ok => {
                let result = self.manager.host(&run.path).and_then(|h| h.last_result());
                match (session, result) {
                    (Some(session), _) if session.read(cx).session().serial() != run.serial => {
                        (MacroFinishKind::DocumentReloaded, String::new())
                    }
                    (Some(session), Some(result)) => self.apply(&session, &mut run, &result, cx),
                    (None, _) => (MacroFinishKind::DocumentClosed, String::new()),
                    (Some(_), None) => (MacroFinishKind::Refused, String::new()),
                }
            }
            RunOutcome::Failed => (MacroFinishKind::Failed, message),
            RunOutcome::Cancelled if run.declined => (MacroFinishKind::Declined, String::new()),
            RunOutcome::Cancelled => (MacroFinishKind::Cancelled, String::new()),
            RunOutcome::NotValid => {
                if run.origin != RunOrigin::Menu {
                    let name = script_file_name(&run.active).to_owned();
                    cx.emit(AutomationRuntimeEvent::Notice(MacroNotice {
                        error: true,
                        title: tr(cx, run.origin.notice_title()),
                        text: tr_args(
                            cx,
                            "automation-validation-lua-script-failed",
                            &[("arg1", name)],
                        ),
                        details: Some(message.clone()).filter(|why| !why.is_empty()),
                        edit: None,
                    }));
                }
                (MacroFinishKind::ValidationRefused, message)
            }
            RunOutcome::HelperLost => (
                MacroFinishKind::Lost,
                tr(cx, "automation-the-script-s-helper-ended"),
            ),
            RunOutcome::ForceStopped => (
                MacroFinishKind::Stopped,
                tr(cx, "automation-the-macro-was-force-stopped"),
            ),
        };
        let dialogs =
            std::mem::take(&mut *run.dialogs.lock().unwrap_or_else(PoisonError::into_inner));
        if matches!(outcome, RunOutcome::Ok | RunOutcome::Failed)
            && !run.cancelled_at_dialog.load(Ordering::SeqCst)
        {
            let alias = format!("{}:{}", script_file_name(&run.path), run.ordinal);
            self.repeat.record_completed_run(
                run.path.clone(),
                run.ordinal,
                run.macro_name.clone(),
                alias,
                dialogs.clone(),
                false,
            );
        }
        let id = self.progress.run_id();
        self.progress.finish_run(kind, &text);
        self.last_message = self.progress.card_text().to_owned();
        let message = match kind {
            MacroFinishKind::Applied
            | MacroFinishKind::AppliedWithProblems(_)
            | MacroFinishKind::Declined
            | MacroFinishKind::ValidationRefused => String::new(),
            _ => self.last_message.clone(),
        };
        let mut log = run.log;
        if !message.is_empty() {
            if !log.is_empty() && !log.ends_with('\n') {
                add_to_log(&mut log, "\n");
            }
            add_to_log(&mut log, &message);
        }
        let finished = Rc::new(FinishedRun {
            run: id,
            outcome: MacroOutcome::of(kind),
            message,
            log,
            script: run.path,
            macro_name: run.macro_name,
            document: run.document,
            dialogs,
        });
        let valid = kind != MacroFinishKind::ValidationRefused;
        self.approved_script_ran(&finished, valid, cx);
        cx.emit(AutomationRuntimeEvent::RunFinished(finished));
        if self.pending_locale_reload && !self.running() {
            self.reload_for_locale(cx);
        }
    }

    fn apply(
        &mut self,
        session: &Entity<DocumentSessionEntity>,
        run: &mut ActiveRun,
        result: &MacroResult,
        cx: &mut Context<Self>,
    ) -> (MacroFinishKind, String) {
        let applied = session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| {
                if run.resolution.is_some() && s.revision() == run.snapshot.revision {
                    run.snapshot.info = macro_snapshot_of(s.document(), s.selection()).info;
                }
                apply_macro_result(s, &run.snapshot, result, &run.macro_name, "")
            })
        });
        if let Err(failure) = applied {
            return (MacroFinishKind::Refused, tr(cx, refusal_text(&failure)));
        }
        let Some(report) = read_karaoke_report(&result.report) else {
            return (MacroFinishKind::Applied, String::new());
        };
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            let runtime = i18n.read(cx).runtime();
            let summary = karaoke_report::summary(runtime, &report);
            let details = karaoke_report::details(runtime, &report);
            self.show_for_a_while(&summary, cx);
            self.progress.note(&details, RunLineLevel::HostInfo);
        }
        let kind = match usize::try_from(report.problems) {
            Ok(problems) if problems > 0 => MacroFinishKind::AppliedWithProblems(problems),
            _ => MacroFinishKind::Applied,
        };
        (kind, String::new())
    }

    fn show_for_a_while(&self, text: &str, cx: &mut Context<Self>) {
        show_status(text, cx);
        let shown = status_shown(cx);
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(REPORT_SHOWN_FOR).await;
            cx.update(|cx| {
                if status_shown(cx) == shown {
                    show_status("", cx);
                }
            });
        })
        .detach();
    }
}
