#![forbid(unsafe_code)]

use hikari_settings::{SettingValue, Settings};
use hikari_updates::{
    BoxedStorage, CheckEvent, MAX_WHATS_NEW_CACHE_BYTES, PackageInfo, PackageKind, ReleaseEntry,
    UpdateChecker, UpdateEnvironment, UpdateFeed, WhatsNew, WhatsNewState,
};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-updates-wn-{}-{n}-{name}",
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

fn recorded_list() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/github-releases/releases.json");
    fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn epoch_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn cache_of(root: &Path) -> PathBuf {
    root.join("cache/whats-new.json")
}

fn cache_in(root: &Path) -> Value {
    fs::read(cache_of(root))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(json!({}))
}

fn set_history(root: &Path, installed: &str, since: &str) {
    let path = cache_of(root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let bytes = serde_json::to_vec(&json!({"installed": installed, "since": since})).unwrap();
    fs::write(path, bytes).unwrap();
}

struct CopyHarness {
    root: PathBuf,
    settings: Rc<RefCell<Settings<BoxedStorage>>>,
    updates: UpdateChecker,
    whats_new: WhatsNew,
}

impl CopyHarness {
    fn start(
        base: &Path,
        name: &str,
        version: &str,
        auto_check: bool,
        online: bool,
        last_version: Option<&str>,
    ) -> Self {
        let root = base.join(name);
        let feed_dir = root.join("feed");
        fs::create_dir_all(&feed_dir).unwrap();
        let list_path = feed_dir.join("releases.json");
        if online {
            fs::write(&list_path, recorded_list()).unwrap();
        } else {
            let _ = fs::remove_file(&list_path);
        }
        if let Some(last) = last_version
            && !cache_of(&root).exists()
        {
            set_history(&root, last, "");
        }
        let settings = Rc::new(RefCell::new(Settings::new(BoxedStorage::file(
            root.join("settings"),
        ))));
        {
            let mut s = settings.borrow_mut();
            let _ = s.set("updater.autoCheck", SettingValue::Bool(auto_check));
            let _ = s.set("updater.nextCheck", SettingValue::Int(epoch_now() + 86_400));
        }
        let feed = UpdateFeed::local(file_url(&feed_dir), vec![]);
        let updates = UpdateChecker::with_settings(
            Rc::clone(&settings),
            feed,
            version,
            UpdateEnvironment::default(),
        );
        let mut whats_new = WhatsNew::new(version, Some(cache_of(&root)));
        whats_new.start(&updates);
        Self {
            root,
            settings,
            updates,
            whats_new,
        }
    }

    fn settle(&mut self) {
        if self.whats_new.state(self.updates.auto_check()) == WhatsNewState::Fetching {
            self.whats_new.fetch_if_needed(&mut self.updates);
        }
    }

    fn versions(&self) -> Vec<String> {
        self.whats_new
            .releases()
            .iter()
            .map(|r| r.version.clone())
            .collect()
    }

    fn state(&self) -> WhatsNewState {
        self.whats_new.state(self.updates.auto_check())
    }

    fn restart(self, base: &Path, version: &str, online: bool) -> Self {
        let name = self
            .root
            .strip_prefix(base)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let auto_check = self.settings.borrow().boolean("updater.autoCheck");
        drop(self);
        Self::start(base, &name, version, auto_check, online, None)
    }
}

// parity: WhatsNewTest::nothingIsFetchedWhileUpdateChecksAreOff
#[test]
fn whats_new_nothing_is_fetched_while_update_checks_are_off() {
    let dir = TempDir::new("off");
    let mut copy = CopyHarness::start(dir.path(), "off", "0.1.3", false, true, Some("0.1.1"));
    assert_eq!(copy.state(), WhatsNewState::Off);
    assert!(copy.whats_new.releases().is_empty());
    assert_eq!(copy.whats_new.since(), "0.1.1");
    assert_eq!(cache_in(&copy.root)["installed"], "0.1.3");
    assert_eq!(cache_in(&copy.root)["since"], "0.1.1");

    copy.whats_new.fetch_if_needed(&mut copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Off);
    assert!(cache_in(&copy.root).get("releases").is_none());

    copy.updates.set_auto_check(true);
    copy.whats_new.on_options_changed(&mut copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Ready);
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);
}

