mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use common::{TempDir, TestSigner, pf};
use hikari_minisign::{parse_public_key, sha256_hex};
use hikari_plugin_protocol::registry::Source;
use hikari_plugin_runtime::installer::{Installer, PluginFolders};
use hikari_plugin_runtime::marketplace::{ListedVersion, Listing, OFFICIAL_KEY};
use hikari_plugin_runtime::package::PackageFile;
use hikari_plugins_ui::marketplace::{
    LinkOutcome, MarketplaceController, MarketplaceTransport, UpdateAction, is_official_listing,
};

const BASE_URL: &str = "https://marketplace.hikarisub.org";
const SAMPLE_PKG: &[u8] = b"sample-plugin-archive-bytes";

#[derive(Default)]
struct StubTransport {
    routes: Mutex<BTreeMap<String, Result<Vec<u8>, String>>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl StubTransport {
    fn set(&self, url: impl Into<String>, body: Vec<u8>) {
        self.routes.lock().unwrap().insert(url.into(), Ok(body));
    }

    fn set_err(&self, url: impl Into<String>, err: impl Into<String>) {
        self.routes
            .lock()
            .unwrap()
            .insert(url.into(), Err(err.into()));
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl MarketplaceTransport for StubTransport {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        self.requests.lock().unwrap().push(url.to_owned());
        let guard = self.routes.lock().unwrap();
        let Some(entry) = guard.get(url) else {
            return Err(format!("404 {url}"));
        };
        let bytes = entry.clone()?;
        if bytes.len() > max_bytes {
            return Err("exceeded download cap".to_owned());
        }
        Ok(bytes)
    }
}

fn market_signer() -> TestSigner {
    TestSigner::numbered(9)
}

fn author_signer() -> TestSigner {
    TestSigner::numbered(7)
}

fn make_installer(root: &TempDir) -> Installer {
    Installer::new(
        PluginFolders {
            plugins: root.path.join("plugins"),
            data: root.path.join("plugin-data"),
            cache: root.path.join("cache"),
            registry: root.path.join("plugins.json"),
        },
        1,
    )
}

fn ver_json(version: &str, api: i64, bytes: &[u8], url: &str, extra: &str) -> String {
    let sha = sha256_hex(bytes);
    let size = bytes.len();
    format!(
        r#"{{"version":"{version}","api":{api},"tier":"restricted","name":"Hello","summary":"Says hello","license":"MIT","authors":["Ana"],"permissions":{{}},"url":"{url}","sha256":"{sha}","size":{size},"published":"2026-11-01T10:00:00Z","readme":"https://marketplace.hikarisub.org/readme.md"{extra}}}"#
    )
}

fn plugin_entry(id: &str, author: &str, key: &str, versions: &str, extra: &str) -> String {
    format!(
        r#"{{"id":"{id}","author":"{author}","authorName":"Ana","repo":"https://github.com/ana/hello","publicKey":"{key}","categories":["Timing"],"versions":[{versions}]{extra}}}"#
    )
}

fn mount_index(transport: &StubTransport, signer: &TestSigner, serial: i64, plugins_json: &str) {
    let body = format!(
        r#"{{"format":1,"serial":{serial},"generated":"2026-11-02T10:00:00Z","apiVersions":{{"1":"1.0.0","4":"1.4.0"}},"featured":[],"plugins":[{plugins_json}]}}"#
    );
    let comment = format!("file:index.json serial:{serial} generated:2026-11-02T10:00:00Z");
    let sig = signer.sign(body.as_bytes(), &comment);
    transport.set(format!("{BASE_URL}/index.json"), body.into_bytes());
    transport.set(format!("{BASE_URL}/index.json.minisig"), sig.into_bytes());
}

fn pkg_files(id: &str, version: &str, extra: &str) -> Vec<PackageFile> {
    let manifest = format!(
        r#"{{"id":"{id}","name":"Hello","version":"{version}","api":1,"main":"lua/main.lua","authors":["Ana"]{extra}}}"#
    );
    vec![
        pf("hikari-plugin.json", manifest.as_bytes()),
        pf("lua/main.lua", b"return {}"),
    ]
}

fn listed_pkg_files(listing: &Listing, version: &str, extra: &str) -> Vec<PackageFile> {
    let merged = format!(r#","publicKey":"{}"{extra}"#, listing.public_key.text());
    pkg_files(&listing.id, version, &merged)
}

fn install_listed_plugin(inst: &Installer, listing: &Listing, version: &str, extra_manifest: &str) {
    let listed = listing
        .versions
        .iter()
        .find(|v| v.version == version)
        .expect("version in listing");
    let files = listed_pkg_files(listing, version, extra_manifest);
    let rev = inst.review_listed(files, listing, listed, true).unwrap();
    inst.install(&rev, false).unwrap();
}

fn make_ctrl(root: &TempDir) -> MarketplaceController {
    MarketplaceController::new(
        Some(BASE_URL.to_owned()),
        market_signer().public,
        Some(root.path.join("serial.txt")),
        1,
        "1.0.0",
    )
}

// parity: PluginMarketplaceTest::theOfficialMarkNeedsTheHandleAndTheKey
#[test]
fn the_official_mark_needs_the_handle_and_the_key() {
    let official_key = parse_public_key(OFFICIAL_KEY).unwrap();
    let other_key = author_signer().public;
    let base = Listing {
        id: "hikarisub.word-count".to_owned(),
        author: "hikarisub".to_owned(),
        author_name: "HikariSub".to_owned(),
        repo: String::new(),
        public_key: official_key,
        categories: vec![],
        revoked: None,
        versions: vec![ListedVersion::default()],
    };
    assert!(is_official_listing(&base));

    let wrong_key = Listing {
        public_key: other_key,
        ..base.clone()
    };
    assert!(!is_official_listing(&wrong_key));

    let wrong_handle = Listing {
        id: "other.word-count".to_owned(),
        ..base
    };
    assert!(!is_official_listing(&wrong_handle));
}

// parity: PluginMarketplaceTest::aRefreshAsksForTheWholeListOnly
#[test]
fn a_refresh_asks_for_the_whole_list_only() {
    let root = TempDir::new("mp_refresh");
    let transport = StubTransport::default();
    let author = author_signer();
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json(
            "1.0.0",
            1,
            SAMPLE_PKG,
            &format!("{BASE_URL}/p/1.0.0.hikariplugin"),
            "",
        ),
        "",
    );
    mount_index(&transport, &market_signer(), 1, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    assert_eq!(
        transport.requests(),
        vec![
            format!("{BASE_URL}/index.json"),
            format!("{BASE_URL}/index.json.minisig")
        ]
    );
}

// parity: PluginMarketplaceTest::startWithoutTheSettingMakesNoRequest
#[test]
fn start_without_the_setting_makes_no_request() {
    let root = TempDir::new("mp_nostart");
    let transport = StubTransport::default();
    let mut ctrl = make_ctrl(&root);
    ctrl.set_update_switches(false, false);
    assert!(!ctrl.startup_check(&transport).unwrap());
    assert!(transport.requests().is_empty());
}

// parity: PluginMarketplaceTest::listingsShowTheNewestVersionThisHikariSubRuns
#[test]
fn listings_show_the_newest_version_this_hikarisub_runs() {
    let root = TempDir::new("mp_newest");
    let transport = StubTransport::default();
    let author = author_signer();
    let v_future = ver_json(
        "2.0.0",
        4,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/2.hikariplugin"),
        "",
    );
    let v_ok = ver_json(
        "1.2.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.2.hikariplugin"),
        "",
    );
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &format!("{v_future},{v_ok}"),
        "",
    );
    mount_index(&transport, &market_signer(), 2, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    assert_eq!(listing.newest(1).unwrap().version, "1.2.0");
}

// parity: PluginMarketplaceTest::listingsTakeTheMarketplacesTextsInTheLanguage
#[test]
fn listings_take_the_marketplaces_texts_in_the_language() {
    let root = TempDir::new("mp_i18n");
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json(
            "1.0.0",
            1,
            SAMPLE_PKG,
            &format!("{BASE_URL}/p/1.hikariplugin"),
            "",
        ),
        "",
    );
    mount_index(&transport, &market, 5, &p);
    let texts = r#"{"format":1,"serial":5,"generated":"2026-11-02T10:00:00Z","plugins":{"com.example.hello":{"1.0.0":{"fr":{"/name":"Bonjour","/summary":"Dit bonjour"}}}}}"#;
    let sig = market.sign(
        texts.as_bytes(),
        "file:index-i18n.json serial:5 generated:2026-11-02T10:00:00Z",
    );
    transport.set(
        format!("{BASE_URL}/index-i18n.json"),
        texts.as_bytes().to_vec(),
    );
    transport.set(
        format!("{BASE_URL}/index-i18n.json.minisig"),
        sig.into_bytes(),
    );

    let mut ctrl = make_ctrl(&root);
    ctrl.set_locale("fr");
    ctrl.refresh(&transport).unwrap();
    assert!(ctrl.load_locale_texts(&transport));
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    assert_eq!(listing.versions[0].name, "Bonjour");
    assert_eq!(listing.versions[0].summary, "Dit bonjour");
}

// parity: PluginMarketplaceTest::textsForAnotherSerialOrNoneLeaveEnglishAndAreAskedForOnce
#[test]
fn texts_for_another_serial_or_none_leave_english_and_are_asked_for_once() {
    let root = TempDir::new("mp_i18n_mismatch");
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json(
            "1.0.0",
            1,
            SAMPLE_PKG,
            &format!("{BASE_URL}/p/1.hikariplugin"),
            "",
        ),
        "",
    );
    mount_index(&transport, &market, 5, &p);
    let wrong_serial = r#"{"format":1,"serial":4,"generated":"2026-11-02T10:00:00Z","plugins":{"com.example.hello":{"1.0.0":{"fr":{"/name":"Vieux"}}}}}"#;
    let sig = market.sign(
        wrong_serial.as_bytes(),
        "file:index-i18n.json serial:4 generated:2026-11-02T10:00:00Z",
    );
    transport.set(
        format!("{BASE_URL}/index-i18n.json"),
        wrong_serial.as_bytes().to_vec(),
    );
    transport.set(
        format!("{BASE_URL}/index-i18n.json.minisig"),
        sig.into_bytes(),
    );

