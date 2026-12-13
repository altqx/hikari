mod common;

use common::{TempDir, TestSigner};
use hikari_minisign::{parse_public_key, sha256_hex};
use hikari_plugin_protocol::manifest::{Manifest, TrustTier};
use hikari_plugin_runtime::marketplace::{
    IndexRefusalKind as Kind, MARKETPLACE_KEY, MarketIndex, OfficialAuthor, in_language,
    listed_manifest_problem, listed_package_problem, load_highest_serial, read_index,
    read_index_texts, revocation, save_highest_serial,
};
use hikari_plugin_runtime::package::this_platform;
use serde_json::{Value, json};

const SAMPLE_PACKAGE: &[u8] = b"a .hikariplugin file";

fn market_signer() -> TestSigner {
    TestSigner::numbered(9)
}

fn author_signer() -> TestSigner {
    TestSigner::numbered(7)
}

fn other_platform() -> &'static str {
    if this_platform() == "linux-x64" {
        "windows-x64"
    } else {
        "linux-x64"
    }
}

fn version_json(number: &str, api: i64, extra: &str) -> String {
    let sha = sha256_hex(SAMPLE_PACKAGE);
    let size = SAMPLE_PACKAGE.len();
    format!(
        r#"{{"version": "{number}", "api": {api}, "tier": "restricted", "name": "Hello", "summary": "Says hello", "license": "MIT", "authors": ["Ana"], "permissions": {{}}, "url": "https://marketplace.hikarisub.org/p/com.example.hello/{number}.hikariplugin", "sha256": "{sha}", "size": {size}, "published": "2026-11-01T10:00:00Z", "readme": "https://example.com/readme.md", "screenshots": [{{"url": "https://example.com/a.png", "caption": "Main", "width": 640, "height": 360}}]{extra}}}"#
    )
}

fn plugin_json(versions: &str, extra: &str) -> String {
    let key = author_signer().public.text();
    format!(
        r#"{{"id": "com.example.hello", "author": "ana", "authorName": "Ana", "repo": "https://github.com/ana/hello", "publicKey": "{key}", "categories": ["Timing"], "versions": [{versions}]{extra}}}"#
    )
}

fn index_json(serial: i64, plugins: &str, format: &str) -> String {
    format!(
        r#"{{"format": {format}, "serial": {serial}, "generated": "2026-11-02T10:00:00Z", "apiVersions": {{"1": "1.0.0", "4": "1.4.0"}}, "featured": ["com.example.hello"], "plugins": [{plugins}]}}"#
    )
}

fn index_comment(serial: i64) -> String {
    format!("file:index.json serial:{serial} generated:2026-11-02T10:00:00Z")
}

fn read_signed(
    json: &str,
    comment: &str,
    highest_seen: i64,
    by: &TestSigner,
) -> Result<MarketIndex, Kind> {
    let market = market_signer();
    let sig = by.sign(json.as_bytes(), comment);
    read_index(json.as_bytes(), &sig, &[market.public], highest_seen).map_err(|e| e.kind)
}

fn sample_index() -> String {
    index_json(
        5,
        &plugin_json(
            &format!(
                "{},{}",
                version_json("1.1.0", 4, ""),
                version_json("1.0.0", 1, "")
            ),
            "",
        ),
        "1",
    )
}

fn per_platform_version(number: &str, platform: &str) -> String {
    let mut v: Value = serde_json::from_str(&version_json(number, 1, "")).unwrap();
    let obj = v.as_object_mut().unwrap();
    obj.remove("url");
    obj.remove("sha256");
    obj.remove("size");
    obj.insert(
        "packages".to_owned(),
        json!({
            platform: {
                "url": "https://example.com/p.hikariplugin",
                "sha256": sha256_hex(SAMPLE_PACKAGE),
                "size": SAMPLE_PACKAGE.len(),
            }
        }),
    );
    v.to_string()
}

fn sample_manifest(id: &str, version: &str, by: &TestSigner) -> Manifest {
    Manifest {
        id: id.to_owned(),
        version: version.to_owned(),
        api: 4,
        public_key: Some(hikari_plugin_protocol::manifest::MinisignPublicKey {
            key_id: u64::from_le_bytes(by.public.id),
            key: by.public.key,
            text: by.public.text(),
        }),
        ..Default::default()
    }
}

