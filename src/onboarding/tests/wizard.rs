#![forbid(unsafe_code)]

use hikari_onboarding::{
    GettingStartedClose, GettingStartedWizard, PluginThemeSummary, has_existing_settings_in_folder,
    mark_first_start_due,
};
use hikari_settings::{
    FileStorage, MemoryStorage, OptionsLists, OutputDeviceChoice, OutputDeviceKind, SettingValue,
    Settings,
};
use hikari_settings_import::{SettingsBackend, SettingsImportController, SettingsImportStore};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-onboarding-{}-{n}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_lists() -> OptionsLists {
    OptionsLists {
        language_tags: vec!["en".into(), "pl".into()],
        language_names: vec!["English".into(), "Polski".into()],
        dictionary_symbols: vec!["en_GB".into(), "en_US".into(), "pl_PL".into()],
        dictionary_names: vec!["English".into(), "English".into(), "Polski".into()],
        renderers: vec!["libass".into(), "xy-VSFilter".into()],
        output_devices: vec![
            OutputDeviceChoice {
                kind: OutputDeviceKind::SystemDefault,
                id: String::new(),
                name: String::new(),
            },
            OutputDeviceChoice {
                kind: OutputDeviceKind::Device,
                id: "{0.0.0.00000000}.{C244E1FF}".into(),
                name: "Speakers".into(),
            },
        ],
        ..OptionsLists::default()
    }
}

fn legacy_config_bytes(extra: &[u8]) -> Vec<u8> {
    let mut out = Vec::from(&b"[HikariSub v0.0.1-rc.1]\r\n"[..]);
    for i in 1..=11 {
        out.extend_from_slice(format!("EDITBOX_TAG_BUTTON_VALUE{i}=\r\n").as_bytes());
    }
    out.extend_from_slice(extra);
    out
}

fn write_legacy_config(root: &Path, bytes: &[u8]) {
    let cfg = root.join("Config/Config.txt");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    fs::write(cfg, bytes).unwrap();
}

fn start_file_session(
    home: &Path,
    legacy_folders: Vec<PathBuf>,
    enable_getting_started: bool,
) -> SettingsImportController<Settings<FileStorage>> {
    let existed = has_existing_settings_in_folder(home);
    let mut settings = Settings::new(FileStorage::open(home));
    mark_first_start_due(&mut settings, existed, enable_getting_started);
    let mut store = SettingsImportStore::new(settings, home, "default");
    store.recover();
    store.settings_mut().sync();
    SettingsImportController::new(Some(store), legacy_folders)
}

// parity: ShellTest::gettingStartedOpensAtTheFirstStartOnly
#[test]
fn getting_started_opens_at_the_first_start_only() {
    let home = TempDir::new("first-start");
    let lists = sample_lists();

    let mut ctrl = start_file_session(home.path(), vec![], true);
    let wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());
    assert_eq!(
        ctrl.store()
            .unwrap()
            .settings()
            .text("workspace.gettingStarted"),
        "due"
    );
    assert_eq!(
        wizard.pages(),
        &[
            "language", "look", "layout", "media", "editing", "ai", "updates", "ready"
        ]
    );
    assert_eq!(wizard.title(), "Welcome to HikariSub");
    assert!(!wizard.can_go_back());
    drop(ctrl);

    let mut ctrl = start_file_session(home.path(), vec![], true);
    let mut wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());
    wizard.put("appearance.theme", SettingValue::Text("light".into()));
    assert!(wizard.next_with_controller(&ctrl, &lists));
    assert_eq!(wizard.page_id(), "look");
    assert!(wizard.can_go_back());

    let dismissed = wizard.dismiss(ctrl.store_mut().unwrap().settings_mut());
    ctrl.store_mut().unwrap().settings_mut().sync();
    assert!(!wizard.visible());
    assert_eq!(
        dismissed,
        GettingStartedClose::Dismissed {
            show_default_notice: true
        }
    );
    assert_eq!(
        ctrl.store()
            .unwrap()
            .settings()
            .text("workspace.gettingStarted"),
        "done"
    );
    assert!(!ctrl.store().unwrap().settings().is_set("appearance.theme"));
    drop(ctrl);

    let mut ctrl = start_file_session(home.path(), vec![], true);
    let wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(!wizard.visible());
    drop(ctrl);

    let older = TempDir::new("older-ini");
    fs::write(older.join("hikari.ini"), "[registry]\nschema=1\n").unwrap();
    let mut ctrl = start_file_session(older.path(), vec![], true);
    let wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        older.path().to_path_buf(),
        true,
        false,
    );
    assert!(!wizard.visible());

    let mut manual = GettingStartedWizard::open_manual(
        ctrl.store().unwrap().settings(),
        &lists,
        None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        older.path().to_path_buf(),
        true,
        false,
    );
    assert!(manual.visible());
    assert_eq!(manual.page_index(), 0);
    let skipped = manual.dismiss(ctrl.store_mut().unwrap().settings_mut());
    assert!(!manual.visible());
    assert_eq!(
        skipped,
        GettingStartedClose::Dismissed {
            show_default_notice: false
        }
    );
    assert_eq!(
        ctrl.store()
            .unwrap()
            .settings()
            .text("workspace.gettingStarted"),
        "done"
    );
}