// parity: WhatsNewTest::aFirstStartShowsTheInstalledVersion
#[test]
fn whats_new_a_first_start_shows_the_installed_version() {
    let dir = TempDir::new("first");
    let mut copy = CopyHarness::start(dir.path(), "first", "0.1.3", true, true, None);
    assert_eq!(copy.state(), WhatsNewState::Fetching);
    assert!(copy.whats_new.releases().is_empty());
    copy.settle();
    assert_eq!(copy.state(), WhatsNewState::Ready);
    assert_eq!(copy.versions(), vec!["0.1.3"]);
    assert_eq!(copy.whats_new.since(), "");
    let r = &copy.whats_new.releases()[0];
    assert_eq!(r.name, "HikariSub 0.1.3");
    assert_eq!(r.date, "2026-10-21");
    assert!(!r.prerelease);
    assert!(r.notes.starts_with("## New"));
    assert!(copy.settings.borrow().integer("updater.nextCheck") > epoch_now() + 86_000);
}

// parity: WhatsNewTest::anUpdateShowsTheReleasesSinceTheVersionRunBefore
#[test]
fn whats_new_an_update_shows_the_releases_since_the_version_run_before() {
    let dir = TempDir::new("update");
    let mut copy = CopyHarness::start(dir.path(), "update", "0.1.3", true, true, Some("0.1.1"));
    copy.settle();
    assert_eq!(copy.whats_new.since(), "0.1.1");
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);
    assert_eq!(copy.whats_new.more(), 0);
    assert!(cache_of(&copy.root).exists());

    let copy = copy.restart(dir.path(), "0.1.3", false);
    assert_eq!(copy.state(), WhatsNewState::Ready);
    assert_eq!(copy.whats_new.since(), "0.1.1");
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);

    copy.updates.set_auto_check(false);
    let copy = copy.restart(dir.path(), "0.1.3", false);
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);

    copy.updates.set_auto_check(true);
    let mut copy = copy.restart(dir.path(), "0.1.4", true);
    copy.settle();
    assert_eq!(copy.whats_new.since(), "0.1.3");
    assert_eq!(copy.state(), WhatsNewState::None);
    assert!(copy.whats_new.releases().is_empty());
}

// parity: WhatsNewTest::aDowngradeNamesNoEarlierVersion
#[test]
fn whats_new_a_downgrade_names_no_earlier_version() {
    let dir = TempDir::new("downgrade");
    let mut copy = CopyHarness::start(dir.path(), "downgrade", "0.1.3", true, true, Some("0.2.0"));
    copy.settle();
    assert_eq!(copy.versions(), vec!["0.1.3"]);
    assert_eq!(copy.whats_new.since(), "");
}

// parity: WhatsNewTest::theChannelFollowsTheUpdateChecker
#[test]
fn whats_new_the_channel_follows_the_update_checker() {
    let dir = TempDir::new("channel");
    let mut copy = CopyHarness::start(dir.path(), "channel", "0.1.3", true, true, Some("0.1.1"));
    copy.settle();
    let _ = fs::remove_file(copy.root.join("feed/releases.json"));

    copy.updates.set_stable_only(false);
    copy.whats_new.on_options_changed(&mut copy.updates);
    assert_eq!(
        copy.versions(),
        vec!["0.1.3", "0.1.3-beta.2", "0.1.2", "0.1.2-rc.1"]
    );
    assert!(copy.whats_new.releases()[1].prerelease);

    copy.updates.set_stable_only(true);
    copy.whats_new.on_options_changed(&mut copy.updates);
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);

    copy.updates.set_stable_only(false);
    set_history(&copy.root, "0.1.0", "");
    let mut copy = copy.restart(dir.path(), "0.1.2", true);
    copy.settle();
    assert_eq!(copy.versions(), vec!["0.1.2", "0.1.2-rc.1", "0.1.1"]);
    assert_eq!(copy.whats_new.releases()[2].name, "HikariSub 0.1.1");
}

// parity: WhatsNewTest::offlineWithNothingCachedHidesTheCard
#[test]
fn whats_new_offline_with_nothing_cached_hides_the_card() {
    let dir = TempDir::new("offline");
    let mut copy = CopyHarness::start(dir.path(), "offline", "0.1.3", true, false, Some("0.1.1"));
    copy.settle();
    assert_eq!(copy.state(), WhatsNewState::Failed);
    assert!(copy.whats_new.releases().is_empty());
    assert!(cache_in(&copy.root).get("releases").is_none());

    fs::write(copy.root.join("feed/releases.json"), recorded_list()).unwrap();
    copy.whats_new.fetch_if_needed(&mut copy.updates);
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);
    copy.whats_new.fetch_if_needed(&mut copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Ready);
}

// parity: WhatsNewTest::aListThatDoesNotReadIsAFailedFetch
#[test]
fn whats_new_a_list_that_does_not_read_is_a_failed_fetch() {
    let dir = TempDir::new("garbage");
    let mut copy = CopyHarness::start(dir.path(), "garbage", "0.1.3", true, false, Some("0.1.1"));
    copy.settle();
    let feed = copy.root.join("feed/releases.json");

    fs::write(&feed, br#"{"message": "API rate limit exceeded"}"#).unwrap();
    copy.whats_new.fetch_if_needed(&mut copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Failed);
    assert!(cache_in(&copy.root).get("releases").is_none());

    fs::write(&feed, b"[null]").unwrap();
    copy.whats_new.fetch_if_needed(&mut copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Failed);
    assert!(cache_in(&copy.root).get("releases").is_none());

    let mut copy = copy.restart(dir.path(), "0.1.3", true);
    copy.settle();
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);
}

