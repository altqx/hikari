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
    RunLineLevel, RunOutcome, TemplatePreviewWindow, TemplaterRun, apply_macro_result,
    measure_service_handler, read_karaoke_report, snapshot_for_macro,
};
use hikari_document::{CommandRefusal, DocumentId, DocumentSession, SessionSerial};
use hikari_hss::HssId;
use hikari_hss_generate::{LuaPermission, lua_codes, permission_to_try};
use hikari_hss_session::HssBinding;
use hikari_lua_protocol::MacroSnapshot;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, DraftFlushHook, HssLua, I18nHandle,
    LocaleChanged, LogSeverity, LuaTrustGlobal, MediaSessionChanged, MediaSessionHandle,
    PluginContent, PreviewSource, ServiceRegistryGlobal, SettingsChanged, SettingsHandle,
    VideoChange, WindowDocumentChanged, WorkspaceChanged, WorkspaceHandle, allow_hss_lua,
    allow_hss_lua_codes, hide_from_video, hss_lua_permission, log_line, lua_trust, lua_trust_given,
    media_session_in, plugin_content, shell_window_of, show_on_video, show_panel,
    show_status_message_in, waiting_hss_lua,
};
use hikari_subtitle::LineId;

use crate::hss_templates::{HssPreview, HssTemplates};
use crate::karaoke_report;
use crate::run_log::open_run;
use crate::runtime::{AutomationRuntime, AutomationRuntimeHandle, MediaAnswers, TemplaterRunEnd};
use crate::template_editor::{PANEL_TEMPLATE_EDITOR, TemplateEditorController};
use crate::template_presets::PluginKaraokePreset;

const STATUS_TIME: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateEditorEvent {
    /// The templates, the preview or the last run changed.
    Changed,
    /// What the preview shows on the video changed.
    VideoChanged,
}

/// How far a templater run is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TemplateRunProgress {
    pub percent: Option<f64>,
    pub stopping: bool,
}

