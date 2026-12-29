use std::path::PathBuf;

use hikari_plugin_runtime::installer::{Installer, PluginFolders};

pub fn installer_in(user_folder: Option<PathBuf>, api_version: i64) -> Option<Installer> {
    let root = user_folder?;
    let folders = PluginFolders {
        plugins: root.join("plugins"),
        data: root.join("plugin-data"),
        cache: root.join("cache").join("plugins"),
        compiled: root.join("cache").join("plugin-code"),
        registry: root.join("plugins.json"),
    };
    Some(Installer::new(folders, api_version))
}
