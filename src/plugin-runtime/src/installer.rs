use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hikari_plugin_protocol::manifest::{
    Manifest, MinHikariVersion, compare_versions, parse_manifest, setting_refusal,
};
use hikari_plugin_protocol::registry::{
    DEV_PREFIX, FolderGrantRecord, InstalledPlugin, Registry, Source, dev_key, load_registry,
    save_registry,
};
use hikari_plugin_protocol::text::{Catalog, catalog_in_dir, localize_in};
use serde_json::{Map, Value};

use crate::marketplace::{ListedVersion, Listing, listed_manifest_problem};
use crate::package::{
    ContentFileChecks, MANIFEST_NAME, Package, PackageFile, PackageProblem, open_package,
    read_plugin_folder, this_platform,
};
use crate::program_clean_up::NeededDownloads;
use crate::program_downloads::{PluginProgramDownloads, mark_executable};
use crate::secrets::SecretOwner;
use hikari_minisign::{PublicKey, Refusal, parse_public_key, verify};

#[derive(Clone, Debug)]
pub struct PluginFolders {
    pub plugins: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    /// HikariSub's compiled copies of plugin code; no plugin or program may write there.
    pub compiled: PathBuf,
    pub registry: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Install,
    Update,
    Reinstall,
    Downgrade,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallRefusalKind {
    Package,
    Signature,
    SignedWithoutKey,
    Registry,
    Listing,
    NeedsNewerHikari,
    OldCode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallRefusal {
    pub kind: InstallRefusalKind,
    pub package: Option<Box<PackageProblem>>,
    pub signature: Option<Refusal>,
    pub needed_hikari: Option<MinHikariVersion>,
    pub detail: String,
}

impl InstallRefusal {
    fn from_package(problem: PackageProblem) -> Self {
        Self {
            kind: InstallRefusalKind::Package,
            package: Some(Box::new(problem)),
            signature: None,
            needed_hikari: None,
            detail: String::new(),
        }
    }

    fn from_signature(refusal: Refusal) -> Self {
        Self {
            kind: InstallRefusalKind::Signature,
            package: None,
            signature: Some(refusal),
            needed_hikari: None,
            detail: String::new(),
        }
    }

    fn signed_without_key() -> Self {
        Self {
            kind: InstallRefusalKind::SignedWithoutKey,
            package: None,
            signature: None,
            needed_hikari: None,
            detail: String::new(),
        }
    }

    fn registry(detail: String) -> Self {
        Self {
            kind: InstallRefusalKind::Registry,
            package: None,
            signature: None,
            needed_hikari: None,
            detail,
        }
    }

    fn listing(detail: String) -> Self {
        Self {
            kind: InstallRefusalKind::Listing,
            package: None,
            signature: None,
            needed_hikari: None,
            detail,
        }
    }

    fn old_code() -> Self {
        Self {
            kind: InstallRefusalKind::OldCode,
            package: None,
            signature: None,
            needed_hikari: None,
            detail: String::new(),
        }
    }

    fn needs_newer_hikari(min_ver: MinHikariVersion) -> Self {
        Self {
            kind: InstallRefusalKind::NeedsNewerHikari,
            package: None,
            signature: None,
            needed_hikari: Some(min_ver),
            detail: format!("Needs HikariSub {min_ver}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct InstallReview {
    pub package: Package,
    pub change: Change,
    pub installed_version: String,
    pub signer: Option<PublicKey>,
    pub pinned: Option<PublicKey>,
    pub needs_retrust: bool,
    pub source: Source,
}

/// Whether the installed manifest still carries the key the plugin was installed with, if it had one.
pub fn keeps_its_key(pinned: Option<&str>, manifest: &Manifest) -> bool {
    let own = manifest.public_key.as_ref().map(crate::protocol_public_key);
    pinned.is_none_or(|pinned| own.is_some() && parse_public_key(pinned) == own)
}

fn needs_retrust(signer: Option<PublicKey>, pinned: Option<PublicKey>) -> bool {
    pinned.is_some() && signer != pinned
}

fn change_from(installed: Option<&InstalledPlugin>, version: &str) -> Change {
    let Some(existing) = installed else {
        return Change::Install;
    };
    match compare_versions(version, &existing.version) {
        Ordering::Greater => Change::Update,
        Ordering::Equal => Change::Reinstall,
        Ordering::Less => Change::Downgrade,
    }
}

static REGISTRY_CHANGES: Mutex<()> = Mutex::new(());

/// Keeps other changes to `plugins.json` out from reading it until the new text is saved.
fn changing_registry() -> MutexGuard<'static, ()> {
    REGISTRY_CHANGES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn write_files(root: &Path, files: &[PackageFile]) -> Result<(), String> {
    for file in files {
        let target = root.join(&file.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::write(&target, &file.data)
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
    }
    Ok(())
}

fn mark_programs_executable(root: &Path, manifest: &Manifest) -> Result<(), String> {
    manifest
        .programs
        .iter()
        .filter_map(|program| program.platforms.get(this_platform()))
        .filter(|run| run.download.is_none())
        .try_for_each(|run| mark_executable(&root.join(&run.path)))
}

fn remove_path_all(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn swap_in(incoming: &Path, target: &Path, old: &Path, keep: Option<&Path>) -> Result<(), String> {
    let _ = remove_path_all(old);
    let replacing = target.exists();
    if replacing {
        fs::rename(target, old)
            .map_err(|e| format!("cannot move aside {}: {e}", target.display()))?;
    }
    if let Err(e) = fs::rename(incoming, target) {
        if replacing {
            let _ = fs::rename(old, target);
        }
        return Err(format!("cannot move into place {}: {e}", target.display()));
    }
    if replacing && let Some(keep_path) = keep {
        if let Some(parent) = keep_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = remove_path_all(keep_path);
        let _ = fs::rename(old, keep_path);
    }
    let _ = remove_path_all(old);
    Ok(())
}

fn key_in(registry: &Registry, id: &str) -> String {
    let dev = dev_key(id);
    if registry.contains_key(&dev) {
        dev
    } else {
        id.to_owned()
    }
}

fn manifest_text(package: &Package) -> String {
    package
        .find_file(MANIFEST_NAME)
        .and_then(|b| std::str::from_utf8(b).ok())
        .unwrap_or_default()
        .to_owned()
}

fn keep_choices(entry: &mut InstalledPlugin, old: &InstalledPlugin, manifest: &Manifest) {
    for setting in &manifest.settings {
        if setting.secret() {
            continue;
        }
        if let Some(value) = old.settings.get(&setting.id)
            && setting_refusal(setting, value).is_none()
        {
            entry.settings.insert(setting.id.clone(), value.clone());
        }
    }
    for req in &manifest.permissions.files {
        if let Some(grant) = old.grants.get(&req.id) {
            entry.grants.insert(
                req.id.clone(),
                FolderGrantRecord {
                    path: grant.path.clone(),
                    writable: grant.writable && req.writable,
                },
            );
        }
    }
}

fn pinned_key_of(plugin: &InstalledPlugin) -> Option<PublicKey> {
    plugin.key.as_deref().and_then(parse_public_key)
}

pub struct Installer {
    folders: PluginFolders,
    api_version: i64,
    app_version: String,
    content_checks: ContentFileChecks,
    locale: String,
}

impl Installer {
    pub fn new(folders: PluginFolders, api_version: i64) -> Self {
        Self {
            folders,
            api_version,
            app_version: String::new(),
            content_checks: ContentFileChecks::default(),
            locale: String::new(),
        }
    }

    pub fn set_app_version(&mut self, version: impl Into<String>) {
        self.app_version = version.into();
    }

    pub fn app_version(&self) -> &str {
        &self.app_version
    }

    pub fn check_content_with(&mut self, checks: ContentFileChecks) {
        self.content_checks = checks;
    }

    pub fn set_locale(&mut self, locale: impl Into<String>) {
        self.locale = locale.into();
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn folders(&self) -> &PluginFolders {
        &self.folders
    }

    pub fn registry(&self) -> Result<Registry, String> {
        let stored = load_registry(&self.folders.registry)?;
        let mut running = BTreeMap::new();
        for (key, plugin) in &stored {
            if plugin.source == Source::Dev {
                if let Some(id) = key.strip_prefix(DEV_PREFIX) {
                    running.insert(id.to_owned(), plugin.clone());
                }
            } else if !stored.contains_key(&dev_key(key)) {
                running.insert(key.clone(), plugin.clone());
            }
        }
        Ok(running)
    }

    pub fn overridden(&self) -> Result<Registry, String> {
        let stored = load_registry(&self.folders.registry)?;
        let mut out = BTreeMap::new();
        for (key, plugin) in &stored {
            if plugin.source != Source::Dev && stored.contains_key(&dev_key(key)) {
                out.insert(key.clone(), plugin.clone());
            }
        }
        Ok(out)
    }

    fn key_of(&self, id: &str) -> String {
        if let Ok(stored) = load_registry(&self.folders.registry) {
            return key_in(&stored, id);
        }
        id.to_owned()
    }

    pub fn code_folder(&self, id: &str) -> PathBuf {
        if let Ok(stored) = load_registry(&self.folders.registry)
            && let Some(dev) = stored.get(&dev_key(id))
        {
            return PathBuf::from(&dev.path);
        }
        self.folders.plugins.join(id)
    }

    pub fn data_folder(&self, id: &str) -> PathBuf {
        self.folders.data.join(self.key_of(id))
    }

    pub fn has_data(&self, id: &str) -> bool {
        fs::read_dir(self.data_folder(id)).is_ok_and(|mut entries| entries.next().is_some())
    }

    pub fn cache_folder(&self, id: &str) -> PathBuf {
        self.folders.cache.join(self.key_of(id))
    }

    pub fn compiled_folder(&self, id: &str) -> PathBuf {
        self.folders.compiled.join(self.key_of(id))
    }

    fn clear_caches(&self, key: &str) {
        for folder in [&self.folders.cache, &self.folders.compiled] {
            let _ = remove_path_all(&folder.join(key));
        }
    }

    pub fn secret_owner(&self, id: &str) -> SecretOwner {
        SecretOwner::new(id, self.key_of(id).starts_with(DEV_PREFIX))
    }

    pub fn previous_folder(&self, id: &str) -> PathBuf {
        self.folders.plugins.join(".previous").join(id)
    }

    /// The HikariSub version `manifest` asks for when this one is older.
    pub fn needs_newer_hikari(&self, manifest: &Manifest) -> Option<MinHikariVersion> {
        manifest
            .min_hikari
            .filter(|min| !self.app_version.is_empty() && !min.satisfied_by(&self.app_version))
    }

    fn refuse_unfit(&self, manifest: &Manifest) -> Result<(), InstallRefusal> {
        if let Some(needed) = self.needs_newer_hikari(manifest) {
            return Err(InstallRefusal::needs_newer_hikari(needed));
        }
        if manifest.has_only_old_code() {
            return Err(InstallRefusal::old_code());
        }
        Ok(())
    }

    fn open_review(&self, files: Vec<PackageFile>) -> Result<InstallReview, InstallRefusal> {
        let package = open_package(files, self.api_version, &self.content_checks)
            .map_err(InstallRefusal::from_package)?;
        self.refuse_unfit(&package.manifest)?;
        let registry = load_registry(&self.folders.registry).map_err(InstallRefusal::registry)?;
        let installed = registry.get(&package.manifest.id);
        let installed_version = installed.map(|i| i.version.clone()).unwrap_or_default();
        let pinned = installed.and_then(pinned_key_of);
        let change = change_from(installed, &package.manifest.version);
        Ok(InstallReview {
            package,
            change,
            installed_version,
            signer: None,
            pinned,
            needs_retrust: false,
            source: Source::File,
        })
    }

    pub fn review(
        &self,
        package_bytes: &[u8],
        files: Vec<PackageFile>,
        signature: Option<&str>,
    ) -> Result<InstallReview, InstallRefusal> {
        let mut review = self.open_review(files)?;
        if let Some(sig) = signature {
            let manifest_key = review
                .package
                .manifest
                .public_key
                .as_ref()
                .map(crate::protocol_public_key);
            let mut refusal: Option<Refusal> = None;
            for candidate in [review.pinned, manifest_key].into_iter().flatten() {
                match verify(package_bytes, sig, &[candidate]) {
                    Ok(verified) => {
                        review.signer = Some(verified.key);
                        break;
                    }
                    Err(err) => {
                        refusal = Some(err);
                        if err != Refusal::UntrustedKey {
                            break;
                        }
                    }
                }
            }
            if review.signer.is_none() {
                return match refusal {
                    Some(r) => Err(InstallRefusal::from_signature(r)),
                    None => Err(InstallRefusal::signed_without_key()),
                };
            }
        }
        review.needs_retrust = needs_retrust(review.signer, review.pinned);
        Ok(review)
    }

    pub fn review_listed(
        &self,
        files: Vec<PackageFile>,
        listing: &Listing,
        listed: &ListedVersion,
        allow_downgrade: bool,
    ) -> Result<InstallReview, InstallRefusal> {
        let mut review = self.open_review(files)?;
        if let Some(problem) =
            listed_manifest_problem(listing, listed, &review.package.manifest, review.pinned)
        {
            return Err(InstallRefusal::listing(problem));
        }
        if review.change == Change::Downgrade && !allow_downgrade {
            return Err(InstallRefusal::listing(format!(
                "version {} is older than the installed {}",
                listed.version, review.installed_version
            )));
        }
        review.signer = Some(listing.public_key);
        review.source = Source::Marketplace;
        Ok(review)
    }

    pub fn review_dev(&self, folder: &Path) -> Result<InstallReview, InstallRefusal> {
        let files = read_plugin_folder(folder).map_err(InstallRefusal::from_package)?;
        let package = open_package(files, self.api_version, &self.content_checks)
            .map_err(InstallRefusal::from_package)?;
        self.refuse_unfit(&package.manifest)?;
        let stored = load_registry(&self.folders.registry).map_err(InstallRefusal::registry)?;
        let mut change = Change::Install;
        let mut installed_version = String::new();
        if let Some(loaded) = stored.get(&dev_key(&package.manifest.id)) {
            change = Change::Reinstall;
            installed_version = loaded.version.clone();
        }
        Ok(InstallReview {
            package,
            change,
            installed_version,
            signer: None,
            pinned: None,
            needs_retrust: false,
            source: Source::Dev,
        })
    }

    pub fn install_dev(&self, review: &InstallReview, folder: &Path) -> Result<(), String> {
        if review.source != Source::Dev {
            return Err("not a dev plugin review".to_owned());
        }
        let _changing = changing_registry();
        let mut stored = load_registry(&self.folders.registry)?;
        let manifest = &review.package.manifest;
        let key = dev_key(&manifest.id);
        let abs = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let mut entry = InstalledPlugin {
            version: manifest.version.clone(),
            enabled: true,
            key: None,
            grants: BTreeMap::new(),
            settings: Map::new(),
            source: Source::Dev,
            auto_update: false,
            path: abs.to_string_lossy().into_owned(),
            accepted: manifest_text(&review.package),
            ..Default::default()
        };
        if let Some(existing) = stored.get(&key) {
            entry.enabled = existing.enabled;
            keep_choices(&mut entry, existing, manifest);
        } else {
            self.clear_caches(&key);
        }
        let data_dir = self.folders.data.join(&key);
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("cannot create {}: {e}", data_dir.display()))?;
        stored.insert(key, entry);
        save_registry(&self.folders.registry, &stored)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))
    }

    pub fn accepted_manifest(&self, id: &str) -> Result<Manifest, String> {
        let stored = load_registry(&self.folders.registry)?;
        let dev = stored
            .get(&dev_key(id))
            .ok_or_else(|| format!("no dev plugin {id}"))?;
        parse_manifest(&dev.accepted, self.api_version)
            .map_err(|_| format!("the manifest accepted for {id} no longer reads"))
    }

    pub fn install(&self, review: &InstallReview, retrusted: bool) -> Result<(), String> {
        if review.source == Source::Dev {
            return Err("a dev plugin is loaded, not installed".to_owned());
        }
        fs::create_dir_all(&self.folders.plugins)
            .map_err(|e| format!("cannot create {}: {e}", self.folders.plugins.display()))?;
        let staging = self
            .folders
            .plugins
            .join(format!(".staging-{}", review.package.manifest.id));
        let _ = remove_path_all(&staging);
        let done = write_files(&staging, &review.package.files)
            .and_then(|()| mark_programs_executable(&staging, &review.package.manifest))
            .and_then(|()| self.put_in_place(&staging, review, retrusted));
        if done.is_err() {
            let _ = remove_path_all(&staging);
        }
        done
    }

    fn put_in_place(
        &self,
        staging: &Path,
        review: &InstallReview,
        retrusted: bool,
    ) -> Result<(), String> {
        let _changing = changing_registry();
        let mut registry = load_registry(&self.folders.registry)?;
        let manifest = &review.package.manifest;
        let existing = registry.get(&manifest.id).cloned();
        let pinned = existing.as_ref().and_then(pinned_key_of);
        if needs_retrust(review.signer, pinned) && !retrusted {
            return Err("the signing key changed; trust the new key to install".to_owned());
        }

        let other_version = existing
            .as_ref()
            .is_some_and(|e| e.version != manifest.version);
        let previous = self.previous_folder(&manifest.id);
        let target = self.folders.plugins.join(&manifest.id);
        let old_dir = self.folders.plugins.join(format!(".old-{}", manifest.id));
        swap_in(
            staging,
            &target,
            &old_dir,
            other_version.then_some(previous.as_path()),
        )?;
        if existing.is_none() {
            let _ = remove_path_all(&previous);
        }
        self.clear_caches(&manifest.id);
        let data_dir = self.folders.data.join(&manifest.id);
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("cannot create {}: {e}", data_dir.display()))?;

        let next_order = registry.values().map(|p| p.installed).max().unwrap_or(0) + 1;
        let mut entry = InstalledPlugin {
            version: manifest.version.clone(),
            enabled: true,
            key: review.signer.map(|k| k.text()),
            grants: BTreeMap::new(),
            settings: Map::new(),
            source: review.source,
            installed: next_order,
            ..Default::default()
        };
        if let Some(old) = &existing {
            entry.installed = old.installed;
            entry.enabled = old.enabled || old.revoked.is_some();
            entry.auto_update = old.auto_update;
            entry.trust_tool_marks = old.trust_tool_marks;
            entry.skip = if old.skip == manifest.version {
                String::new()
            } else {
                old.skip.clone()
            };
            entry.previous = if other_version {
                old.version.clone()
            } else {
                old.previous.clone()
            };
            entry.previous_key = if other_version {
                old.key.clone()
            } else {
                old.previous_key.clone()
            };
            entry.held = if !old.held.is_empty()
                && compare_versions(&old.held, &manifest.version) == Ordering::Greater
            {
                old.held.clone()
            } else {
                String::new()
            };
            keep_choices(&mut entry, old, manifest);
        }
        registry.insert(manifest.id.clone(), entry);
        save_registry(&self.folders.registry, &registry)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))
    }

    pub fn roll_back(&self, id: &str, skip_left: bool) -> Result<String, String> {
        let _changing = changing_registry();
        let mut registry = load_registry(&self.folders.registry)?;
        let entry = registry
            .get_mut(id)
            .ok_or_else(|| format!("not installed: {id}"))?;
        let previous = self.previous_folder(id);
        if entry.previous.is_empty() || !previous.is_dir() {
            return Err(format!("no earlier version of {id} is kept"));
        }
        let restored_key = entry.previous_key.clone().or_else(|| {
            let manifest = self.previous_manifest(id).ok()?;
            let key = entry.key.clone()?;
            keeps_its_key(Some(key.as_str()), &manifest).then_some(key)
        });
        let swapping = self.folders.plugins.join(format!(".rollback-{id}"));
        let _ = remove_path_all(&swapping);
        fs::rename(&previous, &swapping)
            .map_err(|e| format!("cannot move aside {}: {e}", previous.display()))?;
        let target = self.folders.plugins.join(id);
        let old_dir = self.folders.plugins.join(format!(".old-{id}"));
        if let Err(err) = swap_in(&swapping, &target, &old_dir, Some(&previous)) {
            let _ = fs::rename(&swapping, &previous);
            return Err(err);
        }
        self.clear_caches(id);
        let left = entry.version.clone();
        std::mem::swap(&mut entry.version, &mut entry.previous);
        entry.previous_key = std::mem::replace(&mut entry.key, restored_key);
        entry.skip = if skip_left {
            left.clone()
        } else {
            String::new()
        };
        save_registry(&self.folders.registry, &registry)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))?;
        Ok(left)
    }

