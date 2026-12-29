use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, Entity, FontFeatures,
    FontWeight, Global, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, div, prelude::FluentBuilder as _, px,
};
use hikari_accounts::sync::{
    ConflictChoice, ConflictResolution, HistoryList, HistorySnapshot, KindSyncOutcome,
    SyncConflict, SyncEngine, SyncEntry, SyncKind, SyncKindId, SyncPreferences, default_sync_kinds,
    fetch_history_version, list_history,
};
use hikari_accounts::{AccountClient, AccountError, SyncBadgeStatus};
use hikari_settings::{SettingsFile, WindowId};
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, ScrollBar, Segment, SegmentedButtons, rgba,
};
use hikari_shell::{
    BarCommand, CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle,
    InlineBarAction, InlineBarSeverity, InlineBarSpec, LocaleDirectionExt as _, Modality,
    PushButtonKind, SettingsHandle, active_theme, colour_to_rgba, open_dialog_window,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

use crate::{
    AccountController, AccountEvent, push_error_toast, push_info_toast, status_subtitle, tr,
    tr_args,
};

pub const COMMAND_SYNC_KEEP_LOCAL: &str = "GLOBAL_ACCOUNT_SYNC_KEEP_LOCAL";
pub const COMMAND_SYNC_KEEP_REMOTE: &str = "GLOBAL_ACCOUNT_SYNC_KEEP_REMOTE";
pub const COMMAND_SYNC_COMPARE: &str = "GLOBAL_ACCOUNT_SYNC_COMPARE";
pub const COMMAND_SYNC_HISTORY: &str = "GLOBAL_ACCOUNT_SYNC_HISTORY";
pub const COMMAND_SYNC_RESET: &str = "GLOBAL_ACCOUNT_SYNC_RESET";
pub const COMMAND_SYNC_OPT_IN: &str = "GLOBAL_ACCOUNT_SYNC_OPT_IN";

const BARS_CHANGED_COMMAND: &str = "app.inline_bars.changed";
const POLL_INTERVAL: Duration = Duration::from_secs(15 * 60);
const CARD_PAD: f32 = 12.0;
const GAP: f32 = 10.0;
const MAX_HISTORY_PREVIEW_ENTRIES: usize = 50;

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

struct OneShotState<T> {
    value: Option<T>,
    waker: Option<Waker>,
    closed: bool,
}

struct OneShotSender<T> {
    state: Arc<Mutex<OneShotState<T>>>,
}

struct OneShotReceiver<T> {
    state: Arc<Mutex<OneShotState<T>>>,
}

fn oneshot<T>() -> (OneShotSender<T>, OneShotReceiver<T>) {
    let state = Arc::new(Mutex::new(OneShotState {
        value: None,
        waker: None,
        closed: false,
    }));
    (
        OneShotSender {
            state: Arc::clone(&state),
        },
        OneShotReceiver { state },
    )
}

impl<T> OneShotSender<T> {
    fn send(self, value: T) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        guard.value = Some(value);
        guard.closed = true;
        if let Some(waker) = guard.waker.take() {
            waker.wake();
        }
    }
}

impl<T> Drop for OneShotSender<T> {
    fn drop(&mut self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !guard.closed {
            guard.closed = true;
            if let Some(waker) = guard.waker.take() {
                waker.wake();
            }
        }
    }
}

impl<T> Future for OneShotReceiver<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(value) = guard.value.take() {
            return Poll::Ready(Some(value));
        }
        if guard.closed {
            return Poll::Ready(None);
        }
        guard.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

type EngineOp = Box<dyn FnOnce(&mut SyncEngine) + Send>;

struct EngineQueueState {
    pending: VecDeque<EngineOp>,
    draining: bool,
}

struct EngineWorker {
    engine: Mutex<SyncEngine>,
    queue: Mutex<EngineQueueState>,
    pending_kinds: Mutex<Vec<Arc<dyn SyncKind>>>,
}

impl EngineWorker {
    fn new(engine: SyncEngine) -> Self {
        Self {
            engine: Mutex::new(engine),
            queue: Mutex::new(EngineQueueState {
                pending: VecDeque::new(),
                draining: false,
            }),
            pending_kinds: Mutex::new(Vec::new()),
        }
    }

    fn register_kind(&self, adapter: Arc<dyn SyncKind>) {
        self.pending_kinds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(adapter);
    }

    fn enqueue(self: &Arc<Self>, op: impl FnOnce(&mut SyncEngine) + Send + 'static, cx: &App) {
        let should_spawn = {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.pending.push_back(Box::new(op));
            if queue.draining {
                false
            } else {
                queue.draining = true;
                true
            }
        };
        if !should_spawn {
            return;
        }
        let worker = Arc::clone(self);
        cx.background_spawn(async move {
            loop {
                let next_op = {
                    let mut queue = worker.queue.lock().unwrap_or_else(PoisonError::into_inner);
                    match queue.pending.pop_front() {
                        Some(op) => op,
                        None => {
                            queue.draining = false;
                            break;
                        }
                    }
                };
                let mut engine = worker.engine.lock().unwrap_or_else(PoisonError::into_inner);
                let adapters = {
                    let mut kinds = worker
                        .pending_kinds
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    std::mem::take(&mut *kinds)
                };
                for adapter in adapters {
                    engine.register_kind(adapter);
                }
                next_op(&mut engine);
            }
        })
        .detach();
    }

    fn run<T: Send + 'static>(
        self: &Arc<Self>,
        op: impl FnOnce(&mut SyncEngine) -> T + Send + 'static,
        cx: &App,
    ) -> OneShotReceiver<T> {
        let (tx, rx) = oneshot();
        self.enqueue(
            move |engine| {
                tx.send(op(engine));
            },
            cx,
        );
        rx
    }
}

/// Global handle to the app-wide [`SyncController`].
#[derive(Clone)]
pub struct SyncHandle(pub Entity<SyncController>);

impl Global for SyncHandle {}

/// Returns the global [`SyncController`] when installed.
pub fn sync_controller(cx: &App) -> Option<Entity<SyncController>> {
    cx.try_global::<SyncHandle>().map(|h| h.0.clone())
}

fn kinds_with_file_set_aside(cx: &App) -> Vec<SyncKindId> {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return Vec::new();
    };
    let Some(store) = settings.0.read(cx).file_store() else {
        return Vec::new();
    };
    [
        (SettingsFile::Settings, SyncKindId::Settings),
        (SettingsFile::Hotkeys, SyncKindId::Shortcuts),
    ]
    .into_iter()
    .filter(|(file, _)| {
        let path = store.files().path(*file);
        store
            .problems()
            .iter()
            .any(|problem| problem.file == path && problem.kept_as.is_some())
    })
    .map(|(_, kind)| kind)
    .collect()
}

