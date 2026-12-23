use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use hikari_package_info::{PackageKind, detect_current_package_kind};
use sha2::{Digest, Sha256};

use crate::owned_file::write_file_atomically;

pub const MANIFEST_NAME: &str = "bundled-files.sha256";
const SEED_RECORD: &str = ".bundled-files";
const MOVE_RECORD: &str = ".old-folders";
const LEFT_BEHIND: &str = "old-HikariSub";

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
    /// This process's environment, knowing by itself whether it is a portable copy.
    pub fn current() -> Self {
        let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
        let program_folder = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let portable = program_folder
            .as_deref()
            .is_some_and(|folder| is_portable_copy(folder, detect_current_package_kind().kind));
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

/// A build tree has no package marker either, but only an unpacked copy brings the bundled scripts.
fn is_portable_copy(program_folder: &Path, kind: PackageKind) -> bool {
    kind == PackageKind::Portable && program_folder.join("Automation/automation").exists()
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

    /// The folder this process uses; the one entry point for app code.
    pub fn current() -> Self {
        Self::locate(&UserFolderEnv::current())
    }

    /// `HIKARISUB_USER_DIR`, else `<program_folder>/user` when portable, else
    /// `$XDG_CONFIG_HOME/hikarisub` (Linux) or `%APPDATA%\HikariSub` (Windows). Caches always go
    /// to the platform's cache folder.
    pub fn locate(env: &UserFolderEnv) -> Self {
        let home = non_empty(&env.home).unwrap_or("");
        let (platform_root, cache) = if env.windows {
            let root = match non_empty(&env.app_data) {
                Some(ad) => join_clean(ad, "HikariSub", true),
                None => join_clean(home, "AppData/Roaming/HikariSub", true),
            };
            let cache = match non_empty(&env.local_app_data) {
                Some(lad) => join_clean(lad, "HikariSub/cache", true),
                None => join_clean(home, "AppData/Local/HikariSub/cache", true),
            };
            (root, cache)
        } else {
            (
                xdg_dir(&env.xdg_config_home, home, ".config").join("hikarisub"),
                xdg_dir(&env.xdg_cache_home, home, ".cache").join("hikarisub"),
            )
        };
        let own_root = match non_empty(&env.user_dir_override) {
            Some(folder) => Some(PathBuf::from(folder)),
            None => env
                .program_folder
                .as_ref()
                .filter(|_| env.portable)
                .map(|program| program.join("user")),
        };
        Self {
            root: own_root.unwrap_or(platform_root),
            cache,
        }
    }

    /// Qt's earlier `AppConfigLocation` and `AppDataLocation` folders (`HikariSub/HikariSub`).
    pub fn old_qt_folders(env: &UserFolderEnv) -> OldQtFolders {
        let home = non_empty(&env.home).unwrap_or("");
        if env.windows {
            let config = match non_empty(&env.local_app_data) {
                Some(lad) => join_clean(lad, "HikariSub/HikariSub", true),
                None => join_clean(home, "AppData/Local/HikariSub/HikariSub", true),
            };
            let data = match non_empty(&env.app_data) {
                Some(ad) => join_clean(ad, "HikariSub/HikariSub", true),
                None => join_clean(home, "AppData/Roaming/HikariSub/HikariSub", true),
            };
            return OldQtFolders { config, data };
        }
        let config = xdg_dir(&env.xdg_config_home, home, ".config")
            .join("HikariSub")
            .join("HikariSub");
        let data = xdg_dir(&env.xdg_data_home, home, ".local/share")
            .join("HikariSub")
            .join("HikariSub");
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

    pub fn plugin_data(&self) -> PathBuf {
        self.root.join("plugin-data")
    }

    pub fn plugin_programs(&self) -> PathBuf {
        self.root.join("plugin-programs")
    }

    pub fn plugin_registry(&self) -> PathBuf {
        self.root.join("plugins.json")
    }

    pub fn plugin_cache(&self) -> PathBuf {
        self.cache.join("plugins")
    }

    pub fn web_view_data(&self) -> PathBuf {
        self.cache.join("WebView")
    }

    pub fn audio_cache(&self) -> PathBuf {
        self.cache.join("AudioCache")
    }

    pub fn indices(&self) -> PathBuf {
        self.cache.join("Indices")
    }

    /// Maps a bundled program-relative path into its user-folder destination, or `None` when not seeded.
    pub fn seeded_path(bundled_path: &str) -> Option<String> {
        const AUTOLOAD: &str = "Automation/automation/Autoload/";
        const INCLUDE: &str = "Automation/automation/Include/";
        const DICTIONARY: &str = "Dictionary/";
        if !is_safe_relative_path(bundled_path) {
            return None;
        }
        if let Some(rest) = bundled_path.strip_prefix(AUTOLOAD)
            && is_safe_relative_path(rest)
        {
            return Some(format!("automation/autoload/{rest}"));
        }
        if let Some(rest) = bundled_path.strip_prefix(INCLUDE)
            && is_safe_relative_path(rest)
        {
            return Some(format!("automation/include/{rest}"));
        }
        if let Some(name) = bundled_path.strip_prefix(DICTIONARY)
            && !name.contains('/')
            && is_safe_relative_path(name)
            && (name.ends_with(".dic") || name.ends_with(".aff"))
        {
            return Some(format!("dictionaries/{name}"));
        }
        None
    }

    /// Copies the bundled scripts listed in `<program_folder>/bundled-files.sha256` into this folder.
    /// Never run it together with [`UserFolder::seed_dictionaries`]: both write the same record.
    pub fn seed_automation(&self, program_folder: &Path) -> SeedReport {
        self.seed(program_folder, "automation")
    }

    /// The same for the bundled spelling dictionaries.
    pub fn seed_dictionaries(&self, program_folder: &Path) -> SeedReport {
        self.seed(program_folder, "dictionaries")
    }

    fn seed(&self, program_folder: &Path, part: &str) -> SeedReport {
        let mut report = SeedReport::default();
        let bundled_files = bundled_files_of(program_folder, part);
        if bundled_files.is_empty() {
            return report;
        }
        let listing_digest = listing_digest(&bundled_files);
        let record_file = self.root.join(SEED_RECORD);
        let mut record = read_seed_record(&record_file);
        let same_bundle = record.listings.get(part) == Some(&listing_digest);
        let mut changed = !same_bundle;

        for (user, file) in &bundled_files {
            let target = join_rel(&self.root, user);
            let recorded = record.version.get(user);
            let into = if !target.exists() {
                &mut report.copied
            } else if same_bundle || recorded == Some(&file.digest) {
                continue;
            } else {
                let have = sha256_hex_file(&target);
                if have.as_ref() == Some(&file.digest) {
                    record.version.insert(user.clone(), file.digest.clone());
                    continue;
                }
                if have.is_none() || have.as_ref() != recorded {
                    report.kept.push(user.clone());
                    continue;
                }
                &mut report.updated
            };
            if copy_over(&file.source, &target) {
                into.push(user.clone());
                record.version.insert(user.clone(), file.digest.clone());
                changed = true;
            } else {
                report.failed.push(user.clone());
            }
        }

        if !same_bundle {
            let folder = format!("{part}/");
            record.version.retain(|user, recorded| {
                if !user.starts_with(&folder) || bundled_files.contains_key(user) {
                    return true;
                }
                let target = join_rel(&self.root, user);
                if sha256_hex_file(&target).as_ref() != Some(recorded) {
                    return false;
                }
                if fs::remove_file(&target).is_err() {
                    report.failed.push(user.clone());
                    return true;
                }
                report.removed.push(user.clone());
                false
            });
        }

        if report.failed.is_empty() {
            record.listings.insert(part.to_owned(), listing_digest);
        }
        if changed {
            let _ = fs::create_dir_all(&self.root);
            let _ = write_seed_record(&record_file, &record);
        }
        report
    }

    /// Moves earlier `HikariSub/HikariSub` config and data folders into this user folder once.
    pub fn move_in(&self, old_folders: &OldAppFolders, portable: bool) -> MoveReport {
        let mut report = MoveReport::default();
        let record_path = self.root.join(MOVE_RECORD);
        if record_path.exists() {
            return report;
        }
        let finish = |report: MoveReport| {
            if !report.from.is_empty()
                || report.earlier_settings.is_some()
                || report.normal_profile.is_some()
            {
                let _ = fs::create_dir_all(&self.root);
            }
            if self.root.is_dir() {
                let _ = File::create(&record_path);
            }
            report
        };

        if self.settings_file().exists()
            || self.root.join("hikari.ini").exists()
            || self.root.join("hikari.ini.old").exists()
        {
            return finish(report);
        }
        if portable {
            if let Some(cfg) = &old_folders.config
                && cfg.join("hikari.ini").exists()
            {
                report.earlier_settings = Some(cfg.clone());
            }
            if let Some(profile) = &old_folders.normal_profile
                && profile.join("settings.toml").exists()
            {
                report.normal_profile = Some(profile.clone());
            }
            return finish(report);
        }

        let mut old = old_folders.clone();
        if let Some(data) = &old.data
            && data.starts_with(&self.root)
            && data != &self.root
            && data.is_dir()
        {
            let renamed = self.root.join(LEFT_BEHIND);
            if !renamed.exists() && fs::rename(data, &renamed).is_ok() {
                old.data = Some(renamed);
            }
        }

        let mut stay = Vec::new();
        let mut pairs: Vec<(bool, Option<&PathBuf>, Option<&PathBuf>)> = vec![
            (true, old.config.as_ref(), old_folders.config.as_ref()),
            (false, old.data.as_ref(), old_folders.data.as_ref()),
        ];

        for (is_config, folder_opt, orig_opt) in pairs.drain(..) {
            let Some(folder) = folder_opt else {
                continue;
            };
            if !folder.is_dir() {
                continue;
            }
            let moves = if is_config {
                config_moves(folder, &self.root, &self.cache)
            } else {
                data_moves(folder, &self.root, &self.cache, &mut stay)
            };
            if !moves.is_empty() {
                report
                    .from
                    .push(orig_opt.cloned().unwrap_or_else(|| folder.clone()));
            }
            for (source, target) in moves {
                move_entry(
                    &source,
                    &target,
                    &mut report.left_over,
                    &stay,
                    &mut report.kept_back,
                );
            }
            remove_empty_dirs(folder);
            if let Some(parent) = folder.parent()
                && parent != self.root
            {
                let _ = fs::remove_dir(parent);
            }
        }
        finish(report)
    }
}

/// Summary returned by [`UserFolder::seed_automation`] and [`UserFolder::seed_dictionaries`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedReport {
    pub copied: Vec<String>,
    pub updated: Vec<String>,
    pub kept: Vec<String>,
    pub removed: Vec<String>,
    pub failed: Vec<String>,
}

impl SeedReport {
    pub fn and(mut self, other: SeedReport) -> Self {
        self.copied.extend(other.copied);
        self.updated.extend(other.updated);
        self.kept.extend(other.kept);
        self.removed.extend(other.removed);
        self.failed.extend(other.failed);
        self
    }
}

/// Pre-user-folder `HikariSub/HikariSub` config and data folders moved by [`UserFolder::move_in`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OldAppFolders {
    pub config: Option<PathBuf>,
    pub data: Option<PathBuf>,
    /// The installed copies' user folder, which portable copies of beta.7 used too.
    pub normal_profile: Option<PathBuf>,
}