    let mut ctrl = make_ctrl(&root);
    ctrl.set_locale("fr");
    ctrl.refresh(&transport).unwrap();
    assert!(!ctrl.load_locale_texts(&transport));
    let count_after_first = transport.requests().len();
    assert!(!ctrl.load_locale_texts(&transport));
    assert_eq!(transport.requests().len(), count_after_first);
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    assert_eq!(listing.versions[0].name, "Hello");
}

// parity: PluginMarketplaceTest::sameOriginMediaShowsThroughTheMarketplaceOnly
#[test]
fn same_origin_media_shows_through_the_marketplace_only() {
    let root = TempDir::new("mp_media_ok");
    let transport = StubTransport::default();
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><circle cx='12' cy='12' r='8'/></svg>".to_vec();
    let url = format!("{BASE_URL}/media/icon.svg");
    transport.set(&url, svg.clone());
    let ctrl = make_ctrl(&root);
    let got = ctrl.fetch_media(&transport, &url, false).unwrap();
    assert_eq!(got, svg);
}

// parity: PluginMarketplaceTest::offOriginMediaIsNeverRequested
#[test]
fn off_origin_media_is_never_requested() {
    let root = TempDir::new("mp_media_off");
    let transport = StubTransport::default();
    let ctrl = make_ctrl(&root);
    assert!(
        ctrl.fetch_media(&transport, "https://evil.example/icon.svg", false)
            .is_err()
    );
    assert!(
        ctrl.fetch_media(
            &transport,
            &format!("{BASE_URL}:443@evil.example/icon.svg"),
            false
        )
        .is_err()
    );
    assert!(
        ctrl.fetch_media(
            &transport,
            &format!("{BASE_URL}\\@evil.example/icon.svg"),
            false
        )
        .is_err()
    );
    assert!(
        ctrl.fetch_media(&transport, &format!("{BASE_URL} /icon.svg"), false)
            .is_err()
    );
    assert!(transport.requests().is_empty());
}