/// Installs [`SyncController`], registers the 6 Stream (c) adapters, wires account menu / Settings › Account
/// hooks, and registers sync commands.
pub fn install_sync_controller(
    account: Entity<AccountController>,
    user_root: PathBuf,
    cache_dir: &Path,
    cx: &mut App,
) -> Entity<SyncController> {
    let client = account.read(cx).client();
    let mut engine = SyncEngine::new(client, cache_dir);
    for kind in kinds_with_file_set_aside(cx) {
        let _ = engine.forget_baseline(kind);
    }
    for adapter in default_sync_kinds(user_root) {
        engine.register_kind(adapter);
    }
    let controller = cx.new(|cx| SyncController::new(account.clone(), engine, cx));
    cx.set_global(SyncHandle(controller.clone()));

    let sync_for_menu = controller.clone();
    let sync_for_section = controller.clone();
    let initial_badge = controller.read(cx).badge_status();

    account.update(cx, |acc, cx| {
        acc.set_sync_status(initial_badge, cx);
        acc.set_sync_handler(
            Rc::new(move |window, cx| {
                let state = sync_for_menu.read(cx);
                let has_conflicts = !state.conflicts().is_empty();
                let needs_opt_in = !state.preferences().opt_in_completed;
                if has_conflicts {
                    sync_for_menu.update(cx, |ctrl, cx| ctrl.open_compare_dialog(None, window, cx));
                } else if needs_opt_in {
                    sync_for_menu.update(cx, |ctrl, cx| ctrl.open_opt_in_dialog(window, cx));
                } else {
                    sync_for_menu.update(cx, |ctrl, cx| ctrl.sync_now(cx));
                }
            }),
            cx,
        );
        acc.set_sync_section_builder(
            Rc::new(move |_, cx| {
                let sync = sync_for_section.clone();
                cx.new(|cx| SyncSettingsSection::new(sync, cx)).into()
            }),
            cx,
        );
    });

    install_sync_commands(cx);
    controller
}

