use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, ClipboardItem,
    Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, Keystroke, Modifiers, MouseDownEvent, ParentElement as _, Pixels, Render,
    RenderImage, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, canvas, div, img, point, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::{
    PluginApiBridge, PluginLifecycleEvent, PluginRpcError, WebViewPanelSpec,
};
use hikari_shell::controls::{Button, ScrollBar};
use hikari_shell::{
    CommandRegistry, EmptyStateView, HotkeyWindow, I18nEntity, KeymapHandle, LocaleChanged,
    LocaleDirectionExt as _, OverlayOcclusion, OverlayOcclusionEvent, OverlayOcclusionHandle,
    PanelDescriptor, PanelRegistration, TextMenuAction, TextMenuCapabilities, active_theme,
    colour_to_rgba, menu_is_open, panel_padding_px, show_context_menu, text_menu_spec,
};
use hikari_webview_core::{
    DisplaySupport, ForwardedShortcut, LoadedPanelsLedger, LogicalRect, PageQuestion,
    PageTextCommand, PageTextMenu, PanelLifecycleState, SessionEvent, ViewRequest, WebViewBackend,
    WebViewCallbacks, WebViewHandle, WebViewPanelSession, WebViewStart, current_os_release,
    detect_support, xwayland_relaunch_command,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};

use crate::page_plugin::{PageAnswer, PagePlugin, note_panel, page_plugin};
use crate::{
    WebViewRuntime, panel_placement, resolve_panel_icon, snapshot_to_render_image,
    theme_tokens_from_resolved,
};

const LOADING_TEXT_DELAY: Duration = Duration::from_millis(300);
const PICTURE_DEADLINE: Duration = Duration::from_millis(60);
const FRAMES_UNTIL_PICTURE_SHOWS: u32 = 2;

fn command_for_page_key(shortcut: &ForwardedShortcut, cx: &App) -> Option<String> {
    let key = shortcut.key.to_ascii_lowercase();
    let is_passed_on = match key.as_str() {
        "s" | "z" => true,
        "p" => shortcut.shift,
        _ => false,
    };
    if !is_passed_on || !shortcut.ctrl || shortcut.alt {
        return None;
    }
    let keystroke = Keystroke {
        modifiers: Modifiers {
            control: true,
            shift: shortcut.shift,
            ..Modifiers::default()
        },
        key,
        key_char: None,
    };
    let keymap = cx.try_global::<KeymapHandle>()?.0.read(cx);
    keymap
        .resolve_keystroke(HotkeyWindow::Global, &keystroke, false, false)
        .map(str::to_owned)
}

async fn engine_started(
    backend: &dyn WebViewBackend,
    data_folder: &Path,
    cx: &mut AsyncApp,
) -> Result<Option<Box<dyn WebViewStart>>, String> {
    let Some(mut start) = backend.begin_start(data_folder) else {
        return Ok(None);
    };
    while !start.poll()? {
        cx.background_executor()
            .timer(Duration::from_millis(8))
            .await;
    }
    Ok(Some(start))
}

/// gpui drops this with the first frame that doesn't draw the panel.
struct DrawnMark;

/// HikariSub's text menu over the page `view` belongs to.
struct OpenTextMenu {
    view: u64,
    chosen: Rc<Cell<Option<PageTextCommand>>>,
}

fn page_command(action: TextMenuAction) -> PageTextCommand {
    match action {
        TextMenuAction::Undo => PageTextCommand::Undo,
        TextMenuAction::Redo => PageTextCommand::Redo,
        TextMenuAction::Cut => PageTextCommand::Cut,
        TextMenuAction::Copy => PageTextCommand::Copy,
        TextMenuAction::Paste => PageTextCommand::Paste,
        TextMenuAction::Delete => PageTextCommand::Delete,
        TextMenuAction::SelectAll => PageTextCommand::SelectAll,
    }
}

struct SnapshotReady {
    image: Option<Arc<RenderImage>>,
    capture_us: u64,
}

/// Dockable GPUI view hosting one full-trust plugin web view panel.
pub struct WebViewPanelView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    window: AnyWindowHandle,
    session: WebViewPanelSession,
    ipc_tx: Sender<(u64, String)>,
    ipc_rx: Receiver<(u64, String)>,
    menu_tx: Sender<(u64, PageTextMenu)>,
    menu_rx: Receiver<(u64, PageTextMenu)>,
    text_menu: Option<OpenTextMenu>,
    creating: Option<Task<()>>,
    drawn: Option<(EntityId, Subscription)>,
    snap_tx: Sender<SnapshotReady>,
    snap_rx: Receiver<SnapshotReady>,
    last_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    pending_show_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    snapshot: Option<Arc<RenderImage>>,
    snapshot_painted_frames: u32,
    covered_since: Option<Instant>,
    clear_snapshot_after_frames: u32,
    scale_factor: f32,
    closed: bool,
    opening_since: Option<Instant>,
    loading_shown: bool,
    last_capture_us: u64,
    blocked_navigations: Arc<AtomicUsize>,
    blocked_popups: Arc<AtomicUsize>,
    shortcuts_forwarded: Vec<ForwardedShortcut>,
    stand_in: Option<AnyView>,
    body_scroll: ScrollHandle,
    occlusion_entity: Option<Entity<OverlayOcclusion>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for WebViewPanelView {}

impl Focusable for WebViewPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WebViewPanelView {
    pub fn new(
        spec: WebViewPanelSpec,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let scale_factor = window.scale_factor();

        let support = cx
            .try_global::<WebViewRuntime>()
            .and_then(|rt| rt.support_override.clone())
            .unwrap_or_else(|| {
                let raw = HasWindowHandle::window_handle(window)
                    .ok()
                    .map(|h| h.as_raw());
                let os_release = current_os_release();
                detect_support(
                    os_release.as_deref(),
                    raw,
                    std::env::var_os("WAYLAND_DISPLAY").is_some(),
                )
            });

        let theme = theme_tokens_from_resolved(&active_theme(cx));
        let locale = i18n.read(cx).locale().to_string();

        let session = if let Some(rt) = cx.try_global::<WebViewRuntime>() {
            let ledger = rt.ledger.lock().unwrap_or_else(|e| e.into_inner());
            WebViewPanelSession::new(spec, support, Some(&ledger), theme, locale)
        } else {
            WebViewPanelSession::new(spec, support, None, theme, locale)
        };

        let (ipc_tx, ipc_rx) = mpsc::channel();
        let (menu_tx, menu_rx) = mpsc::channel();
        let (snap_tx, snap_rx) = mpsc::channel::<SnapshotReady>();

        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe(&i18n, |this, i18n, _event: &LocaleChanged, cx| {
                let next = i18n.read(cx).locale().to_string();
                this.session.push_locale(next);
                cx.notify();
            }),
        );

        let occlusion_entity = cx
            .try_global::<OverlayOcclusionHandle>()
            .map(|h| h.0.clone());

