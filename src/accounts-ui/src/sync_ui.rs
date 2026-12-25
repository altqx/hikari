use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, Entity, FontWeight, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px,
};
use hikari_accounts::sync::{
    ConflictChoice, ConflictResolution, HistoryList, HistorySnapshot, KindSyncOutcome,
    SyncConflict, SyncEngine, SyncEntry, SyncKind, SyncKindId, SyncPreferences, default_sync_kinds,
};
use hikari_accounts::{AccountError, SyncBadgeStatus};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, CheckBox, ControlColours, Segment, SegmentedButtons, rgba};
use hikari_shell::{
    BarCommand, CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle,
    InlineBarAction, InlineBarSeverity, InlineBarSpec, LocaleDirectionExt as _, Modality,
    PushButtonKind, active_theme, colour_to_rgba, open_dialog_window,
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

/// Global handle to the app-wide [`SyncController`].
#[derive(Clone)]
pub struct SyncHandle(pub Entity<SyncController>);

impl Global for SyncHandle {}

/// Returns the global [`SyncController`] when installed.
pub fn sync_controller(cx: &App) -> Option<Entity<SyncController>> {
    cx.try_global::<SyncHandle>().map(|h| h.0.clone())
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
    let conflicts = handle.read(cx).conflicts();
    if conflicts.is_empty() {
        return Vec::new();
    }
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
                enabled: true,
                command: BarCommand::new(COMMAND_SYNC_KEEP_LOCAL),
            },
            InlineBarAction {
                icon_role: None,
                label: tr(cx, "accounts-conflict-keep-remote").to_string(),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::new(COMMAND_SYNC_KEEP_REMOTE),
            },
            InlineBarAction {
                icon_role: None,
                label: tr(cx, "accounts-conflict-compare").to_string(),
                kind: PushButtonKind::Primary,
                enabled: true,
                command: BarCommand::new(COMMAND_SYNC_COMPARE),
            },
        ],
        close: None,
    }]
}

/// Observable GPUI controller wrapping [`SyncEngine`] for opt-in, sync ticks, conflicts, history, and reset.
pub struct SyncController {
    account: Entity<AccountController>,
    engine: Arc<Mutex<SyncEngine>>,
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
        let preferences = engine.preferences().clone();
        let conflicts = engine.conflicts();
        let last_synced_at = engine.state().last_synced_at;
        let was_signed_in = account.read(cx).state().is_signed_in();
        let engine = Arc::new(Mutex::new(engine));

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
            engine,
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

