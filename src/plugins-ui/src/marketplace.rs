use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hikari_minisign::PublicKey;
use hikari_plugin_protocol::manifest::{Manifest, compare_versions};
use hikari_plugin_protocol::registry::{InstalledPlugin, Source};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::marketplace::{
    Listing, MarketIndex, MarketTexts, OfficialAuthor, in_language, install_link_id,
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
    SkippedKept(String),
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

/// Checks whether updating from `old` to `new` adds permissions not present in `old`.
pub fn update_adds_permissions(old: &Manifest, new: &Manifest) -> bool {
    if new.tier != old.tier && new.tier == hikari_plugin_protocol::manifest::TrustTier::Unrestricted
    {
        return true;
    }
    if new.permissions.all_documents.is_some() && old.permissions.all_documents.is_none() {
        return true;
    }
    if new.permissions.vcs_read.is_some() && old.permissions.vcs_read.is_none() {
        return true;
    }
    if new.permissions.background.is_some() && old.permissions.background.is_none() {
        return true;
    }
    if new.permissions.programs.is_some() && old.permissions.programs.is_none() {
        return true;
    }
    if new.permissions.presence.is_some() && old.permissions.presence.is_none() {
        return true;
    }
    for host in &new.permissions.network_hosts {
        if !old.permissions.network_hosts.contains(host) {
            return true;
        }
    }
    for f in &new.permissions.files {
        let matched = old
            .permissions
            .files
            .iter()
            .any(|o| o.id == f.id && (o.writable || !f.writable));
        if !matched {
            return true;
        }
    }
    false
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
    held_versions: BTreeMap<String, String>,
    kept_versions: BTreeMap<String, String>,
    rolled_back_from: BTreeMap<String, String>,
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
            held_versions: BTreeMap::new(),
            kept_versions: BTreeMap::new(),
            rolled_back_from: BTreeMap::new(),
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

    pub fn held_version(&self, plugin_id: &str) -> Option<&str> {
        self.held_versions.get(plugin_id).map(String::as_str)
    }

    pub fn kept_version(&self, plugin_id: &str) -> Option<&str> {
        self.kept_versions.get(plugin_id).map(String::as_str)
    }

    pub fn keep_current_version(&mut self, plugin_id: &str) {
        if let Some(held) = self.held_versions.remove(plugin_id) {
            self.kept_versions.insert(plugin_id.to_owned(), held);
        }
    }

    pub fn mark_rolled_back(&mut self, plugin_id: &str, left_version: &str) {
        self.rolled_back_from
            .insert(plugin_id.to_owned(), left_version.to_owned());
    }

    pub fn clear_rollback_pin(&mut self, plugin_id: &str) {
        self.rolled_back_from.remove(plugin_id);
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
        if installed.source != Source::File {
            return false;
        }
        let Some(ref pinned_str) = installed.key else {
            return false;
        };
        hikari_minisign::parse_public_key(pinned_str)
            .is_some_and(|pinned| pinned == listing.public_key)
    }

    /// Counts installed marketplace plugins with a newer compatible non-skipped version listed.
    pub fn available_update_count(&self, installed: &BTreeMap<String, InstalledPlugin>) -> usize {
        let Some(ref idx) = self.index else {
            return 0;
        };
        let mut count = 0;
        for (id, entry) in installed {
            if entry.source != Source::Marketplace {
                continue;
            }
            let Some(listing) = idx.find(id) else {
                continue;
            };
            let Some(newest) = listing.newest_for_app(self.api_version, &self.app_version) else {
                continue;
            };
            if compare_versions(&newest.version, &entry.version) == std::cmp::Ordering::Greater
                && self.kept_versions.get(id).map(String::as_str) != Some(newest.version.as_str())
                && self.rolled_back_from.get(id).map(String::as_str)
                    != Some(newest.version.as_str())
            {
                count += 1;
            }
        }
        count
    }

    /// Applies revocations from the current index, disabling revoked versions and returning offers.
    pub fn apply_revocations(&self, installer: &Installer) -> Vec<RevokedOffer> {
        let Some(ref idx) = self.index else {
            return Vec::new();
        };
        let Ok(reg) = installer.registry() else {
            return Vec::new();
        };
        let mut offers = Vec::new();
        for (id, entry) in &reg {
            let Some(listing) = idx.find(id) else {
                continue;
            };
            if let Some(rev) = revocation(listing, &entry.version, self.api_version) {
                let _ = installer.edit(id, |p| {
                    p.enabled = false;
                    p.revoked = Some(rev.clone());
                });
                let last_good = listing
                    .newest_for_app(self.api_version, &self.app_version)
                    .map(|v| v.version.clone());
                offers.push(RevokedOffer {
                    plugin_id: id.clone(),
                    reason: rev.reason,
                    last_good_version: last_good,
                });
            }
        }
        offers
    }

    /// Evaluates one plugin update under automatic or manual (`user_triggered`) rules.
    pub fn evaluate_update<F>(
        &mut self,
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
        if !user_triggered && (!self.check_updates || !self.auto_update) {
            return Ok(UpdateAction::UpToDate);
        }
        let Some(listing) = self.index.as_ref().and_then(|i| i.find(plugin_id)).cloned() else {
            return Ok(UpdateAction::UpToDate);
        };
        let Some(newest) = listing.newest_for_app(self.api_version, &self.app_version) else {
            return Ok(UpdateAction::UpToDate);
        };
        if compare_versions(&newest.version, &installed.version) != std::cmp::Ordering::Greater {
            return Ok(UpdateAction::UpToDate);
        }
        if self.kept_versions.get(plugin_id).map(String::as_str) == Some(newest.version.as_str()) {
            return Ok(UpdateAction::SkippedKept(newest.version.clone()));
        }
        if self.rolled_back_from.get(plugin_id).map(String::as_str) == Some(newest.version.as_str())
        {
            return Ok(UpdateAction::SkippedKept(newest.version.clone()));
        }
        if self.busy_plugins.contains(plugin_id) {
            return Ok(UpdateAction::DeferredBusy(newest.version.clone()));
        }
        let review = load_review(&listing, &newest.version)?;
        let old_manifest = installer.installed_manifest(plugin_id)?;
        if review.needs_retrust || update_adds_permissions(&old_manifest, &review.package.manifest)
        {
            self.held_versions
                .insert(plugin_id.to_owned(), newest.version.clone());
            return Ok(UpdateAction::HeldForConsent(newest.version.clone()));
        }
        installer.install(&review, false)?;
        self.held_versions.remove(plugin_id);
        Ok(UpdateAction::Installed(newest.version.clone()))
    }

    pub fn update_all<F>(
        &mut self,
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
            && compare_versions(&existing.version, &newest.version) != std::cmp::Ordering::Less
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