/// Inline bar source for [`BannerStrip`] showing any unresolved Sync conflict (`docs/accounts.md` §6.3).
pub fn sync_conflict_banner_specs(_window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some(handle) = sync_controller(cx) else {
        return Vec::new();
    };
    let state = handle.read(cx);
    let conflicts = state.conflicts();
    if conflicts.is_empty() {
        return Vec::new();
    }
    let actions_enabled = !state.is_syncing();
    let kinds_joined = conflicts
        .iter()
        .map(|c| tr(cx, kind_short_ftl(c.kind)).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let text = tr_args(
        cx,
        "accounts-conflict-banner-text",
        [("kinds", kinds_joined.as_str().into())],
    )
    .to_string();

    vec![InlineBarSpec {
        key: "account-sync-conflict".to_owned(),
        severity: InlineBarSeverity::Warning,
        icon_role: None,
        text,
        progress: None,
        actions: vec![
            InlineBarAction {
                icon_role: None,
                label: tr(cx, "accounts-conflict-keep-local").to_string(),
                kind: PushButtonKind::Normal,
                enabled: actions_enabled,
                command: BarCommand::new(COMMAND_SYNC_KEEP_LOCAL),
            },
            InlineBarAction {
                icon_role: None,
                label: tr(cx, "accounts-conflict-keep-remote").to_string(),
                kind: PushButtonKind::Normal,
                enabled: actions_enabled,
                command: BarCommand::new(COMMAND_SYNC_KEEP_REMOTE),
            },
            InlineBarAction {
                icon_role: None,
                label: tr(cx, "accounts-conflict-compare").to_string(),
                kind: PushButtonKind::Primary,
                enabled: actions_enabled,
                command: BarCommand::new(COMMAND_SYNC_COMPARE),
            },
        ],
        close: None,
    }]
}

/// Observable GPUI controller wrapping [`SyncEngine`] for opt-in, sync ticks, conflicts, history, and reset.
pub struct SyncController {
    account: Entity<AccountController>,
    client: Arc<AccountClient>,
    worker: Arc<EngineWorker>,
    session_generation: Arc<AtomicU64>,
    preferences: SyncPreferences,
    conflicts: Vec<SyncConflict>,
    syncing: bool,
    last_synced_at: Option<u64>,
    last_error: Option<SharedString>,
    was_signed_in: bool,
    opt_in_shown_this_session: bool,
    opt_in_dialog: Option<DialogWindowHandle>,
    compare_dialog: Option<DialogWindowHandle>,
    history_dialog: Option<DialogWindowHandle>,
    _sync_task: Option<Task<()>>,
    _poll_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl SyncController {
    pub fn new(
        account: Entity<AccountController>,
        engine: SyncEngine,
        cx: &mut Context<Self>,
    ) -> Self {
        let client = Arc::clone(engine.client());
        let preferences = engine.preferences().clone();
        let conflicts = engine.conflicts();
        let last_synced_at = engine.state().last_synced_at;
        let was_signed_in = account.read(cx).state().is_signed_in();
        let session_generation = Arc::new(AtomicU64::new(0));
        let engine = engine.with_session_generation(Arc::clone(&session_generation));
        let worker = Arc::new(EngineWorker::new(engine));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(
            &account,
            |this, _, event: &AccountEvent, cx| match event {
                AccountEvent::SignedIn(_) => {
                    this.was_signed_in = true;
                    this.on_signed_in(true, cx);
                }
                AccountEvent::SignedOut | AccountEvent::AccountDeleted => {
                    this.was_signed_in = false;
                    this.handle_sign_out(cx);
                }
                AccountEvent::SessionExpired => {
                    this._poll_task = None;
                    this.syncing = false;
                    notify_banners_changed(cx);
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.observe(&account, |this, entity, cx| {
            let signed_in = entity.read(cx).state().is_signed_in();
            if signed_in && !this.was_signed_in {
                this.was_signed_in = true;
                this.on_signed_in(false, cx);
            } else if !signed_in && this.was_signed_in {
                this.was_signed_in = false;
                this.handle_sign_out(cx);
            }
        }));

        Self {
            account,
            client,
            worker,
            session_generation,
            preferences,
            conflicts,
            syncing: false,
            last_synced_at,
            last_error: None,
            was_signed_in,
            opt_in_shown_this_session: false,
            opt_in_dialog: None,
            compare_dialog: None,
            history_dialog: None,
            _sync_task: None,
            _poll_task: None,
            _subscriptions: subscriptions,
        }
    }

    fn current_generation(&self) -> u64 {
        self.session_generation.load(Ordering::Acquire)
    }

    /// Registers an additional [`SyncKind`] adapter (e.g. Stream (e) Plugin Sync).
    pub fn register_kind(&self, adapter: Arc<dyn SyncKind>) {
        self.worker.register_kind(adapter);
    }

    pub fn preferences(&self) -> &SyncPreferences {
        &self.preferences
    }

    pub fn conflicts(&self) -> &[SyncConflict] {
        &self.conflicts
    }

    pub fn is_syncing(&self) -> bool {
        self.syncing
    }

    pub fn last_synced_at(&self) -> Option<u64> {
        self.last_synced_at
    }

    pub fn last_error(&self) -> Option<&SharedString> {
        self.last_error.as_ref()
    }

    pub fn is_signed_in(&self, cx: &App) -> bool {
        self.account.read(cx).state().is_signed_in()
    }

    pub fn badge_status(&self) -> SyncBadgeStatus {
        if self.syncing {
            SyncBadgeStatus::Syncing
        } else if !self.conflicts.is_empty() {
            SyncBadgeStatus::Conflict
        } else if !self.preferences.enabled {
            SyncBadgeStatus::Off
        } else {
            SyncBadgeStatus::Idle {
                last_synced_at: self.last_synced_at,
            }
        }
    }

    fn status_in_settings(&self, cx: &App) -> SyncBadgeStatus {
        match self.account.read(cx).state().sync_status() {
            SyncBadgeStatus::SessionExpired => SyncBadgeStatus::SessionExpired,
            SyncBadgeStatus::Offline if self.preferences.enabled => SyncBadgeStatus::Offline,
            _ => self.badge_status(),
        }
    }

    /// Persists the user's one-time opt-in choice and triggers the initial sync when enabled.
    pub fn complete_opt_in(
        &mut self,
        enable: bool,
        kinds: BTreeSet<SyncKindId>,
        cx: &mut Context<Self>,
    ) {
        self.opt_in_dialog = None;
        self.opt_in_shown_this_session = true;
        self.preferences.opt_in_completed = true;
        self.preferences.enabled = enable;
        self.preferences.enabled_kinds = kinds.clone();

        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.worker.enqueue(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) == generation {
                    let _ = engine.complete_opt_in(enable, kinds);
                }
            },
            cx,
        );
        self.update_account_badge(cx);
        cx.notify();
        if enable {
            self.start_poll_loop(cx);
            self.sync_now(cx);
        }
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.preferences.opt_in_completed = true;
        self.preferences.enabled = enabled;

        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.worker.enqueue(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) == generation {
                    let _ = engine.set_enabled(enabled);
                }
            },
            cx,
        );
        self.update_account_badge(cx);
        cx.notify();
        if enabled {
            self.start_poll_loop(cx);
            self.sync_now(cx);
        } else {
            self._poll_task = None;
        }
    }

    pub fn set_kind_enabled(&mut self, kind: SyncKindId, enabled: bool, cx: &mut Context<Self>) {
        if enabled {
            self.preferences.enabled_kinds.insert(kind);
        } else {
            self.preferences.enabled_kinds.remove(&kind);
        }

        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.worker.enqueue(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) == generation {
                    let _ = engine.set_kind_enabled(kind, enabled);
                }
            },
            cx,
        );
        cx.notify();
        if enabled && self.preferences.enabled {
            self.sync_now(cx);
        }
    }

    /// Triggers a background sync cycle.
    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        if self.syncing || !self.preferences.enabled || !self.is_signed_in(cx) {
            return;
        }
        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();

        let rx = self.worker.run(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) != generation {
                    return None;
                }
                let result = engine.sync_now();
                let snapshot = (engine.conflicts(), engine.state().last_synced_at);
                Some((result, snapshot))
            },
            cx,
        );

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let Some(Some((result, (conflicts, last_synced_at)))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.current_generation() != generation || !this.is_signed_in(cx) {
                    return;
                }
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                match result {
                    Ok(_) => {
                        this.last_error = None;
                        this.update_account_badge(cx);
                    }
                    Err(err) if connection_failure_status(&err).is_some() => {
                        this.update_account_badge_after(Some(&err), cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.last_error = Some(msg.clone().into());
                        this.update_account_badge(cx);
                        push_error_toast("accounts-sync-failed", &msg, cx);
                    }
                }
                notify_banners_changed(cx);
                cx.notify();
            });
        }));
    }

    /// Resolves one kind's conflict via Keep-local, Keep-remote, or per-entry Compare choices.
    pub fn resolve_conflict(
        &mut self,
        kind: SyncKindId,
        resolution: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
        if self.syncing || !self.is_signed_in(cx) {
            return;
        }
        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();

        let rx = self.worker.run(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) != generation {
                    return None;
                }
                let result = engine.resolve_conflict(kind, resolution);
                let snapshot = (engine.conflicts(), engine.state().last_synced_at);
                Some((result, snapshot))
            },
            cx,
        );

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let Some(Some((result, (conflicts, last_synced_at)))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.current_generation() != generation || !this.is_signed_in(cx) {
                    return;
                }
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                this.update_account_badge_after(result.as_ref().err(), cx);
                match result {
                    Ok(KindSyncOutcome::Conflict { .. } | KindSyncOutcome::Deferred412) => {
                        this.last_error = None;
                    }
                    Ok(_) => {
                        this.last_error = None;
                        push_info_toast("accounts-conflict-resolved", String::new(), cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.last_error = Some(msg.clone().into());
                        push_error_toast("accounts-conflict-resolve-failed", &msg, cx);
                    }
                }
                notify_banners_changed(cx);
                cx.notify();
            });
        }));
    }

    /// Resolves every currently conflicted kind using either Keep-local or Keep-remote.
    pub fn resolve_all_conflicts(&mut self, keep_local: bool, cx: &mut Context<Self>) {
        if self.syncing || !self.is_signed_in(cx) {
            return;
        }
        let kinds: Vec<SyncKindId> = self.conflicts.iter().map(|c| c.kind).collect();
        if kinds.is_empty() {
            return;
        }
        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();

        let rx = self.worker.run(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) != generation {
                    return None;
                }
                let mut first_err = None;
                for kind in kinds {
                    if gen_ref.load(Ordering::Acquire) != generation {
                        return None;
                    }
                    let res = if keep_local {
                        ConflictResolution::KeepLocal
                    } else {
                        ConflictResolution::KeepRemote
                    };
                    if let Err(err) = engine.resolve_conflict(kind, res)
                        && first_err.is_none()
                    {
                        first_err = Some(err);
                    }
                }
                let snapshot = (engine.conflicts(), engine.state().last_synced_at);
                Some((first_err, snapshot))
            },
            cx,
        );

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let Some(Some((err, (conflicts, last_synced_at)))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.current_generation() != generation || !this.is_signed_in(cx) {
                    return;
                }
                this.syncing = false;
                let all_resolved = err.is_none() && conflicts.is_empty();
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                this.update_account_badge_after(err.as_ref(), cx);
                if let Some(err) = err {
                    let msg = err.to_string();
                    this.last_error = Some(msg.clone().into());
                    push_error_toast("accounts-conflict-resolve-failed", &msg, cx);
                } else {
                    this.last_error = None;
                    if all_resolved {
                        push_info_toast("accounts-conflict-resolved", String::new(), cx);
                    }
                }
                notify_banners_changed(cx);
                cx.notify();
            });
        }));
    }

    /// Resets remote sync state from this machine (`POST /v1/sync/reset` + fresh baseline upload).
    pub fn reset_sync(&mut self, cx: &mut Context<Self>) {
        if self.syncing || !self.is_signed_in(cx) {
            return;
        }
        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();

        let rx = self.worker.run(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) != generation {
                    return None;
                }
                let result = engine.reset_sync(None);
                let snapshot = (engine.conflicts(), engine.state().last_synced_at);
                Some((result, snapshot))
            },
            cx,
        );

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let Some(Some((result, (conflicts, last_synced_at)))) = rx.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.current_generation() != generation || !this.is_signed_in(cx) {
                    return;
                }
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                this.update_account_badge_after(result.as_ref().err(), cx);
                match result {
                    Ok(_) => {
                        this.last_error = None;
                        push_info_toast("accounts-sync-reset-done", String::new(), cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.last_error = Some(msg.clone().into());
                        push_error_toast("accounts-sync-reset-failed", &msg, cx);
                    }
                }
                notify_banners_changed(cx);
                cx.notify();
            });
        }));
    }

    pub fn list_history(
        &self,
        kind: SyncKindId,
        cx: &mut Context<Self>,
    ) -> Task<Result<HistoryList, AccountError>> {
        if !self.is_signed_in(cx) {
            return Task::ready(Err(AccountError::Unauthorized));
        }
        let client = Arc::clone(&self.client);
        cx.background_spawn(async move { list_history(&client, kind) })
    }

    pub fn fetch_history_version(
        &self,
        kind: SyncKindId,
        version_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<HistorySnapshot, AccountError>> {
        if !self.is_signed_in(cx) {
            return Task::ready(Err(AccountError::Unauthorized));
        }
        let client = Arc::clone(&self.client);
        cx.background_spawn(async move { fetch_history_version(&client, kind, &version_id) })
    }

    pub fn restore_history_version(
        &mut self,
        kind: SyncKindId,
        version_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<KindSyncOutcome, AccountError>> {
        if !self.is_signed_in(cx) {
            return Task::ready(Err(AccountError::Unauthorized));
        }
        if self.syncing {
            return Task::ready(Err(AccountError::BadRequest {
                code: "sync_busy".to_owned(),
                message: tr(cx, "accounts-status-syncing").to_string(),
            }));
        }
        let generation = self.current_generation();
        let gen_ref = Arc::clone(&self.session_generation);
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();

        let rx = self.worker.run(
            move |engine| {
                if gen_ref.load(Ordering::Acquire) != generation {
                    return None;
                }
                let result = engine.restore_history_version(kind, &version_id);
                let snapshot = (engine.conflicts(), engine.state().last_synced_at);
                Some((result, snapshot))
            },
            cx,
        );
        let (reply_tx, reply_rx) = oneshot();

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let Some(Some((result, (conflicts, last_synced_at)))) = rx.await else {
                reply_tx.send(Err(AccountError::Unauthorized));
                return;
            };
            let outcome = match this.update(cx, |this, cx| {
                if this.current_generation() != generation || !this.is_signed_in(cx) {
                    return Err(AccountError::Unauthorized);
                }
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                this.update_account_badge_after(result.as_ref().err(), cx);
                notify_banners_changed(cx);
                cx.notify();
                result
            }) {
                Ok(res) => res,
                Err(_) => Err(AccountError::Unauthorized),
            };
            reply_tx.send(outcome);
        }));

        cx.spawn(async move |_, _| reply_rx.await.unwrap_or(Err(AccountError::Unauthorized)))
    }

    /// Opens the first-time "Turn on sync?" modal dialog (all 7 kinds ticked by default).
    pub fn open_opt_in_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = &self.opt_in_dialog {
            if handle.is_open(cx) {
                handle.raise(cx);
                return;
            }
            self.opt_in_dialog = None;
        }
        let controller = cx.entity();
        let view = cx.new(|_| SyncOptInDialog::new(controller.clone()));
        let mut spec = DialogWindowSpec::titled("syncOptIn", "accounts-opt-in-title");
        spec.modality = Modality::Window;
        spec.smallest_width = Some(px(440.0));
        let clear_accept = controller.downgrade();
        spec.on_accept = Some(Rc::new(move |_, cx| {
            let _ = clear_accept.update(cx, |this, cx| {
                this.opt_in_dialog = None;
                cx.notify();
            });
        }));
        let clear_reject = controller.downgrade();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = clear_reject.update(cx, |this, cx| {
                this.opt_in_dialog = None;
                cx.notify();
            });
        }));
        let handle = open_dialog_window(window, cx, view.clone(), spec);
        if let Some(handle) = handle {
            view.update(cx, |dialog, _| dialog.dialog = Some(handle.clone()));
            self.opt_in_dialog = Some(handle);
        }
    }

    /// Opens the side-by-side Compare modal for conflicted entries.
    pub fn open_compare_dialog(
        &mut self,
        kind: Option<SyncKindId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = &self.compare_dialog {
            if handle.is_open(cx) {
                handle.raise(cx);
                return;
            }
            self.compare_dialog = None;
        }
        let conflict = match kind {
            Some(k) => self.conflicts.iter().find(|c| c.kind == k).cloned(),
            None => self.conflicts.first().cloned(),
        };
        let Some(conflict) = conflict else {
            return;
        };
        let controller = cx.entity();
        let view = cx.new(|cx: &mut Context<SyncConflictCompareDialog>| {
            cx.observe(&controller, |_, _, cx| cx.notify()).detach();
            SyncConflictCompareDialog::new(controller.clone(), conflict)
        });
        let mut spec = DialogWindowSpec::titled("syncConflictCompare", "accounts-compare-title");
        spec.modality = Modality::Window;
        spec.resizable = true;
        spec.smallest_width = Some(px(688.0));
        spec.smallest_height = Some(px(440.0));
        let clear_accept = controller.downgrade();
        spec.on_accept = Some(Rc::new(move |_, cx| {
            let _ = clear_accept.update(cx, |this, cx| {
                this.compare_dialog = None;
                cx.notify();
            });
        }));
        let clear_reject = controller.downgrade();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = clear_reject.update(cx, |this, cx| {
                this.compare_dialog = None;
                cx.notify();
            });
        }));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |dialog, _| dialog.dialog = Some(handle.clone()));
            self.compare_dialog = Some(handle);
        }
    }

    /// Opens the 20-version server history drawer/dialog for inspecting and restoring snapshots.
    pub fn open_history_dialog(
        &mut self,
        initial_kind: SyncKindId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = &self.history_dialog {
            if handle.is_open(cx) {
                handle.raise(cx);
                return;
            }
            self.history_dialog = None;
        }
        let controller = cx.entity();
        let view = cx.new(|cx| SyncHistoryDialog::new(controller.clone(), initial_kind, cx));
        let mut spec = DialogWindowSpec::titled("syncHistory", "accounts-history-title");
        spec.modality = Modality::Window;
        spec.resizable = true;
        spec.smallest_width = Some(px(688.0));
        spec.smallest_height = Some(px(500.0));
        let clear_accept = controller.downgrade();
        spec.on_accept = Some(Rc::new(move |_, cx| {
            let _ = clear_accept.update(cx, |this, cx| {
                this.history_dialog = None;
                cx.notify();
            });
        }));
        let clear_reject = controller.downgrade();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = clear_reject.update(cx, |this, cx| {
                this.history_dialog = None;
                cx.notify();
            });
        }));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |dialog, _| dialog.dialog = Some(handle.clone()));
            self.history_dialog = Some(handle);
        }
    }

    fn on_signed_in(&mut self, interactive: bool, cx: &mut Context<Self>) {
        if interactive && !self.preferences.opt_in_completed && !self.opt_in_shown_this_session {
            self.opt_in_shown_this_session = true;
            let weak = cx.entity().downgrade();
            cx.defer(move |cx| {
                let target = cx
                    .active_window()
                    .or_else(|| cx.windows().into_iter().next());
                if let Some(win) = target {
                    let _ = win.update(cx, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.open_opt_in_dialog(window, cx));
                    });
                }
            });
        } else if self.preferences.enabled {
            self.start_poll_loop(cx);
            self.sync_now(cx);
        }
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();
    }

    fn handle_sign_out(&mut self, cx: &mut Context<Self>) {
        self.session_generation.fetch_add(1, Ordering::SeqCst);
        self._sync_task = None;
        self._poll_task = None;
        self.syncing = false;
        self.opt_in_shown_this_session = false;
        self.last_error = None;
        self.conflicts.clear();
        self.last_synced_at = None;
        self.preferences = SyncPreferences::default();
        if let Some(handle) = self.opt_in_dialog.take() {
            handle.reject(cx);
        }
        if let Some(handle) = self.compare_dialog.take() {
            handle.reject(cx);
        }
        if let Some(handle) = self.history_dialog.take() {
            handle.reject(cx);
        }
        self.worker.enqueue(
            |engine| {
                engine.clear_on_sign_out();
            },
            cx,
        );
        self.update_account_badge(cx);
        notify_banners_changed(cx);
        cx.notify();
    }

    fn start_poll_loop(&mut self, cx: &mut Context<Self>) {
        if self._poll_task.is_some() {
            return;
        }
        self._poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if !this.preferences.enabled || !this.is_signed_in(cx) {
                            this._poll_task = None;
                            return false;
                        }
                        this.sync_now(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn update_account_badge(&self, cx: &mut App) {
        self.update_account_badge_after(None, cx);
    }

    fn update_account_badge_after(&self, failure: Option<&AccountError>, cx: &mut App) {
        let badge = failure
            .and_then(connection_failure_status)
            .unwrap_or_else(|| self.badge_status());
        self.account.update(cx, |acc, cx| {
            acc.set_sync_status(badge, cx);
        });
    }
}

/// First-time "Turn on sync?" modal dialog with 7 checkboxes, all ticked by default (Q1005).
pub struct SyncOptInDialog {
    controller: Entity<SyncController>,
    selected: BTreeSet<SyncKindId>,
    dialog: Option<DialogWindowHandle>,
}

impl SyncOptInDialog {
    pub fn new(controller: Entity<SyncController>) -> Self {
        Self {
            controller,
            selected: SyncKindId::ALL.into_iter().collect(),
            dialog: None,
        }
    }

    fn finish(&mut self, enable: bool, cx: &mut Context<Self>) {
        let kinds = self.selected.clone();
        self.controller
            .update(cx, |ctrl, cx| ctrl.complete_opt_in(enable, kinds, cx));
        if let Some(dialog) = self.dialog.take() {
            dialog.accept(cx);
        }
    }
}

impl Render for SyncOptInDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let mut checks = div().flex().flex_col().gap(px(4.0));
        for (idx, kind) in SyncKindId::ALL.into_iter().enumerate() {
            let checked = self.selected.contains(&kind);
            let entity = cx.entity();
            checks = checks.child(
                CheckBox::new(("sync-opt-in", idx), tr(cx, kind_label_ftl(kind)))
                    .checked(checked)
                    .on_toggle(move |on, _, cx| {
                        entity.update(cx, |this, cx| {
                            if on {
                                this.selected.insert(kind);
                            } else {
                                this.selected.remove(&kind);
                            }
                            cx.notify();
                        });
                    }),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w_full()
            .min_w(px(440.0))
            .text_color(rgba(c.text))
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "accounts-opt-in-subtitle")),
            )
            .child(checks)
    }
}

