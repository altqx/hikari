use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::App;
use hikari_api::{Caller, check_write_place};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugins_ui::PluginFileAccess;
use hikari_settings::WindowId;
use hikari_shell::window_project;

use super::plugin_api::caller_id;
use super::{Shared, lock};
use crate::api_host::with_api_host;

pub(super) struct AppPluginFiles(pub Arc<Shared>);

impl PluginFileAccess for AppPluginFiles {
    fn grant(&self, plugin: &str, path: &Path, writable: bool, cx: &mut App) -> Option<String> {
        if !lock(&self.0.plugins).contains_key(plugin) {
            return None;
        }
        let (caller, path) = (caller_id(plugin), path.to_string_lossy());
        Some(with_api_host(cx, |api, _| {
            api.grant_file(&caller, &path, writable)
        }))
    }

    fn grant_folder(&self, plugin: &str, path: &Path, writable: bool, cx: &mut App) {
        if !lock(&self.0.plugins).contains_key(plugin) {
            return;
        }
        let (caller, path) = (caller_id(plugin), path.to_string_lossy());
        with_api_host(cx, |api, _| api.grant_folder(&caller, &path, writable));
    }

    fn check_write(
        &self,
        plugin: &str,
        path: &Path,
        name: &str,
        cx: &mut App,
    ) -> Result<(), PluginRpcError> {
        let caller = Caller {
            id: caller_id(plugin),
            ..Caller::default()
        };
        let path = path.to_string_lossy();
        with_api_host(cx, |_, host| check_write_place(host, &caller, &path, name)).map_err(
            |refused| PluginRpcError {
                data: Some(Box::new(refused.data)),
                ..PluginRpcError::refused(refused.code, refused.message)
            },
        )
    }

    fn project_folder(&self, window: WindowId, cx: &App) -> Option<PathBuf> {
        let project = window_project(window, cx).filter(|project| project.trusted)?;
        Some(project.root)
    }

    fn revoke(&self, plugin: &str, cx: &mut App) {
        let caller = caller_id(plugin);
        with_api_host(cx, |api, _| api.revoke_files(&caller));
    }
}