        if let Some(occ) = occlusion_entity.clone() {
            subscriptions.push(
                cx.subscribe(&occ, |this, _, event: &OverlayOcclusionEvent, cx| {
                    let OverlayOcclusionEvent::Changed { window_id } = *event;
                    if window_id == this.window.window_id() {
                        this.sync_occlusion_state(cx);
                    }
                }),
            );
        }

        let panel = cx.entity().downgrade();
        subscriptions.push(cx.on_window_closed(move |cx, closed| {
            let _ = panel.update(cx, |panel, cx| {
                if panel.window.window_id() == closed {
                    panel.leave_window(cx);
                }
            });
        }));

        subscriptions.push(cx.on_app_quit(|this, cx| {
            this.teardown(cx);
            async {}
        }));

        cx.on_release(|this, cx| this.teardown(cx)).detach();

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                let alive = this.update(cx, |view, cx| {
                    view.tick(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        note_panel(cx.weak_entity(), cx);
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            i18n,
            window: gpui::Window::window_handle(window),
            session,
            ipc_tx,
            ipc_rx,
            menu_tx,
            menu_rx,
            text_menu: None,
            creating: None,
            drawn: None,
            snap_tx,
            snap_rx,
            last_bounds: Rc::new(RefCell::new(None)),
            pending_show_bounds: Rc::new(RefCell::new(None)),
            snapshot: None,
            snapshot_painted_frames: 0,
            covered_since: None,
            clear_snapshot_after_frames: 0,
            scale_factor,
            closed: false,
            opening_since: None,
            loading_shown: false,
            last_capture_us: 0,
            blocked_navigations: Arc::new(AtomicUsize::new(0)),
            blocked_popups: Arc::new(AtomicUsize::new(0)),
            shortcuts_forwarded: Vec::new(),
            stand_in: None,
            body_scroll: ScrollHandle::new(),
            occlusion_entity,
            _subscriptions: subscriptions,
        };
        this.follow_plugin(cx);
        this
    }

    pub fn lifecycle_state(&self) -> &PanelLifecycleState {
        self.session.state()
    }

    pub fn load_error(&self) -> Option<&str> {
        self.session.load_error()
    }

    pub fn is_held(&self) -> bool {
        matches!(self.session.state(), PanelLifecycleState::Held)
    }

    pub fn has_live_webview(&self) -> bool {
        self.session.has_handle()
    }

    pub fn is_parked(&self) -> bool {
        self.session.is_parked()
    }

    pub fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub fn last_capture_us(&self) -> u64 {
        self.last_capture_us
    }

    pub fn last_bounds(&self) -> Option<Bounds<Pixels>> {
        *self.last_bounds.borrow()
    }

    pub fn blocked_navigations(&self) -> usize {
        self.blocked_navigations.load(Ordering::Relaxed)
    }

    pub fn blocked_popups(&self) -> usize {
        self.blocked_popups.load(Ordering::Relaxed)
    }

    pub fn forwarded_shortcuts(&self) -> &[ForwardedShortcut] {
        &self.shortcuts_forwarded
    }

    pub fn icon_valid(&self, window: &Window, cx: &App) -> bool {
        let theme = active_theme(cx);
        let rtl = self.i18n.read(cx).right_to_left();
        resolve_panel_icon(
            &self.session.spec().plugin_id,
            self.session.spec().icon.as_deref(),
            px(16.0),
            &theme,
            rtl,
            window,
            cx,
        )
        .is_some()
    }

    fn make_callbacks(&self, view_number: u64) -> WebViewCallbacks {
        let ipc = self.ipc_tx.clone();
        let menus = self.menu_tx.clone();
        let nav = Arc::clone(&self.blocked_navigations);
        let popups = Arc::clone(&self.blocked_popups);
        WebViewCallbacks {
            on_ipc: Arc::new(move |raw| drop(ipc.send((view_number, raw)))),
            on_blocked_navigation: Arc::new(move |_| {
                nav.fetch_add(1, Ordering::Relaxed);
            }),
            on_blocked_popup: Arc::new(move |_| {
                popups.fetch_add(1, Ordering::Relaxed);
            }),
            on_text_menu: Arc::new(move |menu| {
                let _ = menus.send((view_number, menu));
            }),
        }
    }

    fn raw_parent_or_synthetic(
        window: &Window,
        support: &DisplaySupport,
    ) -> Option<RawWindowHandle> {
        if let Ok(handle) = HasWindowHandle::window_handle(window) {
            return Some(handle.as_raw());
        }
        match support {
            DisplaySupport::ReadyX11 => Some(RawWindowHandle::Xcb(
                raw_window_handle::XcbWindowHandle::new(std::num::NonZeroU32::new(1)?),
            )),
            DisplaySupport::ReadyWindows => Some(RawWindowHandle::Win32(
                raw_window_handle::Win32WindowHandle::new(std::num::NonZeroIsize::new(1)?),
            )),
            _ => None,
        }
    }

    fn ensure_shown(&mut self, bounds: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if self.session.has_handle() {
            let _ = self.session.sync_bounds(to_logical_rect(bounds));
            return;
        }
        let Some(parent) = Self::raw_parent_or_synthetic(window, self.session.support()) else {
            return;
        };
        let Some(runtime) = cx.try_global::<WebViewRuntime>() else {
            return;
        };
        let backend = Arc::clone(&runtime.backend);
        let bridge = Arc::clone(&runtime.bridge);
        let data_folder = runtime.data_folder.clone();
        let bounds = to_logical_rect(bounds);
        let Some(request) =
            self.session
                .request_view(bounds, backend.as_ref(), &data_folder, bridge.as_ref())
        else {
            if !self.session.is_opening() {
                cx.notify();
            }
            return;
        };
        let callbacks = self.make_callbacks(request.number());
        self.creating = Some(cx.spawn(async move |this, cx| {
            let started = engine_started(backend.as_ref(), &data_folder, cx).await;
            let wanted = this.read_with(cx, |view, _| view.session.wants(&request));
            if !matches!(wanted, Ok(true)) {
                return;
            }
            let created = started
                .and_then(|_start| backend.create_child(parent, request.config.clone(), callbacks));
            let _ = this.update(cx, |view, cx| view.take_view(request, created, cx));
        }));
    }

    fn take_view(
        &mut self,
        request: ViewRequest,
        created: Result<Box<dyn WebViewHandle>, String>,
        cx: &mut Context<Self>,
    ) {
        self.with_ledger(cx, |session, bridge, ledger| {
            session.take_view(request, created, bridge, ledger)
        });
    }

    /// Triggers an explicit reload (from `"Load again"` on a held or errored panel).
    pub fn load_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.closed = false;
        let bounds = self.last_bounds.borrow().unwrap_or_else(|| {
            Bounds::new(gpui::point(px(0.0), px(0.0)), size(px(400.0), px(300.0)))
        });
        let Some(bridge) = cx
            .try_global::<WebViewRuntime>()
            .map(|rt| Arc::clone(&rt.bridge))
        else {
            return;
        };
        self.session.load_again(bridge.as_ref());
        self.ensure_shown(bounds, window, cx);
        cx.notify();
    }

