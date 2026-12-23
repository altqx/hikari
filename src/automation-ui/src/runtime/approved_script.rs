use std::path::PathBuf;
use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{Context, WeakEntity};
use hikari_document::atomic_write;
use hikari_lua_protocol::ScriptState;
use hikari_shell::{CommandCaller, DocumentSessionEntity};

use super::{AutomationRuntime, FinishedRun, RunOrigin, active_session, tr};

/// A script an AI agent wrote, whose text the user approved for one run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovedScript {
    pub folder: PathBuf,
    pub file: String,
    pub text: String,
    /// The first macro when there is no name.
    pub macro_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptNotStarted {
    Busy,
    NoDocument,
    NotSaved,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ApprovedScriptEnd {
    LoadFailed(String),
    NoSuchMacro,
    /// Another document became active while the script loaded.
    OtherDocument,
    /// The user stopped it before its macro started, in the user's language.
    Cancelled(String),
    /// The macro couldn't start on the document, and why.
    NotStarted(String),
    /// The script's own check, or one it depends on, refused the selection.
    NotValid(Rc<FinishedRun>),
    Ran(Rc<FinishedRun>),
}

pub(super) struct ApprovedRun {
    path: String,
    macro_name: String,
    session: WeakEntity<DocumentSessionEntity>,
    run: Option<i32>,
    stopping: bool,
    done: oneshot::Sender<ApprovedScriptEnd>,
}

impl AutomationRuntime {
    /// Saves and loads `script`, runs its macro once it is ready, and unloads it after. The file is
    /// refused when its content isn't the approved text.
    pub fn run_approved_script(
        &mut self,
        script: ApprovedScript,
        cx: &mut Context<Self>,
    ) -> Result<oneshot::Receiver<ApprovedScriptEnd>, ScriptNotStarted> {
        if self.approved.is_some() || self.running() || self.manager.busy() {
            return Err(ScriptNotStarted::Busy);
        }
        let session = active_session(cx).ok_or(ScriptNotStarted::NoDocument)?;
        let file = script.folder.join(&script.file);
        let saved = std::fs::create_dir_all(&script.folder).is_ok()
            && atomic_write(&file, script.text.as_bytes(), None).is_ok();
        if !saved {
            return Err(ScriptNotStarted::NotSaved);
        }
        let path = file.to_string_lossy().into_owned();
        self.listed.approve_once(&path, script.text.as_bytes());
        self.note_caller(&path, CommandCaller::Api);
        self.manager.unload(&path);
        self.manager.load(&path);
        if self.manager.host(&path).is_none() {
            self.listed.end_approval();
            return Err(ScriptNotStarted::NotSaved);
        }
        let (done, ended) = oneshot::channel();
        self.approved = Some(ApprovedRun {
            path,
            macro_name: script.macro_name,
            session: session.downgrade(),
            run: None,
            stopping: false,
            done,
        });
        self.refresh(cx);
        Ok(ended)
    }

    /// Cancels the approved script, and ends its helper when it doesn't stop by itself in time.
    pub fn stop_approved_script(&mut self, cx: &mut Context<Self>) {
        let Some(waiting) = self.approved.as_mut() else {
            return;
        };
        waiting.stopping = true;
        if waiting.run.is_none() {
            let why = tr(cx, "automation-the-macro-was-cancelled-nothing");
            self.end_approved_script(ApprovedScriptEnd::Cancelled(why), cx);
            return;
        }
        self.cancel_run(cx);
        self.force_stop_run();
    }

    pub(super) fn force_stop_offered_for(&mut self, path: &str) {
        let stopping = self.approved.as_ref().is_some_and(|w| w.stopping);
        if stopping && self.run.as_ref().is_some_and(|run| run.active == path) {
            self.force_stop_run();
        }
    }

    pub(super) fn continue_approved_script(&mut self, cx: &mut Context<Self>) {
        let Some(waiting) = self.approved.as_ref().filter(|w| w.run.is_none()) else {
            return;
        };
        let path = waiting.path.clone();
        let Some(script) = self.scripts.iter().find(|script| script.path == path) else {
            self.end_approved_script(ApprovedScriptEnd::LoadFailed(String::new()), cx);
            return;
        };
        match script.state {
            ScriptState::Loading => return,
            ScriptState::LoadFailed => {
                let host = self.manager.host(&path);
                let error = host.map(|host| host.last_error()).unwrap_or_default();
                self.end_approved_script(ApprovedScriptEnd::LoadFailed(error), cx);
                return;
            }
            _ => {}
        }
        let mut macros = script.info.macros.iter();
        let wanted = macros
            .position(|entry| waiting.macro_name.is_empty() || entry.name == waiting.macro_name);
        let Some(ordinal) = wanted else {
            self.end_approved_script(ApprovedScriptEnd::NoSuchMacro, cx);
            return;
        };
        if waiting.session.upgrade() != active_session(cx) {
            self.end_approved_script(ApprovedScriptEnd::OtherDocument, cx);
            return;
        }
        let caller = CommandCaller::current(cx);
        cx.set_global(CommandCaller::Api);
        let started = self.start(&path, ordinal, RunOrigin::Menu, false, cx);
        cx.set_global(caller);
        if !started {
            let why = self.last_message.clone();
            self.end_approved_script(ApprovedScriptEnd::NotStarted(why), cx);
            return;
        }
        let run = self.progress.run_id();
        if let Some(waiting) = self.approved.as_mut() {
            waiting.run = Some(run);
        }
    }

    pub(super) fn approved_script_ran(
        &mut self,
        finished: &Rc<FinishedRun>,
        valid: bool,
        cx: &mut Context<Self>,
    ) {
        let run = self.approved.as_ref().and_then(|waiting| waiting.run);
        if run != Some(finished.run) {
            return;
        }
        let end = if valid {
            ApprovedScriptEnd::Ran
        } else {
            ApprovedScriptEnd::NotValid
        };
        self.end_approved_script(end(Rc::clone(finished)), cx);
    }

    fn end_approved_script(&mut self, end: ApprovedScriptEnd, cx: &mut Context<Self>) {
        let Some(ended) = self.approved.take() else {
            return;
        };
        self.listed.end_approval();
        let _ = ended.done.send(end);
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = this.update(cx, |rt, cx| {
                let again = rt.approved.as_ref().is_some_and(|w| w.path == ended.path);
                if !again {
                    rt.unload(&ended.path, cx);
                }
            });
        });
    }
}