// parity: PluginMarketplaceTest::mediaThatBreaksThePackageRulesIsNotShown
#[test]
fn media_that_breaks_the_package_rules_is_not_shown() {
    let root = TempDir::new("mp_media_bad");
    let transport = StubTransport::default();
    let bad_svg =
        b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>".to_vec();
    let url = format!("{BASE_URL}/media/bad.svg");
    transport.set(&url, bad_svg);
    let ctrl = make_ctrl(&root);
    assert!(ctrl.fetch_media(&transport, &url, false).is_err());
}

// parity: PluginMarketplaceTest::anIndexNotSignedForThisListIsIgnored
#[test]
fn an_index_not_signed_for_this_list_is_ignored() {
    let root = TempDir::new("mp_badsig");
    let transport = StubTransport::default();
    let author = author_signer();
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json(
            "1.0.0",
            1,
            SAMPLE_PKG,
            &format!("{BASE_URL}/p/1.hikariplugin"),
            "",
        ),
        "",
    );
    mount_index(&transport, &author, 5, &p);
    let mut ctrl = make_ctrl(&root);
    assert!(ctrl.refresh(&transport).is_err());
    assert!(ctrl.index().is_none());
}

// parity: PluginMarketplaceTest::anOlderListIsIgnoredAndTheHighestSerialIsKept
#[test]
fn an_older_list_is_ignored_and_the_highest_serial_is_kept() {
    let root = TempDir::new("mp_serial");
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json(
            "1.0.0",
            1,
            SAMPLE_PKG,
            &format!("{BASE_URL}/p/1.hikariplugin"),
            "",
        ),
        "",
    );
    mount_index(&transport, &market, 10, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    assert_eq!(ctrl.highest_serial(), 10);

    mount_index(&transport, &market, 9, &p);
    assert!(ctrl.refresh(&transport).is_err());
    assert_eq!(ctrl.highest_serial(), 10);
}

