use crate::check::{
    MANIFEST_ASSET, MAX_CANDIDATES, MAX_MANIFEST_BYTES, ManifestFields, ManifestPackageFields,
    ManifestStatus, OfferKind, ReleaseAsset, ReleaseEntry, ReleasePackages, UPDATE_DAY_SECS,
    UPDATE_WEEK_SECS, UpdatePackage, automatic_check_due, choose_offer, fallback_packages,
    is_prerelease, is_valid_asset_name, is_valid_url_tag, offered_to, package_kind_label,
    read_manifest, update_candidates,
};
use crate::installer::{
    DownloadOutcome, FetchError, LocalFileTransport, UpdateEnvironment, UpdateInstaller,
    UpdateTransport,
};
use crate::signature::{
    MANIFEST_SIGNATURE_ASSET, SignatureProblem, release_keys, release_signature_problem,
};
use hikari_minisign::{MAX_SIGNATURE_BYTES, PublicKey};
use hikari_package_info::{
    Codebase, PackageKind, aur_carries, aur_update_command, has_stable_only_option,
    is_prerelease_tag, stable_only_for,
};
use hikari_settings::{
    FileStorage, MemoryStorage, SettingDefinition, SettingValue, Settings, SettingsStorage,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const RELEASES_PER_PAGE: usize = 50;
const MAX_PAGES: usize = 4;
const MAX_LIST_BYTES: usize = 4 * 1024 * 1024;

/// Source endpoints and trusted signing keys for release checks.
#[derive(Clone, Debug)]
pub struct UpdateFeed {
    pub releases_url: String,
    pub download_base: String,
    pub page_base: String,
    pub paginate: bool,
    pub keys: Vec<PublicKey>,
}

impl UpdateFeed {
    /// Production GitHub releases feed with embedded release signing keys.
    pub fn github() -> Self {
        Self {
            releases_url: format!(
                "https://api.github.com/repos/altqx/hikari/releases?per_page={RELEASES_PER_PAGE}"
            ),
            download_base: "https://github.com/altqx/hikari/releases/download/".to_owned(),
            page_base: "https://github.com/altqx/hikari/releases/tag/".to_owned(),
            paginate: true,
            keys: release_keys(),
        }
    }

    /// Local directory feed (`file://...`) used by tests.
    pub fn local(base_url: impl Into<String>, keys: Vec<PublicKey>) -> Self {
        let mut root = base_url.into();
        if !root.ends_with('/') {
            root.push('/');
        }
        Self {
            releases_url: format!("{root}releases.json"),
            download_base: format!("{root}download/"),
            page_base: format!("{root}releases/tag/"),
            paginate: false,
            keys,
        }
    }
}

/// Structured update offer emitted when a newer release is found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferInfo {
    pub name: String,
    pub tag: String,
    pub version: String,
    pub url: String,
    pub notes: String,
    pub prerelease: bool,
    pub aur_carries: bool,
    pub offer: OfferKind,
    pub requirement: String,
    pub requirement_is_os: bool,
}

impl OfferInfo {
    pub const fn offer_name(&self) -> &'static str {
        match self.offer {
            OfferKind::Install => "install",
            OfferKind::Notify => "notify",
            OfferKind::Requirement => "requirement",
            OfferKind::Aur => "aur",
        }
    }
}

/// Terminal event emitted by [`UpdateChecker`] after a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckEvent {
    Available { offer: OfferInfo, interactive: bool },
    Current { interactive: bool },
    Failed { interactive: bool },
    Silent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    Unread(FetchError),
    Signature(SignatureProblem),
    InvalidManifest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedRelease {
    pub tag: String,
    pub reason: SkipReason,
}

fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn json_i64(value: &serde_json::Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(n);
    }
    let f = value.as_f64()?;
    if f.is_finite() && f == f.floor() && f.abs() <= 9.0e15 {
        Some(f as i64)
    } else {
        None
    }
}

