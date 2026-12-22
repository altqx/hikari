use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task};
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreviewRunner, KaraokeTemplaterPort, PreviewRun,
    SharedLuaTrust, measure_service_handler,
};
use hikari_document::{DocumentSession, SessionSerial};
use hikari_lua_protocol::MacroSnapshot;
use hikari_seams::{GlyphOutlinePort, TextMeasurePort};
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, DraftFlushHook, I18nEntity, LocaleChanged,
};

use crate::template_editor::TemplateEditorController;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateEditorEvent {
    /// The templates, the preview or the last run changed.
    Changed,
    /// What the preview shows on the video changed.
    VideoChanged,
    /// The user trusted the document's Lua.
    DocumentTrusted,
    /// Run the templater on the document now; every pending edit is in it.
    ApplyRequested { selected_only: bool },
}

/// One per shell window: the template editor's controller and the document it edits.
pub struct TemplateEditor {
    controller: TemplateEditorController,
    preview: Rc<RefCell<PreviewPort>>,
    session: Option<Entity<DocumentSessionEntity>>,
    commit_timer: Timer,
    preview_timer: Timer,
    video_changes: u64,
    flush_hook: Option<u64>,
    _results: Task<()>,
    _session_sub: Option<Subscription>,
    _i18n_sub: Subscription,
}

#[derive(Default)]
struct Timer {
    started: u64,
    task: Option<Task<()>>,
}

impl EventEmitter<TemplateEditorEvent> for TemplateEditor {}

enum FromHelper {
    Ready,
    Ran { run: u64, preview: PreviewRun },
}

type PreviewDone = Box<dyn FnOnce(PreviewRun)>;

struct PreviewPort {
    runner: KaraokePreviewRunner,
    results: mpsc::UnboundedSender<FromHelper>,
    waiting: Option<(u64, PreviewDone)>,
    runs: u64,
}

impl KaraokeTemplaterPort for PreviewPort {
    fn available(&self) -> bool {
        self.runner.ready()
    }

    fn preview(&mut self, snapshot: &MacroSnapshot, done: PreviewDone) {
        self.runs += 1;
        let run = self.runs;
        self.waiting = Some((run, done));
        let results = self.results.clone();
        self.runner.run(
            snapshot.clone(),
            Box::new(move |preview| {
                let _ = results.unbounded_send(FromHelper::Ran { run, preview });
            }),
        );
    }

    fn cancel_preview(&mut self) {
        self.waiting = None;
        self.runner.cancel();
    }
}

impl PreviewPort {
    fn finished(&mut self, run: u64, preview: PreviewRun) {
        if let Some((_, done)) = self.waiting.take_if(|(waiting, _)| *waiting == run) {
            done(preview);
        }
    }
}

/// Where the Lua helper is and what it measures text with.
pub struct TemplaterHelper {
    pub helper: PathBuf,
    pub shared_include: PathBuf,
    pub text_measure: Option<Arc<dyn TextMeasurePort>>,
    pub glyph_outlines: Option<Arc<dyn GlyphOutlinePort>>,
}

impl TemplateEditor {
    pub fn new(
        helper: TemplaterHelper,
        trust: SharedLuaTrust,
        i18n: &Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (results, mut from_helper) = mpsc::unbounded();
        let runner =
            KaraokePreviewRunner::new(helper.helper, helper.shared_include.to_string_lossy());
        runner.set_service_handler(measure_service_handler(
            helper.text_measure,
            helper.glyph_outlines,
        ));
        let ready = results.clone();
        runner.on_ready_changed(Arc::new(move || {
            let _ = ready.unbounded_send(FromHelper::Ready);
        }));
        let preview = Rc::new(RefCell::new(PreviewPort {
            runner,
            results,
            waiting: None,
            runs: 0,
        }));
        let mut controller = TemplateEditorController::new(trust);
        controller.set_editable(true);
        controller.set_templater(Some(preview.clone()));
        controller.set_i18n_runtime(i18n.read(cx).runtime());
        Self {
            controller,
            preview,
            session: None,
            commit_timer: Timer::default(),
            preview_timer: Timer::default(),
            video_changes: 0,
            flush_hook: None,
            _results: cx.spawn(async move |this, cx| {
                while let Some(message) = from_helper.next().await {
                    if this.update(cx, |this, cx| this.heard(message, cx)).is_err() {
                        break;
                    }
                }
            }),
            _session_sub: None,
            _i18n_sub: cx.subscribe(i18n, |this, i18n, _: &LocaleChanged, cx| {
                this.controller.set_i18n_runtime(i18n.read(cx).runtime());
                this.after_change(cx);
            }),
        }
    }

    pub fn controller(&self) -> &TemplateEditorController {
        &self.controller
    }

