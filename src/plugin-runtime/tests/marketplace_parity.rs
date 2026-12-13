mod common;

use common::TestSigner;
use hikari_minisign::sha256_hex;
use hikari_plugin_runtime::marketplace::{
    IndexRefusalKind as Kind, MarketIndex, OfficialAuthor, read_index,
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