// parity: WhatsNewTest::aCacheForAnotherRangeIsNotUsed
#[test]
fn whats_new_a_cache_for_another_range_is_not_used() {
    let dir = TempDir::new("stale");
    let mut copy = CopyHarness::start(dir.path(), "stale", "0.1.2", true, true, Some("0.1.1"));
    copy.settle();
    assert_eq!(copy.versions(), vec!["0.1.2"]);

    let mut copy = copy.restart(dir.path(), "0.1.3", false);
    copy.settle();
    assert_eq!(copy.state(), WhatsNewState::Failed);
    assert!(copy.whats_new.releases().is_empty());

    fs::write(cache_of(&copy.root), b"{not json").unwrap();
    let mut copy = copy.restart(dir.path(), "0.1.3", true);
    copy.settle();
    assert_eq!(copy.whats_new.since(), "");
    assert_eq!(copy.versions(), vec!["0.1.3"]);
}

// parity: WhatsNewTest::eachCopyKeepsItsOwnHistory
#[test]
fn whats_new_each_copy_keeps_its_own_history() {
    let dir = TempDir::new("copies");
    let shared = dir.path().join("shared-settings");
    let run = |name: &str, version: &str, online: bool| {
        let root = dir.path().join(name);
        let feed_dir = root.join("feed");
        fs::create_dir_all(&feed_dir).unwrap();
        let list = feed_dir.join("releases.json");
        if online {
            fs::write(&list, recorded_list()).unwrap();
        } else {
            let _ = fs::remove_file(&list);
        }
        let settings = Rc::new(RefCell::new(Settings::new(BoxedStorage::file(&shared))));
        {
            let mut s = settings.borrow_mut();
            let _ = s.set("updater.autoCheck", SettingValue::Bool(true));
            let _ = s.set("updater.nextCheck", SettingValue::Int(epoch_now() + 86_400));
        }
        let mut updates = UpdateChecker::with_settings(
            settings,
            UpdateFeed::local(file_url(&feed_dir), vec![]),
            version,
            UpdateEnvironment::default(),
        );
        let mut wn = WhatsNew::new(version, Some(cache_of(&root)));
        wn.start(&updates);
        wn.fetch_if_needed(&mut updates);
        let versions: Vec<String> = wn.releases().iter().map(|r| r.version.clone()).collect();
        (wn.since().to_owned(), versions)
    };

    set_history(&dir.path().join("package"), "0.1.1", "");
    set_history(&dir.path().join("appimage"), "0.1.1", "");
    let (pkg_since, _) = run("package", "0.1.3", true);
    assert_eq!(pkg_since, "0.1.1");
    let (app_since, app_versions) = run("appimage", "0.1.2", true);
    assert_eq!(app_since, "0.1.1");
    assert_eq!(app_versions, vec!["0.1.2"]);
    let (again_since, again_versions) = run("package", "0.1.3", false);
    assert_eq!(again_since, "0.1.1");
    assert_eq!(again_versions, vec!["0.1.3", "0.1.2"]);
}

// parity: WhatsNewTest::eachCopyHasItsOwnCacheFile
#[test]
fn whats_new_each_copy_has_its_own_cache_file() {
    let file = |kind: PackageKind, executable: &str, app_image: Option<&str>| {
        let env = UpdateEnvironment {
            cache_dir: "/cache".into(),
            package: PackageInfo {
                kind,
                app_image: app_image.map(PathBuf::from),
                aur_channel: None,
            },
            executable: executable.into(),
            windows: false,
            ..UpdateEnvironment::default()
        };
        WhatsNew::cache_file_in(&env)
    };

    let portable = file(PackageKind::Portable, "/home/u/A/hikarisub", None);
    assert!(portable.starts_with("/cache/whats-new-"));
    assert_ne!(
        portable,
        file(PackageKind::Portable, "/home/u/B/hikarisub", None)
    );
    assert_eq!(
        file(PackageKind::Portable, "/home/u/A/hikarisub", None),
        portable
    );

    let image = "/home/u/Apps/HikariSub.AppImage";
    assert_eq!(
        file(
            PackageKind::AppImage,
            "/tmp/.mount_a/usr/bin/hikarisub",
            Some(image)
        ),
        file(
            PackageKind::AppImage,
            "/tmp/.mount_b/usr/bin/hikarisub",
            Some(image)
        )
    );
    assert_ne!(
        file(PackageKind::AppImage, "", Some(image)),
        file(
            PackageKind::AppImage,
            "",
            Some("/home/u/Apps/Other.AppImage")
        )
    );
}

