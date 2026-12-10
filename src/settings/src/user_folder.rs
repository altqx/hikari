use std::path::{Path, PathBuf};

/// Inputs to [`UserFolder::locate`], separated from process environment for deterministic tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserFolderEnv {
    pub user_dir_override: Option<String>,
    pub xdg_config_home: Option<String>,
    pub xdg_data_home: Option<String>,
    pub xdg_cache_home: Option<String>,
    pub home: Option<String>,
    pub app_data: Option<String>,
    pub local_app_data: Option<String>,
    pub program_folder: Option<PathBuf>,
    pub portable: bool,
    pub windows: bool,
}

impl UserFolderEnv {
    pub fn current(portable: bool, program_folder: Option<PathBuf>) -> Self {
        let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
        Self {
            user_dir_override: var("HIKARISUB_USER_DIR"),
            xdg_config_home: var("XDG_CONFIG_HOME"),
            xdg_data_home: var("XDG_DATA_HOME"),
            xdg_cache_home: var("XDG_CACHE_HOME"),
            home: var("HOME").or_else(|| var("USERPROFILE")),
            app_data: var("APPDATA"),
            local_app_data: var("LOCALAPPDATA"),
            program_folder,
            portable,
            windows: cfg!(windows),
        }
    }
}

/// Pre-rewrite Qt `QStandardPaths` config and data directories for one-way profile import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldQtFolders {
    pub config: PathBuf,
    pub data: PathBuf,
}

/// Where HikariSub keeps user configuration, presets, dictionaries, recovery files and caches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserFolder {
    root: PathBuf,
    cache: PathBuf,
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|s| !s.is_empty())
}

fn is_absolute_in_mode(path: &str, windows: bool) -> bool {
    if windows {
        let bytes = path.as_bytes();
        (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/'))
            || path.starts_with("\\\\")
            || path.starts_with("//")
    } else {
        path.starts_with('/')
    }
}

fn join_clean(base: &str, child: &str, windows: bool) -> PathBuf {
    let trimmed = if windows {
        base.trim_end_matches(['\\', '/'])
    } else {
        base.trim_end_matches('/')
    };
    let mut p = PathBuf::from(trimmed);
    for segment in child.split('/') {
        if !segment.is_empty() {
            p.push(segment);
        }
    }
    p
}

fn xdg_dir(value: &Option<String>, home: &str, fallback: &str) -> PathBuf {
    if let Some(v) = non_empty(value)
        && is_absolute_in_mode(v, false)
    {
        return PathBuf::from(v.trim_end_matches('/'));
    }
    join_clean(home, fallback, false)
}

impl UserFolder {
    pub fn new(root: PathBuf, cache: PathBuf) -> Self {
        Self { root, cache }
    }

    /// `HIKARISUB_USER_DIR`, else `<program_folder>/user` when portable, else
    /// `$XDG_CONFIG_HOME/hikarisub` (Linux) or `%APPDATA%\HikariSub` (Windows).
    pub fn locate(env: &UserFolderEnv) -> Self {
        if let Some(override_dir) = non_empty(&env.user_dir_override) {
            let root = PathBuf::from(override_dir);
            let cache = root.join("cache");
            return Self { root, cache };
        }
        if env.portable
            && let Some(program) = &env.program_folder
        {
            let root = program.join("user");
            let cache = root.join("cache");
            return Self { root, cache };
        }
        if env.windows {
            let home = non_empty(&env.home).unwrap_or("");
            let root = match non_empty(&env.app_data) {
                Some(ad) => join_clean(ad, "HikariSub", true),
                None => join_clean(home, "AppData/Roaming/HikariSub", true),
            };
            let cache = match non_empty(&env.local_app_data) {
                Some(lad) => join_clean(lad, "HikariSub/cache", true),
                None => root.join("cache"),
            };
            return Self { root, cache };
        }
        let home = non_empty(&env.home).unwrap_or("");
        let config = xdg_dir(&env.xdg_config_home, home, ".config").join("hikarisub");
        let cache = xdg_dir(&env.xdg_cache_home, home, ".cache").join("hikarisub");
        Self {
            root: config,
            cache,
        }
    }

    /// Qt's earlier `AppConfigLocation` and `AppDataLocation` folders (`HikariSub`).
    pub fn old_qt_folders(env: &UserFolderEnv) -> OldQtFolders {
        let home = non_empty(&env.home).unwrap_or("");
        if env.windows {
            let config = match non_empty(&env.app_data) {
                Some(ad) => join_clean(ad, "HikariSub", true),
                None => join_clean(home, "AppData/Roaming/HikariSub", true),
            };
            let data = match non_empty(&env.local_app_data) {
                Some(lad) => join_clean(lad, "HikariSub", true),
                None => join_clean(home, "AppData/Local/HikariSub", true),
            };
            return OldQtFolders { config, data };
        }
        let config = xdg_dir(&env.xdg_config_home, home, ".config").join("HikariSub");
        let data = xdg_dir(&env.xdg_data_home, home, ".local/share").join("HikariSub");
        OldQtFolders { config, data }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cache(&self) -> &Path {
        &self.cache
    }

    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.toml")
    }

    pub fn hotkeys_file(&self) -> PathBuf {
        self.root.join("hotkeys.toml")
    }

    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.json")
    }

    pub fn legacy_ini_file(&self) -> PathBuf {
        self.root.join("hikari.ini")
    }

    pub fn dictionaries(&self) -> PathBuf {
        self.root.join("dictionaries")
    }

    pub fn catalogs(&self) -> PathBuf {
        self.root.join("catalogs")
    }

    pub fn presets(&self) -> PathBuf {
        self.root.join("presets")
    }

    pub fn recovery(&self) -> PathBuf {
        self.root.join("recovery")
    }

    pub fn automation(&self) -> PathBuf {
        self.root.join("automation")
    }

    pub fn plugins(&self) -> PathBuf {
        self.root.join("plugins")
    }

    pub fn themes(&self) -> PathBuf {
        self.root.join("themes")
    }

    pub fn projects(&self) -> PathBuf {
        self.root.join("projects")
    }

    pub fn qt_import_marker(&self) -> PathBuf {
        self.root.join(".qt-imported")
    }
}