    /// Applies a plugin lifecycle event (`Stopped`, `Disabled`, `Ready`, `Reloaded`).
    pub fn on_plugin_event(
        &mut self,
        event: &PluginLifecycleEvent,
        updated_spec: Option<WebViewPanelSpec>,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        let was_shown = self.session.is_shown();
        let Some((bridge, ledger)) = cx
            .try_global::<WebViewRuntime>()
            .map(|rt| (Arc::clone(&rt.bridge), Arc::clone(&rt.ledger)))
        else {
            return;
        };
        let mut ledger_guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
        let warning = self.session.on_plugin_event(
            event,
            updated_spec,
            bridge.as_ref(),
            Some(&mut ledger_guard),
        );
        drop(ledger_guard);
        if let Some(msg) = warning {
            bridge.log_panel_warning(
                &self.session.spec().plugin_id,
                &self.session.spec().title,
                &msg,
            );
        }
        if matches!(
            event,
            PluginLifecycleEvent::Stopped | PluginLifecycleEvent::Disabled
        ) {
            self.snapshot = None;
            self.covered_since = None;
        } else if was_shown
            && matches!(
                event,
                PluginLifecycleEvent::Ready | PluginLifecycleEvent::Reloaded { .. }
            )
            && let Some(win) = window
        {
            let bounds = self.last_bounds.borrow().unwrap_or_else(|| {
                Bounds::new(gpui::point(px(0.0), px(0.0)), size(px(400.0), px(300.0)))
            });
            self.ensure_shown(bounds, win, cx);
        }
        cx.notify();
    }

    pub(crate) fn take_post(&mut self, dock_id: &str, data: &Value) -> bool {
        let loaded = self.session.spec().dock_id == dock_id && self.session.has_handle();
        if loaded {
            self.session.push_panel_message(data);
        }
        loaded
    }

    pub(crate) fn follow_plugin(&mut self, cx: &mut Context<Self>) {
        let Some(plugin) = page_plugin(cx) else {
            return;
        };
        let spec = self.session.spec().clone();
        let current = plugin.current(&spec.dock_id, cx).filter(|now| *now != spec);
        let had_stand_in = self.stand_in.is_some();
        self.stand_in = plugin.stand_in(&spec, self.window.window_id(), cx);
        let event = match (&self.stand_in, &current) {
            (Some(_), _) if had_stand_in || self.is_held() => None,
            (Some(_), _) => Some(PluginLifecycleEvent::Stopped),
            (None, _) if had_stand_in => Some(PluginLifecycleEvent::Ready),
            (None, Some(now)) => Some(PluginLifecycleEvent::Reloaded {
                version: now.version.clone(),
            }),
            (None, None) => None,
        };
        if let Some(event) = event {
            self.on_plugin_event(&event, current, None, cx);
        }
        let settings = plugin.settings(&spec.plugin_id, cx);
        self.session.push_settings(settings);
        cx.notify();
    }

    fn answers(&self, question: PageQuestion, cx: &Context<Self>) -> PageAnswer {
        let panel = cx.weak_entity();
        Box::new(move |answer, cx| {
            let _ = panel.update(cx, |panel, _| panel.session.answer(question, answer));
        })
    }

    fn ask_plugin(
        &mut self,
        question: PageQuestion,
        ask: impl FnOnce(&dyn PagePlugin, &str, PageAnswer, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(plugin) = page_plugin(cx) else {
            let missing = PluginRpcError::refused("unavailable", "HikariSub offers no API here");
            return self.session.answer(question, Err(missing));
        };
        let answer = self.answers(question, cx);
        let asker = self.session.spec().plugin_id.clone();
        cx.defer(move |cx| ask(plugin.as_ref(), &asker, answer, cx));
    }

    fn send_to_plugin(&self, data: Value, cx: &mut Context<Self>) {
        if let Some(plugin) = page_plugin(cx) {
            let spec = self.session.spec().clone();
            cx.defer(move |cx| plugin.send(&spec, data, cx));
        }
    }

    fn teardown(&mut self, cx: &mut App) {
        self.closed = true;
        self.creating = None;
        *self.pending_show_bounds.borrow_mut() = None;
        self.occlusion_entity = None;
        if let Some((bridge, ledger)) = cx
            .try_global::<WebViewRuntime>()
            .map(|rt| (Arc::clone(&rt.bridge), Arc::clone(&rt.ledger)))
        {
            let mut ledger_guard = ledger.lock().unwrap_or_else(|e| e.into_inner());
            let _ = self.session.close(bridge.as_ref(), Some(&mut ledger_guard));
        }
        self.snapshot = None;
        self.covered_since = None;
    }

    /// The page can't move to another window, so it opens again where the panel is drawn next.
    fn leave_window(&mut self, cx: &mut Context<Self>) {
        self.creating = None;
        self.covered_since = None;
        self.snapshot = None;
        *self.last_bounds.borrow_mut() = None;
        *self.pending_show_bounds.borrow_mut() = None;
        self.with_ledger(cx, WebViewPanelSession::close);
    }

    pub fn close_panel(&mut self, cx: &mut Context<Self>) {
        self.teardown(cx);
        cx.notify();
    }

    fn note_drawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mark = window.use_keyed_state("drawn", cx, |_, _| DrawnMark);
        let known = self.drawn.as_ref().map(|(mark, _)| *mark);
        if known == Some(mark.entity_id()) {
            return;
        }
        let no_longer_drawn = cx.observe_release(&mark, |this, _, _| {
            this.drawn = None;
            this.park();
        });
        self.drawn = Some((mark.entity_id(), no_longer_drawn));
        self.sync_occlusion_state(cx);
    }

    fn make_room_for_notices(&mut self, cx: &App) {
        let (Some(occlusion), Some(panel)) = (&self.occlusion_entity, *self.last_bounds.borrow())
        else {
            return;
        };
        let notices = occlusion
            .read(cx)
            .notices_in(self.window.window_id(), panel);
        let places = notices
            .into_iter()
            .map(|notice| to_logical_rect(notice - panel.origin))
            .collect();
        let _ = self.session.cut_out(places);
    }

    fn sync_occlusion_state(&mut self, cx: &mut Context<Self>) {
        self.make_room_for_notices(cx);
        let is_covered = self.is_covered(cx);
        if !is_covered {
            self.covered_since = None;
        }
        if self.session.is_parked() {
            if !self.is_hidden(cx) {
                let _ = self.session.restore_from_overlay();
                self.clear_snapshot_after_frames = 2;
                cx.notify();
            }
        } else if is_covered && self.covered_since.is_none() && self.session.is_open() {
            self.replace_with_picture(cx);
        }
    }

    fn replace_with_picture(&mut self, cx: &mut Context<Self>) {
        self.covered_since = Some(Instant::now());
        self.snapshot = None;
        self.clear_snapshot_after_frames = 0;
        let pictures = self.snap_tx.clone();
        self.session.capture_snapshot(
            self.scale_factor,
            Box::new(move |picture, capture_us| {
                let image = picture.and_then(snapshot_to_render_image);
                let _ = pictures.send(SnapshotReady { image, capture_us });
            }),
        );
        cx.notify();
    }

