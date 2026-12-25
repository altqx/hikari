use std::env;
use std::path::Path;
use std::sync::Arc;

use gpui::{App, AppContext as _, BorrowAppContext as _};
use hikari_accounts::{AccountClient, AccountClientConfig, LocalAccountStore};
use hikari_accounts_ui::{
    AccountController, AccountHandle, AccountSettingsPageRegistration, install_account_commands,
    install_sync_controller,
};
use hikari_os_hooks::local_only_key_store;
use hikari_settings::UserFolder;
use hikari_shell::SettingsPageRegistry;

const ACCOUNTS_URL_ENV: &str = "HIKARI_ACCOUNTS_URL";

/// Installs the HikariSub account controller, non-roaming keychain store, commands, and Settings › Account page.
pub(crate) fn install(user_folder: Option<&Path>, version: &str, cx: &mut App) {
    let store = Arc::new(LocalAccountStore::new(local_only_key_store()));
    let config = match env::var(ACCOUNTS_URL_ENV)
        .ok()
        .filter(|v| !v.trim().is_empty())
    {
        Some(url) => AccountClientConfig::with_base_url(url, version),
        None => AccountClientConfig::production(version),
    };
    let client = match AccountClient::new(config, store) {
        Ok(client) => Arc::new(client),
        Err(err) => {
            eprintln!("hikari-accounts disabled: {err}");
            return;
        }
    };
    let cache_dir = user_folder.map(|_| UserFolder::current().cache().to_path_buf());
    let controller = cx.new(|_| AccountController::new(client, cache_dir.clone()));
    cx.set_global(AccountHandle(controller.clone()));
    install_account_commands(cx);
    if let (Some(root), Some(cache)) = (user_folder, cache_dir.as_deref()) {
        install_sync_controller(controller.clone(), root.to_path_buf(), cache, cx);
    }
    if cx.has_global::<SettingsPageRegistry>() {
        cx.update_global::<SettingsPageRegistry, _>(|pages, _| {
            pages.register(AccountSettingsPageRegistration);
        });
    }
    if user_folder.is_some() {
        controller.update(cx, |ctrl, cx| ctrl.restore_session(cx));
    }
}