/// One per shell window: the template editor's controller and the document it edits. Its window's
/// views keep it alive.
pub struct TemplateEditor {
    window: Option<WindowId>,
    controller: TemplateEditorController,
    preview: Rc<RefCell<PreviewPort>>,
    results: mpsc::UnboundedSender<FromHelper>,
    session: Option<Entity<DocumentSessionEntity>>,
    document: Option<DocumentId>,
    /// Stands in for `session` while that is a `.hss`.
    hss: Option<HssTemplates>,
    run: Option<ApplyRun>,
    commit_timer: Timer,
    preview_timer: Timer,
    video_changes: u64,
    on_video: Option<OnVideo>,
    follows_media: bool,
    flush_hook: Option<u64>,
    _results: Task<()>,
    follows_workspace: bool,
    follows_i18n: bool,
    _session_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

/// A templater run on a document, which is read-only until the run ends.
struct ApplyRun {
    runner: KaraokePreviewRunner,
    session: WeakEntity<DocumentSessionEntity>,
    document: SessionSerial,
    snapshot: MacroSnapshot,
    progress: TemplateRunProgress,
    logged_as: Option<i32>,
}

/// What the change last put on the video was made from.
#[derive(PartialEq)]
struct OnVideo {
    document: SessionSerial,
    changes: u64,
    window: TemplatePreviewWindow,
}

fn media_time(window: WindowId, cx: &App) -> (i64, bool) {
    media_session_in(window, cx).map_or((0, false), |media| {
        let media = media.read(cx);
        let time_ms = media
            .current_frame()
            .and_then(|frame| media.timeline().ms_at_frame(frame))
            .unwrap_or(0);
        (time_ms, media.is_playing())
    })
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
    Progress(f64),
    Logged(String, RunLineLevel),
    Applied(TemplaterRun),
}

type PreviewDone = Box<dyn FnOnce(PreviewRun)>;

struct PreviewPort {
    runner: KaraokePreviewRunner,
    results: mpsc::UnboundedSender<FromHelper>,
    waiting: Option<(u64, PreviewDone)>,
    runs: u64,
    hss: Option<HssPreview>,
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
        let mut snapshot = snapshot.clone();
        if let Some(hss) = &self.hss {
            hss.prepare(&mut snapshot);
        }
        self.runner.run(
            snapshot,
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

fn templater_runner(
    window: Option<WindowId>,
    cx: &mut Context<TemplateEditor>,
) -> KaraokePreviewRunner {
    let windows = cx.default_global::<TemplateEditorWindows>();
    let runner = KaraokePreviewRunner::new(
        windows.helper.clone(),
        windows.shared_include.to_string_lossy(),
    );
    let services = cx.try_global::<ServiceRegistryGlobal>();
    let measure = measure_service_handler(
        services.map(|s| Arc::clone(s.text_measure())),
        services.map(|s| Arc::clone(s.glyph_outlines())),
    );
    let runtime = cx.try_global::<AutomationRuntimeHandle>();
    runner.set_service_handler(match runtime.zip(window) {
        Some((runtime, window)) => {
            let runtime = runtime.0.read(cx);
            runtime.templater_services(measure, window, cx)
        }
        None => measure,
    });
    runner
}

fn preview_runner(
    results: mpsc::UnboundedSender<FromHelper>,
    window: Option<WindowId>,
    cx: &mut Context<TemplateEditor>,
) -> KaraokePreviewRunner {
    let runner = templater_runner(window, cx);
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
pub(crate) struct TemplateEditorWindows {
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
        Self::try_of_id(window.window_handle().window_id(), cx)
    }

    pub(crate) fn try_of_id(window: gpui::WindowId, cx: &App) -> Option<Entity<Self>> {
        Self::in_window(shell_window_of(window, cx)?, cx)
    }

    /// The template editor of the window that has the keyboard.
    pub fn active(cx: &App) -> Option<Entity<Self>> {
        Self::in_window(shell_window_of(cx.active_window()?.window_id(), cx)?, cx)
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
            runner: preview_runner(results.clone(), window, cx),
            results: results.clone(),
            waiting: None,
            runs: 0,
            hss: None,
        }));
        controller.set_templater(Some(preview.clone()));
        let mut subscriptions = vec![
            cx.observe_global::<WorkspaceHandle>(Self::follow_globals),
            cx.observe_global::<I18nHandle>(Self::follow_globals),
            cx.observe_global::<MediaSessionHandle>(Self::follow_globals),
            cx.observe_global::<LuaTrustGlobal>(|this, cx| {
                this.edit(cx, |c, session| c.trust_changed(session));
            }),
            cx.observe_global::<HssLua>(Self::hss_trust_changed),
            cx.observe_global::<PluginContent>(Self::follow_plugin_presets),
            cx.on_release(|this, cx| {
                this.take_off_video(cx);
                if let Some(run) = this.run.take() {
                    run.release_document(cx);
                    run.log_end(&cancelled(cx), cx);
                }
            }),
        ];
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subscriptions.push(
                cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                    if event.full_reload || event.changed_ids.contains(&ids::TRUST_FOLDERS) {
                        this.hss_trust_changed(cx);
                    }
                }),
            );
        }
        let mut this = Self {
            window,
            controller,
            preview,
            results,
            session: None,
            document: None,
            hss: None,
            run: None,
            commit_timer: Timer::default(),
            preview_timer: Timer::default(),
            video_changes: 0,
            on_video: None,
            follows_media: false,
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
        if !self.follows_media
            && let Some(media) = self.window.and_then(|window| media_session_in(window, cx))
        {
            self.follows_media = true;
            self._subscriptions.push(cx.subscribe(
                &media,
                |this, _, event: &MediaSessionChanged, cx| {
                    let plays_on = event.frame_changed && this.shows_playback(cx);
                    if !event.preview_changed && !plays_on {
                        this.push_to_video(cx);
                        this.follow_media(cx);
                    }
                },
            ));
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
            self._subscriptions.push(cx.subscribe(
                &workspace,
                |this, _, event: &WorkspaceChanged, cx| {
                    if matches!(event, WorkspaceChanged::Reference(_)) {
                        this.follow_reference(cx);
                        this.after_change(cx);
                    }
                },
            ));
            let session = workspace.read(cx).active_session_in(window);
            self.bind_session(session, cx);
        }
    }

    /// The reference may be shown in another window than the active one; it can't be edited there.
    fn follow_reference(&mut self, cx: &App) {
        let shown_as_reference = cx
            .try_global::<WorkspaceHandle>()
            .zip(self.window)
            .is_some_and(|(workspace, window)| {
                let workspace = workspace.0.read(cx);
                workspace.reference().is_some()
                    && workspace.reference() == workspace.active_in(window)
            });
        let current = self.controller.current();
        let included = self
            .hss
            .as_ref()
            .zip(current)
            .is_some_and(|(hss, line)| hss.is_included(line));
        self.controller
            .set_editable(!shown_as_reference && !included);
    }

    fn hss_trust_changed(&mut self, cx: &mut Context<Self>) {
        if self.hss.is_some() {
            self.edit(cx, |c, session| c.trust_changed(session));
        }
    }

    /// Takes over what changed in the `.hss` since the last edit.
    fn follow_hss(&mut self, cx: &mut App) {
        let real = self.session.as_ref().map(|s| s.read(cx).session());
        let Some(real) = real.filter(|real| HssBinding::of(real.document()).is_some()) else {
            if self.hss.take().is_some() {
                self.controller.set_trusted_by_host(None);
                self.controller.set_makes_lines_live(false);
                self.preview.borrow_mut().hss = None;
            }
            return;
        };
        let hss = self.hss.get_or_insert_with(HssTemplates::new);
        self.controller.set_makes_lines_live(true);
        if self.controller.shown() && hss.follow(real, self.controller.current()) {
            self.preview.borrow_mut().hss = Some(hss.preview(real));
        }
        let waiting = self.document.and_then(|id| waiting_hss_lua(id, cx));
        let trusted = waiting.is_none_or(|waiting| waiting.templates == 0);
        self.controller.set_trusted_by_host(Some(trusted));
        self.follow_reference(cx);
    }

    /// Writes the edits of the templates into `real`. The user's own code may run when all of the file's could
    /// before, and none of the file's names becomes a part of it.
    fn write_hss(
        hss: &mut HssTemplates,
        controller: &mut TemplateEditorController,
        document: Option<DocumentId>,
        real: &mut DocumentSession,
        cx: &mut App,
    ) {
        let is_own = controller.take_host_trust();
        if !hss.has_edits() {
            return;
        }
        let binding = |real: &DocumentSession| HssBinding::of(real.document()).cloned();
        let before = is_own.then(|| binding(real)).flatten();
        if !hss.write(real) {
            return;
        }
        let Some(((document, before), after)) = document.zip(before).zip(binding(real)) else {
            return;
        };
        cx.defer(move |cx| {
            let permission = hss_lua_permission(document, cx);
            let own = permission_to_try(&permission, before.blocks(), after.blocks());
            if matches!(own, Some(LuaPermission::Only(_))) {
                allow_hss_lua_codes(document, lua_codes(after.blocks()), cx);
            }
        });
    }

    pub fn controller(&self) -> &TemplateEditorController {
        &self.controller
    }

    /// What the editor works on: the window's document, or the templates of a `.hss` as Lines.
    pub fn session<'a>(&'a self, cx: &'a App) -> Option<&'a DocumentSession> {
        let real = self.session.as_ref()?;
        let hss = self.hss.as_ref().map(|hss| &hss.session);
        Some(hss.unwrap_or_else(|| real.read(cx).session()))
    }

    /// Whether the templates make their Lines on their own, without a click on Apply.
    pub fn makes_lines_live(&self) -> bool {
        self.hss.is_some()
    }

    /// The number the Grid gives the Line that the preview is made for.
    pub fn source_number(&self, cx: &App) -> usize {
        let row = self.session.as_ref().zip(self.controller.source());
        row.and_then(|(real, line)| real.read(cx).document().row(line))
            .map_or(0, |row| row + 1)
    }

    /// Selects the template of a `.hss` block.
    pub fn show_block(&mut self, block: &HssId, cx: &mut Context<Self>) -> bool {
        self.follow_hss(cx);
        let line = self.hss.as_ref().and_then(|hss| hss.line_of(block));
        if line.is_some() {
            self.edit(cx, |c, session| c.set_current(line, session));
        }
        line.is_some()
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
                let _ = this.update(cx, |this, cx| {
                    let Some(hss) = &mut this.hss else {
                        this.controller.commit(session);
                        return;
                    };
                    this.controller.commit(&mut hss.session);
                    Self::write_hss(hss, &mut this.controller, this.document, session, cx);
                });
            });
            session.update(cx, |s, _| s.add_before_history_move_hook(commit))
        });
        self._session_sub = session.as_ref().map(|session| {
            cx.subscribe(session, |this, _, _: &DocumentSessionChanged, cx| {
                this.edit(cx, TemplateEditorController::refresh);
                this.follow_media(cx);
            })
        });
        let workspace = cx.try_global::<WorkspaceHandle>();
        self.document = workspace
            .zip(session.as_ref())
            .and_then(|(workspace, session)| workspace.0.read(cx).document_of(session));
        self.session = session;
        self.hss = None;
        self.follow_hss(cx);
        self.follow_reference(cx);
        if self.session.is_some() {
            self.edit(cx, TemplateEditorController::refresh);
            self.follow_media(cx);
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
        let changes = self.edit(cx, |c, session| c.set_shown(shown, session));
        if changes.is_none() {
            self.controller.set_shown_without_document(shown);
        } else if shown && self.hss.is_some() {
            self.edit(cx, TemplateEditorController::refresh);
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
        self.follow_hss(cx);
        let controller = &mut self.controller;
        let out = if let Some(hss) = &mut self.hss {
            let out = f(controller, &mut hss.session);
            let document = self.document;
            session.update(cx, |s, cx| {
                s.update_session_with(cx, |s, cx| {
                    Self::write_hss(hss, controller, document, s, cx);
                });
            });
            out
        } else {
            session.update(cx, |s, cx| s.update_session(cx, |s| f(controller, s)))
        };
        self.after_change(cx);
        Some(out)
    }

    /// Lets the document's Lua run, here and in Node effects.
    pub fn trust_document(&mut self, cx: &mut Context<Self>) {
        if let (Some(_), Some(document)) = (&self.hss, self.document) {
            allow_hss_lua(document, cx);
            return;
        }
        self.edit(cx, |c, session| c.trust_document(session));
        lua_trust_given(cx);
    }

    /// Runs the templater on the document, with every pending edit in it.
    pub fn apply(&mut self, selected_only: bool, cx: &mut Context<Self>) {
        if self.start_run(selected_only, cx).is_none() {
            return;
        }
        let Some(run) = &self.run else {
            return;
        };
        let results = self.results.clone();
        run.runner.on_progress(Arc::new(move |percent| {
            let _ = results.unbounded_send(FromHelper::Progress(percent));
        }));
        let results = self.results.clone();
        run.runner.on_logged(Arc::new(move |text, level| {
            let _ = results.unbounded_send(FromHelper::Logged(text, level));
        }));
        let results = self.results.clone();
        run.runner.apply(
            selected_only,
            run.snapshot.clone(),
            Box::new(move |run| {
                let _ = results.unbounded_send(FromHelper::Applied(run));
            }),
        );
        run.runner.set_script(BUILTIN_KARAOKE_TEMPLATER);
    }

    fn start_run(&mut self, selected_only: bool, cx: &mut Context<Self>) -> Option<()> {
        if self.run.is_some()
            || self.makes_lines_live()
            || self.edit(cx, |c, session| c.ready_to_apply(selected_only, session)) != Some(true)
        {
            return None;
        }
        let session = self.session.clone()?;
        let (snapshot, document) = session.update(cx, |s, cx| {
            cx.notify();
            s.update_session(cx, |s| {
                let snapshot = snapshot_for_macro(s).ok()?;
                s.set_read_only(true);
                Some((snapshot, s.serial()))
            })
        })?;
        self.run = Some(ApplyRun {
            runner: templater_runner(self.window, cx),
            session: session.downgrade(),
            document,
            snapshot,
            progress: TemplateRunProgress::default(),
            logged_as: in_run_log(cx, |runtime, cx| {
                let name = KaraokePreviewRunner::applied_macro(selected_only);
                runtime.begin_templater_run(name, &session, cx)
            }),
        });
        self.controller.run_started(document);
        self.after_change(cx);
        Some(())
    }

    /// Stops the templater run; the document stays as it was.
    pub fn stop_run(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &mut self.run {
            run.progress.stopping = true;
            run.runner.stop();
            cx.emit(TemplateEditorEvent::Changed);
            cx.notify();
        }
    }

    /// The progress of the templater run on this document, while there is one.
    pub fn run_progress(&self) -> Option<TemplateRunProgress> {
        let run = self.run.as_ref().filter(|_| self.controller.applying())?;
        Some(run.progress)
    }

    fn run_finished(&mut self, ran: TemplaterRun, cx: &mut Context<Self>) {
        let Some(run) = self.run.take() else {
            return;
        };
        run.release_document(cx);
        let document = run.document;
        let mut written = None;
        let (ended, text_id) = match ran.outcome {
            RunOutcome::Ok => match run.write(&ran, cx) {
                Ok(report) => {
                    written = show_report(&report, self.window, cx);
                    self.edit(cx, |c, session| {
                        c.applied(&report, Some(document), session);
                    });
                    ("applied", None)
                }
                Err(refused) => ("refused", Some(refused)),
            },
            RunOutcome::Failed | RunOutcome::NotValid => ("failed", None),
            RunOutcome::Cancelled | RunOutcome::ForceStopped => ("cancelled", None),
            RunOutcome::HelperLost => ("lost", Some("automation-the-script-s-helper-ended")),
        };
        let text = text_id.map_or(ran.message, |id| text_of(id, cx));
        let end = match ended {
            "applied" => written.unwrap_or_else(TemplaterRunEnd::applied),
            "cancelled" => cancelled(cx),
            _ => TemplaterRunEnd::Failed(text.clone()),
        };
        run.log_end(&end, cx);
        self.edit(cx, |c, session| {
            c.run_ended(
                ended,
                &text,
                run.logged_as.unwrap_or_default(),
                document,
                session,
            );
        });
    }

    /// Opens the Automation panel of this window at a run in its log.
    pub fn show_run(run_id: i32, window: &mut Window, cx: &mut App) {
        if let Some(runtime) = cx.try_global::<AutomationRuntimeHandle>() {
            let runtime = runtime.0.clone();
            open_run(run_id, &runtime, window, cx);
        }
    }

    /// Makes `line` the active line of the document.
    pub fn show_line(&self, line: LineId, cx: &mut Context<Self>) {
        if let Some(session) = self.session.clone() {
            session.update(cx, |s, cx| s.navigate_to(line, cx));
        }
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
            FromHelper::Progress(percent) => {
                if let Some(run) = &mut self.run {
                    run.progress.percent = Some(percent);
                    let run_id = run.logged_as.unwrap_or_default();
                    in_run_log(cx, |runtime, cx| {
                        runtime
                            .progress_mut()
                            .runs_mut()
                            .set_progress(run_id, percent);
                        cx.notify();
                    });
                    cx.emit(TemplateEditorEvent::Changed);
                    cx.notify();
                }
            }
            FromHelper::Logged(text, level) => {
                if let Some(run_id) = self.run.as_ref().and_then(|run| run.logged_as) {
                    in_run_log(cx, |runtime, cx| {
                        runtime
                            .progress_mut()
                            .runs_mut()
                            .append(run_id, &text, level);
                        cx.notify();
                    });
                }
            }
            FromHelper::Applied(run) => self.run_finished(run, cx),
        }
    }

    /// Previews again when what a template can ask of the video or audio changed, once playback stops.
    fn follow_media(&mut self, cx: &mut Context<Self>) {
        let Some(window) = self.window.filter(|window| !media_time(*window, cx).1) else {
            return;
        };
        let media = MediaAnswers::of_window(window, cx);
        if media != *self.controller.media() {
            self.edit(cx, |c, session| c.media_changed(media, session));
        }
    }

    /// Whether the video plays inside the time its preview was made for.
    fn shows_playback(&self, cx: &App) -> bool {
        let shown = self.window.zip(self.on_video.as_ref());
        shown.is_some_and(|(window, shown)| {
            let (time_ms, playing) = media_time(window, cx);
            playing && (shown.window.from_ms..shown.window.to_ms).contains(&time_ms)
        })
    }

    /// Puts the previewed lines on the video, or takes them off it.
    fn push_to_video(&mut self, cx: &mut Context<Self>) {
        let session = self.session.clone();
        let now = self
            .window
            .zip(session.as_ref())
            .and_then(|(window, session)| {
                let hss = self.hss.as_ref().map(|hss| &hss.session);
                let session = hss.unwrap_or_else(|| session.read(cx).session());
                let (time_ms, playing) = media_time(window, cx);
                self.controller.video_preview(session).then(|| OnVideo {
                    document: session.serial(),
                    changes: self.controller.video_changed_count(),
                    window: self.controller.video_window(time_ms, playing, session),
                })
            });
        if now == self.on_video {
            return;
        }
        let (Some(window), Some(session), true) = (self.window, session, now.is_some()) else {
            self.take_off_video(cx);
            return;
        };
        self.on_video = now;
        let editor = cx.weak_entity();
        let of = session.downgrade();
        let change: VideoChange = Rc::new(move |document, cx| {
            let (time_ms, playing) = media_time(window, cx);
            editor
                .upgrade()
                .zip(of.upgrade())
                .and_then(|(editor, _)| {
                    let editor = editor.read(cx);
                    let session = editor.session(cx)?;
                    let controller = &editor.controller;
                    controller.video_document(document, time_ms, playing, session)
                })
                .unwrap_or_else(|| document.clone())
        });
        show_on_video(PreviewSource::TemplateEditor(window), &session, change, cx);
    }

    fn take_off_video(&mut self, cx: &mut App) {
        if self.on_video.take().is_some()
            && let Some(window) = self.window
        {
            hide_from_video(PreviewSource::TemplateEditor(window), cx);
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
        self.push_to_video(cx);
        cx.emit(TemplateEditorEvent::Changed);
        cx.notify();
    }
}