    fn park(&mut self) {
        self.covered_since = None;
        if self.session.is_open() {
            let _ = self.session.park_for_overlay();
        }
    }

    fn park_once_picture_shows(&mut self, now: Instant, cx: &mut Context<Self>) {
        let Some(since) = self.covered_since else {
            return;
        };
        let picture_shows =
            self.snapshot.is_some() && self.snapshot_painted_frames >= FRAMES_UNTIL_PICTURE_SHOWS;
        if picture_shows || now.duration_since(since) >= PICTURE_DEADLINE {
            self.park();
        }
        cx.notify();
    }

    pub fn tick(&mut self, cx: &mut Context<Self>) {
        if let Some(rt) = cx.try_global::<WebViewRuntime>() {
            rt.backend.pump_events();
        }
        self.drain_snapshots(cx);
        self.drain_ipc(cx);
        self.follow_text_menu(cx);
        if self.session.limits_check_overdue(Instant::now()) {
            self.refuse_without_limits(cx);
        }
        self.follow_opening(Instant::now(), cx);
        if self.pending_show_bounds.borrow().is_some() && !self.session.is_opening() {
            cx.notify();
        }

        self.park_once_picture_shows(Instant::now(), cx);

        if self.clear_snapshot_after_frames > 0 {
            self.clear_snapshot_after_frames -= 1;
            if self.clear_snapshot_after_frames == 0 && !self.session.is_parked() {
                self.snapshot = None;
            }
            cx.notify();
        }
    }

    fn follow_opening(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.opening_since = self
            .session
            .is_opening()
            .then(|| self.opening_since.unwrap_or(now));
        let loading = self
            .opening_since
            .is_some_and(|since| now.duration_since(since) >= LOADING_TEXT_DELAY);
        if loading != self.loading_shown {
            self.loading_shown = loading;
            cx.notify();
        }
    }

    pub fn drain_snapshots(&mut self, cx: &mut Context<Self>) {
        while let Ok(ready) = self.snap_rx.try_recv() {
            self.last_capture_us = ready.capture_us;
            if self.covered_since.is_none() && !self.session.is_parked() {
                continue;
            }
            self.snapshot = ready.image;
            self.snapshot_painted_frames = 0;
            if self.snapshot.is_none() {
                self.park();
            }
            cx.notify();
        }
    }

    pub fn drain_ipc(&mut self, cx: &mut Context<Self>) {
        let Some(bridge) = cx
            .try_global::<WebViewRuntime>()
            .map(|rt| Arc::clone(&rt.bridge))
        else {
            return;
        };
        let now = Instant::now();
        if self.session.is_requesting() {
            return;
        }
        while let Ok((view_number, raw)) = self.ipc_rx.try_recv() {
            if !self.session.is_current_view(view_number) {
                continue;
            }
            if let Some(event) = self.session.handle_ipc_raw(&raw, now, bridge.as_ref()) {
                match event {
                    SessionEvent::Shortcut(sc) => {
                        self.run_shortcut(&sc, cx);
                        self.shortcuts_forwarded.push(sc);
                    }
                    SessionEvent::PanelMessage(data) => self.send_to_plugin(data, cx),
                    SessionEvent::Call {
                        question,
                        operation,
                        params,
                    } => self.ask_plugin(
                        question,
                        move |plugin, asker, answer, cx| {
                            plugin.call(asker, &operation, params, answer, cx);
                        },
                        cx,
                    ),
                    SessionEvent::SetSetting {
                        question,
                        setting,
                        value,
                    } => self.ask_plugin(
                        question,
                        move |plugin, asker, answer, cx| {
                            let kept = plugin.set_setting(asker, &setting, value, cx);
                            answer(kept.map(|()| Value::Null), cx);
                        },
                        cx,
                    ),
                    SessionEvent::LimitsChecked(false) => self.refuse_without_limits(cx),
                    SessionEvent::LimitsChecked(true) => self.open_checked_page(cx),
                    SessionEvent::ViewFailed => {
                        self.with_ledger(cx, WebViewPanelSession::close_failed_view);
                    }
                    SessionEvent::PageOpened => {
                        let _ = self.session.reveal(self.is_hidden(cx));
                    }
                    SessionEvent::LimitsCheckStarted
                    | SessionEvent::WarningLogged(_)
                    | SessionEvent::WarningSuppressed
                    | SessionEvent::InvalidIpc(_) => {}
                }
                cx.notify();
            }
        }
    }

    fn follow_text_menu(&mut self, cx: &mut Context<Self>) {
        while let Ok((view, wanted)) = self.menu_rx.try_recv() {
            if self.session.is_current_view(view) {
                self.open_text_menu(view, wanted, cx);
            }
        }
        if menu_is_open(self.window.window_id(), cx) {
            return;
        }
        if let Some(menu) = self.text_menu.take()
            && self.session.is_current_view(menu.view)
        {
            let _ = self.session.finish_text_menu(menu.chosen.get());
            self.in_window(cx, |panel, window, _| {
                if panel.focus_handle.is_focused(window) {
                    let _ = panel.session.focus_webview();
                }
            });
        }
    }

    fn open_text_menu(&mut self, view: u64, wanted: PageTextMenu, cx: &mut Context<Self>) {
        let Some(page) = *self.last_bounds.borrow() else {
            let _ = self.session.finish_text_menu(None);
            return;
        };
        let (across, down) = wanted.at;
        let place = point(
            page.size.width * across.clamp(0.0, 1.0),
            page.size.height * down.clamp(0.0, 1.0),
        );
        let capabilities = TextMenuCapabilities {
            read_only: false,
            has_selection: wanted.can_copy,
            has_text: true,
            can_undo: wanted.can_undo,
            can_redo: wanted.can_redo,
            can_paste: wanted.can_paste,
        };
        let chosen = Rc::new(Cell::new(None));
        let choose = Rc::clone(&chosen);
        let spec = text_menu_spec(
            page.origin + place,
            self.i18n.read(cx),
            capabilities,
            move |action, _, _| choose.set(Some(page_command(action))),
        );
        self.in_window(cx, move |panel, window, cx| {
            let _ = panel.session.focus_parent();
            window.focus(&panel.focus_handle, cx);
            if show_context_menu(window, cx, spec) {
                panel.text_menu = Some(OpenTextMenu { view, chosen });
            } else {
                let _ = panel.session.finish_text_menu(None);
            }
        });
    }