impl DialogContent for SyncOptInDialog {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("sync-opt-in-not-now", tr(cx, "accounts-opt-in-not-now"))
                .on_click(cx.listener(|this, _, _, cx| this.finish(false, cx)))
                .into_any_element(),
            Button::new("sync-opt-in-turn-on", tr(cx, "accounts-opt-in-turn-on"))
                .primary()
                .disabled(self.selected.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.finish(true, cx)))
                .into_any_element(),
        ]
    }
}

/// Settings › Account sync section: master toggle, per-kind toggles, Sync now, History, Reset sync.
pub struct SyncSettingsSection {
    controller: Entity<SyncController>,
    confirming_reset: bool,
    _sub: Subscription,
}

impl SyncSettingsSection {
    pub fn new(controller: Entity<SyncController>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&controller, |this, entity, cx| {
            if !entity.read(cx).is_signed_in(cx) {
                this.confirming_reset = false;
            }
            cx.notify();
        });
        Self {
            controller,
            confirming_reset: false,
            _sub: sub,
        }
    }
}

impl Render for SyncSettingsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.controller.read(cx).is_signed_in(cx) {
            return div();
        }
        let c = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let prefs = self.controller.read(cx).preferences().clone();
        let syncing = self.controller.read(cx).is_syncing();
        let badge = self.controller.read(cx).status_in_settings(cx);
        let last_error = self.controller.read(cx).last_error().cloned();
        let status_text = if badge == SyncBadgeStatus::Off {
            tr(cx, "accounts-status-sync-off")
        } else {
            status_subtitle(badge, cx)
        };

        let ctrl_master = self.controller.clone();
        let master_toggle = CheckBox::switch(
            "sync-settings-master-toggle",
            tr(cx, "accounts-sync-master-toggle"),
        )
        .checked(prefs.enabled)
        .on_toggle(move |on, _, cx| {
            ctrl_master.update(cx, |ctrl, cx| ctrl.set_enabled(on, cx));
        });

        let mut kind_list = div().flex().flex_col().gap(px(4.0));
        for (idx, kind) in SyncKindId::ALL.into_iter().enumerate() {
            let checked = prefs.enabled_kinds.contains(&kind);
            let ctrl_kind = self.controller.clone();
            kind_list = kind_list.child(
                CheckBox::new(("sync-settings-kind", idx), tr(cx, kind_label_ftl(kind)))
                    .checked(checked)
                    .disabled(!prefs.enabled)
                    .on_toggle(move |on, _, cx| {
                        ctrl_kind.update(cx, |ctrl, cx| ctrl.set_kind_enabled(kind, on, cx));
                    }),
            );
        }

        let ctrl_sync = self.controller.clone();
        let ctrl_history = self.controller.clone();
        let actions = div()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .gap(px(8.0))
            .child(
                Button::new("sync-settings-sync-now", tr(cx, "accounts-sync-now"))
                    .disabled(syncing || !prefs.enabled)
                    .on_click(move |_, _, cx| {
                        ctrl_sync.update(cx, |ctrl, cx| ctrl.sync_now(cx));
                    }),
            )
            .child(
                Button::new("sync-settings-history", tr(cx, "accounts-sync-history")).on_click(
                    move |_, window, cx| {
                        ctrl_history.update(cx, |ctrl, cx| {
                            ctrl.open_history_dialog(SyncKindId::Settings, window, cx);
                        });
                    },
                ),
            )
            .child(
                Button::new("sync-settings-reset", tr(cx, "accounts-sync-reset"))
                    .disabled(syncing || self.confirming_reset)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirming_reset = true;
                        cx.notify();
                    })),
            );

        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .p(px(CARD_PAD))
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.raised))
            .child(master_toggle)
            .child(div().text_color(rgba(c.muted)).child(status_text))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "accounts-sync-kinds-heading")),
            )
            .child(kind_list)
            .child(actions);

        if let Some(err) = last_error {
            card = card.child(div().text_color(colour_to_rgba(roles.danger())).child(err));
        }

        if self.confirming_reset {
            let ctrl_confirm = self.controller.clone();
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(CARD_PAD))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(colour_to_rgba(roles.warning()))
                    .bg(rgba(c.field))
                    .child(
                        div()
                            .text_color(rgba(c.text))
                            .child(tr(cx, "accounts-sync-reset-confirm-prompt")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(8.0))
                            .child(
                                Button::new(
                                    "sync-settings-reset-confirm",
                                    tr(cx, "accounts-sync-reset-confirm-button"),
                                )
                                .danger()
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.confirming_reset = false;
                                        ctrl_confirm.update(cx, |ctrl, cx| ctrl.reset_sync(cx));
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                Button::new(
                                    "sync-settings-reset-cancel",
                                    tr(cx, "accounts-sync-reset-cancel"),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.confirming_reset = false;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, "accounts-settings-section-sync")),
            )
            .child(card)
    }
}