pub(crate) fn parse_release_list(body: &[u8]) -> (Vec<ReleaseEntry>, bool) {
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(body) else {
        return (Vec::new(), true);
    };
    let Some(list) = json.as_array() else {
        return (Vec::new(), true);
    };
    let mut unreadable = false;
    let mut out = Vec::new();
    for item in list {
        let Some(obj) = item.as_object() else {
            unreadable = true;
            continue;
        };
        let tag = obj.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
        if tag.is_empty() {
            unreadable = true;
            continue;
        }
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(tag);
        let notes = obj.get("body").and_then(|v| v.as_str()).unwrap_or("");
        let published = obj
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let draft = obj.get("draft").and_then(|v| v.as_bool()).unwrap_or(false);
        let prerelease = obj
            .get("prerelease")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut assets = Vec::new();
        if let Some(arr) = obj.get("assets").and_then(|v| v.as_array()) {
            for a in arr {
                if let Some(ao) = a.as_object() {
                    assets.push(ReleaseAsset {
                        name: ao
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                        size: ao.get("size").and_then(json_i64).unwrap_or(0),
                        digest: ao
                            .get("digest")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_owned(),
                    });
                }
            }
        }
        out.push(ReleaseEntry {
            tag: tag.to_owned(),
            name: name.to_owned(),
            url: String::new(),
            notes: notes.to_owned(),
            draft,
            prerelease,
            assets,
            published: published.to_owned(),
        });
    }
    (out, unreadable)
}

fn parse_manifest_fields(body: &[u8]) -> ManifestFields {
    let mut f = ManifestFields::default();
    let Ok(serde_json::Value::Object(m)) = serde_json::from_slice::<serde_json::Value>(body) else {
        return f;
    };
    f.schema = m.get("schema").and_then(json_i64);
    f.version = m.get("version").and_then(|v| v.as_str()).map(str::to_owned);
    f.codebase = m
        .get("codebase")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    if let Some(arr) = m.get("offer_to").and_then(|v| v.as_array()) {
        let mut names = Vec::with_capacity(arr.len());
        let mut all_strings = true;
        for v in arr {
            if let Some(s) = v.as_str() {
                names.push(s.to_owned());
            } else {
                all_strings = false;
            }
        }
        if all_strings {
            f.offer_to = Some(names);
        }
    }
    if let Some(pkgs) = m.get("packages").and_then(|v| v.as_object()) {
        f.packages_is_object = true;
        let mut map = BTreeMap::new();
        for (k, v) in pkgs {
            let Some(o) = v.as_object() else {
                continue;
            };
            map.insert(
                k.clone(),
                ManifestPackageFields {
                    name: o.get("name").and_then(|v| v.as_str()).map(str::to_owned),
                    sha256: o.get("sha256").and_then(|v| v.as_str()).map(str::to_owned),
                    min_os: o.get("min_os").and_then(|v| v.as_str()).map(str::to_owned),
                    min_glibc: o
                        .get("min_glibc")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    size: o.get("size").and_then(json_i64),
                },
            );
        }
        f.packages = map;
    }
    f
}

fn has_asset(release: &ReleaseEntry, name: &str) -> bool {
    release.assets.iter().any(|a| a.name == name)
}

/// Type-erased [`SettingsStorage`] wrapper used by [`UpdateChecker`].
pub enum BoxedStorage {
    Memory(MemoryStorage),
    File(Box<FileStorage>),
    Custom(Box<dyn SettingsStorage + Send>),
}

impl BoxedStorage {
    pub fn memory() -> Self {
        Self::Memory(MemoryStorage::default())
    }

    pub fn file(folder: impl AsRef<Path>) -> Self {
        Self::File(Box::new(FileStorage::open(folder)))
    }

    pub fn new(storage: impl SettingsStorage + Send + 'static) -> Self {
        Self::Custom(Box::new(storage))
    }
}