// parity: WhatsNewTest::theCacheStaysWithinWhatItsReaderTakes
#[test]
fn whats_new_the_cache_stays_within_what_its_reader_takes() {
    let releases: Vec<ReleaseEntry> = ["v0.1.3", "v0.1.2", "v0.1.1"]
        .into_iter()
        .map(|tag| ReleaseEntry {
            tag: tag.into(),
            name: format!("HikariSub {}", &tag[1..]),
            notes: "x".repeat(1000),
            ..ReleaseEntry::default()
        })
        .collect();
    let entries = |content: &[u8]| -> Vec<String> {
        let v: Value = serde_json::from_slice(content).unwrap();
        v["releases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                format!(
                    "{}:{}",
                    r["tag"].as_str().unwrap(),
                    r["notes"].as_str().unwrap().len()
                )
            })
            .collect()
    };

    let installed = "0.1.3";
    let since = "0.1.0";
    let all = WhatsNew::cache_content(installed, since, &releases, MAX_WHATS_NEW_CACHE_BYTES);
    assert_eq!(
        entries(&all),
        vec!["v0.1.3:1000", "v0.1.2:1000", "v0.1.1:1000"]
    );

    let two = WhatsNew::cache_content(installed, since, &releases, all.len() - 1);
    assert!(two.len() < all.len());
    assert_eq!(
        entries(&two),
        vec!["v0.1.3:1000", "v0.1.2:1000", "v0.1.1:0"]
    );

    let one = WhatsNew::cache_content(installed, since, &releases, 1500);
    assert!(one.len() <= 1500);
    assert_eq!(entries(&one), vec!["v0.1.3:1000", "v0.1.2:0", "v0.1.1:0"]);
    let one_val: Value = serde_json::from_slice(&one).unwrap();
    assert_eq!(one_val["since"], since);

    let none = WhatsNew::cache_content(installed, since, &releases, 200);
    assert!(none.len() <= 200);
    assert!(entries(&none).len() < 3);

    let mut channels = Vec::new();
    let mut add = |tag: String, prerelease: bool| {
        channels.push(ReleaseEntry {
            tag,
            prerelease,
            notes: "x".repeat(1000),
            ..ReleaseEntry::default()
        });
    };
    add("v0.2.0".into(), false);
    for beta in (1..=12).rev() {
        add(format!("v0.2.0-beta.{beta}"), true);
    }
    add("v0.1.9".into(), false);

    let whole = WhatsNew::cache_content("0.2.0", since, &channels, MAX_WHATS_NEW_CACHE_BYTES);
    let kept = entries(&WhatsNew::cache_content(
        "0.2.0",
        since,
        &channels,
        whole.len() - 1,
    ));
    assert_eq!(kept.len(), 14);
    assert_eq!(kept.last().unwrap(), "v0.1.9:1000");
    assert_eq!(kept[12], "v0.2.0-beta.1:0");
    assert_eq!(kept[10], "v0.2.0-beta.3:1000");
    assert!(WhatsNew::cache_content(installed, since, &releases, 10).is_empty());
}

// parity: WhatsNewTest::aTrimmedCacheKeepsTheEarlierVersionsCount
#[test]
fn whats_new_a_trimmed_cache_keeps_the_earlier_versions_count() {
    let dir = TempDir::new("trimmed");
    let mut copy = CopyHarness::start(dir.path(), "trimmed", "0.1.13", true, false, Some("0.1.0"));
    copy.settle();
    let releases: Vec<ReleaseEntry> = (1..=13)
        .rev()
        .map(|patch| ReleaseEntry {
            tag: format!("v0.1.{patch}"),
            notes: "x".repeat(1000),
            ..ReleaseEntry::default()
        })
        .collect();
    let full = WhatsNew::cache_content("0.1.13", "0.1.0", &releases, MAX_WHATS_NEW_CACHE_BYTES);
    let trimmed = WhatsNew::cache_content("0.1.13", "0.1.0", &releases, full.len() - 2000);
    fs::create_dir_all(cache_of(&copy.root).parent().unwrap()).unwrap();
    fs::write(cache_of(&copy.root), trimmed).unwrap();

    let copy = copy.restart(dir.path(), "0.1.13", false);
    assert_eq!(copy.state(), WhatsNewState::Ready);
    assert_eq!(copy.whats_new.releases().len(), 10);
    assert_eq!(copy.whats_new.more(), 3);
}

