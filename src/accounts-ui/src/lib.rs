#![forbid(unsafe_code)]

pub mod account_menu;
pub mod manage_view;
pub mod sync_ui;
pub mod title_bar_button;

use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter, Global,
    RenderImage, SharedString, Task, Window,
};
use hikari_accounts::{
    AccountClient, AccountError, AccountProfile, AccountState, AccountStatus, AccountSummary,
    DEFAULT_LOOPBACK_TIMEOUT, DeleteTokenResponse, LoopbackAuthSession, SyncBadgeStatus,
};
use hikari_i18n::FluentArgs;
use hikari_shell::{CommandRegistry, I18nHandle, ToastHandle, ToastLevel};
use image::imageops::{self, FilterType};
use image::{Frame, ImageReader, Limits, RgbaImage};
use serde_json::json;

pub use account_menu::render_account_popover;
pub use manage_view::{
    ACCOUNT_GIT_SITES_SECTION_ID, ACCOUNT_PRIVACY_SECTION_ID, ACCOUNT_PROFILE_SECTION_ID,
    ACCOUNT_SETTINGS_PAGE_ID, AccountSettingsPageRegistration, ManageAccountView,
};
pub use sync_ui::{
    COMMAND_SYNC_COMPARE, COMMAND_SYNC_HISTORY, COMMAND_SYNC_KEEP_LOCAL, COMMAND_SYNC_KEEP_REMOTE,
    COMMAND_SYNC_OPT_IN, COMMAND_SYNC_RESET, SyncConflictCompareDialog, SyncController, SyncHandle,
    SyncHistoryDialog, SyncOptInDialog, SyncSettingsSection, install_sync_controller,
    sync_conflict_banner_specs, sync_controller,
};
pub use title_bar_button::AccountTitleBarButton;

pub const COMMAND_ACCOUNT_SIGN_IN: &str = "GLOBAL_ACCOUNT_SIGN_IN";
pub const COMMAND_ACCOUNT_SIGN_OUT: &str = "GLOBAL_ACCOUNT_SIGN_OUT";
pub const COMMAND_ACCOUNT_MANAGE: &str = "GLOBAL_ACCOUNT_MANAGE";
pub const COMMAND_ACCOUNT_SYNC: &str = "GLOBAL_ACCOUNT_SYNC";
pub const COMMAND_ACCOUNT_CLOUD_STYLES: &str = "GLOBAL_ACCOUNT_CLOUD_STYLES";

const STYLE_MANAGER_COMMAND_ID: &str = "GLOBAL_OPEN_STYLE_MANAGER";
const SETTINGS_COMMAND_ID: &str = "GLOBAL_SETTINGS";
pub const PRIVACY_POLICY_URL: &str = "https://hikarisub.org/privacy";
const MAX_AVATAR_SOURCE_DIM: u32 = 4096;
const MAX_AVATAR_DECODE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_AVATAR_RENDER_SIDE: u32 = 512;
const MAX_CACHED_AVATAR_SIZES: usize = 8;

/// Action callback invoked from the account menu or Settings › Account.
pub type AccountActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
/// Builder for an optional extension section embedded inside Settings › Account.
pub type AccountSectionBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Lifecycle events emitted by [`AccountController`] for sync, cloud styles, and clone consumers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountEvent {
    SignedIn(AccountProfile),
    SignedOut,
    SessionExpired,
    AccountDeleted,
}

/// Optional UI extension hooks plugged in by Sync, Cloud styles, GitHub Clone, and Git sites streams.
#[derive(Clone, Default)]
pub struct AccountExtensions {
    pub on_sync_now: Option<AccountActionCallback>,
    pub on_open_cloud_styles: Option<AccountActionCallback>,
    pub sync_section_builder: Option<AccountSectionBuilder>,
    pub github_clone_section_builder: Option<AccountSectionBuilder>,
    pub git_sites_section_builder: Option<AccountSectionBuilder>,
}

/// Global handle to the app-wide [`AccountController`].
#[derive(Clone)]
pub struct AccountHandle(pub Entity<AccountController>);

impl Global for AccountHandle {}

