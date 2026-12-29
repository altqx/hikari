use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EntityId, EventEmitter, Global,
    Subscription, Task, WeakEntity, Window,
};
use hikari_document::{DocumentId, DocumentSession, SessionSerial, SubtitleDocument};
use hikari_hss_generate::LuaPermission;
use hikari_i18n::I18n;
use hikari_node_effects::karaoke_layout::Resolution;
use hikari_node_effects::{runs_its_own_graphs, sync_plugin_nodes_from_provider};
use hikari_seams::{BlockedNodePlugin, NodePluginProvider, Point2D};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DocumentSessionChanged, DocumentSessionEntity,
    DraftFlushHook, HssLua, I18nHandle, LocaleChanged, LuaTrustGlobal, MediaSessionChanged,
    MediaSessionEntity, MediaSessionHandle, PluginContent, PointPickCallback, PreviewSource,
    ProjectsHandle, ServiceRegistryGlobal, SettingsChanged, SettingsHandle, ToastAction,
    ToastButton, ToastHandle, ToastLevel, VideoChange, VideoOverlayRegistry, WindowDocumentChanged,
    WorkspaceChanged, WorkspaceHandle, active_shell_window, allow_hss_lua_codes, command_window,
    document_project, hide_from_video, hss_lua_permission, lua_trust, lua_trust_given,
    media_session_in, plugin_content, register_panel_commands, shell_window_of, show_on_video,
};
use hikari_subtitle::LineId;

use crate::controller::{Confirmation, NodeEffectsController, PluginContentGraph};
use crate::graph_view::NodeGraphView;
use crate::panels::register_graph_menu;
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

/// One per shell window: the Node effects controller, the document it edits and whether the mode
/// is on. Its window's views keep it alive.
pub struct NodeEffects {
    window: Option<WindowId>,
    controller: NodeEffectsController,
    session: Option<Entity<DocumentSessionEntity>>,
    document: Option<DocumentId>,
    mode_on: bool,
    graph_panel_shown: bool,
    minimap_shown: bool,
    commit_task: Option<Task<()>>,
    timed_edits: u64,
    preview_task: Option<Task<()>>,
    timed_previews: u64,
    poll_task: Option<Task<()>>,
    shown_on_video: Option<OnVideo>,
    attached: Attached,
    followed_media: Option<(EntityId, Subscription)>,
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
    projects: bool,
}

impl EventEmitter<NodeEffectsEvent> for NodeEffects {}

type OpenUrl = Arc<dyn Fn(&str) -> bool>;

#[derive(Default)]
struct NodeEffectsWindows {
    open: HashMap<WindowId, WeakEntity<NodeEffects>>,
    library_folder: Option<PathBuf>,
    open_url: Option<OpenUrl>,
}

impl Global for NodeEffectsWindows {}

/// Sets the user's graph library and how links open, for the windows opened after this.
pub fn set_up_node_effects(
    library_folder: Option<PathBuf>,
    open_url: impl Fn(&str) -> bool + 'static,
    cx: &mut App,
) {
    let windows = cx.default_global::<NodeEffectsWindows>();
    windows.library_folder = library_folder;
    windows.open_url = Some(Arc::new(open_url));
    register_graph_menu(cx);
    register_panel_commands::<NodeGraphView>(cx);
}

impl NodeEffects {
    /// The Node effects of the shell window that `window` belongs to, created on first use. A
    /// window that belongs to none gets one that never has a document.
    pub fn of(window: &Window, cx: &mut App) -> Entity<Self> {
        Self::of_id(window.window_handle().window_id(), cx)
    }

    pub(crate) fn of_id(window: gpui::WindowId, cx: &mut App) -> Entity<Self> {
        let shell = shell_window_of(window, cx);
        if let Some(effects) = shell.and_then(|shell| Self::in_window(shell, cx)) {
            return effects;
        }
        let effects = cx.new(|cx| Self::new(shell, cx));
        if let Some(shell) = shell {
            let open = &mut cx.default_global::<NodeEffectsWindows>().open;
            open.retain(|_, effects| effects.upgrade().is_some());
            open.insert(shell, effects.downgrade());
        }
        effects
    }

    /// Like [`Self::of`], without creating one.
    pub fn try_of(window: &Window, cx: &App) -> Option<Entity<Self>> {
        Self::try_of_id(window.window_handle().window_id(), cx)
    }