impl OldAppFolders {
    pub fn of(env: &UserFolderEnv) -> Self {
        let home = non_empty(&env.home).unwrap_or("");
        let normal_profile = Some(
            UserFolder::locate(&UserFolderEnv {
                user_dir_override: None,
                portable: false,
                ..env.clone()
            })
            .root,
        );
        if env.windows {
            let config = non_empty(&env.local_app_data)
                .map(|lad| join_clean(lad, "HikariSub/HikariSub", true));
            let data =
                non_empty(&env.app_data).map(|ad| join_clean(ad, "HikariSub/HikariSub", true));
            Self {
                config,
                data,
                normal_profile,
            }
        } else {
            let config = xdg_dir(&env.xdg_config_home, home, ".config")
                .join("HikariSub")
                .join("HikariSub");
            let data = xdg_dir(&env.xdg_data_home, home, ".local/share")
                .join("HikariSub")
                .join("HikariSub");
            Self {
                config: Some(config),
                data: Some(data),
                normal_profile,
            }
        }
    }
}

/// Summary returned by [`UserFolder::move_in`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveReport {
    pub from: Vec<PathBuf>,
    pub left_over: Vec<PathBuf>,
    pub kept_back: Vec<PathBuf>,
    pub earlier_settings: Option<PathBuf>,
    pub normal_profile: Option<PathBuf>,
}