impl SettingsStorage for BoxedStorage {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        match self {
            Self::Memory(s) => s.read(setting),
            Self::File(s) => s.read(setting),
            Self::Custom(s) => s.read(setting),
        }
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        match self {
            Self::Memory(s) => s.write(setting, value),
            Self::File(s) => {
                s.write(setting, value);
                let _ = s.flush();
            }
            Self::Custom(s) => s.write(setting, value),
        }
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        match self {
            Self::Memory(s) => s.remove(setting),
            Self::File(s) => {
                s.remove(setting);
                let _ = s.flush();
            }
            Self::Custom(s) => s.remove(setting),
        }
    }
}

/// Checks for newer releases, verifies signed manifests, and drives [`UpdateInstaller`].
pub struct UpdateChecker {
    settings: Rc<RefCell<Settings<BoxedStorage>>>,
    feed: UpdateFeed,
    version: String,
    transport: Arc<dyn UpdateTransport>,
    installer: UpdateInstaller,
    releases: Vec<ReleaseEntry>,
    offer_version: String,
    offer_package: UpdatePackage,
    offer_installable: bool,
    last_list_read: Option<bool>,
    skipped: Vec<SkippedRelease>,
}

impl UpdateChecker {
    pub fn with_folder(
        settings_folder: Option<&Path>,
        feed: UpdateFeed,
        version: impl Into<String>,
        env: UpdateEnvironment,
    ) -> Self {
        let storage = match settings_folder {
            Some(folder) => BoxedStorage::file(folder),
            None => BoxedStorage::memory(),
        };
        Self::with_settings(
            Rc::new(RefCell::new(Settings::new(storage))),
            feed,
            version,
            env,
        )
    }

    pub fn with_settings(
        settings: Rc<RefCell<Settings<BoxedStorage>>>,
        feed: UpdateFeed,
        version: impl Into<String>,
        env: UpdateEnvironment,
    ) -> Self {
        Self::with_transport(settings, feed, version, env, Arc::new(LocalFileTransport))
    }

    pub fn with_transport(
        settings: Rc<RefCell<Settings<BoxedStorage>>>,
        feed: UpdateFeed,
        version: impl Into<String>,
        env: UpdateEnvironment,
        transport: Arc<dyn UpdateTransport>,
    ) -> Self {
        let version = version.into();
        let installer =
            UpdateInstaller::with_transport(env, version.clone(), Arc::clone(&transport));
        Self {
            settings,
            feed,
            version,
            transport,
            installer,
            releases: Vec::new(),
            offer_version: String::new(),
            offer_package: UpdatePackage::default(),
            offer_installable: false,
            last_list_read: None,
            skipped: Vec::new(),
        }
    }

    pub fn settings(&self) -> &Rc<RefCell<Settings<BoxedStorage>>> {
        &self.settings
    }