/// Observable GPUI controller owning [`AccountClient`], [`AccountState`], sign-in tasks, and hooks.
pub struct AccountController {
    client: Arc<AccountClient>,
    state: AccountState,
    avatar_source: Option<Arc<RgbaImage>>,
    avatar_renders: HashMap<u32, Arc<RenderImage>>,
    extensions: AccountExtensions,
    session_generation: u64,
    active_sign_in_cancel: Option<Arc<AtomicBool>>,
    sign_in_task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
}

impl EventEmitter<AccountEvent> for AccountController {}

impl AccountController {
    pub fn new(client: Arc<AccountClient>, cache_dir: Option<PathBuf>) -> Self {
        Self {
            client,
            state: AccountState::new(cache_dir),
            avatar_source: None,
            avatar_renders: HashMap::new(),
            extensions: AccountExtensions::default(),
            session_generation: 0,
            active_sign_in_cancel: None,
            sign_in_task: None,
            refresh_task: None,
        }
    }

    pub fn client(&self) -> Arc<AccountClient> {
        Arc::clone(&self.client)
    }

    pub fn state(&self) -> &AccountState {
        &self.state
    }

    pub fn status(&self) -> &AccountStatus {
        self.state.status()
    }

    pub fn profile(&self) -> Option<&AccountProfile> {
        self.state.profile()
    }

    pub fn summary(&self) -> Option<&AccountSummary> {
        self.state.summary()
    }

    /// Returns the avatar rasterized at the surface's device-pixel size (`logical_px * scale_factor`).
    pub fn avatar_image(
        &mut self,
        logical_px: f32,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let source = self.avatar_source.as_ref()?;
        let side = avatar_device_side(logical_px, scale_factor)?;
        if let Some(cached) = self.avatar_renders.get(&side) {
            return Some(Arc::clone(cached));
        }
        let rendered = render_avatar_at(source, side)?;
        if self.avatar_renders.len() >= MAX_CACHED_AVATAR_SIZES {
            self.drop_avatar_renders(cx);
        }
        self.avatar_renders.insert(side, Arc::clone(&rendered));
        Some(rendered)
    }

    pub fn extensions(&self) -> &AccountExtensions {
        &self.extensions
    }

    pub fn set_sync_handler(&mut self, handler: AccountActionCallback, cx: &mut Context<Self>) {
        self.extensions.on_sync_now = Some(handler);
        cx.notify();
    }

    pub fn set_cloud_styles_handler(
        &mut self,
        handler: AccountActionCallback,
        cx: &mut Context<Self>,
    ) {
        self.extensions.on_open_cloud_styles = Some(handler);
        cx.notify();
    }

    pub fn set_sync_section_builder(
        &mut self,
        builder: AccountSectionBuilder,
        cx: &mut Context<Self>,
    ) {
        self.extensions.sync_section_builder = Some(builder);
        cx.notify();
    }

    pub fn set_github_clone_section_builder(
        &mut self,
        builder: AccountSectionBuilder,
        cx: &mut Context<Self>,
    ) {
        self.extensions.github_clone_section_builder = Some(builder);
        cx.notify();
    }

    pub fn set_git_sites_section_builder(
        &mut self,
        builder: AccountSectionBuilder,
        cx: &mut Context<Self>,
    ) {
        self.extensions.git_sites_section_builder = Some(builder);
        cx.notify();
    }

    pub fn set_sync_status(&mut self, status: SyncBadgeStatus, cx: &mut Context<Self>) {
        self.state.set_sync_status(status);
        cx.notify();
    }

    pub fn set_cloud_style_usage(&mut self, count: u32, limit: u32, cx: &mut Context<Self>) {
        self.state.set_cloud_style_usage(count, limit);
        cx.notify();
    }