struct BundledFile {
    digest: String,
    source: PathBuf,
}

fn bundled_files_of(program_folder: &Path, part: &str) -> BTreeMap<String, BundledFile> {
    let listing = read_bounded_bytes(&program_folder.join(MANIFEST_NAME), MAX_SEED_RECORD_BYTES);
    let listing = String::from_utf8(listing.unwrap_or_default()).unwrap_or_default();
    listing
        .lines()
        .filter_map(|line| {
            let (digest, bundled_path) = line.trim().split_once(' ')?;
            let user = UserFolder::seeded_path(bundled_path)?;
            let in_part = user.split('/').next() == Some(part);
            (in_part && !digest.is_empty()).then(|| {
                let digest = digest.to_ascii_lowercase();
                let source = join_rel(program_folder, bundled_path);
                (user, BundledFile { digest, source })
            })
        })
        .collect()
}

fn listing_digest(files: &BTreeMap<String, BundledFile>) -> String {
    let lines: String = files
        .iter()
        .map(|(user, file)| format!("{} {user}\n", file.digest))
        .collect();
    sha256_hex_bytes(lines.as_bytes())
}

#[derive(Default)]
struct SeedRecord {
    listings: BTreeMap<String, String>,
    version: BTreeMap<String, String>,
}

const MAX_SEED_RECORD_BYTES: u64 = 1024 * 1024;
const MAX_MOVE_DEPTH: usize = 64;