// parity: ShellTest::gettingStartedFinishWritesEveryPage
#[test]
fn getting_started_finish_writes_every_page() {
    let home = TempDir::new("finish-all");
    let lists = sample_lists();
    let mut settings = Settings::new(MemoryStorage::default());
    let initial_theme = settings.text("appearance.theme");
    let other = if initial_theme == "light" {
        "dark"
    } else {
        "light"
    };

    let mut wizard = GettingStartedWizard::open_manual(
        &settings,
        &lists,
        None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "look");
    wizard.select_theme(other);
    assert_eq!(wizard.preview_theme(), Some(other));
    assert_eq!(settings.text("appearance.theme"), initial_theme);
    assert_eq!(
        wizard.values().get("appearance.followSystem"),
        Some(&SettingValue::Bool(false))
    );
    wizard.select_accent("blue");

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "layout");
    wizard.select_layout("Timing");
    assert_eq!(wizard.layout(), "Timing");

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "media");

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "editing");
    wizard.put("autosave.maxFiles", SettingValue::Int(7));

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "ai");

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "updates");
    assert_eq!(
        wizard.values().get("updater.checkForStable"),
        Some(&SettingValue::Bool(true))
    );
    assert!(wizard.stable_recommended());
    wizard.put("updater.checkForStable", SettingValue::Bool(false));
    wizard.put("updater.autoCheck", SettingValue::Bool(true));

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "ready");
    assert_eq!(wizard.next_label(), "Finish");
    assert!(!settings.is_set("autosave.maxFiles"));

    let closed = wizard
        .finish(
            &mut settings,
            &lists,
            None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
            None,
        )
        .unwrap();
    assert!(!wizard.visible());
    assert_eq!(settings.text("appearance.theme"), other);
    assert!(!settings.boolean("appearance.followSystem"));
    assert_eq!(
        settings.list("appearance.accents"),
        vec![format!("{other}=blue")]
    );
    assert_eq!(settings.integer("autosave.maxFiles"), 7);
    assert!(!settings.boolean("updater.checkForStable"));
    assert!(settings.boolean("updater.autoCheck"));
    assert_eq!(settings.text("workspace.gettingStarted"), "done");
    match closed {
        GettingStartedClose::Finished {
            layout_preset,
            full_screen_on_first_video,
            ..
        } => {
            assert_eq!(layout_preset.as_deref(), Some("Timing"));
            assert!(!full_screen_on_first_video);
        }
        other => panic!("expected Finished, got {other:?}"),
    }
}