/// Side-by-side Compare modal for resolving conflicting keys in one synced kind.
pub struct SyncConflictCompareDialog {
    controller: Entity<SyncController>,
    conflict: SyncConflict,
    choices: BTreeMap<String, ConflictChoice>,
    scroll: ScrollHandle,
    dialog: Option<DialogWindowHandle>,
}

impl SyncConflictCompareDialog {
    pub fn new(controller: Entity<SyncController>, conflict: SyncConflict) -> Self {
        let mut choices = BTreeMap::new();
        for entry in &conflict.entries {
            choices.insert(entry.key.clone(), ConflictChoice::Local);
        }
        Self {
            controller,
            conflict,
            choices,
            scroll: ScrollHandle::new(),
            dialog: None,
        }
    }

    fn apply_resolution(&mut self, resolution: ConflictResolution, cx: &mut Context<Self>) {
        if self.controller.read(cx).is_syncing() {
            return;
        }
        let kind = self.conflict.kind;
        self.controller
            .update(cx, |ctrl, cx| ctrl.resolve_conflict(kind, resolution, cx));
        if let Some(dialog) = self.dialog.take() {
            dialog.accept(cx);
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.take() {
            dialog.reject(cx);
        }
    }
}

impl Render for SyncConflictCompareDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let kind_name = tr(cx, kind_short_ftl(self.conflict.kind));
        let subtitle = tr_args(
            cx,
            "accounts-compare-subtitle",
            [("kind", kind_name.as_ref().into())],
        );