    /// Registers an additional [`SyncKind`] adapter (e.g. Stream (e) Plugin Sync).
    pub fn register_kind(&self, adapter: Arc<dyn SyncKind>) {
        let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
        engine.register_kind(adapter);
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

    /// Persists the user's one-time opt-in choice and triggers the initial sync when enabled.
    pub fn complete_opt_in(
        &mut self,
        enable: bool,
        kinds: BTreeSet<SyncKindId>,
        cx: &mut Context<Self>,
    ) {
        self.opt_in_dialog = None;
        self.opt_in_shown_this_session = true;
        {
            let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = engine.complete_opt_in(enable, kinds);
            self.preferences = engine.preferences().clone();
        }
        self.update_account_badge(cx);
        cx.notify();
        if enable {
            self.start_poll_loop(cx);
            self.sync_now(cx);
        }
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        {
            let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = engine.set_enabled(enabled);
            self.preferences = engine.preferences().clone();
        }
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
        {
            let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = engine.set_kind_enabled(kind, enabled);
            self.preferences = engine.preferences().clone();
        }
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
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        cx.notify();

        let engine = Arc::clone(&self.engine);
        let run = cx.background_spawn(async move {
            let mut guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            let result = guard.sync_now();
            let snapshot = (
                guard.preferences().clone(),
                guard.conflicts(),
                guard.state().last_synced_at,
            );
            (result, snapshot)
        });

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let (result, (prefs, conflicts, last_synced_at)) = run.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.preferences = prefs;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                match result {
                    Ok(_) => {
                        this.last_error = None;
                        this.update_account_badge(cx);
                    }
                    Err(AccountError::Unauthorized) => {
                        this.account.update(cx, |acc, cx| {
                            acc.set_sync_status(SyncBadgeStatus::SessionExpired, cx);
                        });
                    }
                    Err(AccountError::Network(_)) | Err(AccountError::Timeout) => {
                        this.account.update(cx, |acc, cx| {
                            acc.set_sync_status(SyncBadgeStatus::Offline, cx);
                        });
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
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        cx.notify();

        let engine = Arc::clone(&self.engine);
        let run = cx.background_spawn(async move {
            let mut guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            let result = guard.resolve_conflict(kind, resolution);
            let snapshot = (guard.conflicts(), guard.state().last_synced_at);
            (result, snapshot)
        });

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let (result, (conflicts, last_synced_at)) = run.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                match result {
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
                this.update_account_badge(cx);
                notify_banners_changed(cx);
                cx.notify();
            });
        }));
    }

    /// Resolves every currently conflicted kind using either Keep-local or Keep-remote.
    pub fn resolve_all_conflicts(&mut self, keep_local: bool, cx: &mut Context<Self>) {
        let kinds: Vec<SyncKindId> = self.conflicts.iter().map(|c| c.kind).collect();
        if kinds.is_empty() {
            return;
        }
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        cx.notify();

        let engine = Arc::clone(&self.engine);
        let run = cx.background_spawn(async move {
            let mut guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            let mut first_err = None;
            for kind in kinds {
                let res = if keep_local {
                    ConflictResolution::KeepLocal
                } else {
                    ConflictResolution::KeepRemote
                };
                if let Err(err) = guard.resolve_conflict(kind, res)
                    && first_err.is_none()
                {
                    first_err = Some(err);
                }
            }
            let snapshot = (guard.conflicts(), guard.state().last_synced_at);
            (first_err, snapshot)
        });

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let (err, (conflicts, last_synced_at)) = run.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                if let Some(err) = err {
                    let msg = err.to_string();
                    this.last_error = Some(msg.clone().into());
                    push_error_toast("accounts-conflict-resolve-failed", &msg, cx);
                } else {
                    this.last_error = None;
                    push_info_toast("accounts-conflict-resolved", String::new(), cx);
                }
                this.update_account_badge(cx);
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
        self.syncing = true;
        self.last_error = None;
        self.update_account_badge(cx);
        cx.notify();

        let engine = Arc::clone(&self.engine);
        let run = cx.background_spawn(async move {
            let mut guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            let result = guard.reset_sync(None);
            let snapshot = (guard.conflicts(), guard.state().last_synced_at);
            (result, snapshot)
        });

        self._sync_task = Some(cx.spawn(async move |this, cx| {
            let (result, (conflicts, last_synced_at)) = run.await;
            let _ = this.update(cx, |this, cx| {
                this.syncing = false;
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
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
                this.update_account_badge(cx);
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
        let engine = Arc::clone(&self.engine);
        cx.background_spawn(async move {
            let guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            guard.list_history(kind)
        })
    }

    pub fn fetch_history_version(
        &self,
        kind: SyncKindId,
        version_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<HistorySnapshot, AccountError>> {
        let engine = Arc::clone(&self.engine);
        cx.background_spawn(async move {
            let guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            guard.fetch_history_version(kind, &version_id)
        })
    }

    pub fn restore_history_version(
        &mut self,
        kind: SyncKindId,
        version_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<KindSyncOutcome, AccountError>> {
        let engine = Arc::clone(&self.engine);
        let run = cx.background_spawn(async move {
            let mut guard = engine.lock().unwrap_or_else(PoisonError::into_inner);
            let result = guard.restore_history_version(kind, &version_id);
            let snapshot = (guard.conflicts(), guard.state().last_synced_at);
            (result, snapshot)
        });
        cx.spawn(async move |this, cx| {
            let (result, (conflicts, last_synced_at)) = run.await;
            let _ = this.update(cx, |this, cx| {
                this.conflicts = conflicts;
                this.last_synced_at = last_synced_at;
                this.update_account_badge(cx);
                notify_banners_changed(cx);
                cx.notify();
            });
            result
        })
    }

    /// Opens the first-time "Turn on sync?" modal dialog (all 7 kinds ticked by default).
    pub fn open_opt_in_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opt_in_dialog.is_some() {
            return;
        }
        let controller = cx.entity();
        let view = cx.new(|_| SyncOptInDialog::new(controller.clone()));
        let mut spec = DialogWindowSpec::titled("syncOptIn", "accounts-opt-in-title");
        spec.modality = Modality::Window;
        spec.smallest_width = Some(px(440.0));
        let ctrl_weak = controller.downgrade();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = ctrl_weak.update(cx, |this, cx| {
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
        let conflict = match kind {
            Some(k) => self.conflicts.iter().find(|c| c.kind == k).cloned(),
            None => self.conflicts.first().cloned(),
        };
        let Some(conflict) = conflict else {
            return;
        };
        let controller = cx.entity();
        let view = cx.new(|_| SyncConflictCompareDialog::new(controller.clone(), conflict));
        let mut spec = DialogWindowSpec::titled("syncConflictCompare", "accounts-compare-title");
        spec.modality = Modality::Window;
        spec.resizable = true;
        spec.smallest_width = Some(px(640.0));
        spec.smallest_height = Some(px(360.0));
        let ctrl_weak = controller.downgrade();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = ctrl_weak.update(cx, |this, cx| {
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
        let controller = cx.entity();
        let view = cx.new(|cx| SyncHistoryDialog::new(controller.clone(), initial_kind, cx));
        let mut spec = DialogWindowSpec::titled("syncHistory", "accounts-history-title");
        spec.modality = Modality::Window;
        spec.resizable = true;
        spec.smallest_width = Some(px(640.0));
        spec.smallest_height = Some(px(400.0));
        let ctrl_weak = controller.downgrade();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = ctrl_weak.update(cx, |this, cx| {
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
        self._sync_task = None;
        self._poll_task = None;
        self.syncing = false;
        self.opt_in_shown_this_session = false;
        self.last_error = None;
        self.conflicts.clear();
        self.last_synced_at = None;
        if let Some(handle) = self.opt_in_dialog.take() {
            handle.reject(cx);
        }
        if let Some(handle) = self.compare_dialog.take() {
            handle.reject(cx);
        }
        if let Some(handle) = self.history_dialog.take() {
            handle.reject(cx);
        }
        {
            let mut engine = self.engine.lock().unwrap_or_else(PoisonError::into_inner);
            engine.clear_on_sign_out();
            self.preferences = engine.preferences().clone();
        }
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
        let badge = self.badge_status();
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
            .w(px(440.0))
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
        let badge = self.controller.read(cx).badge_status();
        let last_error = self.controller.read(cx).last_error().cloned();
        let status_text = status_subtitle(badge, cx);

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
            dialog: None,
        }
    }

    fn apply_resolution(&mut self, resolution: ConflictResolution, cx: &mut Context<Self>) {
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

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(640.0))
            .text_color(rgba(c.text))
            .child(div().text_color(rgba(c.muted)).child(subtitle))
            .child(quick_actions)
            .child(rows)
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
        let mut dialog = Self {
            controller,
            selected_kind: initial_kind,
            loading_list: false,
            history: None,
            list_error: None,
            selected_version: None,
            loading_snapshot: false,
            snapshot: None,
            restoring: false,
            dialog: None,
            _list_task: None,
            _snapshot_task: None,
            _restore_task: None,
        };
        dialog.load_kind(initial_kind, cx);
        dialog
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
            let mut list = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w(px(230.0))
                .p(px(8.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .border_1()
                .border_color(rgba(c.line))
                .bg(rgba(c.raised));

            if self.loading_list {
                list = list.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-history-loading")),
                );
            } else if let Some(history) = &self.history {
                if history.versions.is_empty() {
                    list = list.child(
                        div()
                            .text_color(rgba(c.muted))
                            .child(tr(cx, "accounts-history-empty")),
                    );
                } else {
                    for (idx, ver) in history.versions.iter().enumerate() {
                        let selected =
                            self.selected_version.as_deref() == Some(ver.version_id.as_str());
                        let vid = ver.version_id.clone();
                        let size_label = tr_args(
                            cx,
                            "accounts-history-bytes",
                            [("bytes", (ver.bytes as i64).into())],
                        );
                        let row_bg = if selected {
                            rgba(c.select)
                        } else {
                            rgba(c.raised)
                        };
                        let hover_bg = rgba(c.hover);
                        list = list.child(
                            div()
                                .id(("sync-history-ver", idx))
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .p(px(6.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(row_bg)
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.select_version(vid.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .child(SharedString::from(ver.version_id.clone())),
                                )
                                .child(div().text_color(rgba(c.muted)).child(size_label)),
                        );
                    }
                }
            }
            list
        };

        let right_col = {
            let mut pane = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(8.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .border_1()
                .border_color(rgba(c.line))
                .bg(rgba(c.raised));

            if self.loading_snapshot {
                pane = pane.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-history-loading-snapshot")),
                );
            } else if let Some(snap) = &self.snapshot {
                let active_count = snap.payload.entries.values().filter(|e| !e.deleted).count();
                pane = pane.child(div().font_weight(FontWeight::SEMIBOLD).child(tr_args(
                    cx,
                    "accounts-history-entries-count",
                    [("count", (active_count as i64).into())],
                )));
                let deleted_label = tr(cx, "accounts-compare-deleted").to_string();
                for (key, entry) in snap.payload.entries.iter().take(12) {
                    let preview: SharedString =
                        format_entry_preview(Some(entry), &deleted_label).into();
                    pane = pane.child(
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
            } else {
                pane = pane.child(
                    div()
                        .text_color(rgba(c.muted))
                        .child(tr(cx, "accounts-history-select-prompt")),
                );
            }
            pane
        };

        let mut root = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(640.0))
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
        let can_restore =
            self.selected_version.is_some() && self.snapshot.is_some() && !self.restoring;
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