// parity: PluginMarketplaceTest::aListedPackageInstallsFromTheMarketplace
#[test]
fn a_listed_package_installs_from_the_marketplace() {
    let root = TempDir::new("mp_install");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let url = format!("{BASE_URL}/p/com.example.hello/1.0.0.hikariplugin");
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json("1.0.0", 1, SAMPLE_PKG, &url, ""),
        "",
    );
    mount_index(&transport, &market, 1, &p);
    transport.set(&url, SAMPLE_PKG.to_vec());

    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    let (ver, bytes) = ctrl.download_listed_package(&transport, &listing).unwrap();
    assert_eq!(ver, "1.0.0");
    assert_eq!(bytes, SAMPLE_PKG);
    install_listed_plugin(&inst, &listing, "1.0.0", "");
    assert_eq!(
        inst.registry().unwrap()["com.example.hello"].source,
        Source::Marketplace
    );
}

// parity: PluginMarketplaceTest::aDownloadThatIsNotTheListedPackageIsRefused
#[test]
fn a_download_that_is_not_the_listed_package_is_refused() {
    let root = TempDir::new("mp_badhash");
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let url = format!("{BASE_URL}/p/com.example.hello/1.0.0.hikariplugin");
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json("1.0.0", 1, SAMPLE_PKG, &url, ""),
        "",
    );
    mount_index(&transport, &market, 1, &p);
    transport.set(&url, b"tampered-bytes-of-same-len!".to_vec());
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    assert!(ctrl.download_listed_package(&transport, &listing).is_err());
}

// parity: PluginMarketplaceTest::aDownloadOutsideTheMarketplaceIsNotFetched
#[test]
fn a_download_outside_the_marketplace_is_not_fetched() {
    let root = TempDir::new("mp_offdl");
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let off_url = "https://other.example/1.0.0.hikariplugin";
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json("1.0.0", 1, SAMPLE_PKG, off_url, ""),
        "",
    );
    mount_index(&transport, &market, 1, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let before = transport.requests().len();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    assert!(ctrl.download_listed_package(&transport, &listing).is_err());
    assert_eq!(transport.requests().len(), before);
}