        let quick_actions = div()
            .flex()
            .flex_row_for(dir)
            .flex_wrap()
            .gap(px(8.0))
            .child(
                Button::new(
                    "sync-compare-all-local",
                    tr(cx, "accounts-conflict-keep-local"),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    for choice in this.choices.values_mut() {
                        *choice = ConflictChoice::Local;
                    }
                    cx.notify();
                })),
            )
            .child(
                Button::new(
                    "sync-compare-all-remote",
                    tr(cx, "accounts-conflict-keep-remote"),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    for choice in this.choices.values_mut() {
                        *choice = ConflictChoice::Remote;
                    }
                    cx.notify();
                })),
            );

        let mut rows = div().flex().flex_col().gap(px(8.0));
        let deleted_label = tr(cx, "accounts-compare-deleted").to_string();

        for (idx, entry) in self.conflict.entries.iter().enumerate() {
            let key = entry.key.clone();
            let current_idx = match self
                .choices
                .get(&key)
                .copied()
                .unwrap_or(ConflictChoice::Local)
            {
                ConflictChoice::Local => 0,
                ConflictChoice::Remote => 1,
            };
            let local_preview: SharedString =
                format_entry_preview(entry.local.as_ref(), &deleted_label).into();
            let remote_preview: SharedString =
                format_entry_preview(entry.remote.as_ref(), &deleted_label).into();
            let entity = cx.entity();
            let seg = SegmentedButtons::new(
                ("sync-compare-choice", idx),
                vec![
                    Segment::new(tr(cx, "accounts-compare-use-mine")),
                    Segment::new(tr(cx, "accounts-compare-use-other")),
                ],
                current_idx,
            )
            .on_activate(move |sel, _, cx| {
                let key = key.clone();
                entity.update(cx, |this, cx| {
                    this.choices.insert(
                        key,
                        if sel == 0 {
                            ConflictChoice::Local
                        } else {
                            ConflictChoice::Remote
                        },
                    );
                    cx.notify();
                });
            });

            rows = rows.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(8.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(rgba(c.line))
                    .bg(rgba(c.raised))
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(SharedString::from(entry.key.clone())),
                            )
                            .child(seg),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_color(rgba(c.muted))
                                            .child(tr(cx, "accounts-compare-column-local")),
                                    )
                                    .child(div().child(local_preview)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_color(rgba(c.muted))
                                            .child(tr(cx, "accounts-compare-column-remote")),
                                    )
                                    .child(div().child(remote_preview)),
                            ),
                    ),
            );
        }

        let rows_container = div()
            .relative()
            .flex_1()
            .min_h(px(180.0))
            .child(
                div()
                    .id("sync-compare-rows-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pr(px(10.0))
                    .child(rows),
            )
            .child(ScrollBar::vertical("sync-compare-scrollbar", &self.scroll).at_edge());

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.0))
            .w_full()
            .min_w(px(640.0))
            .text_color(rgba(c.text))
            .child(div().text_color(rgba(c.muted)).child(subtitle))
            .child(quick_actions)
            .child(rows_container)
    }
}

impl DialogContent for SyncConflictCompareDialog {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("sync-compare-cancel", tr(cx, "accounts-compare-cancel"))
                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                .into_any_element(),
            Button::new("sync-compare-apply", tr(cx, "accounts-compare-apply"))
                .primary()
                .disabled(self.controller.read(cx).is_syncing())
                .on_click(cx.listener(|this, _, _, cx| {
                    let choices = this.choices.clone();
                    this.apply_resolution(ConflictResolution::PerEntry(choices), cx);
                }))
                .into_any_element(),
        ]
    }
}