/// Opens the Template editor of the active window on a template of its `.hss`.
pub fn open_template_block(block: HssId, cx: &mut App) {
    show_panel(PANEL_TEMPLATE_EDITOR, cx);
    cx.defer(move |cx| {
        if let Some(editor) = TemplateEditor::active(cx) {
            editor.update(cx, |editor, cx| editor.show_block(&block, cx));
        }
    });
}

fn in_run_log<R>(
    cx: &mut App,
    f: impl FnOnce(&mut AutomationRuntime, &mut Context<AutomationRuntime>) -> R,
) -> Option<R> {
    let runtime = cx.try_global::<AutomationRuntimeHandle>()?.0.clone();
    Some(runtime.update(cx, f))
}

fn text_of(id: &str, cx: &App) -> String {
    cx.try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).get(id).into_owned())
        .unwrap_or_default()
}

fn cancelled(cx: &App) -> TemplaterRunEnd {
    TemplaterRunEnd::Cancelled(text_of("automation-the-macro-was-cancelled-nothing", cx))
}

fn show_report(report: &str, window: Option<WindowId>, cx: &mut App) -> Option<TemplaterRunEnd> {
    let report = read_karaoke_report(report)?;
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let runtime = i18n.read(cx).runtime();
    let summary = karaoke_report::summary(runtime, &report);
    let details = karaoke_report::details(runtime, &report);
    if let Some(window) = window {
        show_status_message_in(window, summary.clone(), STATUS_TIME, cx);
    }
    log_line(cx, LogSeverity::Info, "", details.clone());
    Some(TemplaterRunEnd::Applied {
        problems: report.problems > 0,
        summary,
        details,
    })
}

