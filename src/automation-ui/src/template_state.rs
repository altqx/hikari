use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Global, Subscription, Task, WeakEntity,
    Window,
};
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreviewRunner, KaraokeTemplaterPort, PreviewRun,
    measure_service_handler,
};
use hikari_document::{DocumentSession, SessionSerial};
use hikari_lua_protocol::MacroSnapshot;
use hikari_settings::WindowId;
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, DraftFlushHook, I18nHandle, LocaleChanged,
    LuaTrustGlobal, PluginContent, ServiceRegistryGlobal, WindowDocumentChanged, WorkspaceHandle,
    lua_trust, lua_trust_given, plugin_content, shell_window_of,
};

use crate::template_editor::TemplateEditorController;
use crate::template_presets::PluginKaraokePreset;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateEditorEvent {
    /// The templates, the preview or the last run changed.
    Changed,
    /// What the preview shows on the video changed.
    VideoChanged,
    /// Run the templater on the document now; every pending edit is in it.
    ApplyRequested { selected_only: bool },
}

/// One per shell window: the template editor's controller and the document it edits. Its window's
/// views keep it alive.
pub struct TemplateEditor {
    window: Option<WindowId>,
    controller: TemplateEditorController,
    preview: Rc<RefCell<PreviewPort>>,
    session: Option<Entity<DocumentSessionEntity>>,
    commit_timer: Timer,
    preview_timer: Timer,
    video_changes: u64,
    flush_hook: Option<u64>,
    _results: Task<()>,
    follows_workspace: bool,
    follows_i18n: bool,
    _session_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Default)]
struct Timer {
    started: u64,
    task: Option<Task<()>>,
}

impl EventEmitter<TemplateEditorEvent> for TemplateEditor {}

enum FromHelper {
    Ready,
    Ran { run: u64, preview: Box<PreviewRun> },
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
                let _ = results.unbounded_send(FromHelper::Ran {
                    run,
                    preview: Box::new(preview),
                });
            }),
        );
    }

    fn cancel_preview(&mut self) {
        self.waiting = None;
        self.runner.cancel();
    }
}

fn preview_runner(
    results: mpsc::UnboundedSender<FromHelper>,
    cx: &mut Context<TemplateEditor>,
) -> KaraokePreviewRunner {
    let windows = cx.default_global::<TemplateEditorWindows>();
    let runner = KaraokePreviewRunner::new(
        windows.helper.clone(),
        windows.shared_include.to_string_lossy(),
    );
    let services = cx.try_global::<ServiceRegistryGlobal>();
    runner.set_service_handler(measure_service_handler(
        services.map(|s| Arc::clone(s.text_measure())),
        services.map(|s| Arc::clone(s.glyph_outlines())),
    ));
    runner.on_ready_changed(Arc::new(move || {
        let _ = results.unbounded_send(FromHelper::Ready);
    }));
    runner
}

impl PreviewPort {
    fn finished(&mut self, run: u64, preview: PreviewRun) {
        if let Some((_, done)) = self.waiting.take_if(|(waiting, _)| *waiting == run) {
            done(preview);
        }
    }
}

#[derive(Default)]
struct TemplateEditorWindows {
    open: HashMap<WindowId, WeakEntity<TemplateEditor>>,
    helper: PathBuf,
    shared_include: PathBuf,
}

impl Global for TemplateEditorWindows {}

/// Sets the Lua helper that previews run in, for the windows opened after this.
pub fn set_up_template_editor(helper: PathBuf, shared_include: PathBuf, cx: &mut App) {
    let windows = cx.default_global::<TemplateEditorWindows>();
    windows.helper = helper;
    windows.shared_include = shared_include;
}

impl TemplateEditor {
    /// The template editor of the shell window that `window` belongs to, created on first use. A
    /// window that belongs to none gets one that never has a document.
    pub fn of(window: &Window, cx: &mut App) -> Entity<Self> {
        let shell = shell_window_of(window.window_handle().window_id(), cx);
        if let Some(editor) = shell.and_then(|shell| Self::in_window(shell, cx)) {
            return editor;
        }
        let editor = cx.new(|cx| Self::new(shell, cx));
        if let Some(shell) = shell {
            let open = &mut cx.default_global::<TemplateEditorWindows>().open;
            open.retain(|_, editor| editor.upgrade().is_some());
            open.insert(shell, editor.downgrade());
        }
        editor
    }

    /// Like [`Self::of`], without creating one.
    pub fn try_of(window: &Window, cx: &App) -> Option<Entity<Self>> {
        Self::in_window(shell_window_of(window.window_handle().window_id(), cx)?, cx)
    }

    fn in_window(shell: WindowId, cx: &App) -> Option<Entity<Self>> {
        let windows = cx.try_global::<TemplateEditorWindows>()?;
        windows.open.get(&shell)?.upgrade()
    }

