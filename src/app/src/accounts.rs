use std::env;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, BorrowAppContext as _};
use hikari_accounts::cloud_styles::CloudStyleStore;
use hikari_accounts::sync::{PluginsSyncKind, SyncKindId};
use hikari_accounts::{
    AccountClient, AccountClientConfig, AccountStatus, LocalAccountStore, SyncBadgeStatus,
};
use hikari_accounts_ui::{
    AccountController, AccountEvent, AccountHandle, AccountSettingsPageRegistration,
    install_account_commands, install_sync_controller,
};
use hikari_os_hooks::local_only_key_store;
use hikari_plugin_runtime::sync_bridge::PluginSyncBridge;
use hikari_plugins_ui::install_plugin_sync_approval;
use hikari_settings::UserFolder;
use hikari_shell::SettingsPageRegistry;
use hikari_tools_ui::cloud_styles::{CloudStylesController, CloudStylesHandle};
use hikari_tools_ui::style_manager_window::{StyleManagerRequest, request_style_manager};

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
    let controller = cx.new(|_| AccountController::new(Arc::clone(&client), cache_dir.clone()));
    cx.set_global(AccountHandle(controller.clone()));

    let cloud_store = Arc::new(CloudStyleStore::new(client, cache_dir.clone()));
    let cloud_styles = cx.new(|_| CloudStylesController::new(cloud_store));
    let usage_controller = controller.downgrade();
    let online_controller = controller.downgrade();
    cloud_styles.update(cx, |cs, _| {
        cs.set_usage_callback(Rc::new(move |count, limit, cx| {
            let _ = usage_controller.update(cx, |ctrl, cx| {
                ctrl.set_cloud_style_usage(count, limit, cx);
            });
        }));
        cs.set_online_callback(Rc::new(move |cx| {
            let _ = online_controller.update(cx, |ctrl, cx| {
                if ctrl.state().sync_status() == SyncBadgeStatus::Offline {
                    ctrl.set_sync_status(SyncBadgeStatus::Off, cx);
                    ctrl.refresh_profile(cx);
                }
            });
        }));
    });
    cx.set_global(CloudStylesHandle(cloud_styles.clone()));

    controller.update(cx, |ctrl, cx| {
        ctrl.set_cloud_styles_handler(
            Rc::new(|window, cx| {
                let _ = request_style_manager(StyleManagerRequest::ShowCloudTier, Some(window), cx);
            }),
            cx,
        );
    });

    let cloud_for_observe = cloud_styles.clone();
    let mut was_offline = false;
    cx.observe(&controller, move |ctrl, cx| {
        let (status, sync_status) = {
            let c = ctrl.read(cx);
            (c.status().clone(), c.state().sync_status())
        };
        match status {
            AccountStatus::SignedIn(profile) => {
                let is_offline = sync_status == SyncBadgeStatus::Offline;
                let became_offline = !was_offline && is_offline;
                let recovered = was_offline && !is_offline;
                was_offline = is_offline;
                cloud_for_observe.update(cx, |cs, cx| {
                    cs.handle_sign_in(profile.id, cx);
                    if became_offline {
                        cs.set_offline(true, cx);
                    } else if recovered && cs.is_offline() {
                        cs.set_offline(false, cx);
                        cs.refresh(cx);
                    }
                });
            }
            AccountStatus::SignedOut => {
                was_offline = false;
                cloud_for_observe.update(cx, |cs, cx| cs.handle_sign_out(cx));
            }
            AccountStatus::SigningIn { .. } => {}
        }
    })
    .detach();

    install_account_commands(cx);
    if let (Some(root), Some(cache)) = (user_folder, cache_dir.as_deref()) {
        let sync_ctrl = install_sync_controller(controller.clone(), root.to_path_buf(), cache, cx);
        let plugin_bridge = Arc::new(PluginSyncBridge::new(cache));
        let plugins_kind = Arc::new(
            PluginsSyncKind::new(root.to_path_buf(), Arc::clone(&plugin_bridge))
                .with_app_version(version),
        );
        sync_ctrl.read(cx).register_kind(plugins_kind);

        let approval = install_plugin_sync_approval(plugin_bridge, cx);
        let approval_on_sync = approval.clone();
        let mut last_seen_sync = sync_ctrl.read(cx).last_synced_at();
        cx.observe(&sync_ctrl, move |sync, cx| {
            let (active, synced_at) = {
                let state = sync.read(cx);
                let active = state.is_signed_in(cx)
                    && state.preferences().enabled
                    && state
                        .preferences()
                        .enabled_kinds
                        .contains(&SyncKindId::Plugins);
                (active, state.last_synced_at())
            };
            approval_on_sync.update(cx, |ctrl, cx| {
                ctrl.set_sync_active(active, cx);
                ctrl.refresh_from_bridge(cx);
            });
            if synced_at != last_seen_sync {
                last_seen_sync = synced_at;
                if let Some(agent) = cx.try_global::<crate::presence::PresenceAgent>() {
                    agent.0.reload_workflow_templates();
                }
            }
        })
        .detach();

        let approval_on_account = approval;
        cx.subscribe(&controller, move |_, event: &AccountEvent, cx| {
            if matches!(
                event,
                AccountEvent::SignedOut | AccountEvent::AccountDeleted
            ) {
                approval_on_account.update(cx, |ctrl, cx| ctrl.handle_sign_out(cx));
            }
        })
        .detach();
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