    /// Reads any persisted session from the non-roaming keychain off the UI thread and refreshes `/v1/me`.
    pub fn restore_session(&mut self, cx: &mut Context<Self>) {
        let generation = self.session_generation;
        let client = Arc::clone(&self.client);
        let load = cx.background_spawn(async move { client.store().load_session() });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let loaded = load.await;
            let _ = this.update(cx, |this, cx| {
                if this.session_generation != generation {
                    return;
                }
                if let Ok(Some(session)) = loaded {
                    this.session_generation = this.session_generation.wrapping_add(1);
                    this.state.complete_sign_in(session.account.clone());
                    this.rebuild_avatar_from_state(cx);
                    cx.notify();
                    this.refresh_profile(cx);
                }
            });
        }));
    }

    /// Refreshes account profile, quota summary, and avatar from the accounts service.
    pub fn refresh_profile(&mut self, cx: &mut Context<Self>) {
        let generation = self.session_generation;
        let client = Arc::clone(&self.client);
        let fetch = cx.background_spawn(async move { client.fetch_me() });
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let result = fetch.await;
            let _ = this.update(cx, |this, cx| {
                if this.session_generation != generation || !this.state.is_signed_in() {
                    return;
                }
                match result {
                    Ok(summary) => {
                        let avatar_url = summary.account.avatar_url.clone();
                        this.state.apply_summary(summary);
                        if let Some(url) = avatar_url {
                            this.fetch_avatar_async(url, cx);
                        }
                        cx.notify();
                    }
                    Err(AccountError::Unauthorized) => {
                        this.state.set_sync_status(SyncBadgeStatus::SessionExpired);
                        cx.emit(AccountEvent::SessionExpired);
                        cx.notify();
                    }
                    Err(AccountError::Network(_)) | Err(AccountError::Timeout) => {
                        this.state.set_sync_status(SyncBadgeStatus::Offline);
                        cx.notify();
                    }
                    Err(_) => {}
                }
            });
        }));
    }

    /// Begins the RFC 8252 loopback + PKCE browser sign-in flow and opens the system browser.
    pub fn start_sign_in(&mut self, cx: &mut Context<Self>) {
        if let AccountStatus::SigningIn { authorize_url } = self.state.status() {
            cx.open_url(authorize_url);
            return;
        }
        let session = match LoopbackAuthSession::bind_sign_in(self.client.base_url()) {
            Ok(session) => session,
            Err(err) => {
                self.state.set_error(Some(err.to_string()));
                push_error_toast("accounts-sign-in-failed", &err.to_string(), cx);
                cx.notify();
                return;
            }
        };
        let authorize_url = session.authorize_url().to_owned();
        let cancel = session.cancel_handle();
        self.active_sign_in_cancel = Some(cancel);
        self.state.begin_sign_in(authorize_url.clone());
        cx.open_url(&authorize_url);
        cx.notify();

        let client = Arc::clone(&self.client);
        let exchange = cx.background_spawn(async move {
            let callback = session.wait_for_callback(DEFAULT_LOOPBACK_TIMEOUT)?;
            client.exchange_code(&callback)
        });
        self.sign_in_task = Some(cx.spawn(async move |this, cx| {
            let outcome = exchange.await;
            let _ = this.update(cx, |this, cx| {
                this.active_sign_in_cancel = None;
                this.sign_in_task = None;
                match outcome {
                    Ok(tokens) => {
                        this.session_generation = this.session_generation.wrapping_add(1);
                        let profile = tokens.account.clone();
                        let avatar_url = profile.avatar_url.clone();
                        this.state.complete_sign_in(profile.clone());
                        this.rebuild_avatar_from_state(cx);
                        cx.emit(AccountEvent::SignedIn(profile));
                        if let Some(url) = avatar_url {
                            this.fetch_avatar_async(url, cx);
                        }
                        this.refresh_profile(cx);
                        cx.notify();
                    }
                    Err(AccountError::Cancelled) => {
                        this.state.cancel_sign_in();
                        cx.notify();
                    }
                    Err(err) => {
                        this.state.cancel_sign_in();
                        this.state.set_error(Some(err.to_string()));
                        push_error_toast("accounts-sign-in-failed", &err.to_string(), cx);
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub fn open_browser_again(&self, cx: &mut App) {
        if let AccountStatus::SigningIn { authorize_url } = self.state.status() {
            cx.open_url(authorize_url);
        }
    }

    pub fn authorize_url(&self) -> Option<String> {
        match self.state.status() {
            AccountStatus::SigningIn { authorize_url } => Some(authorize_url.clone()),
            _ => None,
        }
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.active_sign_in_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.sign_in_task = None;
        self.state.cancel_sign_in();
        cx.notify();
    }

    /// Revokes the session on the server, deletes local keychain tokens, and clears cached avatar.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.cancel_sign_in(cx);
        self.refresh_task = None;
        self.session_generation = self.session_generation.wrapping_add(1);
        self.clear_avatar(cx);
        self.state.sign_out_cleanup();
        cx.emit(AccountEvent::SignedOut);
        cx.notify();

        let client = Arc::clone(&self.client);
        let task = cx.background_spawn(async move { client.sign_out() });
        cx.spawn(async move |_, cx| {
            if let Err(err) = task.await {
                cx.update(|cx| {
                    push_error_toast("accounts-sign-out-failed", &err.to_string(), cx);
                });
            }
        })
        .detach();
    }

    /// Downloads the decrypted JSON archive via `GET /v1/account/export`.
    pub fn download_export(&self, cx: &mut Context<Self>) -> Task<Result<Vec<u8>, AccountError>> {
        let client = Arc::clone(&self.client);
        cx.background_spawn(async move { client.export_account_data() })
    }

    /// Requests a two-step confirmation token via `POST /v1/account/delete-token`.
    pub fn request_delete_token(
        &self,
        cx: &mut Context<Self>,
    ) -> Task<Result<DeleteTokenResponse, AccountError>> {
        let client = Arc::clone(&self.client);
        cx.background_spawn(async move { client.request_delete_token() })
    }

    /// Confirms permanent account deletion via `DELETE /v1/account` and clears local state.
    pub fn confirm_delete_account(
        &mut self,
        delete_token: String,
        confirm_handle: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), AccountError>> {
        let client = Arc::clone(&self.client);
        let deleting = cx
            .background_spawn(async move { client.delete_account(&delete_token, &confirm_handle) });
        cx.spawn(async move |this, cx| {
            let result = deleting.await;
            if result.is_ok() {
                let _ = this.update(cx, |this, cx| {
                    this.refresh_task = None;
                    this.session_generation = this.session_generation.wrapping_add(1);
                    this.clear_avatar(cx);
                    this.state.sign_out_cleanup();
                    cx.emit(AccountEvent::AccountDeleted);
                    push_info_toast("accounts-deleted-notice", String::new(), cx);
                    cx.notify();
                });
            }
            result
        })
    }

    pub fn trigger_sync(controller: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let handler = controller.read(cx).extensions.on_sync_now.clone();
        if let Some(handler) = handler {
            handler(window, cx);
        } else {
            open_manage_account(window, cx);
        }
    }

    pub fn open_cloud_styles(controller: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let handler = controller.read(cx).extensions.on_open_cloud_styles.clone();
        if let Some(handler) = handler {
            handler(window, cx);
        } else {
            let _ = CommandRegistry::dispatch_global(
                STYLE_MANAGER_COMMAND_ID,
                &json!({ "tier": "cloud" }),
                Some(window),
                cx,
            );
        }
    }

    fn fetch_avatar_async(&mut self, url: String, cx: &mut Context<Self>) {
        let generation = self.session_generation;
        let client = Arc::clone(&self.client);
        let download = cx.background_spawn(async move { client.fetch_avatar(&url) });
        cx.spawn(async move |this, cx| {
            if let Ok(bytes) = download.await {
                let _ = this.update(cx, |this, cx| {
                    if this.session_generation != generation || !this.state.is_signed_in() {
                        return;
                    }
                    this.state.set_avatar_bytes(bytes);
                    this.rebuild_avatar_from_state(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn drop_avatar_renders(&mut self, cx: &mut Context<Self>) {
        for (_, image) in self.avatar_renders.drain() {
            cx.drop_image(image, None);
        }
    }

    fn clear_avatar(&mut self, cx: &mut Context<Self>) {
        self.avatar_source = None;
        self.drop_avatar_renders(cx);
    }

    fn rebuild_avatar_from_state(&mut self, cx: &mut Context<Self>) {
        self.drop_avatar_renders(cx);
        self.avatar_source = self.state.avatar_bytes().and_then(decode_avatar_source);
    }
}

/// Opens Settings › Account via `GLOBAL_SETTINGS`.
pub fn open_manage_account(window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(
        SETTINGS_COMMAND_ID,
        &json!({ "page": ACCOUNT_SETTINGS_PAGE_ID }),
        Some(window),
        cx,
    );
}

/// Registers global account commands against [`CommandRegistry`].
pub fn install_account_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND_ACCOUNT_SIGN_IN, |_, _, cx| {
            if let Some(handle) = account_controller(cx) {
                handle.update(cx, |controller, cx| controller.start_sign_in(cx));
            }
            Ok(serde_json::Value::Null)
        });
        reg.register_handler(COMMAND_ACCOUNT_SIGN_OUT, |_, _, cx| {
            if let Some(handle) = account_controller(cx) {
                handle.update(cx, |controller, cx| controller.sign_out(cx));
            }
            Ok(serde_json::Value::Null)
        });
        reg.register_handler(COMMAND_ACCOUNT_MANAGE, |_, window, cx| {
            if let Some(window) = window {
                open_manage_account(window, cx);
            }
            Ok(serde_json::Value::Null)
        });
        reg.register_handler(COMMAND_ACCOUNT_SYNC, |_, window, cx| {
            if let (Some(window), Some(handle)) = (window, account_controller(cx)) {
                let handler = handle.read(cx).extensions().on_sync_now.clone();
                if let Some(handler) = handler {
                    handler(window, cx);
                } else {
                    open_manage_account(window, cx);
                }
            }
            Ok(serde_json::Value::Null)
        });
        reg.register_handler(COMMAND_ACCOUNT_CLOUD_STYLES, |_, window, cx| {
            if let (Some(window), Some(handle)) = (window, account_controller(cx)) {
                let handler = handle.read(cx).extensions().on_open_cloud_styles.clone();
                if let Some(handler) = handler {
                    handler(window, cx);
                } else {
                    let _ = CommandRegistry::dispatch_global(
                        STYLE_MANAGER_COMMAND_ID,
                        &json!({ "tier": "cloud" }),
                        Some(window),
                        cx,
                    );
                }
            }
            Ok(serde_json::Value::Null)
        });
    });
}

pub(crate) fn account_controller(cx: &App) -> Option<Entity<AccountController>> {
    cx.try_global::<AccountHandle>().map(|h| h.0.clone())
}

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    cx.global::<I18nHandle>()
        .0
        .read(cx)
        .get(id)
        .into_owned()
        .into()
}

pub(crate) fn tr_args<'a>(
    cx: &App,
    id: &str,
    pairs: impl IntoIterator<Item = (&'a str, hikari_i18n::FluentValue<'a>)>,
) -> SharedString {
    let mut args = FluentArgs::new();
    for (k, v) in pairs {
        args.set(k, v);
    }
    cx.global::<I18nHandle>()
        .0
        .read(cx)
        .format(id, &args)
        .into()
}

pub(crate) fn status_subtitle(status: SyncBadgeStatus, cx: &App) -> SharedString {
    let key = match status {
        SyncBadgeStatus::Off => "accounts-status-signed-in",
        SyncBadgeStatus::Idle { .. } => "accounts-status-sync-idle",
        SyncBadgeStatus::Syncing => "accounts-status-syncing",
        SyncBadgeStatus::Paused => "accounts-status-sync-paused",
        SyncBadgeStatus::Conflict => "accounts-status-sync-conflict",
        SyncBadgeStatus::Offline => "accounts-status-offline",
        SyncBadgeStatus::SessionExpired => "accounts-status-session-expired",
    };
    tr(cx, key)
}

pub(crate) fn push_error_toast(title_ftl: &str, detail: &str, cx: &mut App) {
    let title = tr(cx, title_ftl).to_string();
    let detail = detail.to_owned();
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |t, cx| {
            t.push_notice(ToastLevel::Error, title, detail, cx)
        });
    }
}

pub(crate) fn push_info_toast(title_ftl: &str, detail: String, cx: &mut App) {
    let title = tr(cx, title_ftl).to_string();
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |t, cx| {
            t.push_notice(ToastLevel::Info, title, detail, cx)
        });
    }
}

fn avatar_device_side(logical_px: f32, scale_factor: f32) -> Option<u32> {
    if !logical_px.is_finite() || !scale_factor.is_finite() || logical_px <= 0.0 {
        return None;
    }
    let dpr = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let scaled = (logical_px * dpr).round();
    if scaled < 1.0 {
        Some(1)
    } else if scaled > MAX_AVATAR_RENDER_SIDE as f32 {
        Some(MAX_AVATAR_RENDER_SIDE)
    } else {
        Some(scaled as u32)
    }
}

fn decode_avatar_source(bytes: &[u8]) -> Option<Arc<RgbaImage>> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_AVATAR_SOURCE_DIM);
    limits.max_image_height = Some(MAX_AVATAR_SOURCE_DIM);
    limits.max_alloc = Some(MAX_AVATAR_DECODE_BYTES);
    reader.limits(limits);
    let rgba = reader.decode().ok()?.into_rgba8();
    if rgba.width() == 0 || rgba.height() == 0 {
        return None;
    }
    Some(Arc::new(rgba))
}

fn render_avatar_at(source: &RgbaImage, side: u32) -> Option<Arc<RenderImage>> {
    let (src_w, src_h) = source.dimensions();
    let crop_side = src_w.min(src_h);
    if crop_side == 0 || side == 0 {
        return None;
    }
    let mut bgra = if src_w == src_h {
        if crop_side > side {
            imageops::resize(source, side, side, FilterType::Lanczos3)
        } else {
            source.clone()
        }
    } else {
        let cropped = imageops::crop_imm(
            source,
            (src_w - crop_side) / 2,
            (src_h - crop_side) / 2,
            crop_side,
            crop_side,
        )
        .to_image();
        if crop_side > side {
            imageops::resize(&cropped, side, side, FilterType::Lanczos3)
        } else {
            cropped
        }
    };
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])))
}