    fn new(window: Option<WindowId>, cx: &mut Context<Self>) -> Self {
        let (results, mut from_helper) = mpsc::unbounded();
        let mut controller = TemplateEditorController::new(lua_trust(cx));
        controller.set_editable(true);
        let preview = Rc::new(RefCell::new(PreviewPort {
            runner: preview_runner(results.clone(), cx),
            results,
            waiting: None,
            runs: 0,
        }));
        controller.set_templater(Some(preview.clone()));
        let subscriptions = vec![
            cx.observe_global::<WorkspaceHandle>(Self::follow_globals),
            cx.observe_global::<I18nHandle>(Self::follow_globals),
            cx.observe_global::<LuaTrustGlobal>(|this, cx| {
                this.edit(cx, |c, session| c.trust_changed(session));
            }),
            cx.observe_global::<PluginContent>(Self::follow_plugin_presets),
        ];
        let mut this = Self {
            window,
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
            follows_workspace: false,
            follows_i18n: false,
            _session_sub: None,
            _subscriptions: subscriptions,
        };
        this.follow_globals(cx);
        this.follow_plugin_presets(cx);
        this
    }

    fn follow_plugin_presets(&mut self, cx: &mut Context<Self>) {
        let presets = plugin_content(cx).karaoke_presets.into_iter();
        let presets = presets.map(|preset| PluginKaraokePreset {
            plugin_name: preset.plugin_name,
            file: preset.file,
            bytes: None,
        });
        self.controller.set_plugin_presets(presets.collect());
        cx.notify();
    }

    fn follow_globals(&mut self, cx: &mut Context<Self>) {
        if !self.follows_i18n
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self.follows_i18n = true;
            self.controller.set_i18n_runtime(i18n.read(cx).runtime());
            self._subscriptions
                .push(cx.subscribe(&i18n, |this, i18n, _: &LocaleChanged, cx| {
                    this.controller.set_i18n_runtime(i18n.read(cx).runtime());
                    this.after_change(cx);
                }));
        }
        if !self.follows_workspace
            && let Some(window) = self.window
            && let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone())
        {
            self.follows_workspace = true;
            self._subscriptions.push(cx.subscribe(
                &workspace,
                move |this, _, event: &WindowDocumentChanged, cx| {
                    if event.window == window {
                        this.bind_session(event.session.clone(), cx);
                    }
                },
            ));
            let session = workspace.read(cx).active_session_in(window);
            self.bind_session(session, cx);
        }
    }

    pub fn controller(&self) -> &TemplateEditorController {
        &self.controller
    }

    pub fn session<'a>(&self, cx: &'a App) -> Option<&'a DocumentSession> {
        self.session.as_ref().map(|s| s.read(cx).session())
    }

    /// Follows the window's document; a pending edit goes into the old one first.
    fn bind_session(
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

    /// Lets the document's Lua run, here and in Node effects.
    pub fn trust_document(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, |c, session| c.trust_document(session));
        lua_trust_given(cx);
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
                self.preview.borrow_mut().finished(run, *preview);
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

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_ass::{SaveOptions, encode_ass};
    use hikari_shell::{WorkspaceEntity, commit_pending_edits, register_shell_window};

    use super::*;

    fn open_window(cx: &mut TestAppContext) -> Entity<TemplateEditor> {
        cx.add_window(|_, _| Empty)
            .update(cx, |_, window, cx| {
                register_shell_window(window, cx);
                TemplateEditor::of(window, cx)
            })
            .expect("open")
    }

    #[gpui::test]
    fn a_save_or_close_right_after_an_edit_includes_it_in_that_windows_document(
        cx: &mut TestAppContext,
    ) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        let first = open_window(cx);
        let second = open_window(cx);
        let documents = workspace.update(cx, |w, cx| {
            [WindowId(0), WindowId(1)].map(|window| w.create_new_in(window, cx))
        });
        cx.run_until_parked();

        second.update(cx, |e, cx| {
            assert_eq!(
                e.edit(cx, |c, s| c.insert_template("template syl", s)),
                Some(true)
            );
            e.edit(cx, |c, s| c.set_text("{\\blur2}", s));
        });
        let [one, two] = documents.map(|document| {
            let session = workspace
                .read_with(cx, |w, _| w.session_entity(document))
                .expect("open");
            let saved = session
                .update(cx, |s, cx| s.prepare_save_with_flush(cx))
                .expect("saves");
            String::from_utf8_lossy(&encode_ass(&saved.parts, SaveOptions::default())).into_owned()
        });
        assert!(two.contains("template syl,{\\blur2}"));
        assert!(!one.contains("template syl"));
        first.read_with(cx, |e, cx| {
            let session = e.session(cx).expect("bound");
            assert_eq!(e.controller().template_count(session), 0);
        });

        let edited = workspace
            .read_with(cx, |w, _| w.session_entity(documents[1]))
            .expect("open");
        edited.update(cx, |s, cx| {
            let content = s.session().content_id();
            s.mark_saved(content, cx);
        });
        second.update(cx, |e, cx| e.edit(cx, |c, s| c.set_text("{\\blur3}", s)));
        assert!(!edited.read_with(cx, |s, _| s.is_dirty()));
        cx.update(commit_pending_edits);
        assert!(edited.read_with(cx, |s, _| s.is_dirty()));
    }
}