impl ApplyRun {
    fn log_end(&self, end: &TemplaterRunEnd, cx: &mut App) {
        if let Some(run_id) = self.logged_as {
            in_run_log(cx, |runtime, cx| {
                runtime.finish_templater_run(run_id, end, cx);
            });
        }
    }

    fn release_document(&self, cx: &mut App) {
        let _ = self.session.update(cx, |s, cx| {
            cx.notify();
            s.update_session(cx, |s| {
                if s.serial() == self.document {
                    s.set_read_only(false);
                }
            });
        });
    }

    /// Writes what the run made, as one undo step, and gives its report. A document that is still
    /// trusted stays so. The error is the id of the reason it can't be written.
    fn write(&self, ran: &TemplaterRun, cx: &mut App) -> Result<String, &'static str> {
        let result = ran
            .result
            .as_ref()
            .ok_or("automation-the-macro-s-changes-could")?;
        let trust = lua_trust(cx);
        let written = self.session.update(cx, |s, cx| {
            s.update_session(cx, |s| {
                if s.serial() != self.document {
                    return Err("automation-the-subtitles-were-reloaded-while");
                }
                let trusted = trust.borrow().trusts(s);
                apply_macro_result(s, &self.snapshot, result, &ran.macro_name, "").map_err(
                    |failure| match failure.refusal {
                        Some(CommandRefusal::StaleRevision) => {
                            "automation-the-document-changed-while-the"
                        }
                        Some(CommandRefusal::Protected) => {
                            "automation-the-protected-reference-can-t"
                        }
                        _ => "automation-the-macro-s-changes-could",
                    },
                )?;
                if trusted {
                    trust.borrow_mut().trust(s);
                }
                Ok(())
            })
        });
        match written {
            Ok(written) => written.map(|()| result.report.clone()),
            Err(_) => Err("automation-its-document-was-closed-while"),
        }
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
    use std::cell::Cell;
    use std::path::Path;
    use std::time::Instant;

