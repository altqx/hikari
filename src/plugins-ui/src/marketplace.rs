use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use hikari_i18n::I18n;
use hikari_plugin_protocol::manifest::{
    Manifest, TrustTier, compare_versions, permission_increase, read_permissions,
};
use hikari_plugin_protocol::registry::{InstalledPlugin, Registry, Source};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::marketplace::{
    ListedScreenshot, ListedVersion, Listing, MarketIndex, MarketTexts, OfficialAuthor,
    in_language, revocation,
};

use crate::manifest_text::permission_lines;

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
pub struct RevokedOffer {
    pub plugin_id: String,
    pub reason: String,
    pub last_good_version: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketAction {
    Install,
    Update,
    Installed,
    /// It needs a newer HikariSub.
    Incompatible,
    /// It has no package for this system.
    Unavailable,
}

/// A plugin as the Marketplace view shows it: its newest version that runs here, or its newest one.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownListing {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub author_name: String,
    pub official: bool,
    pub version: String,
    pub unrestricted: bool,
    pub categories: Vec<String>,
    pub permissions: Vec<String>,
    pub license: String,
    pub repo: String,
    pub published: String,
    pub changelog: String,
    pub needs: Option<String>,
    pub icon: String,
    pub screenshots: Vec<ListedScreenshot>,
    pub action: MarketAction,
}

impl ShownListing {
    pub fn matches(&self, search: &str, category: Option<&str>) -> bool {
        let words = search.trim().to_lowercase();
        category.is_none_or(|category| self.categories.iter().any(|c| c == category))
            && [&self.name, &self.summary, &self.author_name]
                .iter()
                .any(|text| text.to_lowercase().contains(&words))
    }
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

/// What the marketplace's index means for the installed plugins.
pub struct MarketplaceController {
    api_version: i64,
    app_version: String,
    check_updates: bool,
    auto_update: bool,
    index: Option<MarketIndex>,
    texts: MarketTexts,
    busy_plugins: BTreeSet<String>,
}

impl MarketplaceController {
    pub fn new(api_version: i64, app_version: impl Into<String>) -> Self {
        Self {
            api_version,
            app_version: app_version.into(),
            check_updates: false,
            auto_update: false,
            index: None,
            texts: MarketTexts::default(),
            busy_plugins: BTreeSet::new(),
        }
    }

    /// Replaces the index. The texts stay only with an index of the same serial.
    pub fn set_index(&mut self, index: MarketIndex) {
        if self.index.as_ref().map(|i| i.serial) != Some(index.serial) {
            self.texts = MarketTexts::default();
        }
        self.index = Some(index);
    }

    pub fn set_texts(&mut self, serial: i64, texts: MarketTexts) {
        if self.index.as_ref().map(|i| i.serial) == Some(serial) {
            self.texts = texts;
        }
    }

    /// The listing `id` and its newest version that runs here.
    pub fn runnable(&self, id: &str) -> Option<(&Listing, &ListedVersion)> {
        let listing = self.index.as_ref()?.find(id)?;
        let version = listing.newest_for_app(self.api_version, &self.app_version)?;
        Some((listing, version))
    }

    fn action(
        &self,
        newest: &ListedVersion,
        runnable: Option<&ListedVersion>,
        installed: Option<&InstalledPlugin>,
    ) -> MarketAction {
        let Some(runnable) = runnable else {
            let supported = newest.api <= self.api_version
                && newest.needs_newer_hikari(&self.app_version).is_none();
            return if supported && !newest.for_this_computer {
                MarketAction::Unavailable
            } else {
                MarketAction::Incompatible
            };
        };
        match installed {
            None => MarketAction::Install,
            Some(installed)
                if compare_versions(&runnable.version, &installed.version) == Ordering::Greater =>
            {
                MarketAction::Update
            }
            Some(_) => MarketAction::Installed,
        }
    }