// parity: WhatsNewTest::theUpdateCheckAndWhatsNewShareTheList
#[test]
fn whats_new_the_update_check_and_whats_new_share_the_list() {
    let dir = TempDir::new("shared");
    let mut copy = CopyHarness::start(dir.path(), "shared", "0.1.2", true, true, Some("0.1.1"));
    assert_eq!(copy.state(), WhatsNewState::Fetching);

    let CheckEvent::Available { offer, .. } = copy.updates.check_now() else {
        panic!("expected v0.1.3 available");
    };
    assert_eq!(offer.version, "0.1.3");
    assert_eq!(copy.updates.last_list_read(), Some(true));

    copy.whats_new.on_releases_read(true, &copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Ready);
    assert_eq!(copy.versions(), vec!["0.1.2"]);

    let _ = copy.updates.check_now();
    assert_eq!(copy.updates.last_list_read(), Some(true));
}

// parity: WhatsNewTest::aReadDuringACheckPastItsListTakesThatList
#[test]
fn whats_new_a_read_during_a_check_past_its_list_takes_that_list() {
    let dir = TempDir::new("late");
    let mut copy = CopyHarness::start(dir.path(), "late", "0.1.3", false, true, Some("0.1.1"));
    assert_eq!(copy.state(), WhatsNewState::Off);

    let _ = copy.updates.check_now();
    assert_eq!(copy.updates.last_list_read(), Some(true));
    let _ = fs::remove_file(copy.root.join("feed/releases.json"));

    copy.updates.set_auto_check(true);
    copy.whats_new.fetch_if_needed(&mut copy.updates);
    assert_eq!(copy.state(), WhatsNewState::Ready);
    assert_eq!(copy.versions(), vec!["0.1.3", "0.1.2"]);
}

