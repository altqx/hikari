use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use hikari_accounts::AccountError;
use hikari_accounts::cloud_styles::{
    CLOUD_STYLE_LIMIT, CloudStyle, CloudStyleStore, CloudStylesFetch, extra_font_names,
    extract_font_names, generate_style_id,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{I18nHandle, ToastHandle, ToastLevel};
use hikari_subtitle::StyleValues;
use hikari_tools::style_manager::{
    ClashChoices, CloudStyleSlot, count_new_styles_for_transfer, transfer_styles_with_choices,
};

/// Callback invoked whenever the Cloud style count or quota limit changes.
pub type CloudUsageCallback = Rc<dyn Fn(u32, u32, &mut App)>;
/// Callback invoked when a Cloud styles network call succeeds (confirming online connectivity).
pub type CloudOnlineCallback = Rc<dyn Fn(&mut App)>;

/// Global handle to the app-wide [`CloudStylesController`].
#[derive(Clone)]
pub struct CloudStylesHandle(pub Entity<CloudStylesController>);

impl Global for CloudStylesHandle {}

/// Synchronous pre-flight validation errors for Cloud style mutations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudMutationError {
    SignedOut,
    Offline,
    Busy,
    LimitReached { count: usize, limit: usize },
    NotEnoughRoom { remaining: usize, limit: usize },
    NotFound,
    Failed(String),
}

/// App-wide GPUI controller bridging [`CloudStyleStore`] with Style manager views.
pub struct CloudStylesController {
    store: Arc<CloudStyleStore>,
    signed_in_account_id: Option<String>,
    offline: bool,
    loading: bool,
    etag: Option<String>,
    limit: u32,
    styles: Vec<CloudStyle>,
    pending_ids: HashSet<String>,
    deleting_ids: HashSet<String>,
    generation: u64,
    finished_writes: u64,
    cache_task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
    on_usage_change: Option<CloudUsageCallback>,
    on_online: Option<CloudOnlineCallback>,
}

impl CloudStylesController {
    pub fn new(store: Arc<CloudStyleStore>) -> Self {
        Self {
            store,
            signed_in_account_id: None,
            offline: false,
            loading: false,
            etag: None,
            limit: CLOUD_STYLE_LIMIT,
            styles: Vec::new(),
            pending_ids: HashSet::new(),
            deleting_ids: HashSet::new(),
            generation: 0,
            finished_writes: 0,
            cache_task: None,
            refresh_task: None,
            on_usage_change: None,
            on_online: None,
        }
    }

    pub fn set_usage_callback(&mut self, callback: CloudUsageCallback) {
        self.on_usage_change = Some(callback);
    }

    pub fn set_online_callback(&mut self, callback: CloudOnlineCallback) {
        self.on_online = Some(callback);
    }

    pub fn is_signed_in(&self) -> bool {
        self.signed_in_account_id.is_some()
    }

    pub fn is_offline(&self) -> bool {
        self.offline
    }