// parity: ShellTest::gettingStartedImportFillsThePagesAndAPageWins
#[test]
fn getting_started_import_fills_the_pages_and_a_page_wins() {
    let home = TempDir::new("import-wins-home");
    let legacy = TempDir::new("import-wins-legacy");
    let lists = sample_lists();
    write_legacy_config(
        legacy.path(),
        &legacy_config_bytes(
            b"GRID_FONT=Arial\r\nAUTOSAVE_MAX_FILES=10\r\nUPDATER_CHECK_FOR_STABLE=false\r\nTAB_TEXT_MAX_CHARS=25\r\n",
        ),
    );

    let mut ctrl = start_file_session(home.path(), vec![legacy.path().to_path_buf()], true);
    let mut wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());
    assert_eq!(wizard.pages().get(1).copied(), Some("import"));

    assert!(wizard.next_with_controller(&ctrl, &lists));
    assert_eq!(wizard.page_id(), "import");
    assert!(ctrl.chosen().contains("setting:grid.font"));
    assert!(ctrl.chosen().contains("setting:autosave.maxFiles"));

    assert!(wizard.next_with_controller(&ctrl, &lists));
    assert_eq!(
        wizard.values().get("autosave.maxFiles"),
        Some(&SettingValue::Int(10))
    );
    assert_eq!(
        wizard.values().get("updater.checkForStable"),
        Some(&SettingValue::Bool(true))
    );
    assert!(!ctrl.store().unwrap().settings().is_set("autosave.maxFiles"));

    wizard.put("autosave.maxFiles", SettingValue::Int(6));
    assert!(wizard.back());
    assert_eq!(wizard.page_id(), "import");
    assert!(wizard.next_with_controller(&ctrl, &lists));
    assert_eq!(
        wizard.values().get("autosave.maxFiles"),
        Some(&SettingValue::Int(6))
    );
    assert_eq!(
        wizard.values().get("updater.checkForStable"),
        Some(&SettingValue::Bool(true))
    );

    while wizard.page_id() != "ready" {
        assert!(wizard.next_with_controller(&ctrl, &lists));
    }
    assert!(!ctrl.store().unwrap().settings().is_set("grid.font"));

    wizard
        .finish_with_controller(&mut ctrl, &lists, None)
        .unwrap();
    ctrl.store_mut().unwrap().settings_mut().sync();
    assert!(!wizard.visible());
    assert_eq!(
        ctrl.store()
            .unwrap()
            .settings()
            .integer("autosave.maxFiles"),
        6
    );
    assert!(
        ctrl.store()
            .unwrap()
            .settings()
            .boolean("updater.checkForStable")
    );
    assert!(
        !ctrl
            .store()
            .unwrap()
            .settings()
            .is_set("program.tabTextMaxChars")
    );
    assert!(ctrl.pending());
    drop(ctrl);

    let mut restarted = start_file_session(home.path(), vec![legacy.path().to_path_buf()], true);
    assert_eq!(
        restarted.store().unwrap().settings().text("grid.font"),
        "Arial"
    );
    assert_eq!(
        restarted
            .store()
            .unwrap()
            .settings()
            .integer("program.tabTextMaxChars"),
        25
    );
    assert_eq!(
        restarted
            .store()
            .unwrap()
            .settings()
            .integer("autosave.maxFiles"),
        6
    );
    assert!(
        restarted
            .store()
            .unwrap()
            .settings()
            .boolean("updater.checkForStable")
    );
    let second = GettingStartedWizard::open_for_start_with_controller(
        &mut restarted,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(!second.visible());
}

// parity: ShellTest::gettingStartedImportFailureKeepsTheWindowOpen
#[test]
fn getting_started_import_failure_keeps_the_window_open() {
    let home = TempDir::new("import-fail-home");
    let legacy = TempDir::new("import-fail-legacy");
    let lists = sample_lists();
    write_legacy_config(
        legacy.path(),
        &legacy_config_bytes(b"GRID_FONT=Arial\r\nAUTOSAVE_MAX_FILES=10\r\n"),
    );

    let mut ctrl = start_file_session(home.path(), vec![legacy.path().to_path_buf()], true);
    let mut wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());
    while wizard.page_id() != "ready" {
        assert!(wizard.next_with_controller(&ctrl, &lists));
    }

    write_legacy_config(
        legacy.path(),
        &legacy_config_bytes(b"GRID_FONT=Verdana\r\nAUTOSAVE_MAX_FILES=10\r\n"),
    );

    let err = wizard
        .finish_with_controller(&mut ctrl, &lists, None)
        .unwrap_err();
    assert!(wizard.visible());
    assert_eq!(wizard.page_id(), "import");
    assert_eq!(wizard.import_problem(), Some(ctrl.status()));
    assert_eq!(err, ctrl.status());
    assert_eq!(
        ctrl.store()
            .unwrap()
            .settings()
            .text("workspace.gettingStarted"),
        "due"
    );
    assert!(!ctrl.store().unwrap().settings().is_set("autosave.maxFiles"));
    assert!(!ctrl.pending());
    assert!(ctrl.chosen().contains("setting:grid.font"));

    assert!(wizard.read_import_again_with_controller(&mut ctrl, &lists));
    assert!(wizard.import_problem().is_none());
    while wizard.page_id() != "ready" {
        assert!(wizard.next_with_controller(&ctrl, &lists));
    }
    wizard
        .finish_with_controller(&mut ctrl, &lists, None)
        .unwrap();
    ctrl.store_mut().unwrap().settings_mut().sync();
    assert!(!wizard.visible());
    assert_eq!(
        ctrl.store()
            .unwrap()
            .settings()
            .text("workspace.gettingStarted"),
        "done"
    );
    assert!(ctrl.pending());
    drop(ctrl);

    let restarted = start_file_session(home.path(), vec![legacy.path().to_path_buf()], true);
    assert_eq!(
        restarted.store().unwrap().settings().text("grid.font"),
        "Verdana"
    );
}