// parity: WhatsNewTest::releaseNotesRenderAsPlainRichText
#[test]
fn whats_new_release_notes_render_as_plain_rich_text() {
    let dir = TempDir::new("render");
    let mut copy = CopyHarness::start(dir.path(), "render", "0.1.3", true, true, None);
    copy.settle();
    let notes = copy.whats_new.releases()[0].notes.clone();
    let muted = "#526170";
    let link = "#145c4c";
    let code = "#edf0f3";

    let html = WhatsNew::render(&notes, muted, link, code);
    assert!(html.contains("Translation mode:"));
    assert!(html.contains("Fixed"));
    for level in 1..=6 {
        assert!(!html.to_ascii_lowercase().contains(&format!("<h{level}")));
    }
    assert!(html.to_ascii_lowercase().contains(muted));
    assert!(html.to_ascii_lowercase().contains(link));
    assert!(html.to_ascii_lowercase().contains(code));
    assert!(html.contains("href=\"https://github.com/altqx/hikari/pull/287\""));
    assert!(html.contains("href=\"https://github.com/altqx/hikari/compare/v0.1.2...v0.1.3\""));
    assert!(!html.to_ascii_lowercase().contains("<img"));
    assert!(html.contains("The karaoke check"));
    assert!(!html.contains("karaoke-check.png"));
    assert!(!html.contains("tracker.gif"));
    assert!(!html.to_ascii_lowercase().contains("<script"));
    assert!(!html.to_ascii_lowercase().contains("&lt;script"));
    assert!(!html.contains("alert(1)"));
    assert!(!html.to_ascii_lowercase().contains("&lt;img"));
    assert!(!html.to_ascii_lowercase().contains("javascript:"));
    assert!(!html.contains("file:///etc/passwd"));
    assert!(html.contains("Run this"));
    assert!(html.contains("AppImage"));
    assert!(!html.to_ascii_lowercase().contains("<body style"));

    let scripted = WhatsNew::render(
        "Keep <SCRIPT type=\"x\">gone()</script> this\n<style>\np { color: red }\n</style >\nand this",
        muted,
        link,
        code,
    );
    assert!(scripted.contains("Keep  this"), "{scripted}");
    assert!(scripted.contains("and this"));
    assert!(!scripted.contains("gone()"));
    assert!(!scripted.contains("color: red"));

    let ticked = WhatsNew::render(
        "A <!-- run `foo` before publishing --> B\n<script>x = `bar`\n`baz`</script> C `kept`",
        muted,
        link,
        code,
    );
    assert!(!ticked.contains("foo"), "{ticked}");
    assert!(!ticked.contains("bar"));
    assert!(!ticked.contains("baz"));
    assert!(ticked.contains("kept"));
    assert!(ticked.contains("C"));

    let fenced = WhatsNew::render(
        "````\n```\n<b>in four</b>\n~~~\n````\n\nUse ``a `<i>tick</i>` here`` and ``two\n<u>lines</u>`` then <s>gone</s> ` lone <q>dropped</q>",
        muted,
        link,
        code,
    );
    assert!(fenced.contains("&lt;b&gt;in four&lt;/b&gt;"), "{fenced}");
    assert!(fenced.contains("&lt;i&gt;tick&lt;/i&gt;"));
    assert!(fenced.contains("&lt;u&gt;lines&lt;/u&gt;"));
    assert!(!fenced.contains("&lt;s&gt;"));
    assert!(fenced.contains("gone"));
    assert!(!fenced.contains("&lt;q&gt;"));
    assert!(fenced.contains("dropped"));

    let indented = WhatsNew::render(
        "Run:\n\n    <b>literal</b> https://example.com/x\n\n- item\n\n    more <i>of it</i>\n",
        muted,
        link,
        code,
    );
    assert!(
        indented.contains("&lt;b&gt;literal&lt;/b&gt;"),
        "{indented}"
    );
    assert!(!indented.contains("href=\"https://example.com/x"));
    assert!(!indented.contains("&lt;i&gt;"));
    assert!(indented.contains("of it"));

    let contained = WhatsNew::render(
        "- item\n\n    ```\n    <b>in item</b>\n\n    https://example.com/y <u>u</u>\n    ```\n\n> ```\n> <i>quoted</i>\n>\n> <s>s</s>\n> ```\n",
        muted,
        link,
        code,
    );
    assert!(
        contained.contains("&lt;b&gt;in item&lt;/b&gt;"),
        "{contained}"
    );
    assert!(contained.contains("&lt;u&gt;u&lt;/u&gt;"));
    assert!(!contained.contains("href=\"https://example.com/y"));
    assert!(contained.contains("&lt;i&gt;quoted&lt;/i&gt;"));
    assert!(contained.contains("&lt;s&gt;s&lt;/s&gt;"));

    let alone = WhatsNew::render("One\n\n<img src=\"x.gif\"> <br>\n\nTwo", muted, link, code);
    assert_eq!(alone.matches("<p").count(), 2, "{alone}");

    let split = WhatsNew::render(
        "Before <script\ntype=\"x\">hidden()</script> after",
        muted,
        link,
        code,
    );
    assert!(!split.contains("hidden()"), "{split}");
    assert!(split.contains("after"));

    let self_closed = WhatsNew::render(
        "Before <script/> after\n\nNext paragraph",
        muted,
        link,
        code,
    );
    assert!(self_closed.contains("Before  after"), "{self_closed}");
    assert!(self_closed.contains("Next paragraph"));

    let escaped = WhatsNew::render(
        "Use \\<video\\> or &lt;audio&gt; or &#60;x&#x3E; but <b>gone</b>, \\\\<i>y</i>\n\n`\\<v\\> &lt;a&gt;` <!-- a --\\> b --> after",
        muted,
        link,
        code,
    );
    assert!(
        escaped.contains("Use &lt;video&gt; or &lt;audio&gt; or &lt;x&gt; but gone, \\y"),
        "{escaped}"
    );
    assert!(escaped.contains("\\&lt;v\\&gt; &amp;lt;a&amp;gt;"));
    assert!(escaped.contains("after"));
    assert!(!escaped.contains(" b "));

    let badge = WhatsNew::render(
        "[![Build status](badge.svg)](https://example.com/build)",
        muted,
        link,
        code,
    );
    assert!(
        badge.contains("href=\"https://example.com/build\""),
        "{badge}"
    );
    assert!(badge.contains("Build status"));

    let badges = WhatsNew::render(
        "[![Use \\<x\\>](b.svg \"t\")](<https://example.com/y> 'u') and `[![a](b.svg)](https://example.com/c)`\n\n```\n[![d](e.svg)](https://example.com/f) \\<g\\>\n```\n",
        muted,
        link,
        code,
    );
    assert!(
        badges.contains("href=\"https://example.com/y\""),
        "{badges}"
    );
    assert!(badges.contains("Use &lt;x&gt;"));
    assert!(badges.contains("[![a](b.svg)](https://example.com/c)"));
    assert!(!badges.contains("href=\"https://example.com/c"));
    assert!(badges.contains("[![d](e.svg)](https://example.com/f) \\&lt;g\\&gt;"));
    assert!(!badges.contains("href=\"https://example.com/f"));

    let parens = WhatsNew::render(
        "[![Build](b_(1).svg)](https://example.com/build_(linux)) and [![Test](t.svg)](https://example.com/t\\(x)",
        muted,
        link,
        code,
    );
    assert!(
        parens.contains("href=\"https://example.com/build_(linux)\""),
        "{parens}"
    );
    assert!(parens.contains("href=\"https://example.com/t(x\""));

    let referenced = WhatsNew::render(
        "[![Build](badge.svg)][build] and [![Test][tbadge]][test] and [![Lint][]][test]\n\n[build]: https://example.com/build\n[test]: https://example.com/test\n[tbadge]: t.svg\n[Lint]: l.svg\n",
        muted,
        link,
        code,
    );
    assert!(
        referenced.contains("href=\"https://example.com/build\""),
        "{referenced}"
    );
    assert!(referenced.contains("href=\"https://example.com/test\""));
    assert!(referenced.contains("Build"));
    assert!(referenced.contains("Test"));
    assert!(referenced.contains("Lint"));
    assert_eq!(
        referenced
            .matches("href=\"https://example.com/test\"")
            .count(),
        2
    );

    let mut many = String::new();
    for i in 0..5000 {
        use std::fmt::Write;
        let _ = write!(
            &mut many,
            "[![b]({i}.svg)](https://example.com/{i}) \\<v\\> &lt;a&gt; "
        );
    }
    let started = Instant::now();
    let many_html = WhatsNew::render(&many, muted, link, code);
    assert!(started.elapsed().as_millis() < 2000);
    assert!(many_html.contains("href=\"https://example.com/4999\""));

    let mut linked = String::new();
    for i in 0..20_000 {
        use std::fmt::Write;
        let _ = write!(
            &mut linked,
            "[![b]({i}.svg)](https://example.com/{i}) \\<{i}\\> "
        );
    }
    let started = Instant::now();
    let linked_html = WhatsNew::render(&linked, muted, link, code);
    assert!(started.elapsed().as_millis() < 2000);
    assert!(linked_html.contains("&lt;19999&gt;"));

    let alts = WhatsNew::render(
        "Before ![Use \\<video\\>](a.png) mid ![x \\<script\\>](b.png) after\n\nNext",
        muted,
        link,
        code,
    );
    assert!(alts.contains("Use &lt;video&gt;"), "{alts}");
    assert!(alts.contains("x &lt;script&gt;"));
    assert!(alts.contains("after"));
    assert!(alts.contains("Next"));

    let closed = WhatsNew::render(
        "<script>const x = `</script>` kept\n\nNext paragraph\n\n<!-- note `-->` after\n\nLast paragraph",
        muted,
        link,
        code,
    );
    assert!(closed.contains("Next paragraph"), "{closed}");
    assert!(closed.contains("Last paragraph"));
    assert!(closed.contains("kept"));
    assert!(closed.contains("after"));
    assert!(!closed.contains("const x"));
    assert!(!closed.contains("note"));

    let declared = WhatsNew::render(
        "A <!DOCTYPE html> B <?xml version=\"1.0\"?> C <![CDATA[x < y]]> D <?php  \necho 1;\n?> E `<?kept?>`",
        muted,
        link,
        code,
    );
    assert!(declared.contains("A  B  C  D"), "{declared}");
    assert!(declared.contains("E"));
    assert!(!declared.contains("&lt;!DOCTYPE"));
    assert!(!declared.contains("xml"));
    assert!(!declared.contains("CDATA"));
    assert!(!declared.contains("x &lt; y"));
    assert!(!declared.contains("echo"));
    assert!(declared.contains("&lt;?kept?&gt;"));

    let wrapped = WhatsNew::render(
        "Text <div\nclass=\"note\"\nid=x>inside</div> more <span  \ntitle=y>z</span>",
        muted,
        link,
        code,
    );
    assert!(wrapped.contains("Text inside more z"), "{wrapped}");
    assert!(!wrapped.contains("class="));
    assert!(!wrapped.contains("title="));

    let wrapped_escaped = WhatsNew::render(
        "Use \\<div\nclass=x> literally, not \\\\<span\ntitle=y>this</span>",
        muted,
        link,
        code,
    );
    assert!(
        wrapped_escaped.contains("Use &lt;div class=x&gt; literally, not \\this"),
        "{wrapped_escaped}"
    );

    let wrapped_code = WhatsNew::render(
        "```\n<div\nclass=a>\n```\n\nUse `<span\ntitle=b>` here\n\nSee <q\n> quoted",
        muted,
        link,
        code,
    );
    assert!(wrapped_code.contains("&lt;div"), "{wrapped_code}");
    assert!(wrapped_code.contains("class=a&gt;"));
    assert!(!wrapped_code.contains("&lt;div class"));
    assert!(wrapped_code.contains("&lt;span title=b&gt;"));
    assert!(wrapped_code.contains("quoted"));

    let quoted = WhatsNew::render(
        "A <span title=\"1 > 0\" data-x='a>b'>kept</span> B",
        muted,
        link,
        code,
    );
    assert!(quoted.contains("A kept B"), "{quoted}");
    assert!(!quoted.contains("1 &gt; 0"));
    assert!(!quoted.contains("a&gt;b"));

    let in_code = WhatsNew::render(
        "Run `curl https://example.com/a...b` or\n```\nhttps://example.com/c\n```\n[the compare](https://example.com/d...e).",
        muted,
        link,
        code,
    );
    assert!(
        !in_code.contains("href=\"https://example.com/a"),
        "{in_code}"
    );
    assert!(!in_code.contains("href=\"https://example.com/c"));
    assert!(in_code.contains("href=\"https://example.com/d...e\""));
    assert!(!in_code.contains("&lt;https"));

    let ends = WhatsNew::render(
        "See https://en.wikipedia.org/wiki/Foo_(bar) and (https://example.com/f) or https://example.com/g_(h)_i?x=(1)(2)). Also \"https://example.com/j\"; https://example.com/k;",
        muted,
        link,
        code,
    );
    assert!(
        ends.contains("href=\"https://en.wikipedia.org/wiki/Foo_(bar)\""),
        "{ends}"
    );
    assert!(ends.contains("href=\"https://example.com/f\""));
    assert!(ends.contains("href=\"https://example.com/g_(h)_i?x=(1)(2)\""));
    assert!(ends.contains("href=\"https://example.com/j\""));
    assert!(ends.contains("href=\"https://example.com/k\""));

    let started = Instant::now();
    let tail = WhatsNew::render(
        &format!(
            "https://example.com/x{}{}",
            ")".repeat(100_000),
            ";".repeat(100_000)
        ),
        muted,
        link,
        code,
    );
    assert!(started.elapsed().as_millis() < 2000);
    assert!(tail.contains("href=\"https://example.com/x\""));

    let commented = WhatsNew::render(
        "Before <!-- one --> after\n<!-- two\nlines -->\nlast `<b>kept</b>`",
        muted,
        link,
        code,
    );
    assert!(commented.contains("Before  after"), "{commented}");
    assert!(!commented.contains("one"));
    assert!(!commented.contains("lines"));
    assert!(commented.contains("last"));
    assert!(commented.contains("&lt;b&gt;kept&lt;/b&gt;"));
}