    /// The listings by name. Revoked plugins and versions are left out.
    pub fn shown_listings(
        &self,
        installed: &Registry,
        locale: &str,
        i18n: &I18n,
    ) -> Vec<ShownListing> {
        let Some(index) = &self.index else {
            return Vec::new();
        };
        let mut shown: Vec<ShownListing> = index
            .plugins
            .iter()
            .filter(|listing| listing.revoked.is_none())
            .filter_map(|listing| {
                let runnable = listing.newest_for_app(self.api_version, &self.app_version);
                let newest = listing.versions.iter().find(|v| v.revoked.is_none())?;
                let copy = installed
                    .get(&listing.id)
                    .filter(|copy| copy.source != Source::Dev);
                let version = runnable.unwrap_or(newest).clone();
                let version = in_language(version, &listing.id, &self.texts, locale);
                let manifest = Manifest {
                    tier: if version.unrestricted {
                        TrustTier::Unrestricted
                    } else {
                        TrustTier::Restricted
                    },
                    permissions: read_permissions(&version.permissions),
                    ..Manifest::default()
                };
                Some(ShownListing {
                    id: listing.id.clone(),
                    action: self.action(newest, runnable, copy),
                    author_name: listing.author_name.clone(),
                    official: is_official_listing(listing),
                    categories: listing.categories.clone(),
                    repo: listing.repo.clone(),
                    permissions: permission_lines(&manifest, None, i18n)
                        .into_iter()
                        .map(|line| line.text)
                        .collect(),
                    needs: version
                        .required_hikari_version(&index.api_versions)
                        .map(|needed| needed.to_string()),
                    published: version.published.chars().take(10).collect(),
                    name: version.name,
                    summary: version.summary,
                    description: version.description,
                    version: version.version,
                    unrestricted: version.unrestricted,
                    license: version.license,
                    changelog: version.changelog,
                    icon: version.icon,
                    screenshots: version.screenshots,
                })
            })
            .collect();
        shown.sort_by_cached_key(|listing| listing.name.to_lowercase());
        shown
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

    /// Skips the update that waits for approval, until a newer one is listed.
    pub fn keep_current_version(installer: &Installer, plugin_id: &str) -> Result<(), String> {
        installer.edit(plugin_id, |p| p.skip = std::mem::take(&mut p.held))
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
        let (listing, newest) = self.runnable(id)?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_minisign::PublicKey;
    use hikari_plugin_runtime::installer::PluginFolders;
    use hikari_plugin_runtime::marketplace::Revocation;
    use hikari_plugin_runtime::package::PackageFile;
    use std::path::PathBuf;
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
                market: MarketplaceController::new(1, "0.1.0"),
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
                r#"{{"id": "{ID}", "name": "Hello", "version": "{version}", "api": 1, "wasm": "plugin.wasm", "authors": ["Ana"], "publicKey": "{}"{extra}}}"#,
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
                        file("plugin.wasm", ""),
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

    #[test]
    fn a_listing_offers_only_what_runs_here() {
        let mut f = Fixture::new();
        let shown = |f: &Fixture| {
            let installed = f.installer.registry().unwrap();
            let mut shown = f.market.shown_listings(&installed, "en", &I18n::bundled());
            shown.pop().map(|listing| (listing.action, listing.version))
        };
        let offers = |action, version: &str| Some((action, version.to_owned()));
        assert_eq!(shown(&f), offers(MarketAction::Installed, "1.0.0"));

        f.list(&["2.0.0", "1.1.0", "1.0.0"]);
        f.listing().versions[0].api = 2;
        assert_eq!(shown(&f), offers(MarketAction::Update, "1.1.0"));

        f.installer.uninstall(ID, true).unwrap();
        assert_eq!(shown(&f), offers(MarketAction::Install, "1.1.0"));

        f.list(&["2.0.0"]);
        f.listing().versions[0].for_this_computer = false;
        assert_eq!(shown(&f), offers(MarketAction::Unavailable, "2.0.0"));
        f.listing().versions[0].api = 2;
        assert_eq!(shown(&f), offers(MarketAction::Incompatible, "2.0.0"));

        f.listing().revoked = Some(Revocation {
            reason: String::new(),
            date: String::new(),
        });
        assert_eq!(shown(&f), None);
    }
}
