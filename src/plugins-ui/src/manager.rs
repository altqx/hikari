use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use hikari_plugin_protocol::registry::Registry;
use hikari_plugin_runtime::installer::{Installer, PluginFolders};
use hikari_theme::PluginIconTheme;

const MAX_THEME_ICON_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedThemeEntry {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    pub path: PathBuf,
}

/// Manages plugin installation, updates, folder grants, and batched theme/icon syncing.
pub struct PluginManagerController {
    installer: Option<Installer>,
    last_error: Option<String>,
    themes: Vec<ManagedThemeEntry>,
    theme_sync_count: usize,
    last_theme_fingerprint: Vec<(String, String, PathBuf)>,
}

impl PluginManagerController {
    pub fn new(user_folder: Option<PathBuf>, api_version: i64) -> Self {
        let installer = user_folder.map(|root| {
            Installer::new(
                PluginFolders {
                    plugins: root.join("plugins"),
                    data: root.join("plugin-data"),
                    cache: root.join("cache").join("plugins"),
                    compiled: root.join("cache").join("plugin-code"),
                    registry: root.join("plugins.json"),
                },
                api_version,
            )
        });
        Self {
            installer,
            last_error: None,
            themes: Vec::new(),
            theme_sync_count: 0,
            last_theme_fingerprint: Vec::new(),
        }
    }

    pub fn installer(&self) -> Option<&Installer> {
        self.installer.as_ref()
    }

    pub fn into_installer(self) -> Option<Installer> {
        self.installer
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn registry(&mut self) -> Result<Registry, String> {
        let Some(inst) = self.installer.as_ref() else {
            let msg = "no user folder configured".to_owned();
            self.last_error = Some(msg.clone());
            return Err(msg);
        };
        match inst.registry() {
            Ok(reg) => {
                self.last_error = None;
                Ok(reg)
            }
            Err(err) => {
                self.last_error = Some(err.clone());
                Err(err)
            }
        }
    }

    pub fn sync_plugin_themes(&mut self) -> bool {
        let Some(inst) = self.installer.as_ref() else {
            return false;
        };
        let Ok(reg) = inst.registry() else {
            return false;
        };
        let mut next = Vec::new();
        let mut fp = Vec::new();
        for (id, entry) in &reg {
            if !entry.enabled {
                continue;
            }
            let Ok(manifest) = inst.installed_manifest(id) else {
                continue;
            };
            let code_root = inst.code_folder(id);
            for theme in &manifest.themes {
                let path = code_root.join(&theme.path);
                fp.push((id.clone(), theme.id.clone(), path.clone()));
                next.push(ManagedThemeEntry {
                    id: theme.id.clone(),
                    plugin_id: id.clone(),
                    title: theme.title.clone(),
                    path,
                });
            }
        }
        if fp == self.last_theme_fingerprint {
            return false;
        }
        self.last_theme_fingerprint = fp;
        self.themes = next;
        self.theme_sync_count += 1;
        true
    }

    pub fn active_themes(&self) -> &[ManagedThemeEntry] {
        &self.themes
    }

    pub fn theme_sync_count(&self) -> usize {
        self.theme_sync_count
    }
}

/// Loads bounded, symlink-free `.svg` icons for only the declared `allowed_roles` from `folder`.
pub fn load_plugin_icon_theme_folder(
    plugin_id: &str,
    theme_id: &str,
    title: &str,
    folder: &Path,
    allowed_roles: &BTreeSet<String>,
) -> PluginIconTheme {
    let mut icons = HashMap::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return PluginIconTheme {
            id: theme_id.to_owned(),
            title: title.to_owned(),
            plugin: plugin_id.to_owned(),
            icons,
        };
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() || ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("svg") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !allowed_roles.contains(stem) {
            continue;
        }
        if let Some(bytes) = read_bounded_svg_file(&path) {
            icons.insert(stem.to_owned(), bytes);
        }
    }
    PluginIconTheme {
        id: theme_id.to_owned(),
        title: title.to_owned(),
        plugin: plugin_id.to_owned(),
        icons,
    }
}

fn read_bounded_svg_file(path: &Path) -> Option<Vec<u8>> {
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_THEME_ICON_BYTES {
        return None;
    }
    let f = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(meta.len().min(MAX_THEME_ICON_BYTES) as usize);
    f.take(MAX_THEME_ICON_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_THEME_ICON_BYTES {
        return None;
    }
    Some(buf)
}
