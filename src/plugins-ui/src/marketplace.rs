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

/// What happens to a downloaded update nobody was asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStep {
    /// It waits for the user, because it asks for more than the installed version.
    Hold,
    /// It waits until the plugin has finished what it is doing.
    WaitUntilIdle,
    Install,
}

/// Decides on `review`, the update of the installed `current`.
pub fn update_step(review: &InstallReview, current: Option<&Manifest>, busy: bool) -> UpdateStep {
    let asks_for_more =
        current.is_none_or(|current| permission_increase(current, &review.package.manifest).any());
    if review.needs_retrust || asks_for_more {
        UpdateStep::Hold
    } else if busy {
        UpdateStep::WaitUntilIdle
    } else {
        UpdateStep::Install
    }
}

/// Drops the update that waits for the user, and passes over that version from now on.
pub fn keep_current(plugin: &mut InstalledPlugin) {
    plugin.skip = std::mem::take(&mut plugin.held);
}

/// An installed version whose revocation the index changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevocationChange {
    pub plugin_id: String,
    pub version: String,
    /// Why it is revoked now, if it wasn't before.
    pub newly_revoked: Option<String>,
    pub problem: Option<String>,
}

/// What the marketplace has for one installed plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    /// A newer version of a plugin installed from the marketplace.
    pub update: Option<String>,
    /// A plugin installed from a file that can become a marketplace install.
    pub can_move: bool,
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

    pub fn index(&self) -> Option<&MarketIndex> {
        self.index.as_ref()
    }

    /// The version `version` of `id`, unless it is revoked or doesn't run here.
    pub fn listed_version(&self, id: &str, version: &str) -> Option<(&Listing, &ListedVersion)> {
        let listing = self.index.as_ref()?.find(id)?;
        let listed = listing.versions.iter().find(|v| v.version == version)?;
        (listing.revoked.is_none()
            && listed.revoked.is_none()
            && listed.api <= self.api_version
            && listed.for_this_computer
            && listed.needs_newer_hikari(&self.app_version).is_none())
        .then_some((listing, listed))
    }

    /// What the marketplace has for each installed plugin it has something for.
    pub fn offers(&self, installed: &Registry) -> BTreeMap<String, Offer> {
        let offer = |id: &str, entry: &InstalledPlugin| {
            let (listing, newest) = self.runnable(id)?;
            let order = compare_versions(&newest.version, &entry.version);
            let offer = match entry.source {
                Source::Marketplace => Offer {
                    update: (order == Ordering::Greater).then(|| newest.version.clone()),
                    can_move: false,
                },
                Source::File => Offer {
                    update: None,
                    can_move: signed_by(entry, listing) && order != Ordering::Less,
                },
                Source::Dev => Offer::default(),
            };
            (offer != Offer::default()).then_some(offer)
        };
        installed
            .iter()
            .filter_map(|(id, entry)| Some((id.clone(), offer(id, entry)?)))
            .collect()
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

    /// The plugins whose update waits for the user: a held one, or a new one that doesn't install itself.
    pub fn waiting_updates(&self, installed: &Registry) -> BTreeSet<String> {
        installed
            .iter()
            .filter(|(id, entry)| {
                !entry.held.is_empty()
                    || self.newer_version(id, entry).is_some_and(|(_, newest)| {
                        newest.version != entry.skip && !self.updates_itself(entry)
                    })
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The updates to download now, as plugin id and version.
    ///
    /// Without `by_user`, only those that install themselves. A version the user passed over, or that
    /// already waits for the user, is left out.
    pub fn updates_to_fetch(&self, installed: &Registry, by_user: bool) -> Vec<(String, String)> {
        installed
            .iter()
            .filter(|(_, entry)| by_user || self.updates_itself(entry))
            .filter_map(|(id, entry)| {
                let (_, newest) = self.newer_version(id, entry)?;
                (newest.version != entry.skip && newest.version != entry.held)
                    .then(|| (id.clone(), newest.version.clone()))
            })
            .collect()
    }

    /// Brings every installed version's revocation in line with the index, turning newly revoked plugins off.
    ///
    /// Only a listing with the key the plugin was installed with may revoke it.
    pub fn apply_revocations(
        &self,
        installer: &Installer,
    ) -> Result<Vec<RevocationChange>, String> {
        let Some(index) = &self.index else {
            return Ok(Vec::new());
        };
        let mut changes = Vec::new();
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
            let saved = installer.edit(&id, |p| {
                p.enabled &= decision.is_none();
                p.revoked = decision.clone();
            });
            changes.push(RevocationChange {
                plugin_id: id,
                version: entry.version,
                newly_revoked: decision
                    .filter(|_| entry.revoked.is_none())
                    .map(|revoked| revoked.reason),
                problem: saved.err(),
            });
        }
        Ok(changes)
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

        fn update(&self, by_user: bool, extra: &str) -> Option<UpdateStep> {
            let installed = self.installer.registry().unwrap();
            let (_, version) = self.market.updates_to_fetch(&installed, by_user).pop()?;
            let review = self.review(&version, extra);
            let current = self.installer.installed_manifest(ID).unwrap();
            let step = update_step(&review, Some(&current), false);
            match step {
                UpdateStep::Hold => self.installer.edit(ID, |p| p.held = version).unwrap(),
                UpdateStep::Install => self.installer.install(&review, false).unwrap(),
                UpdateStep::WaitUntilIdle => {}
            }
            Some(step)
        }

        fn installed(&self) -> InstalledPlugin {
            self.installer.registry().unwrap().remove(ID).unwrap()
        }

        fn waiting(&self) -> usize {
            self.market
                .waiting_updates(&self.installer.registry().unwrap())
                .len()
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
        for by_user in [false, true] {
            let mut f = Fixture::new();
            f.list(&["1.1.0", "1.0.0"]);
            assert_eq!(f.update(by_user, ASKS_FOR_MORE), Some(UpdateStep::Hold));
            assert_eq!(f.update(true, ASKS_FOR_MORE), None);
            assert_eq!(f.installed().version, "1.0.0");
            assert_eq!(f.waiting(), 1);

            f.installer.edit(ID, keep_current).unwrap();
            assert_eq!(f.waiting(), 0);
            assert_eq!(f.update(true, ""), None);

            f.list(&["1.2.0", "1.1.0", "1.0.0"]);
            assert_eq!(f.update(false, ""), Some(UpdateStep::Install));
            assert_eq!(f.installed().version, "1.2.0");
        }
    }

    #[test]
    fn a_plugin_with_automatic_updates_off_waits_for_the_user() {
        let mut f = Fixture::new();
        f.list(&["1.1.0", "1.0.0"]);
        f.installer.edit(ID, |p| p.auto_update = false).unwrap();
        assert_eq!(f.update(false, ""), None);
        assert_eq!(f.waiting(), 1);
        assert_eq!(f.update(true, ""), Some(UpdateStep::Install));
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
        assert_eq!(f.update(true, ""), None);
        assert!(f.market.apply_revocations(&f.installer).unwrap().is_empty());
        assert!(f.installed().enabled);

        f.listing().public_key = KEY;
        let changes = f.market.apply_revocations(&f.installer).unwrap();
        assert_eq!(changes[0].newly_revoked.as_deref(), Some("Broken"));
        assert_eq!(f.installed().revoked.unwrap().last_good, "1.1.0");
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