    use gpui::{Empty, TestAppContext};
    use hikari_ass::{SaveOptions, encode_ass, load_ass};
    use hikari_document::SubtitleDocument;
    use hikari_hss_session::open_hss;
    use hikari_lua_protocol::{MacroDialogueLine, MacroResult};
    use hikari_seams::{Timecodes, VideoMetadata};
    use hikari_settings::{Defaults, SettingValue};
    use hikari_shell::{
        MediaSessionEntity, SettingsEntity, WorkspaceEntity, commit_pending_edits,
        document_on_video, hss_lua_codes, install_hss_lua, register_shell_window,
    };

    use super::*;
    use crate::runtime::AutomationRuntimeConfig;

    struct OneLineTemplater;

    impl KaraokeTemplaterPort for OneLineTemplater {
        fn available(&self) -> bool {
            true
        }

        fn preview(&mut self, snapshot: &MacroSnapshot, done: Box<dyn FnOnce(PreviewRun)>) {
            let source = snapshot.dialogues.iter().find(|d| d.effect == "karaoke");
            let made = source.map(|source| MacroDialogueLine {
                id: 0,
                generated_from: source.id,
                effect: "fx".to_owned(),
                text: "previewed".to_owned(),
                ..source.clone()
            });
            done(PreviewRun {
                result: Some(MacroResult {
                    dialogues: made.into_iter().collect(),
                    report: r#"{"report":"karaoke-templater"}"#.to_owned(),
                    ..MacroResult::default()
                }),
                error: String::new(),
            });
        }