    fn in_window(
        &self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (window, panel) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| act(panel, window, cx))
            });
        });
    }

    fn is_hidden(&self, cx: &App) -> bool {
        self.drawn.is_none() || self.is_covered(cx)
    }

    fn is_covered(&self, cx: &App) -> bool {
        let (Some(occlusion), Some(bounds)) = (&self.occlusion_entity, *self.last_bounds.borrow())
        else {
            return false;
        };
        occlusion
            .read(cx)
            .is_occluded(self.window.window_id(), bounds)
    }

    fn shows_page(&self) -> bool {
        !self.closed
            && matches!(
                self.session.state(),
                PanelLifecycleState::Idle | PanelLifecycleState::Ready
            )
            && self.session.support().is_ready()
    }

    fn open_checked_page(&mut self, cx: &mut Context<Self>) {
        self.with_ledger(cx, WebViewPanelSession::open_checked_page);
    }

    fn refuse_without_limits(&mut self, cx: &mut Context<Self>) {
        self.with_ledger(cx, WebViewPanelSession::refuse_without_limits);
    }

    fn with_ledger(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(
            &mut WebViewPanelSession,
            &dyn PluginApiBridge,
            Option<&mut LoadedPanelsLedger>,
        ) -> Option<String>,
    ) {
        let Some(runtime) = cx.try_global::<WebViewRuntime>() else {
            return;
        };
        let bridge = Arc::clone(&runtime.bridge);
        let warning = {
            let mut ledger = runtime.ledger.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut self.session, bridge.as_ref(), Some(&mut ledger))
        };
        if let Some(message) = warning {
            let spec = self.session.spec();
            bridge.log_panel_warning(&spec.plugin_id, &spec.title, &message);
        }
        cx.notify();
    }

    fn run_shortcut(&self, shortcut: &ForwardedShortcut, cx: &mut Context<Self>) {
        if shortcut.key == "Escape" {
            let _ = self.session.focus_parent();
            return;
        }
        let Some(command) = command_for_page_key(shortcut, cx) else {
            return;
        };
        let (window, panel) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let focused_before = window.focused(cx);
                let _ = CommandRegistry::dispatch_global(&command, &Value::Null, Some(window), cx);
                if window.focused(cx) != focused_before {
                    let _ = panel.read_with(cx, |panel, _| panel.session.focus_parent());
                }
            });
        });
    }

    fn format_ftl(&self, id: &str, arg1: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        let mut out = String::new();
        if self.i18n.read(cx).format_into(id, &args, &mut out) {
            SharedString::from(out)
        } else {
            SharedString::from(self.i18n.read(cx).get(id).into_owned())
        }
    }

    fn render_loading(&self, cx: &App) -> impl IntoElement {
        let text = self
            .i18n
            .read(cx)
            .get("plugins-loading-the-panel")
            .into_owned();
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(panel_padding_px())
            .text_color(colour_to_rgba(active_theme(cx).roles.text()))
            .child(EmptyStateView::new(SharedString::from(text)).with_icon("plugins"))
    }

    fn render_non_webview_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let i18n = self.i18n.read(cx);

        let column = match self.session.state().clone() {
            PanelLifecycleState::Held => {
                let heading = self.format_ftl(
                    "plugins-hikarisub-closed-while-s-panel",
                    &self.session.spec().title,
                    cx,
                );
                let detail = SharedString::from(
                    i18n.get("plugins-its-panels-stay-closed-until")
                        .into_owned(),
                );
                let load_again_label =
                    SharedString::from(i18n.get("plugins-load-again").into_owned());
                div()
                    .my_auto()
                    .flex_none()
                    .w_full()
                    .max_w(px(480.0))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap_3()
                    .child(div().w_full().min_w_0().child(heading))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(detail),
                    )
                    .child(
                        Button::new("webview-load-again", load_again_label)
                            .primary()
                            .on_click(
                                cx.listener(|this, _ev, window, cx| this.load_again(window, cx)),
                            ),
                    )
            }
            PanelLifecycleState::Error(detail) => {
                let heading =
                    SharedString::from(i18n.get("plugins-the-panel-couldn-t-load").into_owned());
                let copy_label = SharedString::from(i18n.get("plugins-copy-0be4419c").into_owned());
                let load_again_label =
                    SharedString::from(i18n.get("plugins-load-again").into_owned());
                let detail_for_copy = detail.clone();
                div()
                    .my_auto()
                    .flex_none()
                    .w_full()
                    .max_w(px(480.0))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap_3()
                    .child(div().w_full().min_w_0().child(heading))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(detail)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .flex_wrap()
                            .justify_center()
                            .gap_2()
                            .child(Button::new("webview-copy-error", copy_label).on_click(
                                cx.listener(move |_this, _ev, _window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        detail_for_copy.clone(),
                                    ));
                                }),
                            ))
                            .child(
                                Button::new("webview-retry-load", load_again_label)
                                    .primary()
                                    .on_click(cx.listener(|this, _ev, window, cx| {
                                        this.load_again(window, cx);
                                    })),
                            ),
                    )
            }
            PanelLifecycleState::NeedsX11(_) => {
                let heading =
                    SharedString::from(i18n.get("plugins-webview-needs-x11").into_owned());
                let relaunch =
                    SharedString::from(i18n.get("plugins-webview-restart-xwayland").into_owned());
                div()
                    .my_auto()
                    .flex_none()
                    .w_full()
                    .max_w(px(480.0))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap_3()
                    .child(div().w_full().min_w_0().child(heading))
                    .child(
                        Button::new("webview-restart-xwayland", relaunch)
                            .primary()
                            .on_click(cx.listener(|_this, _ev, _window, cx| {
                                if let Ok(exe) = std::env::current_exe() {
                                    let args: Vec<_> = std::env::args_os().skip(1).collect();
                                    if xwayland_relaunch_command(&exe, &args).spawn().is_ok() {
                                        cx.quit();
                                    }
                                }
                            })),
                    )
            }
            PanelLifecycleState::DisabledAlmaLinux9 => {
                let msg = SharedString::from(
                    i18n.get("plugins-webview-disabled-almalinux9").into_owned(),
                );
                return div()
                    .size_full()
                    .bg(colour_to_rgba(roles.panel()))
                    .child(EmptyStateView::new(msg).with_icon("plugins"))
                    .into_any_element();
            }
            PanelLifecycleState::Stopped
            | PanelLifecycleState::Disabled
            | PanelLifecycleState::Idle
            | PanelLifecycleState::Ready => {
                let placeholder = self.format_ftl(
                    "plugins-the-layout-keeps-this-place",
                    &self.session.spec().title,
                    cx,
                );
                return div()
                    .size_full()
                    .bg(colour_to_rgba(roles.panel()))
                    .child(EmptyStateView::new(placeholder).with_icon("plugins"))
                    .into_any_element();
            }
        };

        div()
            .relative()
            .size_full()
            .min_w_0()
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .id("webview-non-webview-body")
                    .size_full()
                    .min_w_0()
                    .track_scroll(&self.body_scroll)
                    .overflow_y_scroll()
                    .p(panel_padding_px())
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(column),
            )
            .child(ScrollBar::vertical("webview-non-webview-scroll", &self.body_scroll).at_edge())
            .into_any_element()
    }
}

