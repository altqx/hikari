use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use hikari_plugin_protocol::manifest::{Confinement, Manifest, TrustTier};
use hikari_plugin_protocol::registry::{InstalledPlugin, Registry, Source};
use hikari_plugin_runtime::installer::{
    InstallRefusal, InstallRefusalKind, InstallReview, Installer, PluginFolders,
};
use hikari_plugin_runtime::package::PackageFile;
use hikari_theme::PluginIconTheme;

const MAX_THEME_ICON_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramReachSummary {
    pub id: String,
    pub title: String,
    pub confinement: Confinement,
    pub network: bool,
    pub api: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallQuestionSummary {
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub data_only: bool,
    pub unverified: bool,
    pub key_changed: bool,
    pub needs_retrust: bool,
    pub shows_own_panels: bool,
    pub full_trust: bool,
    pub programs: Vec<ProgramReachSummary>,
    pub permission_keys: Vec<String>,
    pub added_items: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDetailsSummary {
    pub plugin_id: String,
    pub asks_for: Vec<String>,
    pub adds: Vec<String>,
    pub keeps_data_dir: PathBuf,
    pub remembered_folders: Vec<(String, PathBuf, bool)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedThemeEntry {
    pub id: String,
    pub plugin_id: String,
    pub title: String,
    pub path: PathBuf,
}

/// Manages plugin installation, updates, dev reloads, folder grants, and batched theme/icon syncing.
pub struct PluginManagerController {
    installer: Option<Installer>,
    last_error: Option<String>,
    themes: Vec<ManagedThemeEntry>,
    theme_sync_count: usize,
    last_theme_fingerprint: Vec<(String, String, PathBuf)>,
    dev_mtimes: BTreeMap<String, u128>,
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
            dev_mtimes: BTreeMap::new(),
        }
    }

    pub fn into_installer(self) -> Option<Installer> {
        self.installer
    }

    pub fn installer(&self) -> Option<&Installer> {
        self.installer.as_ref()
    }

    pub fn installer_mut(&mut self) -> Option<&mut Installer> {
        self.installer.as_mut()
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

    pub fn refusal_reason(refusal: &InstallRefusal) -> String {
        if !refusal.detail.is_empty() {
            return refusal.detail.clone();
        }
        if let Some(ref pkg) = refusal.package {
            return format!("{pkg:?}");
        }
        if let Some(ref sig) = refusal.signature {
            return format!("{sig:?}");
        }
        format!("{:?}", refusal.kind)
    }

    pub fn review_package(
        &mut self,
        package_bytes: &[u8],
        files: Vec<PackageFile>,
        signature: Option<&str>,
    ) -> Result<InstallReview, InstallRefusal> {
        let Some(inst) = self.installer.as_ref() else {
            return Err(InstallRefusal {
                kind: InstallRefusalKind::Registry,
                package: None,
                signature: None,
                needed_hikari: None,
                detail: "cannot install without a user folder".to_owned(),
            });
        };
        let res = inst.review(package_bytes, files, signature);
        if let Err(ref e) = res {
            self.last_error = Some(Self::refusal_reason(e));
        }
        res
    }

    pub fn review_update_from_file(
        &mut self,
        expected_plugin_id: &str,
        package_bytes: &[u8],
        files: Vec<PackageFile>,
        signature: Option<&str>,
    ) -> Result<InstallReview, String> {
        let review = self
            .review_package(package_bytes, files, signature)
            .map_err(|e| Self::refusal_reason(&e))?;
        if review.package.manifest.id != expected_plugin_id {
            let msg = format!(
                "package is for {} instead of {expected_plugin_id}",
                review.package.manifest.id
            );
            self.last_error = Some(msg.clone());
            return Err(msg);
        }
        Ok(review)
    }

    pub fn install_reviewed(
        &mut self,
        review: &InstallReview,
        retrusted: bool,
    ) -> Result<(), String> {
        let Some(inst) = self.installer.as_ref() else {
            let msg = "cannot install without a user folder".to_owned();
            self.last_error = Some(msg.clone());
            return Err(msg);
        };
        let res = inst.install(review, retrusted);
        if let Err(ref e) = res {
            self.last_error = Some(e.clone());
        }
        res
    }

    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) -> Result<(), String> {
        let Some(inst) = self.installer.as_ref() else {
            return Err("cannot toggle without a user folder".to_owned());
        };
        inst.set_enabled(plugin_id, enabled)
    }

    pub fn uninstall(&mut self, plugin_id: &str, remove_data: bool) -> Result<(), String> {
        let Some(inst) = self.installer.as_ref() else {
            return Err("cannot uninstall without a user folder".to_owned());
        };
        inst.uninstall(plugin_id, remove_data)
    }

    pub fn forget_folder(&mut self, plugin_id: &str, handle: &str) -> Result<(), String> {
        let Some(inst) = self.installer.as_ref() else {
            return Err("no user folder".to_owned());
        };
        inst.set_grant(plugin_id, handle, None)
    }

    pub fn load_dev(&mut self, folder: &Path) -> Result<InstallReview, String> {
        let Some(inst) = self.installer.as_ref() else {
            return Err("cannot load dev plugin without a user folder".to_owned());
        };
        let review = inst
            .review_dev(folder)
            .map_err(|e| Self::refusal_reason(&e))?;
        inst.install_dev(&review, folder)?;
        let stamp = folder_mtime_stamp(folder);
        self.dev_mtimes
            .insert(review.package.manifest.id.clone(), stamp);
        Ok(review)
    }

    pub fn poll_dev_reloads(&mut self) -> Vec<String> {
        let Some(inst) = self.installer.as_ref() else {
            return Vec::new();
        };
        let Ok(reg) = inst.registry() else {
            return Vec::new();
        };
        let mut reloaded = Vec::new();
        for (id, entry) in &reg {
            if entry.source != Source::Dev {
                continue;
            }
            let folder = inst.code_folder(id);
            let stamp = folder_mtime_stamp(&folder);
            let prev = self.dev_mtimes.get(id).copied().unwrap_or(0);
            if stamp != prev
                && let Ok(review) = inst.review_dev(&folder)
                && inst.install_dev(&review, &folder).is_ok()
            {
                self.dev_mtimes.insert(id.clone(), stamp);
                reloaded.push(id.clone());
            }
        }
        reloaded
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

    pub fn summarize_install_question(review: &InstallReview) -> InstallQuestionSummary {
        let m = &review.package.manifest;
        let shows_own_panels = m
            .panels
            .iter()
            .any(|p| !p.qml.is_empty() || !p.entry.is_empty());
        let programs = m
            .programs
            .iter()
            .map(|p| ProgramReachSummary {
                id: p.id.clone(),
                title: p.title.clone(),
                confinement: p.confinement,
                network: p.network,
                api: p.api,
            })
            .collect();
        let key_changed =
            review.pinned.is_some() && review.signer.is_some() && review.signer != review.pinned;
        InstallQuestionSummary {
            plugin_id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            data_only: m.data_only(),
            unverified: review.signer.is_none(),
            key_changed,
            needs_retrust: review.needs_retrust,
            shows_own_panels,
            full_trust: m.tier == TrustTier::Unrestricted,
            programs,
            permission_keys: collect_permission_keys(m),
            added_items: collect_added_items(m),
        }
    }

    pub fn summarize_details(
        manifest: &Manifest,
        installed: &InstalledPlugin,
        data_dir: PathBuf,
    ) -> PluginDetailsSummary {
        let remembered_folders = installed
            .grants
            .iter()
            .map(|(h, g)| (h.clone(), PathBuf::from(&g.path), g.writable))
            .collect();
        PluginDetailsSummary {
            plugin_id: manifest.id.clone(),
            asks_for: collect_permission_keys(manifest),
            adds: collect_added_items(manifest),
            keeps_data_dir: data_dir,
            remembered_folders,
        }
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

fn collect_permission_keys(m: &Manifest) -> Vec<String> {
    let mut out = Vec::new();
    if m.permissions.all_documents.is_some() {
        out.push("documents.all".to_owned());
    }
    if m.permissions.vcs_read.is_some() {
        out.push("vcs.read".to_owned());
    }
    if m.permissions.background.is_some() {
        out.push("background".to_owned());
    }
    if m.permissions.programs.is_some() {
        out.push("programs".to_owned());
    }
    if m.permissions.presence.is_some() {
        out.push("presence".to_owned());
    }
    for host in &m.permissions.network_hosts {
        out.push(format!("network:{host}"));
    }
    for file in &m.permissions.files {
        out.push(format!("files:{}", file.id));
    }
    out
}

fn collect_added_items(m: &Manifest) -> Vec<String> {
    let mut out = Vec::new();
    for c in &m.commands {
        out.push(format!("command:{}", c.id));
    }
    for p in &m.panels {
        out.push(format!("panel:{}", p.id));
    }
    for t in &m.themes {
        out.push(format!("theme:{}", t.id));
    }
    for it in &m.icon_themes {
        out.push(format!("icon_theme:{}", it.id));
    }
    for d in &m.dictionaries {
        out.push(format!("dictionary:{}", d.language));
    }
    for g in &m.graphs {
        out.push(format!("graph:{}", g.path));
    }
    for l in &m.layouts {
        out.push(format!("layout:{}", l.path));
    }
    for n in &m.nodes {
        out.push(format!("node:{}", n.id));
    }
    out
}

const MAX_FOLDER_SCAN_DEPTH: usize = 16;

fn folder_mtime_stamp(dir: &Path) -> u128 {
    folder_mtime_stamp_bounded(dir, 0)
}

fn folder_mtime_stamp_bounded(dir: &Path, depth: usize) -> u128 {
    if depth >= MAX_FOLDER_SCAN_DEPTH {
        return 0;
    }
    let mut max_ns = 0u128;
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&path)
            && let Ok(mod_time) = meta.modified()
            && let Ok(dur) = mod_time.duration_since(std::time::UNIX_EPOCH)
        {
            max_ns = max_ns.max(dur.as_nanos());
        }
        if ft.is_dir() {
            max_ns = max_ns.max(folder_mtime_stamp_bounded(&path, depth + 1));
        }
    }
    max_ns
}