// parity: Marketplace.PinsTheMarketplaceKeyNotTheReleaseKey
#[test]
fn pins_the_marketplace_key_not_the_release_key() {
    let key = parse_public_key(MARKETPLACE_KEY).expect("valid pinned marketplace key");
    assert_eq!(key.id_text(), "EF622DD4D472E463");
}

// parity: Marketplace.PinsHikariSubsOwnAuthorKey
#[test]
fn pins_hikari_subs_own_author_key() {
    let official = OfficialAuthor::hikarisub();
    assert_eq!(official.handle, "hikarisub");
    assert_eq!(official.key.id_text(), "C399EBCEA48BCB30");
}

// parity: Marketplace.OnlyTheOfficialKeyMakesAPluginOfficial
#[test]
fn only_the_official_key_makes_a_plugin_official() {
    let stranger = TestSigner::numbered(41);
    let official = OfficialAuthor {
        handle: "hikarisub".to_owned(),
        key: TestSigner::numbered(40).public,
    };
    assert!(official.owns("hikarisub.macro-chains", Some(official.key)));
    assert!(!official.owns("hikarisub.macro-chains", Some(stranger.public)));
    assert!(!official.owns("hikarisub.macro-chains", None));
    assert!(!official.owns("hikarisubs.macro-chains", Some(official.key)));
    assert!(!official.owns("hikari.macro-chains", Some(official.key)));
    assert!(!official.owns("hikarisub", Some(official.key)));
    assert!(!official.owns("com.hikarisub.tools", Some(official.key)));
}

// parity: Marketplace.ReadsASignedIndex
#[test]
fn reads_a_signed_index() {
    let market = market_signer();
    let idx = read_signed(&sample_index(), &index_comment(5), 0, &market).expect("reads");
    assert_eq!(idx.serial, 5);
    assert_eq!(idx.generated, "2026-11-02T10:00:00Z");
    assert_eq!(idx.api_versions.get(&4).map(String::as_str), Some("1.4.0"));
    assert_eq!(idx.featured, vec!["com.example.hello"]);
    let listing = idx.find("com.example.hello").expect("found");
    assert_eq!(listing.public_key, author_signer().public);
    assert_eq!(listing.categories, vec!["Timing"]);
    assert_eq!(listing.versions.len(), 2);
    assert_eq!(listing.versions[0].version, "1.1.0");
    assert_eq!(listing.versions[0].size, SAMPLE_PACKAGE.len() as i64);
    assert_eq!(listing.versions[0].screenshots.len(), 1);
    assert_eq!(listing.versions[0].screenshots[0].caption, "Main");
    assert!(idx.find("com.example.other").is_none());
}

// parity: Marketplace.RefusesAnIndexNotSignedByTheMarketplaceKey
#[test]
fn refuses_an_index_not_signed_by_the_marketplace_key() {
    let market = market_signer();
    let author = author_signer();
    assert_eq!(
        read_signed(&sample_index(), &index_comment(5), 0, &author),
        Err(Kind::Signature)
    );
    let mut data = sample_index().into_bytes();
    let sig = market.sign(&data, &index_comment(5));
    *data.last_mut().unwrap() = b' ';
    assert_eq!(
        read_index(&data, &sig, &[market.public], 0)
            .unwrap_err()
            .kind,
        Kind::Signature
    );
}

// parity: Marketplace.RefusesASignatureForAnotherFileOrSerial
#[test]
fn refuses_a_signature_for_another_file_or_serial() {
    let market = market_signer();
    let idx = sample_index();
    assert_eq!(
        read_signed(&idx, "timestamp:1 file:test.hikariplugin", 0, &market),
        Err(Kind::OtherFile)
    );
    assert_eq!(
        read_signed(&idx, &index_comment(6), 0, &market),
        Err(Kind::OtherFile)
    );
    assert_eq!(
        read_signed(
            &idx,
            "file:index.json serial:5 generated:2026-11-03T10:00:00Z",
            0,
            &market
        ),
        Err(Kind::OtherFile)
    );
}