/// 20-version server history drawer/dialog supporting preview and monotonic restore.
pub struct SyncHistoryDialog {
    controller: Entity<SyncController>,
    selected_kind: SyncKindId,
    loading_list: bool,
    history: Option<HistoryList>,
    list_error: Option<SharedString>,
    selected_version: Option<String>,
    loading_snapshot: bool,
    snapshot: Option<HistorySnapshot>,
    restoring: bool,
    list_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    dialog: Option<DialogWindowHandle>,
    _list_task: Option<Task<()>>,
    _snapshot_task: Option<Task<()>>,
    _restore_task: Option<Task<()>>,
}

impl SyncHistoryDialog {
    pub fn new(
        controller: Entity<SyncController>,
        initial_kind: SyncKindId,
        cx: &mut Context<Self>,
    ) -> Self {
        let dialog = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = dialog.update(cx, |this, cx| this.load_kind(initial_kind, cx));
        });
        Self {
            controller,
            selected_kind: initial_kind,
            loading_list: true,
            history: None,
            list_error: None,
            selected_version: None,
            loading_snapshot: false,
            snapshot: None,
            restoring: false,
            list_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            dialog: None,
            _list_task: None,
            _snapshot_task: None,
            _restore_task: None,
        }
    }

    fn load_kind(&mut self, kind: SyncKindId, cx: &mut Context<Self>) {
        self.selected_kind = kind;
        self.loading_list = true;
        self.history = None;
        self.list_error = None;
        self.selected_version = None;
        self.snapshot = None;
        self.loading_snapshot = false;
        cx.notify();

        let task = self
            .controller
            .update(cx, |ctrl, cx| ctrl.list_history(kind, cx));
        self._list_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_kind != kind {
                    return;
                }
                this.loading_list = false;
                match result {
                    Ok(list) => {
                        let first_id = list.versions.first().map(|v| v.version_id.clone());
                        this.history = Some(list);
                        if let Some(vid) = first_id {
                            this.select_version(vid, cx);
                        }
                    }
                    Err(err) => {
                        this.list_error = Some(err.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn select_version(&mut self, version_id: String, cx: &mut Context<Self>) {
        self.selected_version = Some(version_id.clone());
        self.loading_snapshot = true;
        self.snapshot = None;
        self.list_error = None;
        cx.notify();

        let kind = self.selected_kind;
        let task = self.controller.update(cx, |ctrl, cx| {
            ctrl.fetch_history_version(kind, version_id.clone(), cx)
        });
        self._snapshot_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_kind != kind
                    || this.selected_version.as_deref() != Some(version_id.as_str())
                {
                    return;
                }
                this.loading_snapshot = false;
                match result {
                    Ok(snap) => this.snapshot = Some(snap),
                    Err(err) => this.list_error = Some(err.to_string().into()),
                }
                cx.notify();
            });
        }));
    }

    fn restore_selected(&mut self, cx: &mut Context<Self>) {
        let Some(version_id) = self.selected_version.clone() else {
            return;
        };
        if self.restoring {
            return;
        }
        self.restoring = true;
        cx.notify();

        let kind = self.selected_kind;
        let task = self.controller.update(cx, |ctrl, cx| {
            ctrl.restore_history_version(kind, version_id, cx)
        });
        self._restore_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.restoring = false;
                match result {
                    Ok(_) => {
                        push_info_toast("accounts-history-restored", String::new(), cx);
                        this.load_kind(kind, cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.list_error = Some(msg.clone().into());
                        push_error_toast("accounts-history-restore-failed", &msg, cx);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialog.take() {
            dialog.accept(cx);
        }
    }
}

impl Render for SyncHistoryDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();

        let mut kind_bar = div().flex().flex_row_for(dir).flex_wrap().gap(px(6.0));
        for (idx, kind) in SyncKindId::ALL.into_iter().enumerate() {
            let active = self.selected_kind == kind;
            let mut btn = Button::new(("sync-history-kind", idx), tr(cx, kind_short_ftl(kind)))
                .on_click(cx.listener(move |this, _, _, cx| this.load_kind(kind, cx)));
            if active {
                btn = btn.primary();
            }
            kind_bar = kind_bar.child(btn);
        }

        let left_col = {
            let mut list_items = div().flex().flex_col().gap(px(4.0));

            if self.loading_list {
                list_items = list_items.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-history-loading")),
                );
            } else if let Some(history) = &self.history {
                if history.versions.is_empty() {
                    list_items = list_items.child(
                        div()
                            .text_color(rgba(c.muted))
                            .child(tr(cx, "accounts-history-empty")),
                    );
                } else {
                    for (idx, ver) in history.versions.iter().enumerate() {
                        let selected =
                            self.selected_version.as_deref() == Some(ver.version_id.as_str());
                        let vid = ver.version_id.clone();
                        let timestamp = format_unix_timestamp(ver.created_at);
                        let size_label = tr_args(
                            cx,
                            "accounts-history-bytes",
                            [("bytes", (ver.bytes as i64).into())],
                        );
                        let meta_line: SharedString =
                            format!("{} · {}", ver.version_id, size_label).into();
                        let row_bg = if selected {
                            rgba(c.select)
                        } else {
                            rgba(c.raised)
                        };
                        let hover_bg = rgba(c.hover);
                        list_items = list_items.child(
                            div()
                                .id(("sync-history-ver", idx))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(6.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(row_bg)
                                .cursor_pointer()
                                .when(!selected, |row| row.hover(move |s| s.bg(hover_bg)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_version(vid.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .font_features(tabular_figures())
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(SharedString::from(timestamp)),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .font_features(tabular_figures())
                                        .text_color(rgba(c.muted))
                                        .child(meta_line),
                                ),
                        );
                    }
                }
            }

            div()
                .relative()
                .flex_none()
                .w(px(240.0))
                .min_h_0()
                .h_full()
                .rounded(px(ThemeMetrics::RADIUS))
                .border_1()
                .border_color(rgba(c.line))
                .bg(rgba(c.raised))
                .child(
                    div()
                        .id("sync-history-list-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.list_scroll)
                        .p(px(8.0))
                        .pr(px(14.0))
                        .child(list_items),
                )
                .child(ScrollBar::vertical("sync-history-list-bar", &self.list_scroll).at_edge())
        };

        let right_col = {
            let mut pane_items = div().flex().flex_col().gap(px(6.0));

            if self.loading_snapshot {
                pane_items = pane_items.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-history-loading-snapshot")),
                );
            } else if let Some(snap) = &self.snapshot {
                let active_count = snap.payload.entries.values().filter(|e| !e.deleted).count();
                pane_items =
                    pane_items.child(div().font_weight(FontWeight::SEMIBOLD).child(tr_args(
                        cx,
                        "accounts-history-entries-count",
                        [("count", (active_count as i64).into())],
                    )));
                let deleted_label = tr(cx, "accounts-compare-deleted").to_string();
                let total_entries = snap.payload.entries.len();
                for (key, entry) in snap
                    .payload
                    .entries
                    .iter()
                    .take(MAX_HISTORY_PREVIEW_ENTRIES)
                {
                    let preview: SharedString =
                        format_entry_preview(Some(entry), &deleted_label).into();
                    pane_items = pane_items.child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(8.0))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(SharedString::from(key.clone())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rgba(c.muted))
                                    .child(preview),
                            ),
                    );
                }
                if total_entries > MAX_HISTORY_PREVIEW_ENTRIES {
                    let remaining = total_entries - MAX_HISTORY_PREVIEW_ENTRIES;
                    pane_items = pane_items.child(div().text_color(rgba(c.muted)).child(tr_args(
                        cx,
                        "accounts-history-more-entries",
                        [("count", (remaining as i64).into())],
                    )));
                }
            } else {
                pane_items = pane_items.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-history-select-prompt")),
                );
            }

            div()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .rounded(px(ThemeMetrics::RADIUS))
                .border_1()
                .border_color(rgba(c.line))
                .bg(rgba(c.raised))
                .child(
                    div()
                        .id("sync-history-preview-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.preview_scroll)
                        .p(px(8.0))
                        .pr(px(14.0))
                        .child(pane_items),
                )
                .child(
                    ScrollBar::vertical("sync-history-preview-bar", &self.preview_scroll).at_edge(),
                )
        };

        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.0))
            .w_full()
            .min_w(px(640.0))
            .text_color(rgba(c.text))
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .child(tr(cx, "accounts-history-subtitle")),
            )
            .child(kind_bar)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .flex_1()
                    .min_h(px(180.0))
                    .gap(px(10.0))
                    .child(left_col)
                    .child(right_col),
            );

        if let Some(err) = &self.list_error {
            root = root.child(
                div()
                    .text_color(colour_to_rgba(roles.danger()))
                    .child(err.clone()),
            );
        }

        root
    }
}