// parity: PluginMarketplaceTest::aDownloadLargerThanListedIsCut
#[test]
fn a_download_larger_than_listed_is_cut() {
    let root = TempDir::new("mp_oversize");
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let url = format!("{BASE_URL}/p/com.example.hello/1.0.0.hikariplugin");
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &ver_json("1.0.0", 1, SAMPLE_PKG, &url, ""),
        "",
    );
    mount_index(&transport, &market, 1, &p);
    transport.set(&url, vec![b'X'; SAMPLE_PKG.len() + 100]);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    assert!(ctrl.download_listed_package(&transport, &listing).is_err());
}

// parity: PluginMarketplaceTest::aFileInstallTheMarketplaceListsOffersTheMove
// parity: PluginMarketplaceTest::aSideloadSignedByAnotherKeyIsNotOfferedTheMove
#[test]
fn file_install_move_offer_checks_matching_key() {
    let root = TempDir::new("mp_move");
    let inst = make_installer(&root);
    let author = author_signer();
    let other = TestSigner::numbered(11);
    let extra = format!(r#","publicKey":"{}""#, author.public_key_line());
    let files = pkg_files("com.example.hello", "1.0.0", &extra);
    let sig = author.sign(SAMPLE_PKG, "v1");
    let rev = inst.review(SAMPLE_PKG, files, Some(&sig)).unwrap();
    inst.install(&rev, false).unwrap();

    let reg = inst.registry().unwrap();
    let installed = &reg["com.example.hello"];
    let ctrl = make_ctrl(&root);
    let same_key_listing = Listing {
        id: "com.example.hello".to_owned(),
        author: "ana".to_owned(),
        author_name: "Ana".to_owned(),
        repo: String::new(),
        public_key: author.public,
        categories: vec![],
        revoked: None,
        versions: vec![ListedVersion::default()],
    };
    assert!(ctrl.can_offer_marketplace_move(installed, &same_key_listing));

    let other_key_listing = Listing {
        public_key: other.public,
        ..same_key_listing
    };
    assert!(!ctrl.can_offer_marketplace_move(installed, &other_key_listing));
}

// parity: PluginMarketplaceTest::aMarketplaceInstallCountsANewerListedVersion
#[test]
fn a_marketplace_install_counts_a_newer_listed_version() {
    let root = TempDir::new("mp_count");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let v1 = ver_json(
        "1.0.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.0.hikariplugin"),
        "",
    );
    let v2 = ver_json(
        "1.1.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.1.hikariplugin"),
        "",
    );
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &format!("{v2},{v1}"),
        "",
    );
    mount_index(&transport, &market, 2, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    install_listed_plugin(&inst, &listing, "1.0.0", "");
    assert_eq!(ctrl.available_update_count(&inst.registry().unwrap()), 1);
}