// parity: ShellTest::gettingStartedAccentIsTheShownThemes
#[test]
fn getting_started_accent_is_the_shown_themes() {
    let home = TempDir::new("accent-shown");
    let lists = sample_lists();
    let mut settings = Settings::new(MemoryStorage::default());
    let _ = settings.set("appearance.theme", SettingValue::Text("dark".into()));
    let _ = settings.set("appearance.followSystem", SettingValue::Bool(true));
    let _ = settings.set(
        "appearance.accents",
        SettingValue::List(vec!["dark=red".into()]),
    );

    let mut wizard = GettingStartedWizard::open_manual(
        &settings,
        &lists,
        None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        home.path().to_path_buf(),
        false,
        false,
    );
    assert!(wizard.visible());
    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.shown_theme(), "light");
    wizard.select_accent("blue");

    let expected = vec!["dark=red".to_owned(), "light=blue".to_owned()];
    assert_eq!(
        wizard.values().get("appearance.accents"),
        Some(&SettingValue::List(expected.clone()))
    );
    while wizard.page_id() != "ready" {
        assert!(wizard.next(
            &settings,
            &lists,
            None::<&SettingsImportController<Settings<MemoryStorage>>>
        ));
    }
    wizard
        .finish(
            &mut settings,
            &lists,
            None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
            None,
        )
        .unwrap();
    assert!(!wizard.visible());
    assert_eq!(settings.list("appearance.accents"), expected);
    assert!(settings.boolean("appearance.followSystem"));
}

// parity: ShellTest::gettingStartedAsksTheEncodingOfALegacyFile
#[test]
fn getting_started_asks_the_encoding_of_a_legacy_file() {
    let home = TempDir::new("encoding-home");
    let legacy = TempDir::new("encoding-legacy");
    let lists = sample_lists();
    write_legacy_config(
        legacy.path(),
        &legacy_config_bytes(b"GRID_FONT=Caf\xe9\r\n"),
    );

    let mut ctrl = start_file_session(home.path(), vec![legacy.path().to_path_buf()], true);
    let mut wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());
    assert!(wizard.next_with_controller(&ctrl, &lists));
    assert_eq!(wizard.page_id(), "import");
    assert!(ctrl.ambiguous_encoding());
    assert!(!ctrl.chosen().contains("setting:grid.font"));

    wizard.set_import_interpretation_with_controller(&mut ctrl, &lists, 1);
    assert_eq!(ctrl.interpretation(), 1);
    assert!(ctrl.chosen().contains("setting:grid.font"));

    while wizard.page_id() != "ready" {
        assert!(wizard.next_with_controller(&ctrl, &lists));
    }
    wizard
        .finish_with_controller(&mut ctrl, &lists, None)
        .unwrap();
    ctrl.store_mut().unwrap().settings_mut().sync();
    assert!(!wizard.visible());
    drop(ctrl);

    let restarted = start_file_session(home.path(), vec![legacy.path().to_path_buf()], true);
    assert_eq!(
        restarted.store().unwrap().settings().text("grid.font"),
        "Caf\u{00e9}"
    );
}

// parity: ShellTest::gettingStartedYourFilesShowsTheUserFolder
#[test]
fn getting_started_your_files_shows_the_user_folder() {
    let home = TempDir::new("your-files");
    let lists = sample_lists();
    let mut ctrl = start_file_session(home.path(), vec![], true);
    let mut wizard = GettingStartedWizard::open_for_start_with_controller(
        &mut ctrl,
        &lists,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());
    for _ in 0..9 {
        if wizard.page_id() == "ready" {
            break;
        }
        assert!(wizard.next_with_controller(&ctrl, &lists));
    }
    assert_eq!(wizard.page_id(), "ready");
    assert_eq!(wizard.user_folder(), home.path());

    let mut opened = Vec::new();
    wizard.open_user_folder(|path| opened.push(path.to_path_buf()));
    assert_eq!(opened, vec![home.path().to_path_buf()]);

    wizard.dismiss(ctrl.store_mut().unwrap().settings_mut());
    assert!(!wizard.visible());
}

