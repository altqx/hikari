use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter, Global,
    Subscription, Task,
};
use hikari_document::{DocumentId, DocumentSession, SessionSerial, SubtitleDocument};
use hikari_i18n::I18n;
use hikari_node_effects::sync_plugin_nodes_from_provider;
use hikari_seams::{BlockedNodePlugin, NodePluginProvider, Point2D};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveDocumentChanged, CommandAvailability, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, DraftFlushHook, I18nHandle, LocaleChanged, LuaTrustGlobal,
    MediaSessionChanged, MediaSessionHandle, PointPickCallback, PreviewSource, ProjectsHandle,
    ServiceRegistryGlobal, ToastAction, ToastButton, ToastHandle, ToastLevel, VideoChange,
    VideoOverlayRegistry, WorkspaceHandle, document_project, hide_from_video, lua_trust,
    lua_trust_given, show_on_video,
};
use hikari_subtitle::LineId;

use crate::controller::{Confirmation, NodeEffectsController};
use crate::text::{tr, tr_args, tr_count};

pub const COMMAND_NODE_EFFECTS: &str = "GLOBAL_NODE_EFFECTS";

const PREVIEW_DELAY: Duration = Duration::from_millis(150);
const COMMIT_DELAY: Duration = Duration::from_millis(800);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// What the Node effects mode panels and the window around them react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeEffectsEvent {
    /// Node effects mode was entered (`true`) or left (`false`); the layout owner rearranges panels.
    ModeChanged(bool),
    /// The graph, selection, sources or preview changed.
    Changed,
    /// Pan the Graph canvas so this node is in the middle.
    CentreOn(String),
    /// Show and focus the Source lines panel.
    SourcesRequested,
    /// Open the Manage library dialog.
    ManageLibrary,
    /// Focus the Graph canvas.
    FocusGraph,
}

/// One per window: the Node effects controller, the document it edits and whether the mode is on.
pub struct NodeEffects {
    controller: NodeEffectsController,
    session: Option<Entity<DocumentSessionEntity>>,
    document: Option<DocumentId>,
    mode_on: bool,
    graph_panels: usize,
    commit_task: Option<Task<()>>,
    timed_edits: u64,
    preview_task: Option<Task<()>>,
    timed_previews: u64,
    poll_task: Option<Task<()>>,
    shown_on_video: Option<OnVideo>,
    attached: Attached,
    _subscriptions: Vec<Subscription>,
    _session_sub: Option<Subscription>,
    flush_hook: Option<u64>,
    pick: Option<VideoPick>,
    picks: u64,
}

struct VideoPick {
    serial: u64,
    registry_id: u64,
    nodes: Vec<String>,
    document: Option<DocumentId>,
    _escape: Subscription,
}

#[derive(PartialEq)]
struct OnVideo {
    document: SessionSerial,
    preview: (u64, Option<LineId>, bool),
}

#[derive(Default)]
struct Attached {
    workspace: bool,
    i18n: bool,
    media: bool,
    projects: bool,
}

impl EventEmitter<NodeEffectsEvent> for NodeEffects {}

/// Global handle to the window's [`NodeEffects`].
#[derive(Clone)]
pub struct NodeEffectsHandle(pub Entity<NodeEffects>);

impl Global for NodeEffectsHandle {}