// parity: PluginMarketplaceTest::anUpdateThatAsksForNothingNewInstallsItself
// parity: PluginMarketplaceTest::eitherSwitchOffLeavesTheUpdateToYou
// parity: PluginMarketplaceTest::anUpdateThatAsksForMoreWaitsForConsent
// parity: PluginMarketplaceTest::keepingTheCurrentVersionPassesOverTheHeldOne
// parity: PluginMarketplaceTest::anUpdateWaitsWhileThePluginIsBusy
#[test]
fn automatic_updates_respect_switches_permissions_kept_and_busy() {
    let root = TempDir::new("mp_auto");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let v1 = ver_json(
        "1.0.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.0.hikariplugin"),
        "",
    );
    let v2 = ver_json(
        "1.1.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.1.hikariplugin"),
        "",
    );
    let p = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &format!("{v2},{v1}"),
        "",
    );
    mount_index(&transport, &market, 2, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.hello").unwrap();
    install_listed_plugin(&inst, &listing, "1.0.0", "");

    ctrl.set_update_switches(true, false);
    assert_eq!(
        ctrl.evaluate_update(&inst, "com.example.hello", false, |l, v| {
            let lv = l.versions.iter().find(|x| x.version == v).unwrap();
            Ok(inst
                .review_listed(listed_pkg_files(l, v, ""), l, lv, false)
                .unwrap())
        })
        .unwrap(),
        UpdateAction::UpToDate
    );

    ctrl.set_update_switches(true, true);
    ctrl.set_plugin_busy("com.example.hello", true);
    assert_eq!(
        ctrl.evaluate_update(&inst, "com.example.hello", false, |_, _| unreachable!())
            .unwrap(),
        UpdateAction::DeferredBusy("1.1.0".to_owned())
    );
    ctrl.set_plugin_busy("com.example.hello", false);

    assert_eq!(
        ctrl.evaluate_update(&inst, "com.example.hello", false, |l, v| {
            let lv = l.versions.iter().find(|x| x.version == v).unwrap();
            let extra = r#","permissions":{"background":"Timers"}"#;
            Ok(inst
                .review_listed(listed_pkg_files(l, v, extra), l, lv, false)
                .unwrap())
        })
        .unwrap(),
        UpdateAction::HeldForConsent("1.1.0".to_owned())
    );
    assert_eq!(ctrl.held_version("com.example.hello"), Some("1.1.0"));

    ctrl.keep_current_version("com.example.hello");
    assert_eq!(ctrl.kept_version("com.example.hello"), Some("1.1.0"));
    assert_eq!(
        ctrl.evaluate_update(&inst, "com.example.hello", false, |_, _| unreachable!())
            .unwrap(),
        UpdateAction::SkippedKept("1.1.0".to_owned())
    );

    let v3 = ver_json(
        "1.2.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.2.hikariplugin"),
        "",
    );
    let p3 = plugin_entry(
        "com.example.hello",
        "ana",
        &author.public_key_line(),
        &format!("{v3},{v2},{v1}"),
        "",
    );
    mount_index(&transport, &market, 3, &p3);
    ctrl.refresh(&transport).unwrap();
    assert_eq!(
        ctrl.evaluate_update(&inst, "com.example.hello", false, |l, v| {
            let lv = l.versions.iter().find(|x| x.version == v).unwrap();
            Ok(inst
                .review_listed(listed_pkg_files(l, v, ""), l, lv, false)
                .unwrap())
        })
        .unwrap(),
        UpdateAction::Installed("1.2.0".to_owned())
    );
}

