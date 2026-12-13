#![forbid(unsafe_code)]

use hikari_settings::{SettingValue, Settings};
use hikari_updates::{
    AboutModel, BoxedStorage, CheckEvent, CreditsModel, OfferInfo, OfferKind, PackageInfo,
    PackageKind, SettingsUpdatesPageModel, UpdateAvailableDialogModel, UpdateChecker,
    UpdateDefaultAction, UpdateEnvironment, UpdateFeed, UpdateNoticeSeverity, WhatsNew,
    WhatsNewDialogModel, WhatsNewHomeLayout, WhatsNewState,
};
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
            "hikari-updates-shell-{}-{n}-{name}",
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

fn recorded_releases_json() -> Vec<u8> {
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

// parity: ShellTest::aboutAndCreditsShowTheNotices
#[test]
fn about_and_credits_show_the_notices() {
    let checker = UpdateChecker::with_settings(
        Rc::new(RefCell::new(Settings::new(BoxedStorage::memory()))),
        UpdateFeed::github(),
        "0.1.3",
        UpdateEnvironment::default(),
    );
    let mut about = AboutModel::new(checker.version_label());
    about.open();
    assert!(about.visible());
    assert!(about.non_modal());
    assert!(about.version_text().contains(&checker.version_label()));
    assert_eq!(about.author, "Subtitle editor by altqx.");
    assert!(
        about
            .licence
            .contains("GNU General Public License, version 3")
    );
    for text in about.all_labels() {
        assert!(!text.contains("Kainote"), "{text}");
        assert!(!text.contains("Bjakja"), "{text}");
    }
    assert_eq!(about.copy_version(), checker.version_label());
    about.close();
    assert!(!about.visible());

    let includes_csri = cfg!(windows);
    let includes_vsfilter = false;
    let mut credits = CreditsModel::new(includes_csri, includes_vsfilter);
    credits.open();
    assert!(credits.visible());
    assert!(credits.non_modal());

    let names: Vec<String> = credits
        .components()
        .into_iter()
        .map(|row| row.name)
        .collect();
    for required in [
        "GPUI",
        "FFmpeg",
        "FFMS2",
        "libass",
        "Hunspell",
        "LuaJIT",
        "ICU",
        "SoundTouch",
        "Harper",
        "YTSubConverter",
        "hunspell-dict-ko",
        "ThamiZha! Solthiruthi",
    ] {
        assert!(names.iter().any(|n| n == required), "missing {required}");
    }
    assert!(!names.iter().any(|n| n == "Aegisub"));
    assert_eq!(names.iter().any(|n| n == "CSRI"), includes_csri);
    assert_eq!(names.iter().any(|n| n == "VSFilter"), includes_vsfilter);

    let with_vsfilter = CreditsModel::new(true, true);
    assert!(with_vsfilter.components().iter().any(|r| r.name == "CSRI"));
    assert!(
        with_vsfilter
            .components()
            .iter()
            .any(|r| r.name == "VSFilter")
    );

    let sources = credits.sources();
    assert_eq!(sources.len(), 6);
    assert_eq!(sources[0].name, "Aegisub");
    assert_eq!(sources[0].copyright, "Aegisub contributors");
    assert_eq!(sources[0].licence, "BSD 3-Clause and ISC");
    assert_eq!(sources[1].name, "Aegisub, arch1t3cht's fork");
    assert_eq!(sources[2].name, "Align to video, from arch1t3cht's fork");
    assert_eq!(sources[2].copyright, "2019 Charlie Jiang");
    assert_eq!(sources[3].name, "arch1t3cht's Aegisub scripts");
    assert_eq!(sources[3].licence, "MIT");
    assert_eq!(sources[4].name, "karaOK");
    assert_eq!(sources[5].name, "ln.kara, from karaOK");
    assert_eq!(sources[5].copyright, "logarithm and petzku");

    assert_eq!(credits.development()[0].name, "altqx");
    assert_eq!(credits.development()[1].name, "Jibrill");
    assert_eq!(credits.translation()[0].name, "altqx");

    about.open();
    assert!(about.visible());
    assert!(credits.visible());
    about.close();
    credits.close();
    assert!(!credits.visible());
}

// parity: ShellTest::creditNamesStayClearOfTheCopyrightColumn
#[test]
fn credit_names_stay_clear_of_the_copyright_column() {
    let mut credits = CreditsModel::new(true, true);
    credits.open();
    assert!(credits.visible());

    let components = credits.components();
    let sources = credits.sources();
    assert!(!components.is_empty());
    assert!(!sources.is_empty());

    for width in [credits.default_width(), credits.minimum_width()] {
        let metrics = credits.column_metrics(width);
        assert!(metrics.name_right <= metrics.copyright_left);
        assert!(metrics.copyright_width > 0.0);
        assert!(credits.overlapping_names(&sources, width).is_empty());
        assert!(credits.overlapping_names(&components, width).is_empty());
    }

    credits.close();
    assert!(!credits.visible());
}

// parity: ShellTest::whatsNewOnHomeAndInHelp
#[test]
fn whats_new_on_home_and_in_help() {
    let dir = TempDir::new("whats-new");
    let feed_dir = dir.path().join("feed");
    fs::create_dir_all(&feed_dir).unwrap();
    fs::write(feed_dir.join("releases.json"), recorded_releases_json()).unwrap();

    let cache_dir = dir.path().join("cache");
    fs::create_dir_all(&cache_dir).unwrap();
    fs::write(
        cache_dir.join("whats-new.json"),
        r#"{"installed":"0.1.1","since":""}"#,
    )
    .unwrap();

    let opened = Arc::new(Mutex::new(Vec::<String>::new()));
    let opened_cb = Arc::clone(&opened);
    let env = UpdateEnvironment {
        cache_dir: cache_dir.to_string_lossy().into_owned(),
        open_url: Some(Arc::new(move |url| {
            opened_cb.lock().unwrap().push(url.to_owned());
            true
        })),
        ..UpdateEnvironment::default()
    };
    let feed = UpdateFeed::local(file_url(&feed_dir), vec![]);
    let settings = Rc::new(RefCell::new(Settings::new(BoxedStorage::memory())));
    {
        let mut s = settings.borrow_mut();
        let _ = s.set("updater.autoCheck", SettingValue::Bool(false));
        let _ = s.set("updater.nextCheck", SettingValue::Int(epoch_now() + 86_400));
    }

    let mut checker =
        UpdateChecker::with_settings(Rc::clone(&settings), feed.clone(), "0.1.3", env.clone());
    let mut whats_new = WhatsNew::new("0.1.3", Some(cache_dir.join("whats-new.json")));
    whats_new.start(&checker);

    let mut dialog = WhatsNewDialogModel::new();
    assert!(dialog.home_card_visible(&whats_new));
    assert_eq!(whats_new.state(checker.auto_check()), WhatsNewState::Off);

    assert!(dialog.activate_home_action(&whats_new, checker.auto_check(), &feed, &env));
    assert_eq!(
        *opened.lock().unwrap(),
        vec![WhatsNew::all_release_notes_url(&feed)]
    );
    opened.lock().unwrap().clear();

    dialog.open();
    assert!(dialog.visible());
    assert!(dialog.non_modal());
    assert!(dialog.resizable());
    assert!(dialog.shows_empty(&whats_new, checker.auto_check()));
    assert!(!dialog.shows_notes(&whats_new, checker.auto_check()));
    dialog.close();
    assert!(!dialog.visible());

    checker.set_auto_check(true);
    whats_new.fetch_if_needed(&mut checker);
    dialog.open();
    assert_eq!(whats_new.state(checker.auto_check()), WhatsNewState::Ready);
    assert!(dialog.shows_notes(&whats_new, checker.auto_check()));
    assert!(!dialog.shows_empty(&whats_new, checker.auto_check()));
    assert_eq!(whats_new.since(), "0.1.1");
    assert_eq!(whats_new.releases().len(), 2);

    assert!(WhatsNew::open_all_release_notes(&feed, &env));
    assert_eq!(
        *opened.lock().unwrap(),
        vec![WhatsNew::all_release_notes_url(&feed)]
    );
    opened.lock().unwrap().clear();
    dialog.close();

    assert!(!dialog.activate_home_action(&whats_new, checker.auto_check(), &feed, &env));
    assert!(dialog.visible());
    assert!(opened.lock().unwrap().is_empty());

    let releases = whats_new.releases();
    assert_eq!(releases[0].name, "HikariSub 0.1.3");
    assert_eq!(releases[1].name, "HikariSub 0.1.2");
    assert!(!releases[1].prerelease);
    let rendered = WhatsNew::render(&releases[0].notes, "#808080", "#0000ff", "#d3d3d3");
    assert!(!rendered.contains("<img"), "{rendered}");
    assert!(!rendered.contains("## "), "{rendered}");
    dialog.close();

    assert_eq!(
        WhatsNewDialogModel::home_layout(1280.0),
        WhatsNewHomeLayout::SideBySide
    );
    assert_eq!(
        WhatsNewDialogModel::home_layout(900.0),
        WhatsNewHomeLayout::Stacked
    );
}

// parity: ShellTest::updateNoticesOpenOnTheDialogFrame
#[test]
fn update_notices_open_on_the_dialog_frame() {
    let settings = Rc::new(RefCell::new(Settings::new(BoxedStorage::memory())));
    let env = UpdateEnvironment {
        package: PackageInfo {
            kind: PackageKind::Arch,
            ..PackageInfo::default()
        },
        ..UpdateEnvironment::default()
    };
    let mut checker =
        UpdateChecker::with_settings(Rc::clone(&settings), UpdateFeed::github(), "0.1.3", env);
    let mut dialog = UpdateAvailableDialogModel::new();

    let current = dialog
        .handle_check_event(CheckEvent::Current { interactive: true }, "")
        .unwrap();
    assert_eq!(current.severity, UpdateNoticeSeverity::Info);
    assert_eq!(current.title, "Check for updates");
    assert_eq!(current.text, "You already have the latest version");

    let failed = dialog
        .handle_check_event(CheckEvent::Failed { interactive: true }, "")
        .unwrap();
    assert_eq!(failed.severity, UpdateNoticeSeverity::Warning);
    assert_eq!(failed.title, "Check for updates");
    assert_eq!(failed.text, "Cannot check for updates");

    let dl_err = UpdateAvailableDialogModel::transfer_notice("The download failed.", false);
    assert_eq!(dl_err.severity, UpdateNoticeSeverity::Error);
    assert_eq!(dl_err.title, "Download and install");
    assert_eq!(dl_err.text, "The download failed.");

    let inst_err = UpdateAvailableDialogModel::transfer_notice("The update was put back.", true);
    assert_eq!(inst_err.severity, UpdateNoticeSeverity::Error);
    assert_eq!(inst_err.title, "Install update");
    assert_eq!(inst_err.text, "The update was put back.");

    let base_offer = OfferInfo {
        tag: "v9.0.0".to_owned(),
        version: "9.0.0".to_owned(),
        name: "HikariSub 9.0.0".to_owned(),
        notes: "## New\n- everything".to_owned(),
        url: "https://example.invalid/v9.0.0".to_owned(),
        prerelease: false,
        offer: OfferKind::Notify,
        requirement: String::new(),
        requirement_is_os: false,
        aur_carries: false,
    };

    assert!(
        dialog
            .handle_check_event(
                CheckEvent::Available {
                    offer: base_offer.clone(),
                    interactive: false,
                },
                "",
            )
            .is_none()
    );
    assert!(dialog.visible());
    assert!(dialog.resizable());
    assert_eq!(dialog.offer().unwrap().name, "HikariSub 9.0.0");
    let html = WhatsNew::render(
        &dialog.offer().unwrap().notes,
        "#808080",
        "#0000ff",
        "#d3d3d3",
    );
    assert!(html.contains("New") && html.contains("everything"));
    assert!(!html.contains("##"));
    assert!(dialog.shows_offer_button());
    assert_eq!(dialog.default_action(), UpdateDefaultAction::Offer);
    assert!(!dialog.shows_requirement());
    dialog.close();
    assert!(!dialog.visible());

    let req_offer = OfferInfo {
        offer: OfferKind::Requirement,
        requirement: "2.99".to_owned(),
        ..base_offer.clone()
    };
    dialog.handle_check_event(
        CheckEvent::Available {
            offer: req_offer,
            interactive: true,
        },
        "",
    );
    assert!(dialog.visible());
    assert!(dialog.shows_requirement());
    assert!(!dialog.shows_offer_button());
    assert_eq!(dialog.default_action(), UpdateDefaultAction::Close);
    dialog.close();

    let aur_cmd = checker.aur_command();
    let aur_offer = OfferInfo {
        offer: OfferKind::Aur,
        aur_carries: true,
        ..base_offer.clone()
    };
    dialog.handle_check_event(
        CheckEvent::Available {
            offer: aur_offer,
            interactive: true,
        },
        aur_cmd.clone(),
    );
    assert!(dialog.visible());
    assert!(dialog.shows_aur_command());
    assert!(dialog.aur_command().contains(" -Syu"));
    assert!(!dialog.shows_offer_button());
    assert_eq!(dialog.default_action(), UpdateDefaultAction::Close);
    assert_eq!(dialog.copy_aur_command(), aur_cmd);
    assert!(dialog.aur_copied());
    dialog.close();

    let aur_pre = OfferInfo {
        offer: OfferKind::Aur,
        aur_carries: false,
        ..base_offer.clone()
    };
    dialog.handle_check_event(
        CheckEvent::Available {
            offer: aur_pre,
            interactive: true,
        },
        "",
    );
    assert!(dialog.visible());
    assert!(dialog.shows_aur_prerelease());
    assert!(!dialog.shows_aur_command());
    assert!(dialog.shows_offer_button());
    dialog.close();

    dialog.handle_check_event(
        CheckEvent::Available {
            offer: base_offer.clone(),
            interactive: true,
        },
        "",
    );
    dialog.skip(&mut checker);
    assert!(!dialog.visible());
    assert_eq!(checker.skipped_version(), "9.0.0");
    assert_eq!(settings.borrow().text("updater.skippedVersion"), "9.0.0");

    dialog.handle_check_event(
        CheckEvent::Available {
            offer: base_offer,
            interactive: true,
        },
        "",
    );
    let before = epoch_now();
    dialog.remind_later(&mut checker);
    assert!(!dialog.visible());
    assert!(checker.next_check() >= before + 7 * 24 * 60 * 60 - 1);
    checker.skip_version("");
}

// parity: ShellTest::settingsUpdatesPageKeepsTheUpdateOptions
#[test]
fn settings_updates_page_keeps_the_update_options() {
    let settings = Rc::new(RefCell::new(Settings::new(BoxedStorage::memory())));
    let mut checker = UpdateChecker::with_settings(
        Rc::clone(&settings),
        UpdateFeed::github(),
        "0.1.3",
        UpdateEnvironment::default(),
    );
    let initial_auto = checker.auto_check();
    checker.skip_version("9.0.0");

    let mut page = SettingsUpdatesPageModel::open(&checker);
    assert!(page.visible());
    assert_eq!(page.auto_check(), initial_auto);
    assert!(page.shows_skipped_version());
    assert_eq!(page.skipped_version(), "9.0.0");

    page.toggle_auto_check(&mut checker);
    page.offer_again(&mut checker);
    assert!(!page.shows_skipped_version());
    assert_eq!(checker.auto_check(), !initial_auto);

    page.close();
    assert!(!page.visible());
    assert_eq!(checker.auto_check(), !initial_auto);
    assert!(checker.skipped_version().is_empty());
    assert_eq!(
        settings.borrow().boolean("updater.autoCheck"),
        !initial_auto
    );
    checker.set_auto_check(initial_auto);
}