// parity: Marketplace.RefusesAnIndexOlderThanOneAlreadySeen
#[test]
fn refuses_an_index_older_than_one_already_seen() {
    let market = market_signer();
    let idx = sample_index();
    assert_eq!(
        read_signed(&idx, &index_comment(5), 6, &market),
        Err(Kind::Older)
    );
    assert!(read_signed(&idx, &index_comment(5), 5, &market).is_ok());
}

// parity: Marketplace.RefusesAnIndexThatFailsItsSchema
#[test]
fn refuses_an_index_that_fails_its_schema() {
    let market = market_signer();
    assert_eq!(
        read_signed(&index_json(5, "", "2"), &index_comment(5), 0, &market),
        Err(Kind::Malformed)
    );
    assert_eq!(
        read_signed(
            &index_json(
                5,
                &plugin_json(&version_json("1.0.0", 1, r#", "extra": 1"#), ""),
                "1"
            ),
            &index_comment(5),
            0,
            &market
        ),
        Err(Kind::Malformed)
    );
    let bad_api = r#"{"format": 1, "serial": 5, "generated": "2026-11-02T10:00:00Z", "apiVersions": {"x": "1.0.0"}, "featured": [], "plugins": []}"#;
    assert_eq!(
        read_signed(bad_api, &index_comment(5), 0, &market),
        Err(Kind::Malformed)
    );
    assert_eq!(
        read_signed("not json", &index_comment(5), 0, &market),
        Err(Kind::Malformed)
    );
}

// parity: Marketplace.NewestSkipsRevokedVersionsAndOnesThisApiCannotRun
#[test]
fn newest_skips_revoked_versions_and_ones_this_api_cannot_run() {
    let market = market_signer();
    let revoked = r#", "revoked": {"reason": "Leaked a token"}"#;
    let idx = read_signed(
        &index_json(
            5,
            &plugin_json(
                &format!(
                    "{},{},{}",
                    version_json("1.2.0", 1, revoked),
                    version_json("1.1.0", 4, ""),
                    version_json("1.0.0", 1, "")
                ),
                "",
            ),
            "1",
        ),
        &index_comment(5),
        0,
        &market,
    )
    .expect("reads");
    let listing = &idx.plugins[0];
    assert_eq!(listing.newest(4).unwrap().version, "1.1.0");
    assert_eq!(listing.newest(1).unwrap().version, "1.0.0");
    assert_eq!(
        listing.versions[0].revoked.as_ref().unwrap().reason,
        "Leaked a token"
    );

    let whole_revoked = read_signed(
        &index_json(5, &plugin_json(&version_json("1.0.0", 1, ""), revoked), "1"),
        &index_comment(5),
        0,
        &market,
    )
    .expect("reads");
    assert!(whole_revoked.plugins[0].revoked.is_some());
    assert!(whole_revoked.plugins[0].newest(4).is_none());
}

// parity: Marketplace.AVersionWithPackagesPerPlatformTakesThisComputersOne
#[test]
fn a_version_with_packages_per_platform_takes_this_computers_one() {
    let market = market_signer();
    let idx = read_signed(
        &index_json(
            5,
            &plugin_json(
                &format!(
                    "{},{}",
                    per_platform_version("1.1.0", other_platform()),
                    per_platform_version("1.0.0", this_platform())
                ),
                "",
            ),
            "1",
        ),
        &index_comment(5),
        0,
        &market,
    )
    .expect("reads");
    let listing = &idx.plugins[0];
    assert!(!listing.versions[0].for_this_computer);
    assert!(listing.versions[0].url.is_empty());
    let newest = listing.newest(1).expect("has one");
    assert_eq!(newest.version, "1.0.0");
    assert_eq!(newest.url, "https://example.com/p.hikariplugin");
    assert_eq!(newest.size, SAMPLE_PACKAGE.len() as i64);

    let none_here = read_signed(
        &index_json(
            5,
            &plugin_json(&per_platform_version("1.0.0", other_platform()), ""),
            "1",
        ),
        &index_comment(5),
        0,
        &market,
    )
    .expect("reads");
    assert!(none_here.plugins[0].newest(1).is_none());
}

// parity: Marketplace.AVersionHasOnePackageOrPackagesPerPlatformNotBoth
#[test]
fn a_version_has_one_package_or_packages_per_platform_not_both() {
    let market = market_signer();
    let mut both: Value =
        serde_json::from_str(&per_platform_version("1.0.0", this_platform())).unwrap();
    let obj = both.as_object_mut().unwrap();
    obj.insert(
        "url".to_owned(),
        Value::String("https://example.com/direct.hikariplugin".to_owned()),
    );
    obj.insert(
        "sha256".to_owned(),
        Value::String(sha256_hex(SAMPLE_PACKAGE)),
    );
    obj.insert("size".to_owned(), json!(SAMPLE_PACKAGE.len()));
    assert_eq!(
        read_signed(
            &index_json(5, &plugin_json(&both.to_string(), ""), "1"),
            &index_comment(5),
            0,
            &market
        ),
        Err(Kind::Malformed)
    );

    let mut neither: Value =
        serde_json::from_str(&per_platform_version("1.0.0", this_platform())).unwrap();
    neither.as_object_mut().unwrap().remove("packages");
    assert_eq!(
        read_signed(
            &index_json(5, &plugin_json(&neither.to_string(), ""), "1"),
            &index_comment(5),
            0,
            &market
        ),
        Err(Kind::Malformed)
    );
}

// parity: Marketplace.ARevocationNamesTheVersionToOfferInstead
#[test]
fn a_revocation_names_the_version_to_offer_instead() {
    let market = market_signer();
    let revoked = r#", "revoked": {"reason": "Broken"}"#;
    let idx = read_signed(
        &index_json(
            5,
            &plugin_json(
                &format!(
                    "{},{},{}",
                    version_json("1.2.0", 1, revoked),
                    version_json("1.1.0", 4, ""),
                    version_json("1.0.0", 1, "")
                ),
                "",
            ),
            "1",
        ),
        &index_comment(5),
        0,
        &market,
    )
    .expect("reads");
    let listing = &idx.plugins[0];
    assert!(revocation(listing, "1.0.0", 1).is_none());
    let rev = revocation(listing, "1.2.0", 1).expect("revoked");
    assert_eq!(rev.reason, "Broken");
    assert_eq!(rev.last_good, "1.0.0");
    let rev4 = revocation(listing, "1.2.0", 4).expect("revoked");
    assert_eq!(rev4.last_good, "1.1.0");
}

// parity: Marketplace.ADownloadMustMatchTheListedSizeAndHash
#[test]
fn a_download_must_match_the_listed_size_and_hash() {
    let market = market_signer();
    let idx = read_signed(&sample_index(), &index_comment(5), 0, &market).expect("reads");
    let listed = &idx.plugins[0].versions[0];
    assert!(listed_package_problem(listed, SAMPLE_PACKAGE).is_none());
    assert!(listed_package_problem(listed, b"short").is_some());
    let mut tampered = SAMPLE_PACKAGE.to_vec();
    tampered[0] ^= 1;
    assert!(listed_package_problem(listed, &tampered).is_some());
}

// parity: Marketplace.APackageMustBeTheListedPluginSignedByTheListedKey
#[test]
fn a_package_must_be_the_listed_plugin_signed_by_the_listed_key() {
    let market = market_signer();
    let author = author_signer();
    let other = TestSigner::numbered(33);
    let idx = read_signed(&sample_index(), &index_comment(5), 0, &market).expect("reads");
    let listing = &idx.plugins[0];
    let listed = &listing.versions[0];

    let good = sample_manifest("com.example.hello", "1.1.0", &author);
    assert!(listed_manifest_problem(listing, listed, &good, None).is_none());
    assert!(listed_manifest_problem(listing, listed, &good, Some(author.public)).is_none());

    let wrong_id = sample_manifest("com.example.other", "1.1.0", &author);
    assert!(listed_manifest_problem(listing, listed, &wrong_id, None).is_some());

    let wrong_ver = sample_manifest("com.example.hello", "1.0.0", &author);
    assert!(listed_manifest_problem(listing, listed, &wrong_ver, None).is_some());

    let mut wrong_tier = good.clone();
    wrong_tier.tier = TrustTier::Unrestricted;
    assert!(listed_manifest_problem(listing, listed, &wrong_tier, None).is_some());

    let wrong_key = sample_manifest("com.example.hello", "1.1.0", &other);
    assert!(listed_manifest_problem(listing, listed, &wrong_key, None).is_some());

    assert!(listed_manifest_problem(listing, listed, &good, Some(other.public)).is_some());
}

// parity: Marketplace.KeepsTheHighestSerialSeen
#[test]
fn keeps_the_highest_serial_seen() {
    let dir = TempDir::new("serial");
    let file = dir.path.join("marketplace.json");
    assert_eq!(load_highest_serial(&file), 0);
    assert!(save_highest_serial(&file, 12));
    assert_eq!(load_highest_serial(&file), 12);
}

// parity: MarketplaceTexts.ReadsTheTextsSignedForTheIndexsSerial
#[test]
fn reads_the_texts_signed_for_the_indexs_serial() {
    let market = market_signer();
    let author = author_signer();
    let body = r#"{"format": 1, "serial": 5, "generated": "2026-11-02T10:00:00Z", "plugins": {"com.example.hello": {"1.1.0": {"ko": {"/name": "안녕"}}}}}"#;
    let comment = "file:index-i18n.json serial:5 generated:2026-11-02T10:00:00Z";
    let sig = market.sign(body.as_bytes(), comment);
    assert!(read_index_texts(body.as_bytes(), &sig, &[market.public], 5).is_some());
    assert!(read_index_texts(body.as_bytes(), &sig, &[market.public], 6).is_none());
    let bad_sig = author.sign(body.as_bytes(), comment);
    assert!(read_index_texts(body.as_bytes(), &bad_sig, &[market.public], 5).is_none());
}

// parity: MarketplaceTexts.TheLocaleOverridesTheLanguageOverEnglish
#[test]
fn the_locale_overrides_the_language_over_english() {
    let market = market_signer();
    let idx = read_signed(&sample_index(), &index_comment(5), 0, &market).expect("reads");
    let listed = idx.plugins[0].versions[0].clone();
    let body = r#"{"format": 1, "serial": 5, "generated": "2026-11-02T10:00:00Z", "plugins": {"com.example.hello": {"1.1.0": {"pt": {"/name": "Olá", "/summary": "Diz olá"}, "pt_BR": {"/summary": "Fala olá"}}}}}"#;
    let comment = "file:index-i18n.json serial:5 generated:2026-11-02T10:00:00Z";
    let sig = market.sign(body.as_bytes(), comment);
    let texts = read_index_texts(body.as_bytes(), &sig, &[market.public], 5).expect("reads");

    let br = in_language(listed.clone(), "com.example.hello", &texts, "pt_BR");
    assert_eq!(br.name, "Olá");
    assert_eq!(br.summary, "Fala olá");

    let en = in_language(listed, "com.example.hello", &texts, "");
    assert_eq!(en.name, "Hello");
    assert_eq!(en.summary, "Says hello");
}

// parity: MarketplaceTexts.OnlyTextPointersApply
#[test]
fn only_text_pointers_apply() {
    let market = market_signer();
    let idx = read_signed(&sample_index(), &index_comment(5), 0, &market).expect("reads");
    let mut listed = idx.plugins[0].versions[0].clone();
    listed.permissions = json!({
        "background": "Runs in background",
        "network": { "hosts": ["api.example.com"], "reason": "Fetches data" },
        "files": [{ "id": "out", "title": "Out", "reason": "Writes files" }]
    });
    let body = r#"{"format": 1, "serial": 5, "generated": "2026-11-02T10:00:00Z", "plugins": {"com.example.hello": {"1.1.0": {"fr": {"/name": "Bonjour", "/version": "9.9.9", "/url": "https://evil.test", "/screenshots/0/caption": "Principal", "/permissions/background": "Arrière-plan", "/permissions/network/reason": "Réseau", "/permissions/files/0/title": "Sortie", "/permissions/files/0/reason": "Écrit"}}}}}"#;
    let comment = "file:index-i18n.json serial:5 generated:2026-11-02T10:00:00Z";
    let sig = market.sign(body.as_bytes(), comment);
    let texts = read_index_texts(body.as_bytes(), &sig, &[market.public], 5).expect("reads");

    let fr = in_language(listed, "com.example.hello", &texts, "fr");
    assert_eq!(fr.name, "Bonjour");
    assert_eq!(fr.version, "1.1.0");
    assert_eq!(fr.screenshots[0].caption, "Principal");
    assert_eq!(fr.permissions["background"], "Arrière-plan");
    assert_eq!(fr.permissions["network"]["reason"], "Réseau");
    assert_eq!(fr.permissions["files"][0]["title"], "Sortie");
    assert_eq!(fr.permissions["files"][0]["reason"], "Écrit");
}

#[test]
fn marketplace_parses_min_hikari_and_filters_incompatible_versions() {
    let market = market_signer();
    let idx_text = index_json(
        5,
        &plugin_json(
            &format!(
                "{},{}",
                version_json("1.1.0", 1, r#", "hikari": ">=2.0.0""#),
                version_json("1.0.0", 1, "")
            ),
            "",
        ),
        "1",
    );

    let idx = read_signed(&idx_text, &index_comment(5), 0, &market).expect("reads index");
    let listing = &idx.plugins[0];
    let latest = &listing.versions[0];
    assert_eq!(
        latest
            .required_hikari_version(&idx.api_versions)
            .map(|v| v.to_string()),
        Some("2.0.0".to_owned())
    );
    assert_eq!(
        listing.versions[1]
            .required_hikari_version(&idx.api_versions)
            .map(|v| v.to_string()),
        Some("1.0.0".to_owned())
    );
    assert_eq!(
        latest.needs_newer_hikari("1.4.0").map(|v| v.to_string()),
        Some("2.0.0".to_owned())
    );
    assert_eq!(
        listing
            .newest_for_app(1, "1.4.0")
            .map(|v| v.version.as_str()),
        Some("1.0.0")
    );
    assert_eq!(
        listing
            .newest_for_app(1, "2.0.0")
            .map(|v| v.version.as_str()),
        Some("1.1.0")
    );

    let bad_text = index_json(
        5,
        &plugin_json(
            &version_json("1.1.0", 1, r#", "hikari": ">=0.1.0-beta.8""#),
            "",
        ),
        "1",
    );
    let err = read_signed(&bad_text, &index_comment(5), 0, &market)
        .expect_err("pre-release hikari requirement must fail index schema");
    assert_eq!(
        err,
        hikari_plugin_runtime::marketplace::IndexRefusalKind::Malformed
    );
}

// parity: ShellTest::onlyTheOfficialKeyEarnsTheByHikariSubBadge
#[test]
fn only_the_official_key_earns_the_by_hikari_sub_badge() {
    let key_a = TestSigner::numbered(71);
    let key_b = TestSigner::numbered(72);

    let default_official = OfficialAuthor::hikarisub();
    assert!(!default_official.owns("hikarisub.macro-chains", Some(key_b.public)));
    assert!(!default_official.owns("com.example.glossary", Some(key_a.public)));
    assert!(!default_official.owns("com.example.hello", Some(key_a.public)));

    let official_hikarisub = OfficialAuthor {
        handle: "hikarisub".to_owned(),
        key: key_b.public,
    };
    assert!(official_hikarisub.owns("hikarisub.macro-chains", Some(key_b.public)));
    assert!(!official_hikarisub.owns("com.example.glossary", Some(key_b.public)));
    assert!(!official_hikarisub.owns("com.example.glossary", Some(key_a.public)));
    assert!(!official_hikarisub.owns("com.example.hello", Some(key_a.public)));

    let official_com = OfficialAuthor {
        handle: "com".to_owned(),
        key: key_a.public,
    };
    assert!(official_com.owns("com.example.hello", Some(key_a.public)));
    assert!(!official_com.owns("com.example.hello", Some(key_b.public)));
    assert!(!official_com.owns("hikarisub.macro-chains", Some(key_b.public)));
}