// parity: PluginMarketplaceTest::updateAllInstallsWhatWaitsWithoutAsking
// parity: PluginMarketplaceTest::updateAllHoldsAnUpdateThatAsksForMore
// parity: PluginMarketplaceTest::updateAllTriesAVersionNewerThanTheHeldOne
// parity: PluginMarketplaceTest::updateAllPassesOverAKeptVersion
// parity: PluginMarketplaceTest::updateAllLeavesARevokedPluginToItsOwnOffer
// parity: PluginMarketplaceTest::updateAllPassesOverAFileInstall
#[test]
fn update_all_handles_waiting_held_newer_kept_revoked_and_file_installs() {
    let root = TempDir::new("mp_update_all");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let key = author.public_key_line();

    let mk = |id: &str, vers: &[&str], extra: &str| {
        let vs = vers
            .iter()
            .map(|v| {
                ver_json(
                    v,
                    1,
                    SAMPLE_PKG,
                    &format!("{BASE_URL}/p/{id}/{v}.hikariplugin"),
                    "",
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        plugin_entry(id, "ana", &key, &vs, extra)
    };
    let plugins_json = [
        mk("com.example.clean", &["1.1.0", "1.0.0"], ""),
        mk("com.example.more", &["1.1.0", "1.0.0"], ""),
        mk("com.example.kept", &["1.1.0", "1.0.0"], ""),
        mk("com.example.revoked", &["1.1.0", "1.0.0"], ""),
    ]
    .join(",");
    mount_index(&transport, &market, 1, &plugins_json);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();

    for id in [
        "com.example.clean",
        "com.example.more",
        "com.example.kept",
        "com.example.revoked",
    ] {
        let l = ctrl.localized_listing(id).unwrap();
        install_listed_plugin(&inst, &l, "1.0.0", "");
    }
    inst.edit("com.example.revoked", |p| {
        p.revoked = Some(hikari_plugin_protocol::registry::Revoked {
            reason: "broken".to_owned(),
            last_good: "1.0.0".to_owned(),
        });
    })
    .unwrap();
    let f_rev = inst
        .review(SAMPLE_PKG, pkg_files("com.example.file", "1.0.0", ""), None)
        .unwrap();
    inst.install(&f_rev, false).unwrap();

    let _ = ctrl.evaluate_update(&inst, "com.example.kept", true, |l, v| {
        let lv = l.versions.iter().find(|x| x.version == v).unwrap();
        Ok(inst
            .review_listed(
                listed_pkg_files(l, v, r#","permissions":{"background":"x"}"#),
                l,
                lv,
                false,
            )
            .unwrap())
    });
    ctrl.keep_current_version("com.example.kept");

    let res = ctrl
        .update_all(&inst, |l, v| {
            let lv = l.versions.iter().find(|x| x.version == v).unwrap();
            let extra = if l.id == "com.example.more" && v == "1.1.0" {
                r#","permissions":{"background":"more"}"#
            } else {
                ""
            };
            Ok(inst
                .review_listed(listed_pkg_files(l, v, extra), l, lv, false)
                .unwrap())
        })
        .unwrap();
    assert_eq!(
        res["com.example.clean"],
        UpdateAction::Installed("1.1.0".into())
    );
    assert_eq!(
        res["com.example.more"],
        UpdateAction::HeldForConsent("1.1.0".into())
    );
    assert_eq!(
        res["com.example.kept"],
        UpdateAction::SkippedKept("1.1.0".into())
    );
    assert_eq!(
        res["com.example.revoked"],
        UpdateAction::SkippedRevoked("com.example.revoked".into())
    );
    assert_eq!(
        res["com.example.file"],
        UpdateAction::SkippedFileInstall("com.example.file".into())
    );

    let p_newer = mk("com.example.more", &["1.2.0", "1.1.0", "1.0.0"], "");
    mount_index(&transport, &market, 2, &p_newer);
    ctrl.refresh(&transport).unwrap();
    let res2 = ctrl
        .update_all(&inst, |l, v| {
            let lv = l.versions.iter().find(|x| x.version == v).unwrap();
            Ok(inst
                .review_listed(listed_pkg_files(l, v, ""), l, lv, false)
                .unwrap())
        })
        .unwrap();
    assert_eq!(
        res2["com.example.more"],
        UpdateAction::Installed("1.2.0".into())
    );
}

// parity: PluginMarketplaceTest::rollBackStaysUntilUndone
#[test]
fn roll_back_stays_until_undone() {
    let root = TempDir::new("mp_rollback");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let v1 = ver_json(
        "1.0.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.0.hikariplugin"),
        "",
    );
    let v2 = ver_json(
        "1.1.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.1.hikariplugin"),
        "",
    );
    let p = plugin_entry(
        "com.example.rb",
        "ana",
        &author.public_key_line(),
        &format!("{v2},{v1}"),
        "",
    );
    mount_index(&transport, &market, 2, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.rb").unwrap();
    install_listed_plugin(&inst, &listing, "1.0.0", "");
    install_listed_plugin(&inst, &listing, "1.1.0", "");

    let left = inst.roll_back("com.example.rb", true).unwrap();
    assert_eq!(left, "1.1.0");
    assert_eq!(inst.registry().unwrap()["com.example.rb"].version, "1.0.0");
    ctrl.mark_rolled_back("com.example.rb", &left);
    assert_eq!(ctrl.available_update_count(&inst.registry().unwrap()), 0);

    ctrl.clear_rollback_pin("com.example.rb");
    assert_eq!(ctrl.available_update_count(&inst.registry().unwrap()), 1);
}

// parity: PluginMarketplaceTest::aRevokedVersionIsTurnedOffAndTheLastGoodOneOffered
#[test]
fn a_revoked_version_is_turned_off_and_the_last_good_one_offered() {
    let root = TempDir::new("mp_revoke");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let v_bad = ver_json(
        "1.1.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.1.hikariplugin"),
        r#","revoked":{"reason":"memory bug","date":"2026-11-03"}"#,
    );
    let v_good = ver_json(
        "1.0.0",
        1,
        SAMPLE_PKG,
        &format!("{BASE_URL}/p/1.0.hikariplugin"),
        "",
    );
    let p = plugin_entry(
        "com.example.rev",
        "ana",
        &author.public_key_line(),
        &format!("{v_bad},{v_good}"),
        "",
    );
    mount_index(&transport, &market, 2, &p);
    let mut ctrl = make_ctrl(&root);
    ctrl.refresh(&transport).unwrap();
    let listing = ctrl.localized_listing("com.example.rev").unwrap();
    install_listed_plugin(&inst, &listing, "1.1.0", "");

    let offers = ctrl.apply_revocations(&inst);
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].reason, "memory bug");
    assert_eq!(offers[0].last_good_version.as_deref(), Some("1.0.0"));
    assert!(!inst.registry().unwrap()["com.example.rev"].enabled);
}