    pub fn session<'a>(&self, cx: &'a App) -> Option<&'a DocumentSession> {
        self.session.as_ref().map(|s| s.read(cx).session())
    }

    /// Follows the window's document; a pending edit goes into the old one first.
    pub fn bind_session(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        if self.session == session {
            return;
        }
        self.edit(cx, |c, s| c.commit(s));
        if let (Some(old), Some(hook)) = (&self.session, self.flush_hook.take()) {
            old.update(cx, |s, _| s.remove_before_history_move_hook(hook));
        }
        self.flush_hook = session.as_ref().map(|session| {
            let this = cx.weak_entity();
            let commit: DraftFlushHook = Arc::new(move |session, cx| {
                let _ = this.update(cx, |this, _| this.controller.commit(session));
            });
            session.update(cx, |s, _| s.add_before_history_move_hook(commit))
        });
        self._session_sub = session.as_ref().map(|session| {
            cx.subscribe(session, |this, _, _: &DocumentSessionChanged, cx| {
                this.edit(cx, TemplateEditorController::refresh);
            })
        });
        self.session = session;
        if self.session.is_some() {
            self.edit(cx, TemplateEditorController::refresh);
        } else {
            self.controller.document_closed();
            self.after_change(cx);
        }
    }

    /// Whether the panel is on screen. The templater starts with the first time it is.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if shown {
            self.preview
                .borrow()
                .runner
                .set_script(BUILTIN_KARAOKE_TEMPLATER);
        }
        if self
            .edit(cx, |c, session| c.set_shown(shown, session))
            .is_none()
        {
            self.controller.set_shown_without_document(shown);
        }
    }

    /// Runs `f` on the controller and the document, then restarts the waits before a commit and a
    /// preview that `f` asked for.
    pub fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut TemplateEditorController, &mut DocumentSession) -> R,
    ) -> Option<R> {
        let session = self.session.clone()?;
        let controller = &mut self.controller;
        let out = session.update(cx, |s, cx| s.update_session(cx, |s| f(controller, s)));
        self.after_change(cx);
        Some(out)
    }

    /// Lets the document's Lua run.
    pub fn trust_document(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, |c, session| c.trust_document(session));
        cx.emit(TemplateEditorEvent::DocumentTrusted);
    }

    /// Asks for a templater run with every pending edit in the document.
    pub fn apply(&mut self, selected_only: bool, cx: &mut Context<Self>) {
        if self.edit(cx, |c, session| c.ready_to_apply(selected_only, session)) == Some(true) {
            cx.emit(TemplateEditorEvent::ApplyRequested { selected_only });
        }
    }

    pub fn run_started(&mut self, document: SessionSerial, cx: &mut Context<Self>) {
        self.controller.run_started(document);
        self.after_change(cx);
    }

    /// Takes the report of a templater run that finished on `document`.
    pub fn applied(&mut self, report: &str, document: SessionSerial, cx: &mut Context<Self>) {
        self.edit(cx, |c, session| c.applied(report, Some(document), session));
    }

    pub fn run_ended(
        &mut self,
        ended: &str,
        text: &str,
        run_id: i32,
        document: SessionSerial,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, |c, session| {
            c.run_ended(ended, text, run_id, document, session);
        });
    }

    fn heard(&mut self, message: FromHelper, cx: &mut Context<Self>) {
        match message {
            FromHelper::Ready => {
                self.edit(cx, TemplateEditorController::refresh);
            }
            FromHelper::Ran { run, preview } => {
                self.preview.borrow_mut().finished(run, preview);
                self.edit(cx, |c, session| c.poll_completions(session));
            }
        }
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        let c = &self.controller;
        self.commit_timer.follow(
            c.commit_timer_active(),
            c.commit_timer_starts(),
            c.commit_delay_ms(),
            TemplateEditorController::flush_commit_timer,
            cx,
        );
        self.preview_timer.follow(
            c.preview_timer_active(),
            c.preview_timer_starts(),
            c.preview_delay_ms(),
            |c, session| c.flush_preview_timer(session),
            cx,
        );
        let video_changes = self.controller.video_changed_count();
        if video_changes != self.video_changes {
            self.video_changes = video_changes;
            cx.emit(TemplateEditorEvent::VideoChanged);
        }
        cx.emit(TemplateEditorEvent::Changed);
        cx.notify();
    }
}

impl Timer {
    fn follow(
        &mut self,
        active: bool,
        started: u64,
        delay_ms: u32,
        fire: fn(&mut TemplateEditorController, &mut DocumentSession),
        cx: &Context<TemplateEditor>,
    ) {
        if !active {
            self.task = None;
        } else if self.task.is_none() || self.started != started {
            self.started = started;
            self.task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay_ms.into()))
                    .await;
                let _ = this.update(cx, |this, cx| this.edit(cx, fire));
            }));
        }
    }
}
