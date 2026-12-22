use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hikari_minisign::PublicKey;
use hikari_plugin_protocol::manifest::{compare_versions, permission_increase};
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::marketplace::{
    ListedVersion, Listing, MarketIndex, MarketTexts, OfficialAuthor, in_language, install_link_id,
    listed_package_problem, load_highest_serial, read_index, read_index_texts, revocation,
    save_highest_serial,
};
use hikari_plugin_runtime::media::{icon_problem, screenshot_problem};
use hikari_plugin_runtime::package::PackageFile;

const MAX_INDEX_FETCH_BYTES: usize = 32 * 1024 * 1024;
const MAX_MEDIA_FETCH_BYTES: usize = 4 * 1024 * 1024;

pub trait MarketplaceTransport: Send + Sync {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateAction {
    Installed(String),
    HeldForConsent(String),
    DeferredBusy(String),
    Skipped(String),
    SkippedRevoked(String),
    SkippedFileInstall(String),
    UpToDate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkOutcome {
    NoMarketplace,
    Unreachable(String),
    NotFound(String),
    AlreadyNewest(String),
    Downloaded { id: String, version: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevokedOffer {
    pub plugin_id: String,
    pub reason: String,
    pub last_good_version: Option<String>,
}

/// Checks whether `target` shares scheme, host, and port with `base` (case-insensitive scheme/host).
pub fn same_origin_url(base: &str, target: &str) -> bool {
    let Some((b_scheme, b_rest)) = base.split_once("://") else {
        return false;
    };
    let Some((t_scheme, t_rest)) = target.split_once("://") else {
        return false;
    };
    if b_scheme.is_empty() || !b_scheme.eq_ignore_ascii_case(t_scheme) {
        return false;
    }
    let Some((b_host, b_port)) = crate::coordination::parse_url_authority(b_rest) else {
        return false;
    };
    let Some((t_host, t_port)) = crate::coordination::parse_url_authority(t_rest) else {
        return false;
    };
    b_host.eq_ignore_ascii_case(t_host) && b_port == t_port
}

/// Returns whether a listing earns the Official badge (both `"hikarisub"` handle and pinned official key).
pub fn is_official_listing(listing: &Listing) -> bool {
    OfficialAuthor::hikarisub().owns(&listing.id, Some(listing.public_key))
}

fn signed_by(installed: &InstalledPlugin, listing: &Listing) -> bool {
    installed
        .key
        .as_deref()
        .and_then(hikari_minisign::parse_public_key)
        .is_some_and(|key| key == listing.public_key)
}

/// Stateful marketplace client coordinating index verification, localized texts, same-origin media,
/// automatic and batch updates, rollbacks, revocations, and `hikari://install/...` links.
pub struct MarketplaceController {
    base_url: Option<String>,
    marketplace_key: PublicKey,
    serial_file: Option<PathBuf>,
    highest_serial: i64,
    api_version: i64,
    app_version: String,
    locale: String,
    check_updates: bool,
    auto_update: bool,
    index: Option<MarketIndex>,
    texts: Option<(i64, MarketTexts)>,
    texts_attempted_for_serial: BTreeSet<(i64, String)>,
    busy_plugins: BTreeSet<String>,
    pending_link: Option<String>,
    last_error: Option<String>,
}

impl MarketplaceController {
    pub fn new(
        base_url: Option<String>,
        marketplace_key: PublicKey,
        serial_file: Option<PathBuf>,
        api_version: i64,
        app_version: impl Into<String>,
    ) -> Self {
        let highest_serial = serial_file.as_deref().map(load_highest_serial).unwrap_or(0);
        Self {
            base_url,
            marketplace_key,
            serial_file,
            highest_serial,
            api_version,
            app_version: app_version.into(),
            locale: "en".to_owned(),
            check_updates: false,
            auto_update: false,
            index: None,
            texts: None,
            texts_attempted_for_serial: BTreeSet::new(),
            busy_plugins: BTreeSet::new(),
            pending_link: None,
            last_error: None,
        }
    }

    pub fn set_locale(&mut self, locale: impl Into<String>) {
        self.locale = locale.into();
    }

    pub fn set_update_switches(&mut self, check_updates: bool, auto_update: bool) {
        self.check_updates = check_updates;
        self.auto_update = auto_update;
    }

    pub fn set_plugin_busy(&mut self, plugin_id: &str, busy: bool) {
        if busy {
            self.busy_plugins.insert(plugin_id.to_owned());
        } else {
            self.busy_plugins.remove(plugin_id);
        }
    }

    pub fn index(&self) -> Option<&MarketIndex> {
        self.index.as_ref()
    }

    pub fn highest_serial(&self) -> i64 {
        self.highest_serial
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Skips the update that waits for approval, until a newer one is listed.
    pub fn keep_current_version(installer: &Installer, plugin_id: &str) -> Result<(), String> {
        installer.edit(plugin_id, |p| p.skip = std::mem::take(&mut p.held))
    }

    /// Startup check: makes zero network requests when `check_updates` is off.
    pub fn startup_check(&mut self, transport: &dyn MarketplaceTransport) -> Result<bool, String> {
        if !self.check_updates {
            return Ok(false);
        }
        self.refresh(transport)?;
        Ok(true)
    }

    /// Fetches and verifies `index.json` + `index.json.minisig`, preserving the highest serial seen.
    pub fn refresh(
        &mut self,
        transport: &dyn MarketplaceTransport,
    ) -> Result<&MarketIndex, String> {
        let Some(base) = self.base_url.clone() else {
            let msg = "no marketplace configured".to_owned();
            self.last_error = Some(msg.clone());
            return Err(msg);
        };
        let index_url = format!("{}/index.json", base.trim_end_matches('/'));
        let sig_url = format!("{index_url}.minisig");
        let index_bytes = transport
            .get(&index_url, MAX_INDEX_FETCH_BYTES)
            .inspect_err(|e| self.last_error = Some(e.clone()))?;
        let sig_bytes = transport
            .get(&sig_url, 64 * 1024)
            .inspect_err(|e| self.last_error = Some(e.clone()))?;
        let sig_str = std::str::from_utf8(&sig_bytes).map_err(|_| "invalid signature encoding")?;
        let parsed = read_index(
            &index_bytes,
            sig_str,
            &[self.marketplace_key],
            self.highest_serial,
        )
        .map_err(|r| {
            let msg = format!("{:?}: {}", r.kind, r.detail);
            self.last_error = Some(msg.clone());
            msg
        })?;
        if parsed.serial > self.highest_serial {
            self.highest_serial = parsed.serial;
            if let Some(ref f) = self.serial_file {
                let _ = save_highest_serial(f, self.highest_serial);
            }
        }
        self.last_error = None;
        Ok(self.index.insert(parsed))
    }

    /// Loads localized marketplace texts once per `(serial, locale)`, keeping English on mismatch.
    pub fn load_locale_texts(&mut self, transport: &dyn MarketplaceTransport) -> bool {
        let Some(base) = self.base_url.clone() else {
            return false;
        };
        let Some(serial) = self.index.as_ref().map(|i| i.serial) else {
            return false;
        };
        let lang = self.locale.clone();
        if lang == "en" || lang.is_empty() {
            return false;
        }
        if !self
            .texts_attempted_for_serial
            .insert((serial, lang.clone()))
        {
            return false;
        }
        let url = format!("{}/index-i18n.json", base.trim_end_matches('/'));
        let sig_url = format!("{url}.minisig");
        let Ok(bytes) = transport.get(&url, MAX_INDEX_FETCH_BYTES) else {
            return false;
        };
        let Ok(sig_bytes) = transport.get(&sig_url, 64 * 1024) else {
            return false;
        };
        let Ok(sig_str) = std::str::from_utf8(&sig_bytes) else {
            return false;
        };
        let Some(texts) = read_index_texts(&bytes, sig_str, &[self.marketplace_key], serial) else {
            return false;
        };
        self.texts = Some((serial, texts));
        true
    }

    pub fn localized_listing(&self, id: &str) -> Option<Listing> {
        let idx = self.index.as_ref()?;
        let mut listing = idx.find(id)?.clone();
        if let Some((texts_serial, texts)) = &self.texts
            && *texts_serial == idx.serial
        {
            listing.versions = listing
                .versions
                .into_iter()
                .map(|v| in_language(v, &listing.id, texts, &self.locale))
                .collect();
        }
        Some(listing)
    }

    /// Fetches a same-origin icon or screenshot and validates it against the package media rules.
    pub fn fetch_media(
        &self,
        transport: &dyn MarketplaceTransport,
        url: &str,
        is_screenshot: bool,
    ) -> Result<Vec<u8>, String> {
        let Some(ref base) = self.base_url else {
            return Err("no marketplace configured".to_owned());
        };
        if !same_origin_url(base, url) {
            return Err("off-origin media is never requested".to_owned());
        }
        let data = transport.get(url, MAX_MEDIA_FETCH_BYTES)?;
        let file_name = url.rsplit('/').next().unwrap_or("media.png").to_owned();
        let pf = PackageFile {
            path: file_name,
            data: data.clone(),
        };
        let problem = if is_screenshot {
            screenshot_problem(&pf)
        } else {
            icon_problem(&pf)
        };
        if let Some(p) = problem {
            return Err(p);
        }
        Ok(data)
    }

    /// Downloads a listed package strictly from the marketplace origin, cutting oversized responses
    /// and verifying SHA-256 + size before returning the bytes.
    pub fn download_listed_package(
        &self,
        transport: &dyn MarketplaceTransport,
        listing: &Listing,
    ) -> Result<(String, Vec<u8>), String> {
        let Some(ref base) = self.base_url else {
            return Err("no marketplace configured".to_owned());
        };
        let Some(ver) = listing.newest_for_app(self.api_version, &self.app_version) else {
            return Err("no compatible version listed".to_owned());
        };
        if !same_origin_url(base, &ver.url) {
            return Err("download URL is outside the marketplace origin".to_owned());
        }
        let limit = usize::try_from(ver.size.max(0)).unwrap_or(0);
        let bytes = transport.get(&ver.url, limit)?;
        if bytes.len() > limit {
            return Err("download exceeded listed size".to_owned());
        }
        if let Some(problem) = listed_package_problem(ver, &bytes) {
            return Err(problem);
        }
        Ok((ver.version.clone(), bytes))
    }

    /// Offers moving a sideloaded file install onto the marketplace only when signing keys match.
    pub fn can_offer_marketplace_move(
        &self,
        installed: &InstalledPlugin,
        listing: &Listing,
    ) -> bool {
        installed.source == Source::File && signed_by(installed, listing)
    }

    fn newer_version<'a>(
        &'a self,
        id: &str,
        installed: &InstalledPlugin,
    ) -> Option<(&'a Listing, &'a ListedVersion)> {
        let listing = self.index.as_ref()?.find(id)?;
        let newest = listing.newest_for_app(self.api_version, &self.app_version)?;
        (installed.source == Source::Marketplace
            && installed.revoked.is_none()
            && signed_by(installed, listing)
            && compare_versions(&newest.version, &installed.version) == Ordering::Greater)
            .then_some((listing, newest))
    }

    fn updates_itself(&self, installed: &InstalledPlugin) -> bool {
        self.check_updates && self.auto_update && installed.auto_update
    }

    /// Counts the updates that wait for the user: held ones, and new ones that don't install themselves.
    pub fn available_update_count(&self, installed: &BTreeMap<String, InstalledPlugin>) -> usize {
        installed
            .iter()
            .filter(|(id, entry)| {
                !entry.held.is_empty()
                    || self.newer_version(id, entry).is_some_and(|(_, newest)| {
                        newest.version != entry.skip && !self.updates_itself(entry)
                    })
            })
            .count()
    }

    /// Brings every installed version's revocation in line with the index, turning newly revoked plugins off.
    ///
    /// Only a listing with the key the plugin was installed with may revoke it.
    pub fn apply_revocations(&self, installer: &Installer) -> Result<Vec<RevokedOffer>, String> {
        let Some(index) = &self.index else {
            return Ok(Vec::new());
        };
        let mut offers = Vec::new();
        for (id, entry) in installer.registry()? {
            let Some(listing) = index.find(&id) else {
                continue;
            };
            if entry.source == Source::Dev || !signed_by(&entry, listing) {
                continue;
            }
            let decision = revocation(listing, &entry.version, self.api_version);
            if decision == entry.revoked {
                continue;
            }
            installer.edit(&id, |p| {
                p.enabled &= decision.is_none();
                p.revoked = decision.clone();
            })?;
            if let Some(revoked) = decision.filter(|_| entry.revoked.is_none()) {
                offers.push(RevokedOffer {
                    plugin_id: id,
                    reason: revoked.reason,
                    last_good_version: (!revoked.last_good.is_empty()).then_some(revoked.last_good),
                });
            }
        }
        Ok(offers)
    }

    /// Installs one plugin's update, or holds it for approval when it asks for more than the installed version.
    pub fn evaluate_update<F>(
        &self,
        installer: &Installer,
        plugin_id: &str,
        user_triggered: bool,
        mut load_review: F,
    ) -> Result<UpdateAction, String>
    where
        F: FnMut(&Listing, &str) -> Result<InstallReview, String>,
    {
        let reg = installer.registry()?;
        let Some(installed) = reg.get(plugin_id) else {
            return Ok(UpdateAction::UpToDate);
        };
        if installed.source != Source::Marketplace {
            return Ok(UpdateAction::SkippedFileInstall(plugin_id.to_owned()));
        }
        if installed.revoked.is_some() {
            return Ok(UpdateAction::SkippedRevoked(plugin_id.to_owned()));
        }
        if !user_triggered && !self.updates_itself(installed) {
            return Ok(UpdateAction::UpToDate);
        }
        let Some((listing, newest)) = self.newer_version(plugin_id, installed) else {
            return Ok(UpdateAction::UpToDate);
        };
        let version = newest.version.clone();
        if installed.skip == version {
            return Ok(UpdateAction::Skipped(version));
        }
        if installed.held == version {
            return Ok(UpdateAction::HeldForConsent(version));
        }
        if self.busy_plugins.contains(plugin_id) {
            return Ok(UpdateAction::DeferredBusy(version));
        }
        let review = load_review(listing, &version)?;
        let current = installer.installed_manifest(plugin_id)?;
        if review.needs_retrust || permission_increase(&current, &review.package.manifest).any() {
            installer.edit(plugin_id, |p| p.held = version.clone())?;
            return Ok(UpdateAction::HeldForConsent(version));
        }
        installer.install(&review, false)?;
        Ok(UpdateAction::Installed(version))
    }

    pub fn update_all<F>(
        &self,
        installer: &Installer,
        mut load_review: F,
    ) -> Result<BTreeMap<String, UpdateAction>, String>
    where
        F: FnMut(&Listing, &str) -> Result<InstallReview, String>,
    {
        let reg = installer.registry()?;
        let ids: Vec<String> = reg.keys().cloned().collect();
        let mut results = BTreeMap::new();
        for id in ids {
            let action = self.evaluate_update(installer, &id, true, &mut load_review)?;
            results.insert(id, action);
        }
        Ok(results)
    }

    pub fn queue_install_link(&mut self, link: impl Into<String>) {
        self.pending_link = Some(link.into());
    }

    pub fn process_pending_link(
        &mut self,
        transport: &dyn MarketplaceTransport,
        installed: &BTreeMap<String, InstalledPlugin>,
    ) -> Option<LinkOutcome> {
        let link = self.pending_link.take()?;
        Some(self.open_install_link(&link, transport, installed))
    }

    pub fn open_install_link(
        &mut self,
        link: &str,
        transport: &dyn MarketplaceTransport,
        installed: &BTreeMap<String, InstalledPlugin>,
    ) -> LinkOutcome {
        if self.base_url.is_none() {
            return LinkOutcome::NoMarketplace;
        }
        let Some(plugin_id) = install_link_id(link) else {
            return LinkOutcome::NotFound(link.to_owned());
        };
        if let Err(err) = self.refresh(transport) {
            return LinkOutcome::Unreachable(err);
        }
        let Some(listing) = self
            .index
            .as_ref()
            .and_then(|i| i.find(&plugin_id))
            .cloned()
        else {
            return LinkOutcome::NotFound(plugin_id);
        };
        let Some(newest) = listing.newest_for_app(self.api_version, &self.app_version) else {
            return LinkOutcome::NotFound(plugin_id);
        };
        if let Some(existing) = installed.get(&plugin_id)
            && compare_versions(&existing.version, &newest.version) != Ordering::Less
        {
            return LinkOutcome::AlreadyNewest(existing.version.clone());
        }
        match self.download_listed_package(transport, &listing) {
            Ok((version, _)) => LinkOutcome::Downloaded {
                id: plugin_id,
                version,
            },
            Err(err) => LinkOutcome::Unreachable(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_plugin_runtime::installer::PluginFolders;
    use hikari_plugin_runtime::marketplace::Revocation;
    use std::sync::atomic::{AtomicU64, Ordering as Atomic};

    const ID: &str = "org.example.hello";
    const KEY: PublicKey = PublicKey {
        id: [7; 8],
        key: [9; 32],
    };

    struct Fixture {
        root: PathBuf,
        installer: Installer,
        market: MarketplaceController,
    }

    impl Fixture {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "hikari-marketplace-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Atomic::Relaxed)
            ));
            let installer = Installer::new(
                PluginFolders {
                    plugins: root.join("plugins"),
                    data: root.join("data"),
                    cache: root.join("cache"),
                    compiled: root.join("compiled"),
                    registry: root.join("plugins.json"),
                },
                1,
            );
            let mut f = Self {
                root,
                installer,
                market: MarketplaceController::new(None, KEY, None, 1, "0.1.0"),
            };
            f.market.set_update_switches(true, true);
            f.list(&["1.0.0"]);
            let first = f.review("1.0.0", "");
            f.installer.install(&first, false).unwrap();
            f
        }

        fn list(&mut self, versions: &[&str]) {
            self.market.index = Some(MarketIndex {
                serial: 1,
                generated: String::new(),
                api_versions: BTreeMap::new(),
                featured: Vec::new(),
                plugins: vec![Listing {
                    id: ID.to_owned(),
                    author: String::new(),
                    author_name: String::new(),
                    repo: String::new(),
                    public_key: KEY,
                    categories: Vec::new(),
                    revoked: None,
                    versions: versions
                        .iter()
                        .map(|v| ListedVersion {
                            version: (*v).to_owned(),
                            for_this_computer: true,
                            ..ListedVersion::default()
                        })
                        .collect(),
                }],
            });
        }

        fn listing(&mut self) -> &mut Listing {
            &mut self.market.index.as_mut().unwrap().plugins[0]
        }

        fn review(&self, version: &str, extra: &str) -> InstallReview {
            let listing = self.market.index().unwrap().find(ID).unwrap();
            let listed = listing
                .versions
                .iter()
                .find(|v| v.version == version)
                .unwrap();
            let manifest = format!(
                r#"{{"id": "{ID}", "name": "Hello", "version": "{version}", "api": 1, "main": "lua/main.lua", "authors": ["Ana"], "publicKey": "{}"{extra}}}"#,
                KEY.text()
            );
            let file = |path: &str, data: &str| PackageFile {
                path: path.to_owned(),
                data: data.as_bytes().to_vec(),
            };
            self.installer
                .review_listed(
                    vec![
                        file("hikari-plugin.json", &manifest),
                        file("lua/main.lua", ""),
                    ],
                    listing,
                    listed,
                    false,
                )
                .unwrap_or_else(|refusal| panic!("{version}: {refusal:?}"))
        }

        fn update(&self, user_triggered: bool, extra: &str) -> UpdateAction {
            self.market
                .evaluate_update(&self.installer, ID, user_triggered, |_, version| {
                    Ok(self.review(version, extra))
                })
                .unwrap()
        }

        fn installed(&self) -> InstalledPlugin {
            self.installer.registry().unwrap().remove(ID).unwrap()
        }

        fn waiting(&self) -> usize {
            self.market
                .available_update_count(&self.installer.registry().unwrap())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const ASKS_FOR_MORE: &str =
        r#", "permissions": {"network": {"hosts": ["example.com"], "reason": "Looks words up"}}"#;

    #[test]
    fn an_update_that_asks_for_more_waits_and_a_kept_version_stays_kept() {
        let mut f = Fixture::new();
        f.list(&["1.1.0", "1.0.0"]);
        for user_triggered in [false, true] {
            assert_eq!(
                f.update(user_triggered, ASKS_FOR_MORE),
                UpdateAction::HeldForConsent("1.1.0".to_owned())
            );
        }
        assert_eq!(f.installed().version, "1.0.0");
        assert_eq!(f.installed().held, "1.1.0");
        assert_eq!(f.waiting(), 1);

        MarketplaceController::keep_current_version(&f.installer, ID).unwrap();
        assert_eq!(f.waiting(), 0);
        assert_eq!(
            f.update(true, ""),
            UpdateAction::Skipped("1.1.0".to_owned())
        );

        f.list(&["1.2.0", "1.1.0", "1.0.0"]);
        assert_eq!(
            f.update(false, ""),
            UpdateAction::Installed("1.2.0".to_owned())
        );
        assert_eq!(f.installed().version, "1.2.0");
    }

    #[test]
    fn a_plugin_with_automatic_updates_off_waits_for_the_user() {
        let mut f = Fixture::new();
        f.list(&["1.1.0", "1.0.0"]);
        f.installer.edit(ID, |p| p.auto_update = false).unwrap();
        assert_eq!(f.update(false, ""), UpdateAction::UpToDate);
        assert_eq!(f.waiting(), 1);
        assert_eq!(
            f.update(true, ""),
            UpdateAction::Installed("1.1.0".to_owned())
        );
    }

    #[test]
    fn a_listing_with_another_key_neither_updates_nor_revokes() {
        let mut f = Fixture::new();
        f.list(&["1.1.0", "1.0.0"]);
        let revoked = Some(Revocation {
            reason: "Broken".to_owned(),
            date: String::new(),
        });
        f.listing().versions[1].revoked = revoked;
        f.listing().public_key.key = [1; 32];
        assert_eq!(f.update(true, ""), UpdateAction::UpToDate);
        assert!(f.market.apply_revocations(&f.installer).unwrap().is_empty());
        assert!(f.installed().enabled);

        f.listing().public_key = KEY;
        let offers = f.market.apply_revocations(&f.installer).unwrap();
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].last_good_version.as_deref(), Some("1.1.0"));
        assert!(!f.installed().enabled);
        assert!(f.market.apply_revocations(&f.installer).unwrap().is_empty());

        f.listing().versions[1].revoked = None;
        f.market.apply_revocations(&f.installer).unwrap();
        assert_eq!(f.installed().revoked, None);
    }
}