    pub fn edit(&self, id: &str, change: impl FnOnce(&mut InstalledPlugin)) -> Result<(), String> {
        let _changing = changing_registry();
        let mut registry = load_registry(&self.folders.registry)?;
        let key = key_in(&registry, id);
        let entry = registry
            .get_mut(&key)
            .ok_or_else(|| format!("not installed: {id}"))?;
        change(entry);
        save_registry(&self.folders.registry, &registry)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))
    }

    /// Edits the persisted non-dev entry for `id` directly, ignoring any `.dev/` shadow.
    pub fn edit_installed_non_dev(
        &self,
        id: &str,
        change: impl FnOnce(&mut InstalledPlugin),
    ) -> Result<(), String> {
        let _changing = changing_registry();
        let mut registry = load_registry(&self.folders.registry)?;
        let entry = registry
            .get_mut(id)
            .filter(|p| p.source != Source::Dev)
            .ok_or_else(|| format!("not installed: {id}"))?;
        change(entry);
        save_registry(&self.folders.registry, &registry)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        if enabled && !self.app_version.is_empty() {
            let manifest = self.installed_manifest(id)?;
            if let Some(needed) = self.needs_newer_hikari(&manifest) {
                return Err(format!("Needs HikariSub {needed}"));
            }
        }
        self.edit(id, |plugin| plugin.enabled = enabled)
    }

    pub fn installed_manifest(&self, id: &str) -> Result<Manifest, String> {
        self.manifest_in(&self.code_folder(id), id)
    }

    pub fn previous_manifest(&self, id: &str) -> Result<Manifest, String> {
        self.manifest_in(&self.previous_folder(id), id)
    }

    /// No plugin is installed, updated or removed until `work` returns. Doesn't call `work` when
    /// `plugins.json` can't be read.
    pub fn with_needed_downloads(&self, work: impl FnOnce(NeededDownloads)) -> Result<(), String> {
        let _changing = changing_registry();
        if !self.folders.registry.is_file() {
            return Err("there is no plugins file".to_owned());
        }
        let mut needed = NeededDownloads::default();
        for (key, plugin) in &load_registry(&self.folders.registry)? {
            let (id, folder) = match key.strip_prefix(DEV_PREFIX) {
                Some(id) if plugin.source == Source::Dev => (id, PathBuf::from(&plugin.path)),
                _ => (key.as_str(), self.folders.plugins.join(key)),
            };
            let previous = self.previous_folder(id);
            let has_previous = !matches!(previous.try_exists(), Ok(false));
            for folder in [Some(folder), has_previous.then_some(previous)]
                .into_iter()
                .flatten()
            {
                match self.manifest_in(&folder, id) {
                    Ok(manifest) => needed.add(id, PluginProgramDownloads::hashes(&manifest)),
                    Err(_) => needed.add_everything(id),
                }
            }
        }
        work(needed);
        Ok(())
    }

    fn manifest_in(&self, folder: &Path, id: &str) -> Result<Manifest, String> {
        let file = folder.join(MANIFEST_NAME);
        let text = fs::read_to_string(&file)
            .map_err(|_| format!("cannot read {MANIFEST_NAME} of {id}"))?;
        let mut manifest = parse_manifest(&text, self.api_version)
            .map_err(|_| format!("the installed {MANIFEST_NAME} of {id} is broken"))?;
        if manifest.id != id {
            return Err(format!("the installed {MANIFEST_NAME} of {id} is broken"));
        }
        localize_in(&mut manifest, folder, &self.locale);
        Ok(manifest)
    }

    pub fn catalog(&self, id: &str) -> Result<Catalog, String> {
        catalog_in_dir(&self.code_folder(id), &self.locale)
    }

    pub fn set_setting(&self, id: &str, setting: &str, value: Value) -> Result<(), String> {
        let manifest = self.installed_manifest(id)?;
        let declared = manifest
            .settings
            .iter()
            .find(|s| s.id == setting)
            .ok_or_else(|| format!("\u{201C}{setting}\u{201D} isn't a setting of {id}"))?;
        if declared.secret() {
            return Err(format!(
                "\u{201C}{setting}\u{201D} is kept in the system keychain"
            ));
        }
        if let Some(refused) = setting_refusal(declared, &value) {
            return Err(refused);
        }
        self.edit(id, |plugin| {
            plugin.settings.insert(setting.to_owned(), value);
        })
    }

    pub fn set_grant(
        &self,
        id: &str,
        request: &str,
        grant: Option<FolderGrantRecord>,
    ) -> Result<(), String> {
        let manifest = self.installed_manifest(id)?;
        let asked = manifest
            .permissions
            .files
            .iter()
            .find(|r| r.id == request)
            .ok_or_else(|| format!("\u{201C}{request}\u{201D} isn't a folder {id} asks for"))?;
        self.edit(id, |plugin| match grant {
            Some(mut g) => {
                g.writable = g.writable && asked.writable;
                plugin.grants.insert(request.to_owned(), g);
            }
            None => {
                plugin.grants.remove(request);
            }
        })
    }

    pub fn uninstall(&self, id: &str, remove_data: bool) -> Result<(), String> {
        let _changing = changing_registry();
        let mut registry = load_registry(&self.folders.registry)?;
        let key = key_in(&registry, id);
        let entry = registry
            .remove(&key)
            .ok_or_else(|| format!("not installed: {id}"))?;
        if entry.source == Source::Dev {
            self.clear_caches(&key);
            if remove_data {
                let _ = remove_path_all(&self.folders.data.join(&key));
            }
            return save_registry(&self.folders.registry, &registry)
                .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()));
        }
        let folder = self.folders.plugins.join(id);
        if folder.exists() {
            remove_path_all(&folder)
                .map_err(|e| format!("cannot remove {}: {e}", folder.display()))?;
        }
        self.clear_caches(id);
        let _ = remove_path_all(&self.previous_folder(id));
        if remove_data {
            let data = self.folders.data.join(id);
            if data.exists() {
                remove_path_all(&data)
                    .map_err(|e| format!("cannot remove {}: {e}", data.display()))?;
            }
        }
        save_registry(&self.folders.registry, &registry)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))
    }

    /// Uninstalls a persisted marketplace plugin `id` directly, never touching `.dev/` or file installs.
    ///
    /// Returns `Ok(true)` when uninstalled, `Ok(false)` when `id` is already absent or not a
    /// marketplace plugin, and `Err` on real filesystem or registry I/O failures.
    pub fn uninstall_marketplace(&self, id: &str, remove_data: bool) -> Result<bool, String> {
        let _changing = changing_registry();
        let mut registry = load_registry(&self.folders.registry)?;
        let is_marketplace = registry
            .get(id)
            .is_some_and(|p| p.source == Source::Marketplace);
        if !is_marketplace {
            return Ok(false);
        }
        registry.remove(id);
        let folder = self.folders.plugins.join(id);
        if folder.exists() {
            remove_path_all(&folder)
                .map_err(|e| format!("cannot remove {}: {e}", folder.display()))?;
        }
        self.clear_caches(id);
        let _ = remove_path_all(&self.previous_folder(id));
        if remove_data {
            let data = self.folders.data.join(id);
            if data.exists() {
                remove_path_all(&data)
                    .map_err(|e| format!("cannot remove {}: {e}", data.display()))?;
            }
        }
        save_registry(&self.folders.registry, &registry)
            .map_err(|e| format!("cannot write {}: {e}", self.folders.registry.display()))?;
        Ok(true)
    }
}