impl BasePanel for WebViewPanelView {
    fn panel_name(&self) -> &'static str {
        "plugin-webview"
    }

    fn dump(&self, _cx: &App) -> PanelState {
        let mut state = PanelState::new(self.session.spec().dock_id.clone());
        state.info = PanelInfo::panel(json!({
            "plugin_id": self.session.spec().plugin_id,
            "panel_id": self.session.spec().panel_id,
            "dock_id": self.session.spec().dock_id,
        }));
        state
    }
}

impl Panel for WebViewPanelView {
    fn title(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let rtl = self.i18n.read(cx).right_to_left();
        let icon = resolve_panel_icon(
            &self.session.spec().plugin_id,
            self.session.spec().icon.as_deref(),
            px(16.0),
            &theme,
            rtl,
            window,
            cx,
        );
        let dir = self.i18n.read(cx).direction();
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap_1()
            .min_w_0()
            .children(icon)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(self.session.spec().title.clone())),
            )
    }
}

impl Render for WebViewPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale_factor = window.scale_factor();
        let _ = self.session.set_scale(self.scale_factor);
        let drawn_in = gpui::Window::window_handle(window);
        if self.window.window_id() != drawn_in.window_id() {
            self.leave_window(cx);
            self.window = drawn_in;
        }
        self.note_drawn(window, cx);
        let resolved_theme = active_theme(cx);
        self.session
            .push_theme(theme_tokens_from_resolved(&resolved_theme));

        if let Some(plugin) = page_plugin(cx) {
            let spec = self.session.spec().clone();
            window.use_keyed_state("shown", cx, move |_, cx| plugin.panel_shown(&spec, cx));
        }
        if let Some(stand_in) = self.stand_in.clone() {
            return div().size_full().child(stand_in);
        }

        let pending = self.pending_show_bounds.borrow_mut().take();
        if self.shows_page()
            && let Some(bounds) = pending
        {
            self.ensure_shown(bounds, window, cx);
            self.sync_occlusion_state(cx);
        }

        if self.snapshot.is_some() {
            self.snapshot_painted_frames = self.snapshot_painted_frames.saturating_add(1);
        }

        if !self.shows_page() {
            return div().size_full().child(self.render_non_webview_body(cx));
        }

        let last_bounds = Rc::clone(&self.last_bounds);
        let pending_show = Rc::clone(&self.pending_show_bounds);
        let needs_show = !self.session.has_handle();
        let panel = cx.entity().downgrade();
        let snapshot_layer = self
            .snapshot
            .clone()
            .map(|image| img(image).size_full().absolute().top_0().left_0());

        div()
            .relative()
            .size_full()
            .bg(colour_to_rgba(resolved_theme.roles.background()))
            .children(snapshot_layer)
            .children(self.loading_shown.then(|| self.render_loading(cx)))
            .child(
                canvas(
                    |_bounds, _window, _cx| (),
                    move |bounds, (), window, _| {
                        let changed = *last_bounds.borrow() != Some(bounds);
                        *last_bounds.borrow_mut() = Some(bounds);
                        if needs_show || changed {
                            *pending_show.borrow_mut() = Some(bounds);
                        }
                        window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                            if phase.capture() {
                                let _ =
                                    panel.read_with(cx, |panel, _| panel.session.focus_parent());
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}

/// Lazy `PanelRegistration` for one full-trust plugin web view panel.
pub struct WebViewPanelRegistration {
    spec: WebViewPanelSpec,
}

impl WebViewPanelRegistration {
    pub fn new(spec: WebViewPanelSpec) -> Self {
        Self { spec }
    }

    pub fn spec(&self) -> &WebViewPanelSpec {
        &self.spec
    }
}

impl PanelRegistration for WebViewPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let (min_w, min_h) = self.spec.minimum_size;
        PanelDescriptor {
            icon: self.spec.icon.clone().map(Cow::Owned),
            preferred_placement: panel_placement(self.spec.area),
            minimum_body_hint: size(px(min_w as f32), px(min_h as f32)),
            show_in_view_menu: true,
            ..PanelDescriptor::new(
                Cow::Owned(self.spec.dock_id.clone()),
                Cow::Borrowed("plugins-panel"),
            )
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let (min_w, min_h) = self.spec.minimum_size;
        let icon_role = self
            .spec
            .icon
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|raw| {
                SharedString::from(hikari_theme::plugin_icon_role(&self.spec.plugin_id, raw))
            })
            .unwrap_or_else(|| SharedString::from(hikari_plugin_protocol::DEFAULT_PANEL_ICON));
        let meta = DockPanelMeta {
            name: self.spec.dock_id.clone(),
            title: SharedString::from(self.spec.title.clone()),
            icon: Some(icon_role),
            tip: None,
            min_size: size(px(min_w as f32), px(min_h as f32)),
            closable: true,
            floatable: true,
            allowed_in_sidebar: true,
            preferred_placement: panel_placement(self.spec.area),
        };
        let spec = self.spec.clone();
        let i18n = i18n.clone();
        let entity = cx.new(|cx| WebViewPanelView::new(spec, i18n, window, cx));
        DockPanelEntry::new(meta, entity)
    }
}

fn to_logical_rect(bounds: Bounds<Pixels>) -> LogicalRect {
    LogicalRect::new(
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PagePluginHandle, follow_page_plugins, post_to_page};
    use gpui::{TestAppContext, VisualTestContext};
    use hikari_plugin_protocol::{PanelArea, TrustTier};
    use hikari_shell::{
        ContextMenuHost, Keymap, context_menu_for, covers_web_views, cuts_into_web_views,
        install_shell_globals,
    };
    use hikari_webview_core::{FakeWebViewBackend, LimitsProof, WebViewCreateConfig};
    use std::any::Any;

    thread_local! {
        static APP: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
    }

    /// Runs an app task inside `create_child`, like WebView2 while it waits.
    struct BackendThatRunsTasks(FakeWebViewBackend);

    impl WebViewBackend for BackendThatRunsTasks {
        fn name(&self) -> &'static str {
            self.0.name()
        }

        fn uses_https_scheme(&self) -> bool {
            self.0.uses_https_scheme()
        }

        fn create_child(
            &self,
            parent: RawWindowHandle,
            config: WebViewCreateConfig,
            callbacks: WebViewCallbacks,
        ) -> Result<Box<dyn WebViewHandle>, String> {
            let app = APP.with_borrow(|app| app.clone().unwrap());
            app.update(|cx| cx.refresh_windows());
            self.0.create_child(parent, config, callbacks)
        }

        fn limits_proof(&self) -> &LimitsProof {
            self.0.limits_proof()
        }
    }

    struct NoApi;

    impl PluginApiBridge for NoApi {}

    struct Popup;

    impl Render for Popup {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(covers_web_views())
        }
    }

    /// Draws the panel and the popup like the dock: only again when they change themselves.
    struct Workspace {
        panel: Entity<WebViewPanelView>,
        popup: Entity<Popup>,
        menus: Entity<ContextMenuHost>,
        shown: Shown,
    }

    fn menus(cx: &mut Context<Workspace>) -> Entity<ContextMenuHost> {
        let i18n = cx.new(|_| I18nEntity::bundled());
        cx.new(|_| ContextMenuHost::new(i18n, Keymap::with_defaults()))
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Shown {
        Panel,
        Home,
        Popup,
        Toast,
    }

    impl Render for Workspace {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let full = gpui::StyleRefinement::default().absolute().size_full();
            let toast = div().absolute().w(px(40.0)).h(px(20.0));
            div()
                .size_full()
                .children(
                    (self.shown != Shown::Home).then(|| self.panel.clone().cached(full.clone())),
                )
                .children((self.shown == Shown::Popup).then(|| self.popup.clone().cached(full)))
                .children((self.shown == Shown::Toast).then(|| toast.child(cuts_into_web_views())))
                .child(self.menus.clone())
        }
    }

    fn next_tick(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_millis(9));
        cx.run_until_parked();
    }

    struct OpenedBoard<'a> {
        backend: Arc<BackendThatRunsTasks>,
        workspace: Entity<Workspace>,
        panel: Entity<WebViewPanelView>,
        root: std::path::PathBuf,
        cx: &'a mut VisualTestContext,
    }

    fn open_board<'a>(name: &str, cx: &'a mut TestAppContext) -> OpenedBoard<'a> {
        APP.set(Some(cx.to_async()));
        let root = std::env::temp_dir().join(format!("hikari-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("panel.html"), "<p>panel</p>").unwrap();
        let backend = Arc::new(BackendThatRunsTasks(
            FakeWebViewBackend::with_unchecked_limits(false),
        ));
        let (runtime, _) = WebViewRuntime::new(
            backend.clone(),
            Arc::new(NoApi),
            root.join("plugin-panels.json"),
            root.join("web-view"),
        );
        cx.update(|cx| {
            install_shell_globals(cx);
            cx.set_global(runtime.with_support_override(DisplaySupport::ReadyX11));
        });
        let spec = WebViewPanelSpec {
            plugin_id: "com.example.board".into(),
            panel_id: "board".into(),
            dock_id: "plugin:com.example.board/board".into(),
            title: "Board".into(),
            icon: None,
            area: PanelArea::Right,
            minimum_size: (220, 100),
            entry: "panel.html".into(),
            plugin_root: root.clone(),
            version: "1.0.0".into(),
            trust: TrustTier::Unrestricted,
        };
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (workspace, cx) = cx.add_window_view(|window, cx| Workspace {
            panel: cx.new(|cx| WebViewPanelView::new(spec, i18n, window, cx)),
            popup: cx.new(|_| Popup),
            menus: menus(cx),
            shown: Shown::Panel,
        });
        let panel = workspace.read_with(cx, |workspace, _| workspace.panel.clone());
        OpenedBoard {
            backend,
            workspace,
            panel,
            root,
            cx,
        }
    }

    #[gpui::test]
    fn a_panel_opens_while_other_tasks_use_the_app(cx: &mut TestAppContext) {
        let OpenedBoard {
            backend,
            workspace,
            panel,
            root,
            cx,
        } = open_board("panel-view", cx);
        let tell = |cx: &mut VisualTestContext, message: &str| {
            backend.0.emit_ipc(0, message);
            next_tick(cx);
        };

        next_tick(cx);
        assert_eq!(backend.0.records().len(), 1);
        tell(cx, r#"{"kind":"limits_checked","contained":true}"#);
        assert!(panel.read_with(cx, |panel, _| panel.has_live_webview()));
        assert!(!panel.read_with(cx, |panel, _| panel.session.is_open()));
        tell(cx, r#"{"kind":"page_opened"}"#);
        assert!(panel.read_with(cx, |panel, _| panel.session.is_open()));
        assert_eq!(backend.0.records().len(), 1);

        let show = |cx: &mut VisualTestContext, shown| {
            workspace.update(cx, |workspace, cx| {
                workspace.shown = shown;
                cx.notify();
            });
            for _ in 0..4 {
                next_tick(cx);
            }
            let page = backend.0.records().pop().unwrap();
            let page = page.lock().unwrap();
            assert_eq!(page.scale, 2.0);
            (page.parked, page.cut_out.len())
        };
        assert_eq!(show(cx, Shown::Panel), (false, 0));
        assert_eq!(show(cx, Shown::Home), (true, 0));
        assert_eq!(show(cx, Shown::Panel), (false, 0));
        assert_eq!(show(cx, Shown::Popup), (true, 0));
        assert_eq!(show(cx, Shown::Panel), (false, 0));
        assert_eq!(show(cx, Shown::Toast), (false, 1));
        assert_eq!(show(cx, Shown::Panel), (false, 0));

        show(cx, Shown::Home);
        let (_, cx) = cx.add_window_view(|_, cx| Workspace {
            panel: panel.clone(),
            popup: cx.new(|_| Popup),
            menus: menus(cx),
            shown: Shown::Panel,
        });
        for _ in 0..4 {
            next_tick(cx);
        }
        assert!(backend.0.records()[0].lock().unwrap().closed);
        assert_eq!(backend.0.records().len(), 2);

        backend
            .0
            .emit_ipc(1, hikari_webview_core::VIEW_FAILED_MESSAGE);
        next_tick(cx);
        assert!(panel.read_with(cx, |panel, _| panel.load_error().is_some()));
        assert!(!panel.read_with(cx, |panel, _| panel.has_live_webview()));

        panel.update(cx, |panel, cx| panel.close_panel(cx));
        APP.set(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn a_page_gets_the_text_command_the_user_chose(cx: &mut TestAppContext) {
        let OpenedBoard {
            backend, root, cx, ..
        } = open_board("panel-menu", cx);
        next_tick(cx);
        let opened = [
            r#"{"kind":"limits_checked","contained":true}"#,
            r#"{"kind":"page_opened"}"#,
        ];
        for message in opened {
            backend.0.emit_ipc(0, message);
            next_tick(cx);
        }
        let wanted = PageTextMenu {
            at: (0.5, 0.5),
            can_undo: true,
            can_redo: true,
            can_copy: true,
            can_paste: true,
        };
        for keys in [&["down", "enter"][..], &["escape"]] {
            backend.0.emit_text_menu(0, wanted);
            next_tick(cx);
            cx.update(|window, cx| {
                let menu = context_menu_for(Window::window_handle(window).window_id(), cx).unwrap();
                for key in keys {
                    let key = Keystroke::parse(key).unwrap();
                    assert!(menu.update(cx, |menu, cx| menu.handle_key(&key, window, cx)));
                }
            });
            next_tick(cx);
        }
        {
            let records = backend.0.records();
            let page = records[0].lock().unwrap();
            let chosen = [Some(PageTextCommand::Undo), None];
            assert_eq!(page.finished_text_menus, chosen);
            assert_eq!(page.focus_calls, 2, "the page has the keyboard again");
        }
        APP.set(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn a_command_from_the_page_takes_the_keyboard_only_when_it_moves_the_focus(
        cx: &mut TestAppContext,
    ) {
        let OpenedBoard {
            backend, root, cx, ..
        } = open_board("panel-command", cx);
        next_tick(cx);
        let tell = |cx: &mut VisualTestContext, message: &str| {
            backend.0.emit_ipc(0, message);
            next_tick(cx);
        };
        tell(cx, r#"{"kind":"limits_checked","contained":true}"#);
        tell(cx, r#"{"kind":"page_opened"}"#);

        let ran = Arc::new(AtomicUsize::new(0));
        cx.update(|_, cx| {
            let list = cx.focus_handle();
            let commands = cx.global_mut::<CommandRegistry>();
            let counted = ran.clone();
            commands.register_handler("GLOBAL_COMMAND_PALETTE", move |_, window, cx| {
                counted.fetch_add(1, Ordering::Relaxed);
                window.unwrap().focus(&list, cx);
                Ok(Value::Null)
            });
            let counted = ran.clone();
            commands.register_handler("GLOBAL_UNDO", move |_, _, _| {
                counted.fetch_add(1, Ordering::Relaxed);
                Ok(Value::Null)
            });
        });
        let given_to_app = || backend.0.records()[0].lock().unwrap().focus_parent_calls;

        let before = given_to_app();
        tell(cx, r#"{"kind":"shortcut","key":"z","ctrl":true}"#);
        assert_eq!(ran.load(Ordering::Relaxed), 1);
        assert_eq!(given_to_app(), before, "undo leaves it in the page");

        tell(
            cx,
            r#"{"kind":"shortcut","key":"P","ctrl":true,"shift":true}"#,
        );
        assert_eq!(ran.load(Ordering::Relaxed), 2);
        assert_eq!(given_to_app(), before + 1, "the command list gets it");

        APP.set(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[derive(Default)]
    struct Board {
        asked: RefCell<Vec<String>>,
        stopped: Cell<bool>,
    }

    impl PagePlugin for Board {
        fn panel_shown(&self, _: &WebViewPanelSpec, _: &mut App) -> Box<dyn Any> {
            Box::new(())
        }

        fn stand_in(
            &self,
            _: &WebViewPanelSpec,
            _: gpui::WindowId,
            cx: &mut App,
        ) -> Option<AnyView> {
            self.stopped.get().then(|| cx.new(|_| Popup).into())
        }

        fn current(&self, _: &str, _: &App) -> Option<WebViewPanelSpec> {
            None
        }

        fn settings(&self, _: &str, _: &App) -> Value {
            json!({ "stopped": self.stopped.get() })
        }

        fn call(&self, plugin: &str, name: &str, _: Value, answer: PageAnswer, cx: &mut App) {
            self.asked.borrow_mut().push(format!("{plugin} {name}"));
            answer(Err(PluginRpcError::unknown_operation(name)), cx);
        }

        fn send(&self, panel: &WebViewPanelSpec, data: Value, _: &mut App) {
            let sent = format!("{} {data}", panel.panel_id);
            self.asked.borrow_mut().push(sent);
        }

        fn set_setting(
            &self,
            plugin: &str,
            name: &str,
            value: Value,
            _: &mut App,
        ) -> Result<(), PluginRpcError> {
            let kept = format!("{plugin} {name}={value}");
            self.asked.borrow_mut().push(kept);
            Ok(())
        }
    }

    #[gpui::test]
    fn a_page_talks_with_its_plugin_and_goes_when_the_plugin_stops(cx: &mut TestAppContext) {
        let plugin = Rc::new(Board::default());
        cx.update(|cx| cx.set_global(PagePluginHandle(plugin.clone())));
        let OpenedBoard {
            backend, root, cx, ..
        } = open_board("panel-plugin", cx);
        let tell = |cx: &mut VisualTestContext, view: usize, messages: &[&str]| {
            for &message in messages {
                backend.0.emit_ipc(view, message);
                next_tick(cx);
            }
        };
        next_tick(cx);
        tell(
            cx,
            0,
            &[
                r#"{"kind":"limits_checked","contained":true}"#,
                r#"{"kind":"page_opened"}"#,
                r#"{"kind":"rpc","id":1,"method":"lines.list"}"#,
                r#"{"kind":"panel_message","payload":"hi"}"#,
                r#"{"kind":"set_setting","id":2,"setting":"size","value":3}"#,
            ],
        );
        assert_eq!(
            plugin.asked.borrow()[..],
            [
                "com.example.board lines.list",
                "board \"hi\"",
                "com.example.board size=3"
            ]
        );
        let scripts = |view: usize| {
            let records = backend.0.records();
            let page = records[view].lock().unwrap();
            page.scripts.clone()
        };
        let answers = scripts(0);
        let answers = &answers[answers.len() - 2..];
        assert!(answers[0].contains("unknown_operation"));
        assert!(answers[1].contains(r#""id":2,"result":null"#));

        let dock = "plugin:com.example.board/board";
        assert!(!cx.update(|_, cx| post_to_page("plugin:com.example.board/other", &json!(1), cx)));
        assert!(cx.update(|_, cx| post_to_page(dock, &json!(1), cx)));
        assert_eq!(scripts(0).last().unwrap(), "window.__hikariMessage(1);");

        plugin.stopped.set(true);
        cx.update(|_, cx| follow_page_plugins(cx));
        next_tick(cx);
        assert!(backend.0.records()[0].lock().unwrap().closed);
        assert!(!cx.update(|_, cx| post_to_page(dock, &json!(2), cx)));

        plugin.stopped.set(false);
        cx.update(|_, cx| follow_page_plugins(cx));
        for _ in 0..4 {
            next_tick(cx);
        }
        assert_eq!(backend.0.records().len(), 2);
        APP.set(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn quitting_closes_the_page_before_its_window(cx: &mut TestAppContext) {
        let OpenedBoard {
            backend,
            root,
            cx,
            panel,
            ..
        } = open_board("panel-quit", cx);
        next_tick(cx);
        assert!(!backend.0.records()[0].lock().unwrap().closed);

        cx.cx.update(App::shutdown);
        assert!(backend.0.records()[0].lock().unwrap().closed);

        drop(panel);
        APP.set(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn keys_from_a_page_run_commands_the_app_has(cx: &mut TestAppContext) {
        let shortcut = |key: &str, shift| ForwardedShortcut {
            key: key.into(),
            ctrl: true,
            shift,
            alt: false,
        };
        cx.update(|cx| {
            install_shell_globals(cx);
            for (key, shift, command) in [
                ("s", false, "GLOBAL_SAVE_SUBS"),
                ("z", false, "GLOBAL_UNDO"),
                ("P", true, "GLOBAL_COMMAND_PALETTE"),
            ] {
                let found = command_for_page_key(&shortcut(key, shift), cx).unwrap();
                assert_eq!(found, command);
                assert!(
                    CommandRegistry::with_builtin_actions()
                        .descriptor(&found)
                        .is_some()
                );
            }
            assert_eq!(command_for_page_key(&shortcut("o", false), cx), None);
        });
    }
}