impl NodeEffects {
    /// The shared Node effects state, created on first use; it binds to the workspace, media,
    /// i18n and service globals whenever they are installed.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(handle) = cx.try_global::<NodeEffectsHandle>() {
            return handle.0.clone();
        }
        let entity = cx.new(Self::new);
        cx.set_global(NodeEffectsHandle(entity.clone()));
        entity
    }

    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<NodeEffectsHandle>().map(|h| h.0.clone())
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let mut controller = NodeEffectsController::new();
        controller.set_editable(true);
        controller.set_i18n(current_i18n(cx));
        controller.set_trust(lua_trust(cx));
        let started = Instant::now();
        controller.set_compare_clock(Box::new(move || started.elapsed().as_millis() as i64));
        let subscriptions = vec![
            cx.observe_global::<WorkspaceHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<I18nHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<MediaSessionHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<ProjectsHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<ServiceRegistryGlobal>(|this, cx| this.attach_services(cx)),
            cx.observe_global::<LuaTrustGlobal>(|this, cx| {
                this.with_document(cx, NodeEffectsController::trust_changed);
            }),
            cx.observe_self(|this, cx| {
                this.drop_stale_pick(cx);
                this.push_video_preview(cx);
            }),
            cx.on_release(|this, cx| this.end_pick(cx)),
        ];
        let mut this = Self {
            controller,
            session: None,
            document: None,
            mode_on: false,
            graph_panels: 0,
            commit_task: None,
            timed_edits: 0,
            preview_task: None,
            timed_previews: 0,
            poll_task: None,
            shown_on_video: None,
            attached: Attached::default(),
            _subscriptions: subscriptions,
            _session_sub: None,
            flush_hook: None,
            pick: None,
            picks: 0,
        };
        this.attach_services(cx);
        this.attach_globals(cx);
        this
    }

    fn attach_services(&mut self, cx: &mut Context<Self>) {
        let Some(services) = cx.try_global::<ServiceRegistryGlobal>() else {
            return;
        };
        self.controller
            .set_measure(Some(Arc::clone(services.0.text_measure())));
        self.controller
            .set_glyphs(Some(Arc::clone(services.0.glyph_outlines())));
        let lua = Arc::clone(services.0.lua_node_executor());
        self.controller
            .set_lua_factory(Some(Box::new(move || Arc::clone(&lua))));
        self.media_changed(cx);
    }

    fn media_changed(&mut self, cx: &mut Context<Self>) {
        let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let timeline = media.read(cx).timeline();
        let fps = timeline.timecodes().frames_per_second().unwrap_or(0.0);
        let identity = timeline
            .audio()
            .map(|audio| format!("{:?} {audio:?}", timeline.audio_path()));
        let audio = identity.and_then(|identity| {
            let services = cx.try_global::<ServiceRegistryGlobal>()?;
            Some((Arc::clone(services.0.audio_peaks()), identity))
        });
        self.controller.set_video_fps(fps);
        if self.controller.set_audio_port(audio)
            && self.controller.shown()
            && let Some(session) = &self.session
        {
            self.controller.run_preview_sync(session.read(cx).session());
        }
        self.after_change(cx);
    }

    fn project_changed(&mut self, cx: &mut Context<Self>) {
        let project = self
            .document
            .and_then(|document| document_project(document, cx));
        self.controller
            .set_project_folder(project.as_ref().map(|project| project.root.as_path()));
        cx.emit(NodeEffectsEvent::Changed);
        cx.notify();
    }

    fn attach_globals(&mut self, cx: &mut Context<Self>) {
        if !self.attached.i18n
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self.controller.set_i18n(current_i18n(cx));
            self._subscriptions
                .push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                    this.controller.set_i18n(current_i18n(cx));
                    cx.emit(NodeEffectsEvent::Changed);
                    cx.notify();
                }));
            self.attached.i18n = true;
        }
        if !self.attached.media
            && let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone())
        {
            self._subscriptions.push(cx.subscribe(
                &media,
                |this, media, event: &MediaSessionChanged, cx| {
                    if event.clock_changed || event.timeline_changed {
                        let ms = media.read(cx).position_ms(Instant::now());
                        this.video_time_changed(ms, cx);
                    }
                    if event.timeline_changed {
                        this.media_changed(cx);
                    }
                },
            ));
            self.attached.media = true;
            self.media_changed(cx);
        }
        if !self.attached.projects
            && let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone())
        {
            self._subscriptions
                .push(cx.observe(&projects, |this, _, cx| this.project_changed(cx)));
            self.attached.projects = true;
        }
        if !self.attached.workspace
            && let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone())
        {
            self._subscriptions.push(cx.subscribe(
                &workspace,
                |this, _, event: &ActiveDocumentChanged, cx| {
                    this.document = event.current;
                    this.project_changed(cx);
                    this.bind_session(event.session.clone(), cx);
                },
            ));
            self.attached.workspace = true;
            self.document = workspace.read(cx).active_document();
            self.project_changed(cx);
            let session = workspace.read(cx).active_session_entity();
            self.bind_session(session, cx);
        }
    }

    pub fn controller(&self) -> &NodeEffectsController {
        &self.controller
    }

    /// Mutates the controller without touching the document, for view-only state like selection.
    pub fn controller_mut(&mut self, cx: &mut Context<Self>) -> &mut NodeEffectsController {
        cx.notify();
        &mut self.controller
    }

    pub fn session_entity(&self) -> Option<&Entity<DocumentSessionEntity>> {
        self.session.as_ref()
    }

    pub fn document<'a>(&self, cx: &'a App) -> Option<&'a SubtitleDocument> {
        self.session.as_ref().map(|s| s.read(cx).document())
    }

    pub fn has_document(&self) -> bool {
        self.session.is_some()
    }

    /// Whether Node effects mode is on.
    pub fn mode_on(&self) -> bool {
        self.mode_on
    }

    /// Whether Node effects mode can be entered now: a file is open.
    pub fn can_enter(&self) -> bool {
        self.mode_on || self.session.is_some()
    }

    /// Enters or leaves Node effects mode, committing a pending graph edit first.
    pub fn set_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.mode_on || (on && self.session.is_none()) {
            return;
        }
        self.commit(cx);
        self.mode_on = on;
        self.sync_shown(cx);
        cx.emit(NodeEffectsEvent::ModeChanged(on));
        if on {
            cx.emit(NodeEffectsEvent::FocusGraph);
        }
        cx.notify();
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        let on = !self.mode_on;
        self.set_mode(on, cx);
    }

    /// Called by a Graph panel while it is open, so the preview runs outside Node effects mode too.
    pub fn graph_panel_opened(&mut self, cx: &mut Context<Self>) {
        self.graph_panels += 1;
        self.sync_shown(cx);
    }

    pub fn graph_panel_closed(&mut self, cx: &mut Context<Self>) {
        self.graph_panels = self.graph_panels.saturating_sub(1);
        self.sync_shown(cx);
    }

    pub fn request(&mut self, event: NodeEffectsEvent, cx: &mut Context<Self>) {
        cx.emit(event);
    }

    fn sync_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.mode_on || self.graph_panels > 0;
        if shown == self.controller.shown() {
            return;
        }
        match self.session.clone() {
            Some(session) => {
                let controller = &mut self.controller;
                session.update(cx, |s, cx| {
                    s.update_session(cx, |sess| controller.set_shown(shown, Some(sess)));
                });
            }
            None => self.controller.set_shown(shown, None),
        }
        self.after_change(cx);
    }

    fn bind_session(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        if self.session.as_ref().map(Entity::entity_id) == session.as_ref().map(Entity::entity_id) {
            return;
        }
        self.commit(cx);
        if let (Some(old), Some(hook)) = (&self.session, self.flush_hook.take()) {
            old.update(cx, |s, _| s.remove_before_history_move_hook(hook));
        }
        self.session = session.clone();
        self.flush_hook = session.as_ref().map(|session| {
            let this = cx.weak_entity();
            let commit: DraftFlushHook = Arc::new(move |session, cx| {
                let _ = this.update(cx, |this, _| this.controller.commit(session));
            });
            session.update(cx, |s, _| s.add_before_history_move_hook(commit))
        });
        self._session_sub = session.as_ref().map(|entity| {
            cx.subscribe(entity, |this, _, event: &DocumentSessionChanged, cx| {
                if event.diff.document || event.diff.selection || event.diff.history {
                    this.refresh(cx);
                }
            })
        });
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        match &self.session {
            Some(session) => self.controller.refresh(session.read(cx).session()),
            None => self.controller.document_closed(),
        }
        self.after_change(cx);
    }

    fn video_time_changed(&mut self, ms: i64, cx: &mut Context<Self>) {
        if !self.controller.shown() {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        let before = self.controller.source();
        self.controller
            .video_time_changed(ms, session.read(cx).session());
        if self.controller.source() != before {
            self.after_change(cx);
        }
    }

    /// Takes over `provider`'s nodes. Returns the plugins whose nodes can't run.
    pub fn plugin_nodes_changed(
        &mut self,
        provider: &dyn NodePluginProvider,
        cx: &mut Context<Self>,
    ) -> Vec<BlockedNodePlugin> {
        let blocked = sync_plugin_nodes_from_provider(provider);
        if let Some(session) = &self.session {
            self.controller
                .catalogue_changed(session.read(cx).session());
        }
        self.after_change(cx);
        blocked
    }

    /// Runs `f` against the controller and the active document; a graph edit is committed as one
    /// undo step once edits stop for 800 ms.
    pub fn edit<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut NodeEffectsController, &mut DocumentSession) -> R,
    ) -> Option<R> {
        let session = self.session.clone()?;
        let controller = &mut self.controller;
        let out = session.update(cx, |s, cx| s.update_session(cx, |sess| f(controller, sess)));
        self.after_change(cx);
        Some(out)
    }

    /// Like [`Self::edit`], for read-only document access.
    pub fn with_document<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut NodeEffectsController, &DocumentSession) -> R,
    ) -> Option<R> {
        let session = self.session.clone()?;
        let out = f(&mut self.controller, session.read(cx).session());
        self.after_change(cx);
        Some(out)
    }

    /// Lets the document's Lua run, here and in the Template editor.
    pub fn trust_document(&mut self, cx: &mut Context<Self>) {
        self.edit(cx, NodeEffectsController::trust_document);
        lua_trust_given(cx);
    }

    /// The next click on the video sets the selected nodes' point `field`. Asked again, it stops.
    pub fn toggle_pick(&mut self, field: &str, cx: &mut Context<Self>) {
        let stop = self.controller.picking_point() == field;
        self.end_pick(cx);
        if !stop {
            self.controller.pick_point(field);
            self.pick = self.begin_pick(cx);
            if self.pick.is_none() {
                self.controller.cancel_pick();
            }
        }
        self.request(NodeEffectsEvent::Changed, cx);
        cx.notify();
    }

    fn begin_pick(&mut self, cx: &mut Context<Self>) -> Option<VideoPick> {
        if self.controller.picking_point().is_empty() {
            return None;
        }
        self.picks += 1;
        let serial = self.picks;
        let this = cx.weak_entity();
        let ended: PointPickCallback = Box::new(move |point, cx| {
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.pick_ended(serial, point, cx));
            });
        });
        let registry_id = VideoOverlayRegistry::begin_point_pick_global(None, ended, cx)?;
        let escape = cx.intercept_keystrokes(|event, _, cx| {
            if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                VideoOverlayRegistry::cancel_point_pick_global(cx);
                cx.stop_propagation();
            }
        });
        Some(VideoPick {
            serial,
            registry_id,
            nodes: self.controller.selection().to_vec(),
            document: self.document,
            _escape: escape,
        })
    }

    fn pick_ended(&mut self, serial: u64, point: Option<Point2D>, cx: &mut Context<Self>) {
        if self.pick.take_if(|pick| pick.serial == serial).is_none() {
            return;
        }
        if let Some(point) = point {
            self.edit(cx, |c, session| c.point_picked(point.x, point.y, session));
        }
        self.controller.cancel_pick();
        self.request(NodeEffectsEvent::Changed, cx);
        cx.notify();
    }

    fn drop_stale_pick(&mut self, cx: &mut Context<Self>) {
        let stale = self.pick.as_ref().is_some_and(|pick| {
            pick.document != self.document || pick.nodes != self.controller.selection()
        });
        if stale {
            self.end_pick(cx);
            self.request(NodeEffectsEvent::Changed, cx);
        }
    }

    fn end_pick(&mut self, cx: &mut App) {
        self.controller.cancel_pick();
        let Some(pick) = self.pick.take() else {
            return;
        };
        let active = cx
            .try_global::<VideoOverlayRegistry>()
            .and_then(VideoOverlayRegistry::active_point_pick_id);
        if active == Some(pick.registry_id) {
            VideoOverlayRegistry::cancel_point_pick_global(cx);
        }
    }

    /// Writes a pending graph edit to the document now.
    pub fn commit(&mut self, cx: &mut Context<Self>) {
        self.commit_task = None;
        if !self.controller.has_pending_edit() {
            return;
        }
        let Some(session) = self.session.clone() else {
            return;
        };
        let controller = &mut self.controller;
        session.update(cx, |s, cx| {
            s.update_session(cx, |sess| controller.commit(sess))
        });
        self.after_change(cx);
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        if self.controller.has_pending_edit() {
            let edits = self.controller.edits();
            if self.commit_task.is_none() || edits != self.timed_edits {
                self.timed_edits = edits;
                self.commit_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(COMMIT_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        this.commit_task = None;
                        this.commit(cx);
                    });
                }));
            }
        } else {
            self.commit_task = None;
        }
        match self.controller.preview_wait() {
            Some(wait) if self.preview_task.is_none() || wait != self.timed_previews => {
                self.timed_previews = wait;
                self.preview_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(PREVIEW_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        this.preview_task = None;
                        this.start_preview(cx);
                    });
                }));
            }
            Some(_) => {}
            None => self.preview_task = None,
        }
        if self.controller.applying().is_some() && self.poll_task.is_none() {
            self.poll_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL_INTERVAL).await;
                    let busy = this.update(cx, |this, cx| this.poll(cx));
                    if !matches!(busy, Ok(true)) {
                        break;
                    }
                }
            }));
        }
        self.push_video_preview(cx);
        self.post_confirmation(cx);
        cx.emit(NodeEffectsEvent::Changed);
        cx.notify();
    }

    fn start_preview(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        if let Some(job) = self.controller.start_preview(session.read(cx).session()) {
            let run = cx.background_spawn(async move { job.run() });
            cx.spawn(async move |this, cx| {
                let result = run.await;
                let _ = this.update(cx, |this, cx| {
                    if this.controller.finish_preview(result) {
                        this.start_preview(cx);
                    }
                    this.after_change(cx);
                });
            })
            .detach();
        }
        self.after_change(cx);
    }

    fn post_confirmation(&mut self, cx: &mut Context<Self>) {
        let Some(done) = self.controller.take_confirmation() else {
            return;
        };
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let message = match &done {
            Confirmation::SavedToLibrary { project: true } => {
                tr(cx, "node-effects-saved-to-this-project-s")
            }
            Confirmation::SavedToLibrary { project: false } => {
                tr(cx, "node-effects-saved-to-your-library")
            }
            Confirmation::NotSavedToLibrary { name } => {
                tr_args(cx, "node-effects-couldn-t-save-to-the", &[name])
            }
            Confirmation::DeletedNodes(n) => tr_count(cx, "node-effects-deleted-node-s", *n, &[]),
            Confirmation::DeletedGraph { name, lines: 0 } => {
                tr_args(cx, "node-effects-deleted", &[name])
            }
            Confirmation::DeletedGraph { name, lines } => {
                tr_count(cx, "node-effects-deleted-and-its-line-s", *lines, &[name])
            }
        };
        let undo = done
            .undoable()
            .then(|| self.session.clone())
            .flatten()
            .map(|session| {
                let step = session.read(cx).session().history_cursor();
                let session = session.downgrade();
                Arc::new(move |cx: &mut App| {
                    let _ = session.update(cx, |s, cx| {
                        if s.session().history_cursor() == step {
                            s.undo(cx);
                        }
                    });
                }) as ToastAction
            });
        let level = match done {
            Confirmation::NotSavedToLibrary { .. } => ToastLevel::Error,
            _ => ToastLevel::Info,
        };
        let title = tr(cx, "node-effects-node-effects");
        let actions = undo
            .map(|run| vec![ToastButton::new("node-effects-undo", Some(run))])
            .unwrap_or_default();
        toasts.update(cx, |t, cx| {
            t.push_notice_with_actions(level, title, message, actions, cx);
        });
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.session.clone() else {
            self.poll_task = None;
            return false;
        };
        let controller = &mut self.controller;
        let finished = session.update(cx, |s, cx| {
            s.update_session(cx, |sess| controller.poll_apply(sess))
        });
        let busy = self.controller.applying().is_some();
        if !busy {
            self.poll_task = None;
        }
        if finished || busy {
            self.after_change(cx);
        }
        busy
    }

    fn push_video_preview(&mut self, cx: &mut Context<Self>) {
        let source = PreviewSource::NodeEffects(WindowId(0));
        let session = self.session.clone();
        let shown = session.as_ref().and_then(|session| {
            Some(OnVideo {
                document: session.read(cx).session().serial(),
                preview: self.controller.video_state()?,
            })
        });
        if shown == self.shown_on_video {
            return;
        }
        let shows = shown.is_some();
        self.shown_on_video = shown;
        let effects = cx.weak_entity();
        let change: VideoChange = Rc::new(move |document, cx| {
            effects
                .upgrade()
                .and_then(|effects| effects.read(cx).controller.video_document(document))
                .unwrap_or_else(|| document.clone())
        });
        match session {
            Some(session) if shows => show_on_video(source, &session, change, cx),
            _ => hide_from_video(source, cx),
        }
    }
}

