use std::path::PathBuf;

use hikari_plugin_protocol::registry::Registry;
use hikari_plugin_runtime::installer::{Installer, PluginFolders};

/// Manages plugin installation, updates and folder grants.
pub struct PluginManagerController {
    installer: Option<Installer>,
    last_error: Option<String>,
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
}