    pub fn feed(&self) -> &UpdateFeed {
        &self.feed
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn installer(&self) -> &UpdateInstaller {
        &self.installer
    }

    pub fn installer_mut(&mut self) -> &mut UpdateInstaller {
        &mut self.installer
    }

    pub fn releases(&self) -> &[ReleaseEntry] {
        &self.releases
    }

    pub fn last_list_read(&self) -> Option<bool> {
        self.last_list_read
    }

    pub fn skipped_releases(&self) -> &[SkippedRelease] {
        &self.skipped
    }

    pub fn auto_check(&self) -> bool {
        self.settings.borrow().boolean("updater.autoCheck")
    }

    pub fn set_auto_check(&self, on: bool) {
        let _ = self
            .settings
            .borrow_mut()
            .set("updater.autoCheck", SettingValue::Bool(on));
    }

    pub fn stable_only(&self) -> bool {
        self.settings.borrow().boolean("updater.checkForStable")
    }

    pub fn set_stable_only(&self, on: bool) {
        let _ = self
            .settings
            .borrow_mut()
            .set("updater.checkForStable", SettingValue::Bool(on));
    }

    pub fn auto_install(&self) -> bool {
        self.settings.borrow().boolean("updater.autoInstall")
    }

    pub fn set_auto_install(&self, on: bool) {
        let _ = self
            .settings
            .borrow_mut()
            .set("updater.autoInstall", SettingValue::Bool(on));
    }

    pub fn next_check(&self) -> i64 {
        self.settings.borrow().integer("updater.nextCheck")
    }

    pub fn set_next_check(&self, secs_since_epoch: i64) {
        let _ = self
            .settings
            .borrow_mut()
            .set("updater.nextCheck", SettingValue::Int(secs_since_epoch));
    }

    pub fn skipped_version(&self) -> String {
        self.settings.borrow().text("updater.skippedVersion")
    }

    pub fn skip_version(&self, version: &str) {
        let _ = self.settings.borrow_mut().set(
            "updater.skippedVersion",
            SettingValue::Text(version.to_owned()),
        );
    }

    pub fn remind_in_a_week(&self) {
        self.set_next_check(epoch_now() + UPDATE_WEEK_SECS);
    }

    pub fn version_label(&self) -> String {
        format!(
            "{} ({})",
            self.version,
            package_kind_label(self.installer.environment().package.kind)
        )
    }

    pub fn prerelease_build(&self) -> bool {
        is_prerelease_tag(&self.version)
    }

    pub fn stable_only_option(&self) -> bool {
        let pkg = &self.installer.environment().package;
        has_stable_only_option(pkg.kind, pkg.aur_channel)
    }

    pub fn stable_only_applied(&self) -> bool {
        let pkg = &self.installer.environment().package;
        stable_only_for(self.stable_only(), pkg.kind, pkg.aur_channel)
    }

    pub fn installs_updates(&self) -> bool {
        self.installer.environment().package.kind.installs_updates()
    }

    pub fn is_aur(&self) -> bool {
        self.installer.environment().package.kind == PackageKind::Arch
    }

    pub fn aur_command(&self) -> String {
        let env = self.installer.environment();
        aur_update_command(&env.aur_helper, env.package.aur_channel)
    }

    pub fn asset_url(&self, tag: &str, asset: &str) -> String {
        if !is_valid_url_tag(tag) || !is_valid_asset_name(asset) {
            return String::new();
        }
        format!("{}{tag}/{asset}", self.feed.download_base)
    }

    pub fn page_url(&self, tag: &str) -> String {
        if is_valid_url_tag(tag) {
            format!("{}{tag}", self.feed.page_base)
        } else {
            String::new()
        }
    }

    pub fn release_page_of(&self, version: &str) -> String {
        self.page_url(&format!("v{version}"))
    }

    pub fn open_release_page(&self, url: &str) -> bool {
        if url.is_empty() || !url.starts_with(&self.feed.page_base) {
            return false;
        }
        self.installer
            .environment()
            .open_url
            .as_ref()
            .map(|open| open(url))
            .unwrap_or(false)
    }

    /// Reads the releases feed without running an update check or advancing `next_check`.
    pub fn read_releases(&mut self) -> bool {
        match self.fetch_releases() {
            Ok((releases, ok)) => {
                if ok {
                    self.releases = releases;
                }
                self.last_list_read = Some(ok);
                ok
            }
            Err(()) => {
                self.last_list_read = Some(false);
                false
            }
        }
    }

    /// Runs an interactive update check immediately.
    pub fn check_now(&mut self) -> CheckEvent {
        self.run_check(true)
    }

    /// Runs a background startup check only when `auto_check` is enabled and `next_check` is due.
    pub fn check_on_startup(&mut self) -> Option<CheckEvent> {
        if !automatic_check_due(self.auto_check(), epoch_now(), self.next_check()) {
            return None;
        }
        Some(self.run_check(false))
    }

    /// Downloads the currently offered installable update.
    pub fn download_offer(&mut self) -> DownloadOutcome {
        if !self.offer_installable {
            return DownloadOutcome::Ignored;
        }
        let url = self.asset_url(
            &format!("v{}", self.offer_version),
            &self.offer_package.name,
        );
        let version = self.offer_version.clone();
        let package = self.offer_package.clone();
        self.installer.download(&version, &package, &url, true)
    }

    fn fetch_releases(&self) -> Result<(Vec<ReleaseEntry>, bool), ()> {
        let mut all = Vec::new();
        let mut unreadable = false;
        for page in 1..=MAX_PAGES {
            let url = if page == 1 {
                self.feed.releases_url.clone()
            } else if self.feed.releases_url.contains('?') {
                format!("{}&page={page}", self.feed.releases_url)
            } else {
                format!("{}?page={page}", self.feed.releases_url)
            };
            let body = self.transport.fetch(&url, MAX_LIST_BYTES).map_err(|_| ())?;
            let listed = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.as_array().map(Vec::len))
                .unwrap_or(0);
            let (entries, page_bad) = parse_release_list(&body);
            unreadable = unreadable || page_bad;
            all.extend(entries);
            if !self.feed.paginate || listed < RELEASES_PER_PAGE {
                break;
            }
        }
        Ok((all, !unreadable))
    }