// parity: PluginMarketplaceTest::aLinkFetchesTheListThenTheListedPackage
// parity: PluginMarketplaceTest::aLinkAlwaysFetchesTheListAgain
// parity: PluginMarketplaceTest::aLinkToTheNewestInstalledVersionOnlyFetchesTheList
// parity: PluginMarketplaceTest::aLinkToAPluginTheListLacksSaysSo
// parity: PluginMarketplaceTest::aLinkWhileTheMarketplaceIsUnreachableSaysSo
// parity: PluginMarketplaceTest::onlyTheLastLinkCounts
// parity: PluginMarketplaceTest::aLinkWithoutAMarketplaceSaysSo
#[test]
fn install_links_cover_fetch_recheck_newest_missing_unreachable_last_wins_and_unconfigured() {
    let root = TempDir::new("mp_links");
    let inst = make_installer(&root);
    let transport = StubTransport::default();
    let market = market_signer();
    let author = author_signer();
    let pkg_url = format!("{BASE_URL}/p/com.example.link/1.0.0.hikariplugin");
    let p = plugin_entry(
        "com.example.link",
        "ana",
        &author.public_key_line(),
        &ver_json("1.0.0", 1, SAMPLE_PKG, &pkg_url, ""),
        "",
    );
    mount_index(&transport, &market, 1, &p);
    transport.set(&pkg_url, SAMPLE_PKG.to_vec());

    let mut ctrl = make_ctrl(&root);
    let outcome = ctrl.open_install_link(
        "hikarisub://plugin/install?id=com.example.link",
        &transport,
        &BTreeMap::new(),
    );
    assert_eq!(
        outcome,
        LinkOutcome::Downloaded {
            id: "com.example.link".to_owned(),
            version: "1.0.0".to_owned(),
        }
    );

    let listing = ctrl.localized_listing("com.example.link").unwrap();
    install_listed_plugin(&inst, &listing, "1.0.0", "");
    let before = transport.requests().len();
    let reg = inst.registry().unwrap();
    assert_eq!(
        ctrl.open_install_link(
            "hikarisub://plugin/install?id=com.example.link",
            &transport,
            &reg
        ),
        LinkOutcome::AlreadyNewest("1.0.0".to_owned())
    );
    assert_eq!(transport.requests().len(), before + 2);

    assert_eq!(
        ctrl.open_install_link(
            "hikarisub://plugin/install?id=com.example.absent",
            &transport,
            &reg
        ),
        LinkOutcome::NotFound("com.example.absent".to_owned())
    );

    ctrl.queue_install_link("hikarisub://plugin/install?id=com.example.absent");
    ctrl.queue_install_link("hikarisub://plugin/install?id=com.example.link");
    assert_eq!(
        ctrl.process_pending_link(&transport, &reg),
        Some(LinkOutcome::AlreadyNewest("1.0.0".to_owned()))
    );

    transport.set_err(format!("{BASE_URL}/index.json"), "network down");
    assert!(matches!(
        ctrl.open_install_link(
            "hikarisub://plugin/install?id=com.example.link",
            &transport,
            &reg
        ),
        LinkOutcome::Unreachable(_)
    ));

    let mut no_mp = MarketplaceController::new(None, market.public, None, 1, "1.0.0");
    assert_eq!(
        no_mp.open_install_link(
            "hikarisub://plugin/install?id=com.example.link",
            &transport,
            &reg
        ),
        LinkOutcome::NoMarketplace
    );
}