// parity: WhatsNewTest::onlyWebLinksOpen
#[test]
fn whats_new_only_web_links_open() {
    let dir = TempDir::new("links");
    let opened = Arc::new(Mutex::new(Vec::<String>::new()));
    let opened_cb = Arc::clone(&opened);
    let env = UpdateEnvironment {
        open_url: Some(Arc::new(move |url| {
            opened_cb.lock().unwrap().push(url.to_owned());
            true
        })),
        ..UpdateEnvironment::default()
    };
    let feed = UpdateFeed::local(file_url(&dir.path().join("feed")), vec![]);

    assert!(WhatsNew::open_link(
        "https://github.com/altqx/hikari/pull/287",
        &env
    ));
    assert!(!WhatsNew::open_link("javascript:alert(1)", &env));
    assert!(!WhatsNew::open_link("file:///etc/passwd", &env));
    assert!(!WhatsNew::open_link("https://user:pw@example.com/", &env));
    assert!(!WhatsNew::open_link("", &env));
    assert!(WhatsNew::open_all_release_notes(&feed, &env));

    let expected_all = format!("{}releases", file_url(&dir.path().join("feed/")));
    assert_eq!(
        *opened.lock().unwrap(),
        vec![
            "https://github.com/altqx/hikari/pull/287".to_owned(),
            expected_all,
        ]
    );
    assert_eq!(
        WhatsNew::all_release_notes_url(&UpdateFeed::github()),
        "https://github.com/altqx/hikari/releases"
    );
}

// parity: WhatsNewTest::notesWithALongTableKeepRenderingAsTheyChange
#[test]
fn notes_with_a_long_table_keep_rendering_as_they_change() {
    use std::fmt::Write;

    let muted = "#808080";
    let link = "#0000ff";
    let code = "#d3d3d3";
    let mut previous = String::new();
    for tick in 0..4usize {
        let mut markdown = String::from("| Change | Where |\n|---|---|\n");
        for row in 0..40usize {
            let _ = writeln!(markdown, "| `change {row}` | place {} |", row + tick);
        }
        let rendered = WhatsNew::render(&markdown, muted, link, code);
        assert!(rendered.contains("<table"), "tick {tick}: {rendered}");
        assert!(rendered.contains("</table>"), "tick {tick}: {rendered}");
        assert_eq!(rendered.matches("<tr>").count(), 41, "tick {tick}");
        for row in 0..40usize {
            assert!(
                rendered.contains(&format!("change {row}</code>")),
                "tick {tick} row {row}"
            );
            assert!(
                rendered.contains(&format!("place {}", row + tick)),
                "tick {tick} row {row}"
            );
        }
        if tick > 0 {
            assert_ne!(rendered, previous);
        }
        previous = rendered;
    }
}