        fn cancel_preview(&mut self) {}
    }

    #[gpui::test]
    fn the_preview_follows_the_video_unless_node_effects_shows_one(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(MediaSessionHandle(media.clone()));
        });
        media.update(cx, |media, cx| {
            let video = VideoMetadata::default();
            let timecodes = Timecodes::cfr(25, 1, 250);
            media.set_video(Some("/v/ep1.mkv".into()), video, timecodes, vec![0], cx);
        });
        let editor = open_window(cx);
        let document = workspace.update(cx, |w, cx| w.create_new_in(WindowId(0), cx));
        cx.run_until_parked();
        let session = workspace
            .read_with(cx, |w, _| w.session_entity(document))
            .expect("open");
        let script = b"[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,karaoke,{\\k50}Ha\n\
            Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\blur2}\n";
        session.update(cx, |s, cx| {
            let loaded =
                DocumentSession::new(SubtitleDocument::new(load_ass(script).document), false);
            s.replace_session(loaded, cx);
        });
        cx.run_until_parked();
        let on_video = |cx: &mut TestAppContext| {
            let plain = session.read_with(cx, |s, _| s.document().clone());
            let shown = cx.update(|cx| document_on_video(document, plain, cx));
            shown
                .lines()
                .map(|l| String::from_utf8_lossy(&l.text).into_owned())
                .collect::<String>()
        };

        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| {
                c.set_templater(Some(Rc::new(RefCell::new(OneLineTemplater))));
                c.trust_document(s);
                c.set_shown(true, s);
                c.set_preview_on_video(true);
                c.flush_preview_timer(s);
            });
        });
        assert!(on_video(cx).contains("previewed"));

        let changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&changes);
        cx.update(|cx| {
            cx.subscribe(&media, move |_, event: &MediaSessionChanged, _| {
                counted.set(counted.get() + u32::from(event.preview_changed));
            })
            .detach();
        });
        for (frame, plays, expected) in [(50, false, 1), (51, true, 2), (52, true, 2)] {
            media.update(cx, |media, cx| {
                media.show_video_frame(frame, frame * 40_000, plays, Instant::now(), cx);
            });
            cx.run_until_parked();
            assert_eq!(changes.get(), expected, "frame {frame}");
        }

        let node_effects = PreviewSource::NodeEffects(WindowId(0));
        let nothing: VideoChange = Rc::new(|_, _| SubtitleDocument::new(load_ass(b"").document));
        cx.update(|cx| show_on_video(node_effects, &session, nothing, cx));
        assert_eq!(on_video(cx), "");
        cx.update(|cx| hide_from_video(node_effects, cx));
        assert!(on_video(cx).contains("previewed"));

        editor.update(cx, |e, cx| e.edit(cx, |c, s| c.set_shown(false, s)));
        assert!(!on_video(cx).contains("previewed"));
    }

    #[gpui::test]
    fn a_new_video_or_new_keyframes_ask_for_the_preview_again(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(MediaSessionHandle(media.clone()));
        });
        let editor = open_window(cx);
        workspace.update(cx, |w, cx| w.create_new_in(WindowId(0), cx));
        cx.run_until_parked();
        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| {
                c.set_templater(Some(Rc::new(RefCell::new(OneLineTemplater))));
                c.set_shown(true, s);
                assert!(c.insert_template("template syl", s));
                c.trust_document(s);
            });
        });
        let previews = |cx: &mut TestAppContext| {
            editor.update(cx, |e, cx| {
                let waits = e.controller().preview_timer_active();
                e.edit(cx, |c, s| c.flush_preview_timer(s));
                waits
            })
        };
        assert!(previews(cx));
        assert!(!previews(cx));

        media.update(cx, |media, cx| {
            let timecodes = Timecodes::cfr(25, 1, 250);
            let video = VideoMetadata::default();
            media.set_video(Some("/v/ep1.mkv".into()), video, timecodes, vec![0], cx);
        });
        cx.run_until_parked();
        assert!(previews(cx));
        media.update(cx, |media, cx| media.set_keyframes(vec![0, 48], cx));
        cx.run_until_parked();
        assert!(previews(cx));
    }

    #[gpui::test]
    fn a_run_is_one_undo_step_and_the_document_is_read_only_only_while_it_runs(
        cx: &mut TestAppContext,
    ) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        let editor = open_window(cx);
        let document = workspace.update(cx, |w, cx| w.create_new_in(WindowId(0), cx));
        cx.run_until_parked();
        let session = workspace
            .read_with(cx, |w, _| w.session_entity(document))
            .expect("open");
        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| {
                c.set_templater(Some(Rc::new(RefCell::new(OneLineTemplater))));
                c.set_shown(true, s);
                assert!(c.insert_template("template syl", s));
                c.flush_preview_timer(s);
            });
        });
        let lines =
            |cx: &mut TestAppContext| session.read_with(cx, |s, _| s.document().lines().count());
        let read_only =
            |cx: &mut TestAppContext| session.read_with(cx, |s, _| s.session().is_read_only());
        let before = lines(cx);
        let ends = |outcome, cx: &mut TestAppContext| {
            editor.update(cx, |e, cx| {
                assert!(e.start_run(false, cx).is_some());
                let run = e.run.as_ref().expect("runs");
                let mut dialogues = run.snapshot.dialogues.clone();
                dialogues.push(MacroDialogueLine {
                    id: 0,
                    effect: "fx".to_owned(),
                    ..MacroDialogueLine::default()
                });
                assert!(e.session(cx).expect("open").is_read_only());
                let result = MacroResult {
                    dialogues,
                    info: run.snapshot.info.clone(),
                    styles: run.snapshot.styles.clone(),
                    ..MacroResult::default()
                };
                let run = TemplaterRun {
                    outcome,
                    macro_name: "Apply karaoke template".to_owned(),
                    result: (outcome == RunOutcome::Ok).then_some(result),
                    message: String::new(),
                };
                e.run_finished(run, cx);
            });
        };

        let runtime = cx.update(|cx| {
            let config = AutomationRuntimeConfig {
                helper_path: "no-helper".into(),
                shipped_dir: "no-scripts".into(),
                user_dir: None,
                behind_drive: None,
            };
            let runtime = cx.new(|cx| AutomationRuntime::new(config, None, cx));
            cx.set_global(AutomationRuntimeHandle(runtime.clone()));
            runtime
        });
        workspace.update(cx, |w, cx| {
            w.set_destination(document, Some("mine.ass".into()), cx);
            let other = w.create_new_in(WindowId(1), cx);
            w.set_active(other, cx);
            assert_ne!(w.active_document(), Some(document));
        });
        ends(RunOutcome::HelperLost, cx);
        assert!(!read_only(cx));
        assert_eq!(lines(cx), before);
        let run_id = editor.read_with(cx, |e, _| e.controller().outcome().expect("ended").run_id);
        runtime.read_with(cx, |rt, _| {
            let run = rt.progress().runs().run(run_id).expect("in the log");
            assert_eq!(run.state, "failed");
            assert_eq!(run.document, "mine.ass");
        });

        ends(RunOutcome::Ok, cx);
        assert!(!read_only(cx));
        editor.read_with(cx, |e, cx| {
            assert!(e.controller().trusted(e.session(cx).expect("open")));
        });
        assert_eq!(lines(cx), before + 1);
        session.update(cx, |s, cx| {
            assert!(s.update_session(cx, DocumentSession::undo))
        });
        assert_eq!(lines(cx), before);
    }

    fn open_window(cx: &mut TestAppContext) -> Entity<TemplateEditor> {
        cx.add_window(|_, _| Empty)
            .update(cx, |_, window, cx| {
                register_shell_window(window, cx);
                TemplateEditor::of(window, cx)
            })
            .expect("open")
    }

    #[gpui::test]
    fn the_templates_of_a_hss_follow_the_trusted_folders(cx: &mut TestAppContext) {
        const FILE: &str = "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Song]\n\n\
            [karaoke k7d4n2ce] 0:01 0:03\nstyle: Song\n~ 0 hi\n\n\
            [template t5k2m7qa]\nclass: syl\nstyle: Song\nbody:\n  {\\frz!syl.i!}\n";
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(SettingsHandle(settings.clone()));
            let any_folder = |_: &Path, cx: &App| {
                let settings = cx.global::<SettingsHandle>().0.read(cx);
                !settings.list(ids::TRUST_FOLDERS, WindowId(0)).is_empty()
            };
            install_hss_lua(any_folder, cx);
        });
        let editor = open_window(cx);
        workspace.update(cx, |w, cx| {
            let song = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
            let document = w.create_unsaved_in(WindowId(0), song, cx);
            w.set_destination(document, Some("folder/song.hss".into()), cx);
        });
        cx.run_until_parked();
        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| {
                c.set_templater(Some(Rc::new(RefCell::new(OneLineTemplater))));
                c.set_shown(true, s);
            });
        });
        for folders in [vec!["folder".to_owned()], vec![]] {
            let trusted = !folders.is_empty();
            settings.update(cx, |s, cx| {
                s.set(ids::TRUST_FOLDERS, SettingValue::List(folders), cx)
                    .expect("set");
            });
            editor.read_with(cx, |e, cx| {
                let session = e.session(cx).expect("bound");
                assert_eq!(e.controller().template_count(session), 1);
                assert_eq!(e.controller().trusted(session), trusted);
            });
        }
    }

    #[gpui::test]
    fn a_save_right_after_a_template_edit_in_an_hss_has_it_and_lets_its_lua_run(
        cx: &mut TestAppContext,
    ) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        let editor = open_window(cx);
        let file = b"HikariSub Source 1\n\n[style Default]\nfont: 60 Arial\n\n@b2b3c4d5 0 1\nstyle: Default\n> La la\n";
        let song = open_hss(file, None);
        let document = workspace.update(cx, |w, cx| {
            w.create_unsaved_in(WindowId(0), SubtitleDocument::new(song.document), cx)
        });
        cx.run_until_parked();
        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| {
                c.set_shown(true, s);
                assert!(c.insert_template("template syl", s));
            });
        });
        cx.run_until_parked();
        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| c.set_text("{\\frz!syl.i!}", s));
        });
        cx.update(|cx| assert!(hss_lua_codes(document, cx).is_empty()));

        workspace
            .update(cx, |w, cx| {
                w.prepare_save(document, Some("song.hss".into()), None, cx)
            })
            .expect("saves");
        cx.update(|cx| {
            assert_eq!(hss_lua_codes(document, cx).len(), 1);
            assert_eq!(waiting_hss_lua(document, cx), None);
        });
    }

    #[gpui::test]
    fn own_code_that_a_name_of_the_file_fills_in_asks_first(cx: &mut TestAppContext) {
        const FILE: &[u8] =
            b"HikariSub Source 1\nseed: a2b3c4d5\n\n[style Song]\nfont: 60 Arial\n\n\
            [karaoke k7d4n2ce] 0:01 0:03\nstyle: Song\nactor: os.time()\n~ 0 hi\n";
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        let editor = open_window(cx);
        let song = SubtitleDocument::new(open_hss(FILE, None).document);
        let document = workspace.update(cx, |w, cx| w.create_unsaved_in(WindowId(0), song, cx));
        cx.run_until_parked();
        editor.update(cx, |e, cx| {
            e.edit(cx, |c, s| c.set_shown(true, s));
            e.edit(cx, |c, s| assert!(c.insert_template("template syl", s)));
        });
        cx.run_until_parked();
        for (text, asks) in [("{\\frz!syl.i!}", false), ("{\\frz!$actor!}", true)] {
            editor.update(cx, |e, cx| {
                e.edit(cx, |c, s| {
                    c.set_text(text, s);
                    c.commit(s);
                });
            });
            cx.run_until_parked();
            cx.update(|cx| {
                assert_eq!(hss_lua_codes(document, cx).len(), 1, "{text}");
                assert_eq!(waiting_hss_lua(document, cx).is_some(), asks, "{text}");
            });
        }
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
            let saved = workspace
                .update(cx, |w, cx| {
                    w.prepare_save(document, Some("copy.ass".into()), None, cx)
                })
                .expect("saves");
            let file = encode_ass(&saved.snapshot.parts, SaveOptions::default());
            String::from_utf8_lossy(&file).into_owned()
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