    pub(crate) fn try_of_id(window: gpui::WindowId, cx: &App) -> Option<Entity<Self>> {
        Self::in_window(shell_window_of(window, cx)?, cx)
    }

    /// The Node effects of the active shell window.
    pub fn active(cx: &App) -> Option<Entity<Self>> {
        Self::in_window(active_shell_window(cx), cx)
    }

    pub fn in_window(shell: WindowId, cx: &App) -> Option<Entity<Self>> {
        let windows = cx.try_global::<NodeEffectsWindows>()?;
        windows.open.get(&shell)?.upgrade()
    }

    fn new(window: Option<WindowId>, cx: &mut Context<Self>) -> Self {
        let mut controller = NodeEffectsController::new();
        controller.set_editable(true);
        controller.set_i18n(current_i18n(cx));
        controller.set_trust(lua_trust(cx));
        let started = Instant::now();
        controller.set_compare_clock(Box::new(move || started.elapsed().as_millis() as i64));
        let shared = cx.default_global::<NodeEffectsWindows>();
        if let Some(folder) = shared.library_folder.clone() {
            controller.set_library_folder(folder);
        }
        if let Some(open_url) = shared.open_url.clone() {
            controller.set_url_opener(Box::new(move |url| open_url(url)));
        }
        let mut subscriptions = vec![
            cx.observe_global::<WorkspaceHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<I18nHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<MediaSessionHandle>(Self::follow_media),
            cx.observe_global::<ProjectsHandle>(|this, cx| this.attach_globals(cx)),
            cx.observe_global::<ServiceRegistryGlobal>(|this, cx| this.attach_services(cx)),
            cx.observe_global::<LuaTrustGlobal>(|this, cx| {
                this.with_document(cx, NodeEffectsController::trust_changed);
            }),
            cx.observe_global::<HssLua>(Self::follow_hss_lua),
            cx.observe_global::<PluginContent>(Self::follow_plugin_graphs),
            cx.observe_self(|this, cx| {
                this.drop_stale_pick(cx);
                this.push_video_preview(cx);
            }),
            cx.on_release(|this, cx| {
                this.leave_video(cx);
                this.end_pick(cx);
            }),
        ];
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subscriptions.push(
                cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                    if event.full_reload || event.changed_ids.contains(&ids::TRUST_FOLDERS) {
                        this.follow_hss_lua(cx);
                    }
                }),
            );
        }
        let mut this = Self {
            window,
            controller,
            session: None,
            document: None,
            mode_on: false,
            graph_panel_shown: false,
            minimap_shown: false,
            commit_task: None,
            timed_edits: 0,
            preview_task: None,
            timed_previews: 0,
            poll_task: None,
            shown_on_video: None,
            attached: Attached::default(),
            followed_media: None,
            _subscriptions: subscriptions,
            _session_sub: None,
            flush_hook: None,
            pick: None,
            picks: 0,
        };
        this.attach_services(cx);
        this.attach_globals(cx);
        this.follow_plugin_graphs(cx);
        this
    }

    /// The Lua of a `.hss` may run here when it may for the Lines the file makes.
    fn follow_hss_lua(&mut self, cx: &mut Context<Self>) {
        if self.read_hss_lua(cx) {
            self.with_document(cx, NodeEffectsController::trust_changed);
        }
    }

    fn read_hss_lua(&mut self, cx: &App) -> bool {
        let session = self.session.as_ref();
        let is_hss = session.is_some_and(|s| runs_its_own_graphs(s.read(cx).document()));
        if is_hss {
            let permission = self.session_document(cx);
            let permission = permission.map(|document| hss_lua_permission(document, cx));
            self.controller
                .set_hss_lua(permission.unwrap_or(LuaPermission::Denied));
        }
        is_hss
    }

    fn session_document(&self, cx: &App) -> Option<DocumentId> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        workspace.document_of(self.session.as_ref()?)
    }

    /// Lets the Lua that was written here make the file's Lines too.
    fn keep_written_lua(&mut self, cx: &mut Context<Self>) {
        let codes = self.controller.take_written_lua();
        let Some(session) = self.session.clone().filter(|_| !codes.is_empty()) else {
            return;
        };
        cx.defer(move |cx| {
            let workspace = cx.try_global::<WorkspaceHandle>();
            let document = workspace.and_then(|w| w.0.read(cx).document_of(&session));
            if let Some(document) = document {
                allow_hss_lua_codes(document, codes, cx);
            }
        });
    }

    fn follow_plugin_graphs(&mut self, cx: &mut Context<Self>) {
        let graphs = plugin_content(cx).node_graphs.into_iter();
        let graphs = graphs.map(|graph| PluginContentGraph {
            plugin: graph.plugin,
            plugin_name: graph.plugin_name,
            title: graph.title,
            file: graph.file,
        });
        self.controller.set_plugin_graphs(graphs.collect());
        cx.notify();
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

    /// The video of this one's window.
    pub(crate) fn media(&self, cx: &App) -> Option<Entity<MediaSessionEntity>> {
        media_session_in(self.window?, cx)
    }

    fn media_changed(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self.media(cx) else {
            return;
        };
        let timeline = media.read(cx).timeline();
        let fps = timeline.timecodes().frames_per_second().unwrap_or(0.0);
        let identity = timeline
            .audio()
            .map(|audio| format!("{:?} {audio:?}", timeline.audio_path()));
        let resolution = timeline.video().map(|video| Resolution {
            width: video.width,
            height: video.height,
        });
        let audio = identity.and_then(|identity| {
            let services = cx.try_global::<ServiceRegistryGlobal>()?;
            Some((Arc::clone(services.0.audio_peaks()), identity))
        });
        self.controller.set_video_fps(fps);
        self.controller.set_video_resolution(resolution);
        self.controller.set_audio_port(audio);
        self.after_change(cx);
    }

    fn project_changed(&mut self, cx: &mut Context<Self>) {
        let project = self
            .document
            .and_then(|document| document_project(document, cx));
        let file = self.document.and_then(|document| {
            cx.try_global::<WorkspaceHandle>()?
                .0
                .read(cx)
                .source_file(document)
                .map(PathBuf::from)
        });
        self.controller
            .set_project_folder(project.as_ref().map(|project| project.root.as_path()));
        self.controller.set_document_path(file.as_deref());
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
        self.follow_media(cx);
        if !self.attached.projects
            && let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone())
        {
            self._subscriptions
                .push(cx.observe(&projects, |this, _, cx| this.project_changed(cx)));
            self.attached.projects = true;
        }
        if !self.attached.workspace
            && let Some(window) = self.window
            && let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone())
        {
            self._subscriptions.push(cx.subscribe(
                &workspace,
                move |this, _, event: &WindowDocumentChanged, cx| {
                    if event.window == window {
                        this.document = event.current;
                        this.project_changed(cx);
                        this.bind_session(event.session.clone(), cx);
                    }
                },
            ));
            self._subscriptions.push(cx.subscribe(
                &workspace,
                |this, _, event: &WorkspaceChanged, cx| {
                    if matches!(event, WorkspaceChanged::TabLabelsChanged) {
                        this.project_changed(cx);
                    }
                },
            ));
            self.attached.workspace = true;
            self.document = workspace.read(cx).active_in(window);
            self.project_changed(cx);
            let session = workspace.read(cx).active_session_in(window);
            self.bind_session(session, cx);
        }
    }

    fn follow_media(&mut self, cx: &mut Context<Self>) {
        let Some(media) = self.media(cx) else {
            return;
        };
        let followed = self.followed_media.as_ref().map(|(id, _)| *id);
        if followed == Some(media.entity_id()) {
            return;
        }
        let subscription = cx.subscribe(&media, |this, media, event: &MediaSessionChanged, cx| {
            if event.clock_changed || event.timeline_changed || event.frame_changed {
                let ms = media.read(cx).position_ms(Instant::now());
                this.video_time_changed(ms, cx);
            }
            if event.timeline_changed {
                this.media_changed(cx);
            }
        });
        self.followed_media = Some((media.entity_id(), subscription));
        self.media_changed(cx);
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

    pub fn minimap_shown(&self) -> bool {
        self.minimap_shown
    }

    pub fn toggle_minimap(&mut self, cx: &mut Context<Self>) {
        self.minimap_shown = !self.minimap_shown;
        self.request(NodeEffectsEvent::Changed, cx);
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

    /// Makes the document's selected lines the sources of its typesetting graph, or of the next one
    /// added; false when no line is selected.
    pub fn target_selected_lines(&mut self, cx: &mut Context<Self>) -> bool {
        self.edit(cx, |c, session| {
            let lines = session.selection().selected.clone();
            let any = !lines.is_empty();
            if any {
                c.set_target_lines(lines, session);
            }
            any
        })
        .unwrap_or(false)
    }

    pub fn toggle_mode(&mut self, cx: &mut Context<Self>) {
        let on = !self.mode_on;
        self.set_mode(on, cx);
    }

    /// The preview also runs outside Node effects mode while the Graph panel is on screen.
    pub(crate) fn set_graph_panel_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.graph_panel_shown = shown;
        self.sync_shown(cx);
    }

    pub fn request(&mut self, event: NodeEffectsEvent, cx: &mut Context<Self>) {
        cx.emit(event);
    }

    fn sync_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.mode_on || self.graph_panel_shown;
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
                let _ = this.update(cx, |this, cx| {
                    this.controller.commit(session);
                    this.keep_written_lua(cx);
                });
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
        self.read_hss_lua(cx);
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

    /// Takes over `provider`'s nodes in every window. Returns the plugins whose nodes can't run.
    pub fn plugin_nodes_changed(
        provider: &dyn NodePluginProvider,
        cx: &mut App,
    ) -> Vec<BlockedNodePlugin> {
        let blocked = sync_plugin_nodes_from_provider(provider);
        let windows = cx.default_global::<NodeEffectsWindows>();
        let open: Vec<_> = windows
            .open
            .values()
            .filter_map(WeakEntity::upgrade)
            .collect();
        for effects in open {
            effects.update(cx, |effects, cx| {
                if let Some(session) = &effects.session {
                    effects
                        .controller
                        .catalogue_changed(session.read(cx).session());
                }
                effects.after_change(cx);
            });
        }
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
        self.keep_written_lua(cx);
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
        let (Some(window), Some(session), true) = (self.window, session, shown.is_some()) else {
            self.leave_video(cx);
            return;
        };
        self.shown_on_video = shown;
        let effects = cx.weak_entity();
        let own = session.downgrade();
        let change: VideoChange = Rc::new(move |document, cx| {
            effects
                .upgrade()
                .zip(own.upgrade())
                .and_then(|(effects, own)| {
                    let own = own.read(cx).document();
                    effects.read(cx).controller.video_document(document, own)
                })
                .unwrap_or_else(|| document.clone())
        });
        show_on_video(PreviewSource::NodeEffects(window), &session, change, cx);
    }

    fn leave_video(&mut self, cx: &mut App) {
        if self.shown_on_video.take().is_some()
            && let Some(window) = self.window
        {
            hide_from_video(PreviewSource::NodeEffects(window), cx);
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
        registry.register_handler(COMMAND_NODE_EFFECTS, |_, window, cx| {
            let shell = command_window(window.as_deref(), cx);
            if let Some(effects) = shell.and_then(|shell| NodeEffects::in_window(shell, cx)) {
                effects.update(cx, |this, cx| this.toggle_mode(cx));
            }
            Ok(serde_json::Value::Null)
        });
        registry.set_availability(COMMAND_NODE_EFFECTS, |cx| {
            if NodeEffects::active(cx).is_some_and(|e| e.read(cx).can_enter()) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
        registry.set_checked(COMMAND_NODE_EFFECTS, |cx| {
            NodeEffects::active(cx).is_some_and(|e| e.read(cx).mode_on())
        });
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use gpui::{Empty, TestAppContext, WindowHandle};
    use hikari_ass::{SaveOptions, encode_ass, load_ass};
    use hikari_document::Selection;
    use hikari_node_effects::{
        GraphEnd, GraphNode, GraphWire, NodeGraph, document_graphs, edit_graph,
    };
    use hikari_seams::{
        LuaNodeExecutor, NodeCall, NodeFailure, NodePluginBlock, NodePluginDescriptor,
        NodePluginListing, NodeRows, NodeValue, NoopTextMeasurePort, TextExtents, TextMeasurePort,
        TextMeasureStyle, Timecodes, VideoMetadata,
    };
    use hikari_shell::{
        WorkspaceEntity, commit_pending_edits, document_on_video, register_shell_window,
    };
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
            let effects = cx.new(|cx| NodeEffects::new(None, cx));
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

    #[gpui::test]
    fn the_selected_lines_become_the_sources_of_the_next_typesetting_graph(
        cx: &mut TestAppContext,
    ) {
        let song = load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,one\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,two\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,three\n",
        );
        let session = cx.new(|_| DocumentSessionEntity::new(DocumentSession::from_loaded(song)));
        let effects = cx.new(|cx| NodeEffects::new(None, cx));
        effects.update(cx, |e, cx| {
            e.bind_session(Some(session.clone()), cx);
            e.edit(cx, |_, s| s.set_selection(Selection::default()));
            assert!(!e.target_selected_lines(cx));

            let ids: Vec<LineId> = e
                .document(cx)
                .expect("open")
                .lines()
                .map(|l| l.id)
                .collect();
            let chosen = BTreeSet::from([ids[0], ids[2]]);
            e.edit(cx, |_, s| {
                s.set_selection(Selection {
                    selected: chosen.clone(),
                    active: Some(ids[2]),
                    ..Selection::default()
                });
            });
            assert!(e.target_selected_lines(cx));
            e.edit(cx, |c, s| c.add_typesetting_graph(0, "Sign", s));
            let sources = e.controller().sources(e.document(cx).expect("open"));
            let sources: BTreeSet<LineId> = sources
                .iter()
                .filter(|row| row.chosen)
                .map(|row| row.line)
                .collect();
            assert_eq!(sources, chosen);
        });
    }

    fn open_window(cx: &mut TestAppContext) -> (WindowHandle<Empty>, Entity<NodeEffects>) {
        let window = cx.add_window(|_, _| Empty);
        let effects = window
            .update(cx, |_, window, cx| {
                register_shell_window(window, cx);
                NodeEffects::of(window, cx)
            })
            .expect("open");
        (window, effects)
    }

    fn workspace(cx: &mut TestAppContext) -> Entity<WorkspaceEntity> {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| cx.set_global(WorkspaceHandle(workspace.clone())));
        workspace
    }

    #[gpui::test]
    fn each_window_has_its_own_mode_document_and_place_on_the_video(cx: &mut TestAppContext) {
        let workspace = workspace(cx);
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.update(|cx| cx.set_global(MediaSessionHandle(media)));
        let (first_window, first) = open_window(cx);
        let (_, second) = open_window(cx);
        let [a, b] = workspace.update(cx, |w, cx| {
            [WindowId(0), WindowId(1)].map(|window| w.create_new_in(window, cx))
        });
        cx.run_until_parked();

        second.update(cx, |e, cx| {
            e.set_mode(true, cx);
            assert_eq!(e.edit(cx, |c, doc| c.new_graph(doc)), Some(true));
        });
        workspace.update(cx, |w, cx| w.activate_window(WindowId(1), cx));
        cx.run_until_parked();
        first.read_with(cx, |e, _| {
            assert!(!e.mode_on() && e.controller().graphs().is_empty());
        });
        let lines = |id, cx: &mut TestAppContext| {
            workspace.read_with(cx, |w, cx| {
                w.session(id, cx).expect("open").document().lines().count()
            })
        };
        assert_eq!(lines(b, cx), lines(a, cx) + 1);

        let gone = first.downgrade();
        first.update(cx, |e, cx| {
            let session = e.session.clone().expect("open");
            e.shown_on_video = Some(OnVideo {
                document: session.read(cx).session().serial(),
                preview: (0, None, false),
            });
            let empty: VideoChange = Rc::new(|_, _| SubtitleDocument::new(load_ass(b"").document));
            show_on_video(PreviewSource::NodeEffects(WindowId(0)), &session, empty, cx);
        });
        let changed_on_video = |cx: &mut TestAppContext| {
            let document = workspace.read_with(cx, |w, cx| {
                w.session(a, cx).expect("open").document().clone()
            });
            let lines = document.lines().count();
            cx.update(|cx| document_on_video(a, document, cx).lines().count() != lines)
        };
        assert!(changed_on_video(cx));
        drop(first);
        first_window
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert!(gone.upgrade().is_none());
        assert!(!changed_on_video(cx));
        assert!(cx.update(|cx| NodeEffects::active(cx) == Some(second)));
    }

    #[gpui::test]
    fn the_source_shown_on_the_video_follows_a_seek(cx: &mut TestAppContext) {
        let workspace = workspace(cx);
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.update(|cx| cx.set_global(MediaSessionHandle(media.clone())));
        let (_window, effects) = open_window(cx);
        let document = workspace.update(cx, |w, cx| w.create_new_in(WindowId(0), cx));
        let session = workspace
            .read_with(cx, |w, _| w.session_entity(document))
            .expect("open");
        let signs = load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,one\n\
              Dialogue: 0,0:00:02.00,0:00:03.00,Sign,,0,0,0,,two\n",
        );
        session.update(cx, |s, cx| {
            s.replace_session(DocumentSession::from_loaded(signs), cx);
        });
        cx.run_until_parked();
        let ids = effects.update(cx, |e, cx| {
            e.set_mode(true, cx);
            let lines = e.document(cx).expect("open").lines();
            let ids: Vec<LineId> = lines.map(|l| l.id).collect();
            e.edit(cx, |_, s| {
                s.set_selection(Selection {
                    selected: ids.iter().copied().collect(),
                    active: Some(ids[0]),
                    ..Selection::default()
                });
            });
            assert!(e.target_selected_lines(cx));
            e.edit(cx, |c, s| c.add_typesetting_graph(0, "Sign", s));
            e.edit(cx, |c, _| c.set_preview_on_video(true));
            ids
        });
        for (ms, shown) in [(2500, ids[1]), (1500, ids[0])] {
            media.update(cx, |media, cx| {
                media.show_video_frame(ms / 40, ms * 1_000, false, Instant::now(), cx);
            });
            cx.run_until_parked();
            effects.read_with(cx, |e, _| assert_eq!(e.controller().source(), Some(shown)));
        }
    }

    struct SquareLetters;

    impl TextMeasurePort for SquareLetters {
        fn measure(&self, _: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            Some(TextExtents {
                width: 10.0 * text.len() as f64,
                height: 10.0,
                ..TextExtents::default()
            })
        }
    }

    #[gpui::test]
    fn syllables_are_as_wide_as_the_open_video_shows_them(cx: &mut TestAppContext) {
        let workspace = workspace(cx);
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.update(|cx| cx.set_global(MediaSessionHandle(media.clone())));
        let (_window, effects) = open_window(cx);
        let song = load_ass(
            b"[Script Info]\nPlayResX: 640\nPlayResY: 480\n\n[V4+ Styles]\n\
              Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
              Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
              [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n",
        );
        let song = SubtitleDocument::new(song.document);
        workspace.update(cx, |w, cx| w.create_unsaved_in(WindowId(0), song, cx));
        media.update(cx, |media, cx| {
            let video = VideoMetadata {
                width: 1920,
                height: 1080,
                frame_count: 250,
                ..VideoMetadata::default()
            };
            media.set_video(
                Some("ep.mkv".into()),
                video,
                Timecodes::cfr(25, 1, 250),
                vec![0],
                cx,
            );
        });
        cx.run_until_parked();

        let widths = effects.update(cx, |e, cx| {
            e.controller_mut(cx)
                .set_measure(Some(Arc::new(SquareLetters)));
            e.edit(cx, |c, doc| {
                assert!(c.new_graph(doc));
                let entry = document_graphs(doc.document()).remove(0);
                let mut graph = entry.graph.expect("readable");
                graph.nodes.push(GraphNode::new("info", "units.info"));
                let end = |node: &str, port: &str| GraphEnd {
                    node: node.to_owned(),
                    port: port.to_owned(),
                };
                graph.wires.push(GraphWire {
                    from: end("info", "width"),
                    to: end("emit", "layer"),
                    via: Vec::new(),
                });
                edit_graph(doc, entry.line, &graph).expect("edits");
                c.refresh(doc);
                assert!(c.apply(false, doc));
                c.finish_apply_blocking(doc);
                let made = doc.document().lines().filter(|l| l.layer.value != 0);
                made.map(|l| l.layer.value).collect::<Vec<_>>()
            })
        });
        assert_eq!(widths, Some(vec![15, 15]));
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
        let (_, effects) = open_window(cx);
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
            let blocked = cx.update(|cx| NodeEffects::plugin_nodes_changed(&OnePlugin { on }, cx));
            assert_eq!(blocked.is_empty(), on);
            effects.read_with(cx, |e, _| {
                let runs = e.controller().problems().iter().all(|p| p.node != "glow");
                assert_eq!(runs, on);
            });
            assert_eq!(written(cx), before);
        }

        effects.update(cx, |e, cx| {
            e.with_document(cx, |c, doc| c.set_seed(4711, doc));
        });
        cx.update(|cx| NodeEffects::plugin_nodes_changed(&OnePlugin { on: false }, cx));
        assert_eq!(written(cx), before);
        cx.executor().advance_clock(COMMIT_DELAY);
        cx.run_until_parked();
        let file = String::from_utf8_lossy(&written(cx)).into_owned();
        assert!(file.contains("\"seed\":4711") && file.contains("com.example.glow"));
    }

    #[gpui::test]
    fn the_source_line_follows_the_video_of_its_own_window(cx: &mut TestAppContext) {
        let workspace = workspace(cx);
        let media = cx.new(|_| MediaSessionEntity::new());
        cx.update(|cx| cx.set_global(MediaSessionHandle(media)));
        let windows = [open_window(cx), open_window(cx)];
        let effects = windows[1].1.clone();
        let song = load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ki\n\
              Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\k50}ra\n",
        );
        let document = SubtitleDocument::new(song.document);
        workspace.update(cx, |w, cx| w.create_unsaved_in(WindowId(1), document, cx));
        cx.run_until_parked();
        effects.update(cx, |e, cx| {
            e.controller_mut(cx)
                .set_measure(Some(Arc::new(NoopTextMeasurePort)));
            e.set_mode(true, cx);
            assert_eq!(e.edit(cx, |c, doc| c.new_graph(doc)), Some(true));
            e.controller_mut(cx).set_preview_on_video(true);
        });

        let source_start_after = |window: usize, ms, cx: &mut TestAppContext| {
            let media = windows[window].1.read_with(cx, |e, cx| e.media(cx));
            media
                .expect("open")
                .update(cx, |media, cx| media.seek_ms(ms, Instant::now(), cx));
            effects.read_with(cx, |e, cx| {
                e.controller()
                    .source_start_ms(e.document(cx).expect("open"))
            })
        };
        for active in [0, 1] {
            workspace.update(cx, |w, cx| w.activate_window(WindowId(active), cx));
            cx.run_until_parked();
            assert_eq!(source_start_after(1, 3_500, cx), 3_000);
            assert_eq!(source_start_after(0, 1_500, cx), 3_000);
            assert_eq!(source_start_after(1, 1_500, cx), 1_000);
        }
    }

    #[gpui::test]
    fn closing_the_last_document_keeps_the_mode_on_and_forgets_its_graph(cx: &mut TestAppContext) {
        let workspace = workspace(cx);
        let (_, effects) = open_window(cx);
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
        let workspace = workspace(cx);
        let (_, effects) = open_window(cx);
        let document = workspace.update(cx, |w, cx| w.create_new(cx));
        let session = workspace
            .read_with(cx, |w, _| w.session_entity(document))
            .expect("open");
        effects.update(cx, |e, cx| {
            e.edit(cx, |c, doc| c.new_graph(doc));
            e.with_document(cx, |c, doc| c.set_seed(4711, doc));
            assert!(e.controller().has_pending_edit());
        });

        let saved = workspace
            .update(cx, |w, cx| {
                w.prepare_save(document, Some("graph.ass".into()), None, cx)
            })
            .expect("saves");
        let file = encode_ass(&saved.snapshot.parts, SaveOptions::default());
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

        let revision = |cx: &TestAppContext| session.read_with(cx, |s, _| s.session().revision());
        let before = revision(cx);
        for seed in [1, 42] {
            effects.update(cx, |e, cx| {
                e.with_document(cx, |c, doc| c.set_seed(seed, doc));
            });
        }
        cx.executor().advance_clock(COMMIT_DELAY);
        cx.run_until_parked();
        assert!(!effects.read_with(cx, |e, _| e.controller().has_pending_edit()));
        assert_eq!(revision(cx), before);
    }

    #[gpui::test]
    fn a_pick_on_the_video_sets_the_point_until_the_selection_changes(cx: &mut TestAppContext) {
        let workspace = workspace(cx);
        let (_, effects) = open_window(cx);
        cx.update(|cx| cx.set_global(VideoOverlayRegistry::new()));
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