fn is_safe_relative_path(rel: &str) -> bool {
    if rel.is_empty() || rel.contains('\\') || rel.contains('\0') {
        return false;
    }
    let bytes = rel.as_bytes();
    if bytes[0] == b'/' || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return false;
    }
    if rel
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return false;
    }
    let mut has_normal = false;
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            _ => return false,
        }
    }
    has_normal
}

fn read_bounded_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

fn read_seed_record(path: &Path) -> SeedRecord {
    let mut record = SeedRecord::default();
    let Some(bytes) = read_bounded_bytes(path, MAX_SEED_RECORD_BYTES) else {
        return record;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return record;
    };
    for raw in text.lines() {
        let line = raw.trim();
        let Some((digest, rel)) = line.split_once(' ') else {
            continue;
        };
        if let Some(part) = rel.strip_prefix('*') {
            if !part.is_empty() {
                record.listings.insert(part.to_owned(), digest.to_owned());
            }
        } else if is_safe_relative_path(rel) {
            record.version.insert(rel.to_owned(), digest.to_owned());
        }
    }
    record
}

fn write_seed_record(path: &Path, record: &SeedRecord) -> bool {
    let mut out = String::new();
    for (part, digest) in &record.listings {
        out.push_str(&format!("{digest} *{part}\n"));
    }
    for (rel, digest) in &record.version {
        out.push_str(digest);
        out.push(' ');
        out.push_str(rel);
        out.push('\n');
    }
    write_file_atomically(path, out.as_bytes(), None).is_ok()
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for seg in rel.split('/') {
        if !seg.is_empty() {
            out.push(seg);
        }
    }
    out
}