impl DialogContent for SyncHistoryDialog {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let restore_label = if self.restoring {
            tr(cx, "accounts-history-restoring")
        } else {
            tr(cx, "accounts-history-restore")
        };
        let can_restore = self.selected_version.is_some()
            && self.snapshot.is_some()
            && !self.restoring
            && !self.controller.read(cx).is_syncing();
        vec![
            Button::new("sync-history-close", tr(cx, "accounts-history-close"))
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                .into_any_element(),
            Button::new("sync-history-restore", restore_label)
                .primary()
                .disabled(!can_restore)
                .on_click(cx.listener(|this, _, _, cx| this.restore_selected(cx)))
                .into_any_element(),
        ]
    }
}

fn install_sync_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND_SYNC_KEEP_LOCAL, |args, _, cx| {
            if let Some(handle) = sync_controller(cx) {
                if let Some(kind) = kind_from_args(args) {
                    handle.update(cx, |ctrl, cx| {
                        ctrl.resolve_conflict(kind, ConflictResolution::KeepLocal, cx);
                    });
                } else {
                    handle.update(cx, |ctrl, cx| ctrl.resolve_all_conflicts(true, cx));
                }
            }
            Ok(Value::Null)
        });
        reg.register_handler(COMMAND_SYNC_KEEP_REMOTE, |args, _, cx| {
            if let Some(handle) = sync_controller(cx) {
                if let Some(kind) = kind_from_args(args) {
                    handle.update(cx, |ctrl, cx| {
                        ctrl.resolve_conflict(kind, ConflictResolution::KeepRemote, cx);
                    });
                } else {
                    handle.update(cx, |ctrl, cx| ctrl.resolve_all_conflicts(false, cx));
                }
            }
            Ok(Value::Null)
        });
        reg.register_handler(COMMAND_SYNC_COMPARE, |args, window, cx| {
            if let (Some(window), Some(handle)) = (window, sync_controller(cx)) {
                let kind = kind_from_args(args);
                handle.update(cx, |ctrl, cx| ctrl.open_compare_dialog(kind, window, cx));
            }
            Ok(Value::Null)
        });
        reg.register_handler(COMMAND_SYNC_HISTORY, |args, window, cx| {
            if let (Some(window), Some(handle)) = (window, sync_controller(cx)) {
                let kind = kind_from_args(args).unwrap_or(SyncKindId::Settings);
                handle.update(cx, |ctrl, cx| ctrl.open_history_dialog(kind, window, cx));
            }
            Ok(Value::Null)
        });
        reg.register_handler(COMMAND_SYNC_RESET, |_, _, cx| {
            if let Some(handle) = sync_controller(cx) {
                handle.update(cx, |ctrl, cx| ctrl.reset_sync(cx));
            }
            Ok(Value::Null)
        });
        reg.register_handler(COMMAND_SYNC_OPT_IN, |_, window, cx| {
            if let (Some(window), Some(handle)) = (window, sync_controller(cx)) {
                handle.update(cx, |ctrl, cx| ctrl.open_opt_in_dialog(window, cx));
            }
            Ok(Value::Null)
        });
    });
}

fn connection_failure_status(err: &AccountError) -> Option<SyncBadgeStatus> {
    match err {
        AccountError::Unauthorized | AccountError::SignedOut => {
            Some(SyncBadgeStatus::SessionExpired)
        }
        AccountError::Network(_) | AccountError::Timeout => Some(SyncBadgeStatus::Offline),
        _ => None,
    }
}

fn kind_from_args(args: &Value) -> Option<SyncKindId> {
    args.get("kind")
        .and_then(Value::as_str)
        .and_then(SyncKindId::from_api_name)
}

fn notify_banners_changed(cx: &mut App) {
    if cx.has_global::<CommandRegistry>() {
        let _ = CommandRegistry::dispatch_global(BARS_CHANGED_COMMAND, &Value::Null, None, cx);
    }
}

const fn kind_label_ftl(kind: SyncKindId) -> &'static str {
    match kind {
        SyncKindId::Settings => "accounts-kind-settings",
        SyncKindId::Shortcuts => "accounts-kind-shortcuts",
        SyncKindId::Layouts => "accounts-kind-layouts",
        SyncKindId::SnippetsAndNodes => "accounts-kind-snippets-and-nodes",
        SyncKindId::Presets => "accounts-kind-presets",
        SyncKindId::StyleCatalogues => "accounts-kind-style-catalogues",
        SyncKindId::Plugins => "accounts-kind-plugins",
    }
}

const fn kind_short_ftl(kind: SyncKindId) -> &'static str {
    match kind {
        SyncKindId::Settings => "accounts-kind-short-settings",
        SyncKindId::Shortcuts => "accounts-kind-short-shortcuts",
        SyncKindId::Layouts => "accounts-kind-short-layouts",
        SyncKindId::SnippetsAndNodes => "accounts-kind-short-snippets-and-nodes",
        SyncKindId::Presets => "accounts-kind-short-presets",
        SyncKindId::StyleCatalogues => "accounts-kind-short-style-catalogues",
        SyncKindId::Plugins => "accounts-kind-short-plugins",
    }
}

fn format_unix_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

fn format_entry_preview(entry: Option<&SyncEntry>, deleted_label: &str) -> String {
    match entry {
        None => deleted_label.to_owned(),
        Some(e) if e.deleted => deleted_label.to_owned(),
        Some(e) => {
            let raw = match &e.value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if raw.chars().count() > 120 {
                let mut truncated: String = raw.chars().take(119).collect();
                truncated.push('…');
                truncated
            } else {
                raw
            }
        }
    }
}
