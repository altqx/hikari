#![forbid(unsafe_code)]

use hikari_minisign::{PublicKey, parse_public_key, sha256_hex};
use hikari_settings::{SettingValue, Settings};
use hikari_updates::{
    BoxedStorage, CheckEvent, DownloadOutcome, InstallerState, OfferKind, PackageInfo, PackageKind,
    UpdateChecker, UpdateEnvironment, UpdateFeed,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-updates-checker-{}-{n}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if raw.starts_with('/') {
        format!("file://{raw}")
    } else {
        format!("file:///{raw}")
    }
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn signer_key() -> PublicKey {
    parse_public_key(&fs::read_to_string(fixture_dir().join("signer.pub")).unwrap()).unwrap()
}

fn write_bytes(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn make_feed(root: &Path, name: &str, json: &[u8]) -> UpdateFeed {
    let base = root.join(name);
    write_bytes(&base.join("releases.json"), json);
    UpdateFeed::local(file_url(&base), vec![signer_key()])
}

fn linux_env(kind: PackageKind, cache: &Path) -> UpdateEnvironment {
    UpdateEnvironment {
        package: PackageInfo {
            kind,
            app_image: None,
            aur_channel: None,
        },
        cache_dir: cache.to_string_lossy().into_owned(),
        glibc_version: "2.39".into(),
        pkexec: "/bin/false".into(),
        windows: false,
        ..UpdateEnvironment::default()
    }
}

fn publish_fixture(
    root: &Path,
    feed_name: &str,
    version: &str,
    fixture_stem: Option<&str>,
    include_sig: bool,
) -> (Value, Vec<u8>) {
    let deb_bytes = format!("deb package {version}").into_bytes();
    let app_bytes = format!("appimage {version}").into_bytes();
    let deb_name = format!("hikarisub-{version}-linux-amd64.deb");
    let app_name = format!("HikariSub-{version}-linux-x86_64.AppImage");
    let dir = root
        .join(feed_name)
        .join("download")
        .join(format!("v{version}"));
    write_bytes(&dir.join(&deb_name), &deb_bytes);
    write_bytes(&dir.join(&app_name), &app_bytes);
    let mut assets = vec![
        json!({
            "name": deb_name,
            "size": deb_bytes.len() as i64,
            "digest": format!("sha256:{}", sha256_hex(&deb_bytes))
        }),
        json!({
            "name": app_name,
            "size": app_bytes.len() as i64,
            "digest": format!("sha256:{}", sha256_hex(&app_bytes))
        }),
    ];
    if let Some(stem) = fixture_stem {
        let mbytes = fs::read(fixture_dir().join(format!("{stem}.json"))).unwrap();
        write_bytes(&dir.join("hikarisub-update.json"), &mbytes);
        assets.push(json!({
            "name": "hikarisub-update.json",
            "size": mbytes.len() as i64,
            "digest": ""
        }));
        if include_sig {
            let sbytes = fs::read(fixture_dir().join(format!("{stem}.json.minisig"))).unwrap();
            write_bytes(&dir.join("hikarisub-update.json.minisig"), &sbytes);
            assets.push(json!({
                "name": "hikarisub-update.json.minisig",
                "size": sbytes.len() as i64,
                "digest": ""
            }));
        }
    }
    let release = json!({
        "tag_name": format!("v{version}"),
        "name": format!("HikariSub {version}"),
        "draft": false,
        "prerelease": version.contains('-'),
        "body": format!("Notes {version}"),
        "html_url": "https://example.invalid/not-used",
        "assets": assets
    });
    (release, deb_bytes)
}

const K_FEED: &[u8] = br#"[
  {"tag_name": "v0.3.0", "name": "Draft", "draft": true, "prerelease": false, "html_url": "d", "body": ""},
  {"tag_name": "v0.1.1", "name": "Old", "draft": false, "prerelease": false, "html_url": "o", "body": ""},
  {"tag_name": "v0.2.0-rc.1", "name": "RC", "draft": false, "prerelease": false, "html_url": "rc", "body": ""},
  {"tag_name": "v0.1.5", "name": "Flagged", "draft": false, "prerelease": true, "html_url": "f", "body": ""},
  {"tag_name": "v0.1.2", "name": null, "draft": false, "prerelease": false,
   "html_url": "https://example.invalid/r/0.1.2", "body": "Fixes"}
]"#;

// parity: UpdateCheckerTest::reportsANewerStableReleaseOrAPrerelease
#[test]
fn update_checker_reports_a_newer_stable_release_or_a_prerelease() {
    let dir = TempDir::new("newer");
    let feed = make_feed(dir.path(), "feed", K_FEED);
    let mut checker =
        UpdateChecker::with_folder(None, feed.clone(), "0.1.0", UpdateEnvironment::default());
    let CheckEvent::Available { offer, .. } = checker.check_now() else {
        panic!("expected Available");
    };
    assert_eq!(offer.tag, "v0.1.2");
    assert_eq!(offer.name, "v0.1.2");
    assert_eq!(offer.notes, "Fixes");
    assert_eq!(offer.url, format!("{}v0.1.2", feed.page_base));
    assert_eq!(offer.offer, OfferKind::Notify);

    checker.set_stable_only(false);
    let CheckEvent::Available { offer, .. } = checker.check_now() else {
        panic!("expected Available prerelease");
    };
    assert_eq!(offer.tag, "v0.2.0-rc.1");
    assert!(offer.prerelease);
    assert_eq!(checker.version_label(), "0.1.0 (portable)");
    assert!(!checker.installs_updates());
}

// parity: UpdateCheckerTest::upToDateAndFailuresOnlyWhenAsked
#[test]
fn update_checker_up_to_date_and_failures_only_when_asked() {
    let dir = TempDir::new("uptodate");
    let mut current = UpdateChecker::with_folder(
        None,
        make_feed(dir.path(), "feed", K_FEED),
        "0.1.2",
        UpdateEnvironment::default(),
    );
    assert_eq!(
        current.check_now(),
        CheckEvent::Current { interactive: true }
    );

    let missing_feed = UpdateFeed::local(file_url(&dir.path().join("missing")), vec![]);
    let mut offline =
        UpdateChecker::with_folder(None, missing_feed, "0.1.0", UpdateEnvironment::default());
    assert_eq!(
        offline.check_now(),
        CheckEvent::Failed { interactive: true }
    );

    let mut garbage = UpdateChecker::with_folder(
        None,
        make_feed(dir.path(), "garbage", br#"{"message": "rate limited"}"#),
        "0.1.0",
        UpdateEnvironment::default(),
    );
    assert_eq!(
        garbage.check_now(),
        CheckEvent::Current { interactive: true }
    );
    assert_eq!(garbage.last_list_read(), Some(false));

    let mut malformed = UpdateChecker::with_folder(
        None,
        make_feed(dir.path(), "malformed", br#"[null, {"tag_name": 7}]"#),
        "0.1.0",
        UpdateEnvironment::default(),
    );
    assert_eq!(
        malformed.check_now(),
        CheckEvent::Current { interactive: true }
    );
    assert_eq!(malformed.last_list_read(), Some(false));

    let mut untagged = UpdateChecker::with_folder(
        None,
        make_feed(dir.path(), "untagged", br#"[{"tag_name": ""}]"#),
        "0.1.0",
        UpdateEnvironment::default(),
    );
    let _ = untagged.check_now();
    assert_eq!(untagged.last_list_read(), Some(false));
}

// parity: UpdateCheckerTest::automaticCheckFollowsTheOptionAndTheSchedule
#[test]
fn update_checker_automatic_check_follows_the_option_and_the_schedule() {
    let dir = TempDir::new("schedule");
    let settings_file = dir.path().join("settings-dir");
    let missing = UpdateFeed::local(file_url(&dir.path().join("missing")), vec![]);
    let mut checker = UpdateChecker::with_folder(
        Some(&settings_file),
        missing,
        "0.1.0",
        UpdateEnvironment::default(),
    );
    assert!(!checker.auto_check());
    assert!(checker.stable_only());
    assert!(checker.auto_install());
    assert!(checker.check_on_startup().is_none());

    checker.set_auto_check(true);
    let before = epoch_now();
    assert_eq!(checker.check_on_startup(), Some(CheckEvent::Silent));
    assert!(checker.next_check() >= before + 24 * 60 * 60);
    assert!(checker.check_on_startup().is_none());

    checker.remind_in_a_week();
    assert!(checker.next_check() >= before + 7 * 24 * 60 * 60);
    checker.set_auto_install(false);

    let again = UpdateChecker::with_folder(
        Some(&settings_file),
        UpdateFeed::local("file:///unused/", vec![]),
        "0.1.0",
        UpdateEnvironment::default(),
    );
    assert!(again.auto_check());
    assert!(!again.auto_install());
    assert_eq!(again.next_check(), checker.next_check());

    let feed = make_feed(dir.path(), "feed", K_FEED);
    let mut due = UpdateChecker::with_folder(
        Some(&settings_file),
        feed.clone(),
        "0.1.0",
        UpdateEnvironment::default(),
    );
    due.set_next_check(0);
    let version = match due.check_on_startup() {
        Some(CheckEvent::Available {
            offer,
            interactive: false,
        }) => offer.version,
        other => panic!("expected Available(false), got {other:?}"),
    };
    assert!(!version.is_empty());
    due.skip_version(&version);

    let skip_cache = dir.path().join("cache-skip");
    let mut skipping = UpdateChecker::with_folder(
        Some(&settings_file),
        feed.clone(),
        "0.1.0",
        linux_env(PackageKind::Deb, &skip_cache),
    );
    assert_eq!(skipping.skipped_version(), version);
    skipping.set_next_check(0);
    let skipped_at = epoch_now();
    assert_eq!(skipping.check_on_startup(), Some(CheckEvent::Silent));
    assert!(skipping.next_check() >= skipped_at + 24 * 60 * 60);
    assert_eq!(skipping.installer().state(), InstallerState::Idle);

    let CheckEvent::Available { offer, .. } = skipping.check_now() else {
        panic!("interactive check ignores skipped version");
    };
    assert_eq!(offer.version, version);

    skipping.skip_version("");
    let mut offered = UpdateChecker::with_folder(
        Some(&settings_file),
        feed,
        "0.1.0",
        UpdateEnvironment::default(),
    );
    assert!(offered.skipped_version().is_empty());
    offered.set_next_check(0);
    let Some(CheckEvent::Available { offer, .. }) = offered.check_on_startup() else {
        panic!("expected Available after clearing skip");
    };
    assert_eq!(offer.version, version);
}

// parity: UpdateCheckerTest::manifestsChooseTheReleaseAndItsPackage
#[test]
fn update_checker_manifests_choose_the_release_and_its_package() {
    let dir = TempDir::new("manifests");
    let name = "manifests";
    let (legacy_only, _) = publish_fixture(dir.path(), name, "0.4.0", Some("v0.4.0-legacy"), true);
    let (broken, _) = publish_fixture(dir.path(), name, "0.3.0", Some("v0.3.0"), true);
    write_bytes(
        &dir.path()
            .join(name)
            .join("download/v0.3.0/hikarisub-update.json"),
        br#"{"schema": 1, "version": "#,
    );
    let (wanted, wanted_deb) = publish_fixture(dir.path(), name, "0.2.0", Some("v0.2.0"), true);
    let (older, _) = publish_fixture(dir.path(), name, "0.1.5", Some("v0.1.5"), true);

    let json = serde_json::to_vec(&json!([older, legacy_only, wanted, broken])).unwrap();
    let feed = make_feed(dir.path(), name, &json);
    let cache = dir.path().join("cache-manifests");
    let mut checker =
        UpdateChecker::with_folder(None, feed, "0.1.0", linux_env(PackageKind::Deb, &cache));

    let CheckEvent::Available { offer, .. } = checker.check_now() else {
        panic!("expected Available");
    };
    assert_eq!(offer.tag, "v0.2.0");
    assert_eq!(offer.offer, OfferKind::Install);
    assert_eq!(checker.version_label(), "0.1.0 (deb)");
    assert!(checker.installs_updates());

    assert_eq!(checker.download_offer(), DownloadOutcome::Ready);
    assert_eq!(checker.installer().state(), InstallerState::Ready);
    assert_eq!(checker.installer().ready_version(), "0.2.0");
    let expected_file = format!(
        "{}/deb/0.2.0/hikarisub-0.2.0-linux-amd64.deb",
        cache.display()
    );
    assert_eq!(checker.installer().ready_file(), expected_file);
    assert_eq!(fs::read(&expected_file).unwrap(), wanted_deb);
    assert!(cache.join("pending-deb.json").exists());
}

// parity: UpdateCheckerTest::releasesWithoutManifestAreOnlyNamed
#[test]
fn update_checker_releases_without_manifest_are_only_named() {
    let dir = TempDir::new("fallback");
    let name = "fallback";
    let (plain, _) = publish_fixture(dir.path(), name, "0.2.0", None, false);
    let json = serde_json::to_vec(&json!([plain])).unwrap();
    let feed = make_feed(dir.path(), name, &json);
    let cache = dir.path().join("cache-fallback");
    let mut checker = UpdateChecker::with_folder(
        None,
        feed.clone(),
        "0.1.0",
        linux_env(PackageKind::Deb, &cache),
    );
    let CheckEvent::Available { offer, .. } = checker.check_now() else {
        panic!("expected Available");
    };
    assert_eq!(offer.tag, "v0.2.0");
    assert_eq!(offer.offer, OfferKind::Notify);
    assert_eq!(offer.url, format!("{}v0.2.0", feed.page_base));
    assert_eq!(checker.download_offer(), DownloadOutcome::Ignored);
    assert_eq!(checker.installer().state(), InstallerState::Idle);
    assert!(!cache.join("deb").exists());
}

// parity: UpdateCheckerTest::releasesWithABadOrMissingSignatureAreSkipped
#[test]
fn update_checker_releases_with_a_bad_or_missing_signature_are_skipped() {
    let dir = TempDir::new("signatures");
    let name = "signatures";
    let (replayed, _) = publish_fixture(dir.path(), name, "0.5.0", Some("v0.5.0-replayed"), true);
    let (stranger, _) = publish_fixture(dir.path(), name, "0.4.0", Some("v0.4.0-stranger"), true);
    let (unsigned, _) = publish_fixture(dir.path(), name, "0.3.0", Some("v0.3.0"), false);
    let (tampered, _) = publish_fixture(dir.path(), name, "0.2.5", Some("v0.2.5"), true);
    write_bytes(
        &dir.path()
            .join(name)
            .join("download/v0.2.5/hikarisub-update.json"),
        br#"{"schema":1,"version":"0.2.5","codebase":"qt","offer_to":["qt"],"packages":{}}"#,
    );
    let (good, _) = publish_fixture(dir.path(), name, "0.2.0", Some("v0.2.0"), true);
    let json = serde_json::to_vec(&json!([replayed, stranger, unsigned, tampered, good])).unwrap();
    let feed = make_feed(dir.path(), name, &json);

    let mut checker = UpdateChecker::with_folder(
        None,
        feed.clone(),
        "0.1.0",
        linux_env(PackageKind::Deb, &dir.path().join("cache-sig")),
    );
    let CheckEvent::Available { offer, .. } = checker.check_now() else {
        panic!("expected good release v0.2.0");
    };
    assert_eq!(offer.tag, "v0.2.0");
    assert_eq!(offer.offer, OfferKind::Install);

    let mut untrusting_feed = feed;
    untrusting_feed.keys.clear();
    let mut untrusting = UpdateChecker::with_folder(
        None,
        untrusting_feed,
        "0.1.0",
        linux_env(PackageKind::Deb, &dir.path().join("cache-untrusting")),
    );
    assert_eq!(
        untrusting.check_now(),
        CheckEvent::Current { interactive: true }
    );
}

// parity: UpdateCheckerTest::theOfferFollowsThePackageKind
#[test]
fn update_checker_the_offer_follows_the_package_kind() {
    let dir = TempDir::new("kinds");
    let name = "kinds";
    let (r, _) = publish_fixture(dir.path(), name, "0.2.0", Some("v0.2.0-glibc240"), true);
    let json = serde_json::to_vec(&json!([r])).unwrap();
    let feed = make_feed(dir.path(), name, &json);

    let mut deb = UpdateChecker::with_folder(
        None,
        feed.clone(),
        "0.1.0",
        linux_env(PackageKind::Deb, &dir.path().join("cache-kinds")),
    );
    let CheckEvent::Available { offer, .. } = deb.check_now() else {
        panic!("expected Requirement");
    };
    assert_eq!(offer.offer, OfferKind::Requirement);
    assert_eq!(offer.requirement, "2.40");
    assert!(!offer.requirement_is_os);

    let mut rpm = UpdateChecker::with_folder(
        None,
        feed.clone(),
        "0.1.0",
        linux_env(PackageKind::Rpm, &dir.path().join("cache-kinds")),
    );
    let CheckEvent::Available { offer, .. } = rpm.check_now() else {
        panic!("expected Notify for rpm");
    };
    assert_eq!(offer.offer, OfferKind::Notify);

    let aur_cache = dir.path().join("cache-aur");
    let mut aur = UpdateChecker::with_folder(
        None,
        feed,
        "0.1.0",
        linux_env(PackageKind::Arch, &aur_cache),
    );
    assert!(!aur.installs_updates());
    assert_eq!(aur.version_label(), "0.1.0 (AUR)");
    let CheckEvent::Available { offer, .. } = aur.check_now() else {
        panic!("expected Aur");
    };
    assert_eq!(offer.offer, OfferKind::Aur);

    aur.set_auto_check(true);
    aur.set_next_check(0);
    let Some(CheckEvent::Available { offer, .. }) = aur.check_on_startup() else {
        panic!("expected automatic Aur offer");
    };
    assert_eq!(offer.offer, OfferKind::Aur);
    assert_eq!(aur.installer().state(), InstallerState::Idle);
    assert!(!aur_cache.exists());
}

// parity: UpdateCheckerTest::automaticCheckDownloadsWhenInstallingIsOn
#[test]
fn update_checker_automatic_check_downloads_when_installing_is_on() {
    let dir = TempDir::new("automatic");
    let name = "automatic";
    let (r, _) = publish_fixture(dir.path(), name, "0.2.0", Some("v0.2.0"), true);
    let json = serde_json::to_vec(&json!([r])).unwrap();
    let feed = make_feed(dir.path(), name, &json);

    let cache = dir.path().join("cache-automatic");
    let mut checker = UpdateChecker::with_folder(
        None,
        feed.clone(),
        "0.1.0",
        linux_env(PackageKind::Deb, &cache),
    );
    checker.set_auto_check(true);
    checker.set_next_check(0);
    assert_eq!(checker.check_on_startup(), Some(CheckEvent::Silent));
    assert_eq!(checker.installer().state(), InstallerState::Ready);

    let mut off = UpdateChecker::with_folder(
        None,
        feed,
        "0.1.0",
        linux_env(PackageKind::Deb, &dir.path().join("cache-off")),
    );
    off.set_auto_install(false);
    off.set_auto_check(true);
    off.set_next_check(0);
    let Some(CheckEvent::Available { offer, .. }) = off.check_on_startup() else {
        panic!("expected Available when auto_install is off");
    };
    assert_eq!(offer.offer, OfferKind::Install);
    assert_eq!(off.installer().state(), InstallerState::Idle);
}

// parity: UpdateCheckerTest::releasePagesAreOnlyTheFeedsOwn
#[test]
fn update_checker_release_pages_are_only_the_feeds_own() {
    let github = UpdateFeed::github();
    assert_eq!(
        github.releases_url,
        "https://api.github.com/repos/altqx/hikari/releases?per_page=50"
    );
    assert!(github.paginate);

    let opened = Arc::new(Mutex::new(Vec::<String>::new()));
    let opened_cb = Arc::clone(&opened);
    let env = UpdateEnvironment {
        open_url: Some(Arc::new(move |url| {
            opened_cb.lock().unwrap().push(url.to_owned());
            true
        })),
        ..UpdateEnvironment::default()
    };
    let checker = UpdateChecker::with_folder(None, github, "0.1.0", env);
    assert_eq!(
        checker.release_page_of("0.2.0"),
        "https://github.com/altqx/hikari/releases/tag/v0.2.0"
    );
    assert_eq!(checker.release_page_of("../x"), "");

    assert!(!checker.open_release_page("https://example.invalid/altqx/hikari/releases/tag/v0.2.0"));
    assert!(!checker.open_release_page(""));
    assert!(opened.lock().unwrap().is_empty());

    assert!(checker.open_release_page(&checker.release_page_of("0.2.0")));
    assert_eq!(
        *opened.lock().unwrap(),
        vec!["https://github.com/altqx/hikari/releases/tag/v0.2.0"]
    );
}

// parity: UpdateCheckerTest::aChangeFromAnyWriterIsFollowedAndKept
#[test]
fn update_checker_a_change_from_any_writer_is_followed_and_kept() {
    let dir = TempDir::new("followed");
    let path = dir.path().join("followed-dir");
    let store = Rc::new(RefCell::new(Settings::new(BoxedStorage::file(&path))));
    let checker = UpdateChecker::with_settings(
        Rc::clone(&store),
        UpdateFeed::local("file:///unused/", vec![]),
        "0.1.0",
        UpdateEnvironment::default(),
    );
    checker.set_auto_check(true);
    assert!(checker.auto_check());

    store.borrow_mut().reset("updater.autoCheck");
    assert!(!checker.auto_check());

    let _ = store
        .borrow_mut()
        .set("updater.skippedVersion", SettingValue::Text("0.2.0".into()));
    assert_eq!(checker.skipped_version(), "0.2.0");

    checker.remind_in_a_week();
    assert!(!store.borrow().boolean("updater.autoCheck"));
    assert!(!store.borrow().is_set("updater.autoCheck"));
    assert_eq!(store.borrow().text("updater.skippedVersion"), "0.2.0");
}