fn sha256_hex_bytes(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn sha256_hex_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let read = file.read(&mut buf).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Some(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn copy_unsynced(source: &Path, target: &Path) -> bool {
    let (Ok(mut input), Ok(mut output)) = (File::open(source), File::create(target)) else {
        return false;
    };
    let mut buf = [0u8; 65536];
    loop {
        match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if output.write_all(&buf[..n]).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    output.flush().is_ok()
}

fn copy_over(source: &Path, target: &Path) -> bool {
    if let Some(parent) = target.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let mut part = target.as_os_str().to_os_string();
    part.push(".hikari-part");
    let part_path = PathBuf::from(part);
    let _ = fs::remove_file(&part_path);
    if !copy_unsynced(source, &part_path) {
        let _ = fs::remove_file(&part_path);
        return false;
    }
    if fs::rename(&part_path, target).is_ok() {
        return true;
    }
    #[cfg(windows)]
    {
        if target.exists()
            && fs::remove_file(target).is_ok()
            && fs::rename(&part_path, target).is_ok()
        {
            return true;
        }
    }
    let _ = fs::remove_file(&part_path);
    false
}

fn sorted_entry_names(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn config_moves(folder: &Path, root: &Path, cache: &Path) -> Vec<(PathBuf, PathBuf)> {
    sorted_entry_names(folder)
        .into_iter()
        .map(|name| {
            let target = if name == "Dictionary" {
                root.join("dictionaries")
            } else if name == "Catalog" {
                root.join("catalogs")
            } else if name.starts_with("FontCatalogs") && name.ends_with(".txt") {
                root.join("catalogs").join(&name)
            } else if name == "layouts.json" {
                root.join("presets").join(&name)
            } else if name == "AudioCache" || name == "Indices" {
                cache.join(&name)
            } else {
                root.join(&name)
            };
            (folder.join(&name), target)
        })
        .collect()
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.file_type().is_dir() && !meta.file_type().is_symlink())
}

fn data_moves(
    folder: &Path,
    root: &Path,
    cache: &Path,
    stay: &mut Vec<PathBuf>,
) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    for name in sorted_entry_names(folder) {
        let path = folder.join(&name);
        if name == "Recovery" {
            out.push((path, root.join("recovery")));
        } else if name.starts_with("HandedOn-") {
            out.push((path, cache.join(&name)));
        } else if name == "Automation" && is_real_dir(&path) {
            for sub in sorted_entry_names(&path) {
                let scripts = path.join(&sub);
                if sub != "automation" || !is_real_dir(&scripts) {
                    out.push((scripts, root.join(&sub)));
                    continue;
                }
                let mut parts = sorted_entry_names(&scripts);
                let rank = |part: &str| match part {
                    "autoload" => 0,
                    "Autoload" => 1,
                    "Include" => 2,
                    "include" => 3,
                    _ => 4,
                };
                parts.sort_by_key(|p| rank(p));
                for part in parts {
                    let lower = match part.as_str() {
                        "Autoload" => "autoload",
                        "Include" => "include",
                        other => other,
                    };
                    let part_path = scripts.join(&part);
                    if lower == "include" {
                        stay.push(part_path.join("l0").join("DependencyControl.moon"));
                        stay.push(part_path.join("l0").join("DependencyControl"));
                    } else if lower == "autoload" {
                        stay.push(part_path.join("l0.DependencyControl.Toolbox.moon"));
                    }
                    out.push((part_path, root.join("automation").join(lower)));
                }
            }
        } else {
            out.push((path, root.join(&name)));
        }
    }
    out
}

fn move_entry(
    source: &Path,
    target: &Path,
    left_over: &mut Vec<PathBuf>,
    stay: &[PathBuf],
    kept_back: &mut Vec<PathBuf>,
) {
    move_entry_depth(source, target, left_over, stay, kept_back, 0);
}

fn move_entry_depth(
    source: &Path,
    target: &Path,
    left_over: &mut Vec<PathBuf>,
    stay: &[PathBuf],
    kept_back: &mut Vec<PathBuf>,
    depth: usize,
) {
    if depth >= MAX_MOVE_DEPTH {
        left_over.push(source.to_path_buf());
        return;
    }
    if stay.iter().any(|s| s == source) {
        kept_back.push(source.to_path_buf());
        return;
    }
    let holds_stay = stay.iter().any(|s| s.starts_with(source) && s != source);
    let Ok(from_meta) = fs::symlink_metadata(source) else {
        return;
    };
    if from_meta.file_type().is_symlink() {
        left_over.push(source.to_path_buf());
        return;
    }
    let to_meta = fs::symlink_metadata(target).ok();

    if let Some(to_m) = to_meta {
        if !from_meta.file_type().is_dir()
            || !to_m.file_type().is_dir()
            || to_m.file_type().is_symlink()
        {
            left_over.push(source.to_path_buf());
            return;
        }
    } else {
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if !holds_stay && fs::rename(source, target).is_ok() {
            return;
        }
        if !from_meta.file_type().is_dir() {
            if fs::copy(source, target).is_err() {
                let _ = fs::remove_file(target);
            } else if fs::remove_file(source).is_ok() {
                return;
            }
            left_over.push(source.to_path_buf());
            return;
        }
        let _ = fs::create_dir_all(target);
    }

    for name in sorted_entry_names(source) {
        move_entry_depth(
            &source.join(&name),
            &target.join(&name),
            left_over,
            stay,
            kept_back,
            depth + 1,
        );
    }
    let _ = fs::remove_dir(source);
}

fn remove_empty_dirs(folder: &Path) {
    remove_empty_dirs_depth(folder, 0);
}

fn remove_empty_dirs_depth(folder: &Path, depth: usize) {
    if depth >= MAX_MOVE_DEPTH {
        return;
    }
    let Ok(rd) = fs::read_dir(folder) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&p)
            && meta.file_type().is_dir()
            && !meta.file_type().is_symlink()
        {
            remove_empty_dirs_depth(&p, depth + 1);
        }
    }
    let _ = fs::remove_dir(folder);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unpacked_copy_without_a_package_marker_keeps_its_own_user_folder() {
        let program = std::env::temp_dir().join(format!("hikari-portable-{}", std::process::id()));
        fs::create_dir_all(&program).unwrap();
        assert!(!is_portable_copy(&program, PackageKind::Portable));
        fs::create_dir_all(program.join("Automation/automation")).unwrap();
        assert!(is_portable_copy(&program, PackageKind::Portable));
        assert!(!is_portable_copy(&program, PackageKind::Deb));
        fs::remove_dir_all(&program).unwrap();
    }
}