fn current_i18n(cx: &App) -> I18n {
    let mut i18n = I18n::bundled();
    if let Some(handle) = cx.try_global::<I18nHandle>() {
        let language = handle.0.read(cx).runtime().language().to_owned();
        i18n.set_language(&language);
    }
    i18n
}

/// Gives the `GLOBAL_NODE_EFFECTS` command (View › Node effects and its hotkey) its handler,
/// availability and checked state.
pub fn register_node_effects_command(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(COMMAND_NODE_EFFECTS, |_, _, cx| {
            let effects = NodeEffects::global(cx);
            effects.update(cx, |this, cx| this.toggle_mode(cx));
            Ok(serde_json::Value::Null)
        });
        registry.set_availability(COMMAND_NODE_EFFECTS, |cx| {
            match NodeEffects::try_global(cx) {
                Some(effects) if effects.read(cx).can_enter() => CommandAvailability::Enabled,
                Some(_) => CommandAvailability::Disabled(None),
                None if cx
                    .try_global::<WorkspaceHandle>()
                    .is_some_and(|w| w.0.read(cx).active_session_entity().is_some()) =>
                {
                    CommandAvailability::Enabled
                }
                None => CommandAvailability::Disabled(None),
            }
        });
        registry.set_checked(COMMAND_NODE_EFFECTS, |cx| {
            NodeEffects::try_global(cx).is_some_and(|e| e.read(cx).mode_on())
        });
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use gpui::TestAppContext;
    use hikari_ass::{SaveOptions, encode_ass, load_ass};
    use hikari_node_effects::{
        GraphEnd, GraphNode, GraphWire, NodeGraph, document_graphs, edit_graph,
    };
    use hikari_seams::{
        LuaNodeExecutor, NodeCall, NodeFailure, NodePluginBlock, NodePluginDescriptor,
        NodePluginListing, NodeRows, NodeValue, NoopTextMeasurePort,
    };
    use hikari_shell::{WorkspaceEntity, commit_pending_edits};
    use serde_json::json;

    use super::*;

    #[derive(Default)]
    struct RecordedLua(Mutex<Vec<String>>);

    impl RecordedLua {
        fn runs(&self) -> usize {
            self.0.lock().expect("lock").len()
        }

        fn codes_after(&self, runs: usize) -> BTreeSet<String> {
            let codes = self.0.lock().expect("lock");
            codes[runs..].iter().cloned().collect()
        }
    }

    impl LuaNodeExecutor for RecordedLua {
        fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
            self.0.lock().expect("lock").push(call.code.clone());
            Ok(call
                .rows
                .iter()
                .map(|_| vec![NodeValue::Number(1.0)])
                .collect())
        }
    }

    struct LuaDocument {
        session: Entity<DocumentSessionEntity>,
        effects: Entity<NodeEffects>,
        lua: Arc<RecordedLua>,
        line: LineId,
        graph: NodeGraph,
    }

    impl LuaDocument {
        fn open(cx: &mut TestAppContext) -> Self {
            let song = load_ass(
                b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                  Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n",
            );
            let session =
                cx.new(|_| DocumentSessionEntity::new(DocumentSession::from_loaded(song)));
            let lua = Arc::new(RecordedLua::default());
            let effects = cx.new(NodeEffects::new);
            effects.update(cx, |e, cx| {
                let port = Arc::clone(&lua);
                let c = e.controller_mut(cx);
                c.set_measure(Some(Arc::new(NoopTextMeasurePort)));
                c.set_lua_factory(Some(Box::new(move || port.clone())));
                e.bind_session(Some(session.clone()), cx);
                e.set_mode(true, cx);
                assert_eq!(e.edit(cx, |c, doc| c.new_graph(doc)), Some(true));
            });
            let entry = session.read_with(cx, |s, _| document_graphs(s.document()).remove(0));
            let mut graph = entry.graph.expect("readable");
            graph.nodes.push(GraphNode::new("lua", "lua.code"));
            let end = |node: &str, port: &str| GraphEnd {
                node: node.to_owned(),
                port: port.to_owned(),
            };
            graph.wires.push(GraphWire {
                from: end("lua", "n"),
                to: end("emit", "layer"),
                via: Vec::new(),
            });
            Self {
                session,
                effects,
                lua,
                line: entry.line,
                graph,
            }
        }

        fn put_code(&mut self, code: &str, cx: &mut TestAppContext) {
            self.graph.nodes.last_mut().expect("added").fields =
                json!({ "code": code, "outputs": [{ "name": "n", "type": "Number" }] });
            self.session.update(cx, |s, cx| {
                s.update_session(cx, |s| {
                    edit_graph(s, self.line, &self.graph).expect("edits");
                });
            });
        }

        fn trust(&self, cx: &mut TestAppContext) {
            self.effects.update(cx, |e, cx| {
                e.edit(cx, |c, doc| c.trust_document(doc));
            });
        }

        fn trusted(&self, cx: &mut TestAppContext) -> bool {
            self.effects.read_with(cx, |e, _| {
                assert!(e.controller().has_lua());
                e.controller().trusted()
            })
        }

        fn runs_after_the_wait(&self, cx: &mut TestAppContext) -> usize {
            cx.executor().advance_clock(PREVIEW_DELAY);
            cx.run_until_parked();
            self.lua.runs()
        }
    }

    #[gpui::test]
    fn lua_that_another_caller_puts_in_a_trusted_graph_asks_again(cx: &mut TestAppContext) {
        let mut doc = LuaDocument::open(cx);
        doc.put_code("n = 1", cx);
        assert!(!doc.trusted(cx));
        assert_eq!(doc.runs_after_the_wait(cx), 0);
        doc.trust(cx);
        assert!(doc.trusted(cx));
        let approved_runs = doc.runs_after_the_wait(cx);
        assert!(approved_runs > 0);

        doc.put_code("n = 2", cx);
        assert!(!doc.trusted(cx));
        assert_eq!(doc.runs_after_the_wait(cx), approved_runs);

        assert!(doc.session.update(cx, |s, cx| s.undo(cx)));
        assert!(doc.trusted(cx));
        let approved_runs = doc.runs_after_the_wait(cx);
        assert!(doc.session.update(cx, |s, cx| s.redo(cx)));
        assert!(!doc.trusted(cx));
        assert_eq!(doc.runs_after_the_wait(cx), approved_runs);
    }

    #[gpui::test]
    fn a_burst_of_edits_runs_one_preview_after_the_wait(cx: &mut TestAppContext) {
        let mut doc = LuaDocument::open(cx);
        doc.put_code("n = 1", cx);
        doc.trust(cx);
        let one_preview = doc.runs_after_the_wait(cx);
        assert!(one_preview > 0);

        for n in 2..6 {
            doc.effects.update(cx, |e, cx| {
                let code = json!(format!("n = {n}"));
                e.with_document(cx, |c, s| c.set_field("lua", "code", &code, s));
            });
            cx.executor().advance_clock(PREVIEW_DELAY / 2);
            cx.run_until_parked();
            assert_eq!(doc.lua.runs(), one_preview);
        }
        assert_eq!(doc.runs_after_the_wait(cx), 2 * one_preview);
        assert_eq!(doc.runs_after_the_wait(cx), 2 * one_preview);
    }

    #[gpui::test]
    fn an_edit_during_a_preview_stops_it_and_the_next_one_uses_it(cx: &mut TestAppContext) {
        let mut doc = LuaDocument::open(cx);
        doc.put_code("n = 1", cx);
        doc.trust(cx);
        let earlier_runs = doc.runs_after_the_wait(cx);

        doc.effects.update(cx, |e, cx| {
            e.with_document(cx, |c, s| {
                c.set_field("lua", "code", &json!("n = 2"), s);
                let running = c.start_preview(s).expect("a preview");
                c.set_field("lua", "code", &json!("n = 3"), s);
                assert!(c.start_preview(s).is_none());
                assert!(c.finish_preview(running.run()));
                let next = c.start_preview(s).expect("the next preview");
                assert!(!c.finish_preview(next.run()));
            });
        });
        assert_eq!(
            doc.lua.codes_after(earlier_runs),
            BTreeSet::from(["n = 3".to_owned()])
        );
    }

    struct OnePlugin {
        on: bool,
    }

    impl NodePluginProvider for OnePlugin {
        fn list_nodes(&self) -> NodePluginListing {
            let (plugin, plugin_name) = ("com.example.glow".to_owned(), "Glow".to_owned());
            if self.on {
                let node = NodePluginDescriptor {
                    plugin,
                    plugin_name,
                    node: "glow".to_owned(),
                    ..NodePluginDescriptor::default()
                };
                return NodePluginListing {
                    nodes: vec![node],
                    blocked: Vec::new(),
                };
            }
            NodePluginListing {
                nodes: Vec::new(),
                blocked: vec![BlockedNodePlugin {
                    plugin,
                    plugin_name,
                    block: NodePluginBlock::Off,
                }],
            }
        }

        fn generation(&self) -> u64 {
            0
        }
    }

    #[gpui::test]
    fn a_graph_keeps_the_node_of_a_plugin_that_is_turned_off_and_on(cx: &mut TestAppContext) {
        let song = load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n",
        );
        let session = cx.new(|_| DocumentSessionEntity::new(DocumentSession::from_loaded(song)));
        let effects = cx.new(NodeEffects::new);
        effects.update(cx, |e, cx| {
            e.bind_session(Some(session.clone()), cx);
            assert_eq!(e.edit(cx, |c, doc| c.new_graph(doc)), Some(true));
        });
        session.update(cx, |s, cx| {
            let entry = document_graphs(s.session().document()).remove(0);
            let mut graph = entry.graph.expect("readable");
            graph
                .nodes
                .push(GraphNode::new("glow", "plugin:com.example.glow/glow"));
            s.update_session(cx, |s| edit_graph(s, entry.line, &graph).expect("edits"));
        });
        let written = |cx: &mut TestAppContext| {
            session.read_with(cx, |s, _| {
                encode_ass(s.document().parts(), SaveOptions::default())
            })
        };
        let before = written(cx);

        for on in [true, false, true] {
            effects.update(cx, |e, cx| {
                let blocked = e.plugin_nodes_changed(&OnePlugin { on }, cx);
                assert_eq!(blocked.is_empty(), on);
                let runs = e.controller().problems().iter().all(|p| p.node != "glow");
                assert_eq!(runs, on);
            });
            assert_eq!(written(cx), before);
        }

        effects.update(cx, |e, cx| {
            e.with_document(cx, |c, doc| c.set_seed(4711, doc));
        });
        effects.update(cx, |e, cx| {
            e.plugin_nodes_changed(&OnePlugin { on: false }, cx)
        });
        assert_eq!(written(cx), before);
        cx.executor().advance_clock(COMMIT_DELAY);
        cx.run_until_parked();
        let file = String::from_utf8_lossy(&written(cx)).into_owned();
        assert!(file.contains("\"seed\":4711") && file.contains("com.example.glow"));
    }

    #[gpui::test]
    fn closing_the_last_document_keeps_the_mode_on_and_forgets_its_graph(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let effects = cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            NodeEffects::global(cx)
        });
        let document = workspace.update(cx, |w, cx| w.create_new(cx));
        effects.update(cx, |e, cx| {
            e.set_mode(true, cx);
            assert_eq!(e.edit(cx, |c, doc| c.new_graph(doc)), Some(true));
            assert_eq!(e.controller().graphs().len(), 1);
        });

        workspace.update(cx, |w, cx| w.close(document, cx));
        effects.read_with(cx, |e, _| {
            assert!(e.mode_on() && !e.has_document());
            assert!(e.controller().graphs().is_empty() && e.controller().view().is_none());
        });

        workspace.update(cx, |w, cx| w.create_new(cx));
        effects.read_with(cx, |e, _| {
            assert!(e.mode_on() && e.has_document());
            assert!(e.controller().graphs().is_empty());
        });
    }

    #[gpui::test]
    fn a_save_close_or_undo_right_after_a_graph_edit_includes_the_edit(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let effects = cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            NodeEffects::global(cx)
        });
        let document = workspace.update(cx, |w, cx| w.create_new(cx));
        let session = workspace
            .read_with(cx, |w, _| w.session_entity(document))
            .expect("open");
        effects.update(cx, |e, cx| {
            e.edit(cx, |c, doc| c.new_graph(doc));
            e.with_document(cx, |c, doc| c.set_seed(4711, doc));
            assert!(e.controller().has_pending_edit());
        });

        let saved = session
            .update(cx, |s, cx| s.prepare_save_with_flush(cx))
            .expect("saves");
        let file = encode_ass(&saved.parts, SaveOptions::default());
        assert!(String::from_utf8_lossy(&file).contains("\"seed\":4711"));
        assert!(!effects.read_with(cx, |e, _| e.controller().has_pending_edit()));

        session.update(cx, |s, cx| {
            let content = s.session().content_id();
            s.mark_saved(content, cx);
        });
        effects.update(cx, |e, cx| {
            e.with_document(cx, |c, doc| c.set_seed(42, doc))
        });
        assert!(!session.read_with(cx, |s, _| s.is_dirty()));
        cx.update(commit_pending_edits);
        assert!(session.read_with(cx, |s, _| s.is_dirty()));

        for seed in [815, 816] {
            effects.update(cx, |e, cx| {
                e.with_document(cx, |c, doc| c.set_seed(seed, doc));
            });
            cx.executor().advance_clock(COMMIT_DELAY * 3 / 4);
            cx.run_until_parked();
            assert!(effects.read_with(cx, |e, _| e.controller().has_pending_edit()));
        }
        assert!(session.update(cx, |s, cx| s.undo(cx)));
        cx.run_until_parked();
        assert_eq!(effects.read_with(cx, |e, _| e.controller().seed()), 42);
    }

    #[gpui::test]
    fn a_pick_on_the_video_sets_the_point_until_the_selection_changes(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let effects = cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(VideoOverlayRegistry::new());
            NodeEffects::global(cx)
        });
        workspace.update(cx, |w, cx| w.create_new(cx));
        cx.run_until_parked();
        let node = effects.update(cx, |e, cx| {
            e.edit(cx, |c, doc| c.new_graph(doc));
            e.with_document(cx, |c, doc| {
                c.add_node("units.array", 0.0, 0.0, None, None, doc)
            })
            .flatten()
            .expect("added")
        });
        let select = |nodes: Vec<String>, cx: &mut TestAppContext| {
            effects.update(cx, |e, cx| {
                e.controller_mut(cx).set_selection(nodes);
            });
        };
        select(vec![node.clone()], cx);
        let picking = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            let asked = cx.update(|cx| cx.global::<VideoOverlayRegistry>().is_point_pick_active());
            let shown = effects.read_with(cx, |e, _| !e.controller().picking_point().is_empty());
            assert_eq!(asked, shown);
            asked
        };

        for _ in 0..2 {
            effects.update(cx, |e, cx| e.toggle_pick("spacing", cx));
        }
        assert!(!picking(cx));

        effects.update(cx, |e, cx| e.toggle_pick("spacing", cx));
        select(Vec::new(), cx);
        assert!(!picking(cx));

        select(vec![node.clone()], cx);
        effects.update(cx, |e, cx| e.toggle_pick("spacing", cx));
        assert!(picking(cx));
        cx.update(|cx| {
            VideoOverlayRegistry::complete_point_pick_global(Point2D::new(320.0, 180.0), cx)
        });
        assert!(!picking(cx));
        let graph = effects.read_with(cx, |e, cx| {
            document_graphs(e.document(cx).expect("open"))
                .remove(0)
                .graph
        });
        let graph = graph.expect("readable");
        let edited = graph.nodes.iter().find(|n| n.id == node).expect("kept");
        let axis = |i: usize| edited.fields["spacing"][i].as_f64();
        assert_eq!((axis(0), axis(1)), (Some(320.0), Some(180.0)));
    }
}