#[cfg(test)]
mod tests {
    use gpui::DevicePixels;
    use image::{ImageFormat, Rgba};

    use super::*;

    fn encode_png(image: &RgbaImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn avatar_downsamples_to_surface_device_pixels_and_center_crops_to_bgra() {
        let mut src = RgbaImage::from_pixel(460, 300, Rgba([10, 20, 30, 255]));
        for y in 0..300 {
            for x in 80..380 {
                src.put_pixel(x, y, Rgba([220, 40, 15, 255]));
            }
        }
        let decoded = decode_avatar_source(&encode_png(&src)).expect("decode png");

        let menu_1x = render_avatar_at(&decoded, avatar_device_side(22.0, 1.0).unwrap()).unwrap();
        assert_eq!(menu_1x.size(0).width, DevicePixels(22));
        assert_eq!(menu_1x.size(0).height, DevicePixels(22));

        let menu_2x = render_avatar_at(&decoded, avatar_device_side(22.0, 2.0).unwrap()).unwrap();
        assert_eq!(menu_2x.size(0).width, DevicePixels(44));
        assert_eq!(menu_2x.size(0).height, DevicePixels(44));

        let settings_2x =
            render_avatar_at(&decoded, avatar_device_side(40.0, 2.0).unwrap()).unwrap();
        assert_eq!(settings_2x.size(0).width, DevicePixels(80));
        assert_eq!(settings_2x.size(0).height, DevicePixels(80));
        let center_pixel = settings_2x.as_bytes(0).unwrap();
        let mid = (40 * 80 + 40) * 4;
        assert_eq!(&center_pixel[mid..mid + 4], &[15, 40, 220, 255]);

        let tiny = RgbaImage::from_pixel(16, 16, Rgba([1, 2, 3, 255]));
        let tiny_render = render_avatar_at(&tiny, 40).unwrap();
        assert_eq!(tiny_render.size(0).width, DevicePixels(16));
        assert_eq!(tiny_render.size(0).height, DevicePixels(16));
    }
}