    pub fn is_loading(&self) -> bool {
        self.loading
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    pub fn styles(&self) -> &[CloudStyle] {
        &self.styles
    }

    pub fn slots(&self) -> Vec<CloudStyleSlot> {
        self.styles
            .iter()
            .map(|s| CloudStyleSlot {
                id: s.id.clone(),
                etag: s.etag.clone(),
                updated_at: s.updated_at,
                style: s.style.clone(),
                fonts: s.font_names.clone(),
            })
            .collect()
    }

    /// Loads cached Cloud styles off the UI thread for `account_id`, then starts a background refresh.
    pub fn handle_sign_in(&mut self, account_id: String, cx: &mut Context<Self>) {
        if self.signed_in_account_id.as_deref() == Some(account_id.as_str()) {
            return;
        }
        self.signed_in_account_id = Some(account_id.clone());
        self.generation = self.generation.wrapping_add(1);
        self.cache_task = None;
        self.refresh_task = None;
        self.offline = false;
        self.loading = true;
        self.etag = None;
        self.limit = CLOUD_STYLE_LIMIT;
        self.styles.clear();
        self.pending_ids.clear();
        self.deleting_ids.clear();
        self.notify_usage(cx);
        cx.notify();

        let generation = self.generation;
        let store = Arc::clone(&self.store);
        let load = cx.background_spawn(async move { store.load_cache_for(&account_id) });
        self.cache_task = Some(cx.spawn(async move |this, cx| {
            let cached = load.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.is_signed_in() {
                    return;
                }
                if let Some(cached) = cached {
                    this.etag = cached.etag;
                    this.limit = if cached.limit == 0 {
                        CLOUD_STYLE_LIMIT
                    } else {
                        cached.limit
                    };
                    this.styles = cached.styles;
                    this.notify_usage(cx);
                    cx.notify();
                }
                this.refresh(cx);
            });
        }));
    }

    /// Clears in-memory Cloud styles and deletes the local disk cache off the UI thread on sign-out.
    pub fn handle_sign_out(&mut self, cx: &mut Context<Self>) {
        let had_state = self.signed_in_account_id.is_some() || !self.styles.is_empty();
        let prev_account = self.signed_in_account_id.take();
        self.generation = self.generation.wrapping_add(1);
        self.cache_task = None;
        self.refresh_task = None;
        self.offline = false;
        self.loading = false;
        self.etag = None;
        self.limit = CLOUD_STYLE_LIMIT;
        self.styles.clear();
        self.pending_ids.clear();
        self.deleting_ids.clear();
        let store = Arc::clone(&self.store);
        cx.background_spawn(async move {
            match prev_account {
                Some(account_id) => store.clear_cache_for(&account_id),
                None => store.clear_cache(),
            }
        })
        .detach();
        if had_state {
            cx.notify();
        }
    }

    /// Marks the controller offline when the account layer detects network loss.
    pub fn set_offline(&mut self, offline: bool, cx: &mut Context<Self>) {
        if self.offline != offline {
            self.offline = offline;
            cx.notify();
        }
    }

    /// Performs a conditional `GET /v1/styles` refresh off the UI thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.is_signed_in() {
            return;
        }
        let generation = self.generation;
        let finished_writes = self.finished_writes;
        let store = Arc::clone(&self.store);
        let etag = self.etag.clone();
        self.loading = true;
        cx.notify();
        let fetch = cx.background_spawn(async move { store.list(etag.as_deref()) });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.is_signed_in() {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(CloudStylesFetch::NotModified) => {
                        this.offline = false;
                        this.notify_online(cx);
                    }
                    Ok(CloudStylesFetch::Updated(_)) if this.finished_writes != finished_writes => {
                        this.refresh(cx);
                        return;
                    }
                    Ok(CloudStylesFetch::Updated(snapshot)) => {
                        this.offline = false;
                        this.etag = snapshot.etag;
                        this.limit = if snapshot.limit == 0 {
                            CLOUD_STYLE_LIMIT
                        } else {
                            snapshot.limit
                        };
                        let pending_local: Vec<CloudStyle> = this
                            .styles
                            .iter()
                            .filter(|s| this.pending_ids.contains(&s.id))
                            .cloned()
                            .collect();
                        let mut merged: Vec<CloudStyle> = snapshot
                            .styles
                            .into_iter()
                            .filter(|s| !this.deleting_ids.contains(&s.id))
                            .map(|server_style| {
                                pending_local
                                    .iter()
                                    .find(|p| p.id == server_style.id)
                                    .cloned()
                                    .unwrap_or(server_style)
                            })
                            .collect();
                        for pending in pending_local {
                            if !merged.iter().any(|s| s.id == pending.id) {
                                merged.push(pending);
                            }
                        }
                        this.styles = merged;
                        this.notify_usage(cx);
                        this.notify_online(cx);
                    }
                    Err(AccountError::Network(_)) | Err(AccountError::Timeout) => {
                        this.offline = true;
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        }));
    }

    /// Creates a single Cloud style optimistically and persists it via `PUT /v1/styles/:id`.
    pub fn create_style(
        &mut self,
        style: StyleValues,
        additional_fonts: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Result<usize, CloudMutationError> {
        self.ensure_writable()?;
        let limit = self.limit as usize;
        if self.styles.len() >= limit {
            return Err(CloudMutationError::LimitReached {
                count: self.styles.len(),
                limit,
            });
        }
        let id = generate_style_id().map_err(|e| CloudMutationError::Failed(e.to_string()))?;
        let font_names = extract_font_names(&style, &additional_fonts);
        let name = String::from_utf8_lossy(&style.name).into_owned();
        let pending = CloudStyle {
            id: id.clone(),
            name,
            style: style.clone(),
            font_names,
            etag: String::new(),
            updated_at: 0,
        };
        let row = self.styles.len();
        self.pending_ids.insert(id.clone());
        self.styles.push(pending);
        self.etag = None;
        self.notify_usage(cx);
        cx.notify();

        let generation = self.generation;
        let store = Arc::clone(&self.store);
        let task =
            cx.background_spawn(async move { store.create_with_id(&id, style, &additional_fonts) });
        let rollback_id = self.styles[row].id.clone();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.finished_writes += 1;
                this.pending_ids.remove(&rollback_id);
                match result {
                    Ok(saved) => {
                        this.offline = false;
                        this.etag = None;
                        if let Some(entry) = this.styles.iter_mut().find(|s| s.id == saved.id) {
                            *entry = saved;
                        } else {
                            this.styles.push(saved);
                        }
                        this.notify_usage(cx);
                        this.notify_online(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        this.styles.retain(|s| s.id != rollback_id);
                        this.handle_mutation_error("styles-cloud-save-failed", err, cx);
                        this.notify_usage(cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        Ok(row)
    }

    /// Updates an existing Cloud style optimistically and persists it via `PUT /v1/styles/:id` with `If-Match`.
    pub fn update_style(
        &mut self,
        id: &str,
        style: StyleValues,
        additional_fonts: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Result<usize, CloudMutationError> {
        self.ensure_writable()?;
        let Some(index) = self.styles.iter().position(|s| s.id == id) else {
            return Err(CloudMutationError::NotFound);
        };
        let previous = self.styles[index].clone();
        if self.pending_ids.contains(id) || previous.etag.is_empty() {
            return Err(CloudMutationError::Busy);
        }
        let expected_etag = previous.etag.clone();
        let font_names = extract_font_names(&style, &additional_fonts);
        let name = String::from_utf8_lossy(&style.name).into_owned();
        self.pending_ids.insert(id.to_owned());
        self.styles[index].name = name;
        self.styles[index].style = style.clone();
        self.styles[index].font_names = font_names;
        self.styles[index].etag.clear();
        self.etag = None;
        cx.notify();

        let generation = self.generation;
        let store = Arc::clone(&self.store);
        let style_id = id.to_owned();
        let task = cx.background_spawn(async move {
            store.update(&style_id, &expected_etag, style, &additional_fonts)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.finished_writes += 1;
                this.pending_ids.remove(&previous.id);
                match result {
                    Ok(saved) => {
                        this.offline = false;
                        this.etag = None;
                        if let Some(entry) = this.styles.iter_mut().find(|s| s.id == saved.id) {
                            *entry = saved;
                        } else {
                            this.styles.push(saved);
                        }
                        this.notify_online(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        if let Some(entry) = this.styles.iter_mut().find(|s| s.id == previous.id) {
                            *entry = previous;
                        }
                        this.handle_mutation_error("styles-cloud-save-failed", err, cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        Ok(index)
    }

    /// Deletes one or more Cloud styles by ID via `DELETE /v1/styles/:id` with `If-Match`.
    pub fn delete_styles(
        &mut self,
        ids: &[String],
        cx: &mut Context<Self>,
    ) -> Result<(), CloudMutationError> {
        self.ensure_writable()?;
        let mut to_delete = Vec::new();
        for id in ids {
            if let Some(existing) = self.styles.iter().find(|s| &s.id == id) {
                if self.pending_ids.contains(&existing.id) || existing.etag.is_empty() {
                    return Err(CloudMutationError::Busy);
                }
                if !to_delete.iter().any(|d: &CloudStyle| d.id == existing.id) {
                    to_delete.push(existing.clone());
                }
            }
        }
        if to_delete.is_empty() {
            return Ok(());
        }
        let deleting_ids: Vec<String> = to_delete.iter().map(|s| s.id.clone()).collect();
        for id in &deleting_ids {
            self.deleting_ids.insert(id.clone());
        }
        self.styles.retain(|s| !deleting_ids.contains(&s.id));
        self.etag = None;
        self.notify_usage(cx);
        cx.notify();

        let generation = self.generation;
        let store = Arc::clone(&self.store);
        let task = cx.background_spawn(async move {
            let mut failed: Vec<(CloudStyle, AccountError)> = Vec::new();
            for item in to_delete {
                if let Err(err) = store.delete(&item.id, &item.etag) {
                    failed.push((item, err));
                }
            }
            failed
        });
        cx.spawn(async move |this, cx| {
            let failed = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.finished_writes += 1;
                for id in &deleting_ids {
                    this.deleting_ids.remove(id);
                }
                if failed.is_empty() {
                    this.offline = false;
                    this.notify_online(cx);
                    return;
                }
                let mut last_err = None;
                for (item, err) in failed {
                    if !matches!(err, AccountError::NotFound(_))
                        && !this.styles.iter().any(|s| s.id == item.id)
                    {
                        this.styles.push(item);
                    }
                    last_err = Some(err);
                }
                if let Some(err) = last_err {
                    this.handle_mutation_error("styles-cloud-delete-failed", err, cx);
                }
                this.notify_usage(cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    /// Saves a batch of styles into Cloud respecting clash choices and the 100-style account cap.
    pub fn save_batch_with_choices(
        &mut self,
        styles: &[StyleValues],
        choices: &ClashChoices,
        cx: &mut Context<Self>,
    ) -> Result<Vec<usize>, CloudMutationError> {
        self.ensure_writable()?;
        let current: Vec<StyleValues> = self.styles.iter().map(|s| s.style.clone()).collect();
        let added_count = count_new_styles_for_transfer(&current, styles, choices);
        let limit = self.limit as usize;
        let remaining = limit.saturating_sub(self.styles.len());
        if added_count > remaining {
            return Err(if remaining == 0 {
                CloudMutationError::LimitReached {
                    count: self.styles.len(),
                    limit,
                }
            } else {
                CloudMutationError::NotEnoughRoom { remaining, limit }
            });
        }
        let mut next = current;
        let before_len = next.len();
        let landed = transfer_styles_with_choices(&mut next, styles, choices);
        let mut unique_landed = Vec::with_capacity(landed.len());
        for row in landed {
            if !unique_landed.contains(&row) {
                unique_landed.push(row);
            }
        }
        if unique_landed.is_empty() {
            return Ok(unique_landed);
        }
        for &row in &unique_landed {
            if row < before_len
                && (self.pending_ids.contains(&self.styles[row].id)
                    || self.styles[row].etag.is_empty())
            {
                return Err(CloudMutationError::Busy);
            }
        }
        let mut result_rows = Vec::with_capacity(unique_landed.len());
        for row in unique_landed {
            let style = next[row].clone();
            if row < before_len {
                let id = self.styles[row].id.clone();
                let fonts = extra_font_names(&self.styles[row].style, &self.styles[row].font_names);
                let updated_row = self.update_style(&id, style, fonts, cx)?;
                result_rows.push(updated_row);
            } else {
                let created_row = self.create_style(style, Vec::new(), cx)?;
                result_rows.push(created_row);
            }
        }
        Ok(result_rows)
    }

    fn ensure_writable(&self) -> Result<(), CloudMutationError> {
        if !self.is_signed_in() {
            return Err(CloudMutationError::SignedOut);
        }
        if self.offline {
            return Err(CloudMutationError::Offline);
        }
        Ok(())
    }

    fn notify_usage(&self, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_usage_change.clone() {
            let count = self.styles.len() as u32;
            let limit = self.limit;
            cx.defer(move |cx| cb(count, limit, cx));
        }
    }

    fn notify_online(&self, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_online.clone() {
            cx.defer(move |cx| cb(cx));
        }
    }

    fn handle_mutation_error(
        &mut self,
        title_key: &'static str,
        err: AccountError,
        cx: &mut Context<Self>,
    ) {
        let should_refresh = matches!(
            err,
            AccountError::PreconditionFailed { .. } | AccountError::CloudStyleLimitReached
        );
        let detail = match &err {
            AccountError::CloudStyleLimitReached => {
                let mut args = FluentArgs::new();
                args.set("count", FluentValue::from(self.limit as i64));
                args.set("limit", FluentValue::from(self.limit as i64));
                format_i18n(cx, "styles-cloud-limit-reached", &args)
            }
            AccountError::PreconditionFailed { .. } => get_i18n(cx, "styles-cloud-conflict"),
            AccountError::Network(_) | AccountError::Timeout => {
                self.offline = true;
                get_i18n(cx, "styles-cloud-offline-note")
            }
            other => other.to_string(),
        };
        let title = get_i18n(cx, title_key);
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
            toasts.update(cx, |host, cx| {
                host.push_notice(ToastLevel::Error, title, detail, cx);
            });
        }
        if should_refresh {
            self.etag = None;
            self.refresh(cx);
        }
    }
}

fn get_i18n(cx: &App, key: &str) -> String {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get(key).into_owned())
        .unwrap_or_else(|| key.to_owned())
}

fn format_i18n(cx: &App, key: &str, args: &FluentArgs<'_>) -> String {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(key, args))
        .unwrap_or_else(|| key.to_owned())
}