    fn signed_manifest(&self, tag: &str, signed: bool) -> Result<Vec<u8>, SkipReason> {
        if !signed {
            return Err(SkipReason::Signature(SignatureProblem::Missing));
        }
        let body = self
            .transport
            .fetch(
                &self.asset_url(tag, MANIFEST_ASSET),
                MAX_MANIFEST_BYTES as usize,
            )
            .map_err(SkipReason::Unread)?;
        if body.is_empty() {
            return Err(SkipReason::InvalidManifest);
        }
        let signature = self
            .transport
            .fetch(
                &self.asset_url(tag, MANIFEST_SIGNATURE_ASSET),
                MAX_SIGNATURE_BYTES,
            )
            .map_err(SkipReason::Unread)?;
        let signature = std::str::from_utf8(&signature)
            .map_err(|_| SkipReason::Signature(SignatureProblem::Malformed))?;
        match release_signature_problem(
            &body,
            Some(signature),
            tag,
            MANIFEST_ASSET,
            &self.feed.keys,
        ) {
            Some(problem) => Err(SkipReason::Signature(problem)),
            None => Ok(body),
        }
    }

    fn skip(&mut self, release: &ReleaseEntry, reason: SkipReason) {
        self.skipped.push(SkippedRelease {
            tag: release.tag.clone(),
            reason,
        });
    }

    fn run_check(&mut self, interactive: bool) -> CheckEvent {
        self.skipped.clear();
        let (releases, read_ok) = match self.fetch_releases() {
            Ok(pair) => pair,
            Err(()) => {
                self.last_list_read = Some(false);
                self.set_next_check(epoch_now() + UPDATE_DAY_SECS);
                return if interactive {
                    CheckEvent::Failed { interactive: true }
                } else {
                    CheckEvent::Silent
                };
            }
        };
        if read_ok {
            self.releases = releases.clone();
        }
        self.last_list_read = Some(read_ok);

        let mut candidates =
            update_candidates(&releases, &self.version, self.stable_only_applied());
        candidates.truncate(MAX_CANDIDATES);

        for candidate in candidates {
            if has_asset(&candidate, MANIFEST_ASSET) {
                let signed = has_asset(&candidate, MANIFEST_SIGNATURE_ASSET);
                let body = match self.signed_manifest(&candidate.tag, signed) {
                    Ok(body) => body,
                    Err(reason) => {
                        self.skip(&candidate, reason);
                        continue;
                    }
                };
                let manifest = read_manifest(&parse_manifest_fields(&body), &candidate);
                if manifest.status == ManifestStatus::Invalid {
                    self.skip(&candidate, SkipReason::InvalidManifest);
                    continue;
                }
                let packages = if manifest.status == ManifestStatus::Valid {
                    manifest.packages
                } else {
                    fallback_packages(&candidate)
                };
                if !offered_to(&packages, Codebase::Current) {
                    continue;
                }
                return self.finish_offer(&candidate, &packages, interactive);
            }
            let packages = fallback_packages(&candidate);
            if offered_to(&packages, Codebase::Current) {
                return self.finish_offer(&candidate, &packages, interactive);
            }
        }

        self.set_next_check(epoch_now() + UPDATE_DAY_SECS);
        if interactive {
            CheckEvent::Current { interactive: true }
        } else {
            CheckEvent::Silent
        }
    }