// parity: ShellTest::gettingStartedStepsGoAnywhereAndTheSummaryGoesBack
#[test]
fn getting_started_steps_go_anywhere_and_the_summary_goes_back() {
    let home = TempDir::new("steps-summary");
    let lists = sample_lists();
    let mut settings = Settings::new(MemoryStorage::default());
    let mut wizard = GettingStartedWizard::open_manual(
        &settings,
        &lists,
        None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());

    assert!(wizard.go_to_page("updates"));
    assert_eq!(wizard.page_id(), "updates");
    assert!(wizard.visited("updates"));
    assert!(!wizard.visited("ai"));

    assert!(wizard.back());
    assert_eq!(wizard.page_id(), "ai");
    assert!(wizard.back());
    assert_eq!(wizard.page_id(), "editing");

    assert!(wizard.go_to_page("ready"));
    assert_eq!(wizard.title(), "You’re set");
    assert_eq!(wizard.summary_value("ai"), "Off");

    assert!(wizard.go_to_page("look"));
    assert_eq!(wizard.page_id(), "look");
    assert_eq!(
        wizard.values().get("appearance.iconTheme"),
        Some(&SettingValue::Text("hikarisub".into()))
    );
    assert!(!wizard.shows_plugin_themes());

    let dawn = "plugin:com.example.looks/dawn";
    wizard.install_plugin_theme(PluginThemeSummary {
        id: dawn.to_owned(),
        title: "Dawn".to_owned(),
    });
    assert!(wizard.shows_plugin_themes());
    assert_eq!(wizard.plugin_themes()[0].id, dawn);

    wizard.uninstall_plugin_theme(dawn);
    assert!(!wizard.shows_plugin_themes());

    wizard.dismiss(&mut settings);
    assert!(!wizard.visible());
}

// parity: ShellTest::gettingStartedWritesAiAndDiscordAndFullScreenTypesetsOnTheFirstVideo
#[test]
fn getting_started_writes_ai_and_discord_and_full_screen_typesets_on_the_first_video() {
    let home = TempDir::new("ai-discord-fullscreen");
    let lists = sample_lists();
    let mut settings = Settings::new(MemoryStorage::default());
    let mut wizard = GettingStartedWizard::open_manual(
        &settings,
        &lists,
        None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());

    while wizard.page_id() != "layout" {
        assert!(wizard.next(
            &settings,
            &lists,
            None::<&SettingsImportController<Settings<MemoryStorage>>>
        ));
    }
    wizard.select_layout("fullScreen");

    while wizard.page_id() != "updates" {
        assert!(wizard.next(
            &settings,
            &lists,
            None::<&SettingsImportController<Settings<MemoryStorage>>>
        ));
    }
    assert_eq!(
        wizard.values().get("privacy.discordPresence"),
        Some(&SettingValue::Bool(false))
    );
    wizard.put("privacy.discordPresence", SettingValue::Bool(true));

    assert!(wizard.next(
        &settings,
        &lists,
        None::<&SettingsImportController<Settings<MemoryStorage>>>
    ));
    assert_eq!(wizard.page_id(), "ready");
    assert_eq!(
        wizard.summary_value("layout"),
        "Full screen, once a video is open"
    );

    let closed = wizard
        .finish(
            &mut settings,
            &lists,
            None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
            None,
        )
        .unwrap();
    assert!(!wizard.visible());
    assert!(settings.boolean("privacy.discordPresence"));
    match closed {
        GettingStartedClose::Finished {
            layout_preset,
            full_screen_on_first_video,
            ..
        } => {
            assert_eq!(layout_preset.as_deref(), Some("Typesetting"));
            assert!(full_screen_on_first_video);
        }
        other => panic!("expected Finished, got {other:?}"),
    }
}

// parity: ShellTest::gettingStartedLaterOpensSettingsAtTheStepsSetting
#[test]
fn getting_started_later_opens_settings_at_the_steps_setting() {
    let home = TempDir::new("later-settings");
    let lists = sample_lists();
    let mut settings = Settings::new(MemoryStorage::default());
    let mut wizard = GettingStartedWizard::open_manual(
        &settings,
        &lists,
        None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        home.path().to_path_buf(),
        true,
        false,
    );
    assert!(wizard.visible());

    assert!(wizard.go_to_page("ai"));
    wizard.put("ai.off", SettingValue::Bool(true));
    assert_eq!(wizard.later_setting(), Some("ai.off"));
    assert_eq!(wizard.later_settings_page(), Some("ai"));

    let closed = wizard
        .later(
            &mut settings,
            &lists,
            None::<&mut SettingsImportController<Settings<MemoryStorage>>>,
        )
        .unwrap();
    assert!(!wizard.visible());
    assert_eq!(settings.text("workspace.gettingStarted"), "done");
    match closed {
        GettingStartedClose::Finished {
            open_settings_at, ..
        } => {
            assert_eq!(open_settings_at.as_deref(), Some("ai.off"));
        }
        other => panic!("expected Finished, got {other:?}"),
    }
}