    fn finish_offer(
        &mut self,
        release: &ReleaseEntry,
        packages: &ReleasePackages,
        interactive: bool,
    ) -> CheckEvent {
        let env = self.installer.environment();
        let mut chosen = choose_offer(
            env.package.kind,
            env.windows,
            packages,
            &env.os_version,
            &env.glibc_version,
        );
        if chosen.kind == OfferKind::Install && !self.installer.can_install() {
            chosen.kind = OfferKind::Notify;
        }
        let version = release
            .tag
            .strip_prefix('v')
            .unwrap_or(&release.tag)
            .to_owned();
        self.offer_version = version.clone();
        self.offer_package = chosen.package.clone();
        self.offer_installable = chosen.kind == OfferKind::Install;

        let offer = OfferInfo {
            name: release.name.clone(),
            tag: release.tag.clone(),
            version: version.clone(),
            url: self.page_url(&release.tag),
            notes: release.notes.clone(),
            prerelease: is_prerelease(release),
            aur_carries: aur_carries(is_prerelease(release), env.package.aur_channel),
            offer: chosen.kind,
            requirement: chosen.requirement,
            requirement_is_os: chosen.requirement_is_os,
        };

        self.set_next_check(epoch_now() + UPDATE_DAY_SECS);

        let skipped = self.skipped_version();
        if !interactive && !skipped.is_empty() && version == skipped {
            return CheckEvent::Silent;
        }
        if self.offer_installable && !interactive && self.auto_install() {
            let _ = self.download_offer();
            return CheckEvent::Silent;
        }
        CheckEvent::Available { offer, interactive }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_check_tells_why_it_passed_over_each_release() {
        let root = std::env::temp_dir().join(format!("hikari-updates-skip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let badly_signed = root.join("download/v0.2.0");
        fs::create_dir_all(&badly_signed).unwrap();
        fs::write(badly_signed.join(MANIFEST_ASSET), "{}").unwrap();
        fs::write(badly_signed.join(MANIFEST_SIGNATURE_ASSET), "junk").unwrap();
        let release = |tag: &str, assets: &[&str]| {
            let assets: Vec<_> = assets
                .iter()
                .map(|name| serde_json::json!({ "name": name, "size": 2 }))
                .collect();
            serde_json::json!({ "tag_name": tag, "assets": assets })
        };
        let signed = [MANIFEST_ASSET, MANIFEST_SIGNATURE_ASSET];
        let releases = serde_json::json!([
            release("v0.4.0", &[MANIFEST_ASSET]),
            release("v0.3.0", &signed),
            release("v0.2.0", &signed),
        ]);
        fs::write(root.join("releases.json"), releases.to_string()).unwrap();

        let path = root.to_string_lossy().replace('\\', "/");
        let feed = UpdateFeed::local(
            format!("file:///{}", path.trim_start_matches('/')),
            release_keys(),
        );
        let mut checker =
            UpdateChecker::with_folder(None, feed, "0.1.0", UpdateEnvironment::default());
        assert_eq!(
            checker.check_now(),
            CheckEvent::Current { interactive: true }
        );
        let skipped = checker.skipped_releases();
        let tags: Vec<_> = skipped.iter().map(|release| release.tag.as_str()).collect();
        assert_eq!(tags, ["v0.4.0", "v0.3.0", "v0.2.0"]);
        assert_eq!(
            skipped[0].reason,
            SkipReason::Signature(SignatureProblem::Missing)
        );
        assert!(matches!(skipped[1].reason, SkipReason::Unread(_)));
        assert_eq!(
            skipped[2].reason,
            SkipReason::Signature(SignatureProblem::Malformed)
        );
        let _ = fs::remove_dir_all(&root);
    }
}
