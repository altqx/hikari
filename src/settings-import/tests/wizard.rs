#![forbid(unsafe_code)]

use hikari_settings::migrations::HOTKEYS_SETTING;
use hikari_settings::{FileStorage, Settings};
use hikari_settings_import::{
    ImportRowFilter, ImportWizardModel, SettingsBackend, SettingsImportController,
    SettingsImportStore, check_removed_features_rules,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-si-wizard-{}-{n}-{name}",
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

fn config_bytes(extra: &str) -> Vec<u8> {
    let mut out = String::from("[HikariSub v0.0.1-rc.1]\r\n");
    for i in 1..=11 {
        out.push_str(&format!("EDITBOX_TAG_BUTTON_VALUE{i}=\r\n"));
    }
    out.push_str(extra);
    out.into_bytes()
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn open_controller(
    home: &Path,
    defaults: Vec<PathBuf>,
) -> SettingsImportController<Settings<FileStorage>> {
    let settings = Settings::new(FileStorage::open(home));
    let mut store = SettingsImportStore::new(settings, home, "default");
    store.recover();
    store.settings_mut().sync();
    SettingsImportController::new(Some(store), defaults)
}

fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if raw.starts_with('/') {
        format!("file://{raw}")
    } else {
        format!("file:///{raw}")
    }
}

// parity: ShellTest::legacySettingsImportThroughTheWindow
#[test]
fn legacy_settings_import_through_the_window() {
    let home = TempDir::new("window-home");
    let legacy = TempDir::new("window-legacy");
    let config = config_bytes("GRID_FONT=Arial\r\nPROGRAM_THEME=Mine\r\n");
    let hotkeys = b"[Kainote v0.9.0.1500]\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n";
    write_file(&legacy.join("Config/Config.txt"), &config);
    write_file(&legacy.join("Config/Hotkeys.txt"), hotkeys);

    let mut ctrl = open_controller(home.path(), vec![]);
    assert!(!ctrl.can_roll_back());
    let mut wizard = ImportWizardModel::new();
    wizard.open();
    assert!(wizard.visible());
    assert_eq!(wizard.step(), 1);
    assert!(wizard.shows_next());
    assert!(!wizard.can_advance(&ctrl));
    assert!(!wizard.shows_import());

    let legacy_path = legacy.path().to_string_lossy().into_owned();
    assert!(ctrl.add_root(&legacy_path));
    assert!(wizard.select_root(&mut ctrl, &legacy_path));
    assert_eq!(ctrl.root(), Some(legacy.path()));
    assert!(wizard.can_advance(&ctrl));

    assert!(wizard.next(&ctrl));
    assert_eq!(wizard.step(), 2);
    assert!(wizard.shows_back() && wizard.shows_import());
    assert!(!wizard.shows_next());
    assert!(ctrl.chosen().contains("setting:grid.font"));
    assert!(ctrl.chosen().contains("shortcut:GLOBAL_SAVE_SUBS:G"));

    let selectable = ctrl.rows().iter().filter(|r| r.selectable).count();
    assert_eq!(wizard.visible_rows(&ctrl).len(), selectable);
    let theme_row = ctrl
        .rows()
        .into_iter()
        .find(|r| r.key == "PROGRAM_THEME")
        .expect("PROGRAM_THEME row");
    assert_eq!(theme_row.disposition, "excluded");
    assert!(!theme_row.selectable);
    assert!(
        !wizard
            .visible_rows(&ctrl)
            .iter()
            .any(|r| r.id == theme_row.id)
    );

    wizard.set_filter(ImportRowFilter::All);
    assert_eq!(wizard.visible_rows(&ctrl).len(), ctrl.rows().len());
    assert!(
        wizard
            .visible_rows(&ctrl)
            .iter()
            .any(|r| r.id == theme_row.id)
    );

    wizard.set_filter(ImportRowFilter::SelectableOnly);
    assert_eq!(wizard.visible_rows(&ctrl).len(), selectable);

    let last_selectable = ctrl
        .rows()
        .into_iter()
        .rev()
        .find(|r| r.selectable)
        .expect("selectable row");
    let was_chosen = ctrl.chosen().contains(&last_selectable.id);
    ctrl.set_chosen(&last_selectable.id, !was_chosen);
    assert_eq!(ctrl.chosen().contains(&last_selectable.id), !was_chosen);
    ctrl.choose_all("proposed", true);
    assert_eq!(ctrl.chosen().contains(&last_selectable.id), was_chosen);

    let chosen_before_back = ctrl.chosen().clone();
    assert!(wizard.back());
    assert_eq!(wizard.step(), 1);
    assert!(wizard.next(&ctrl));
    assert_eq!(ctrl.chosen(), &chosen_before_back);

    let count = ctrl.chosen().len();
    assert!(wizard.import(&mut ctrl));
    assert_eq!(wizard.step(), 3);
    assert_eq!(
        wizard.result_headline(),
        format!("{count} setting(s) imported.")
    );
    assert!(ctrl.status().contains("starts again"));
    assert!(wizard.shows_close());
    assert!(!wizard.shows_cancel() && !wizard.shows_back());
    assert_eq!(ctrl.store().unwrap().settings().text("grid.font"), "Tahoma");
    wizard.close();
    assert!(!wizard.visible());
    drop(ctrl);

    let mut restarted = open_controller(home.path(), vec![]);
    assert_eq!(
        restarted.store().unwrap().settings().text("grid.font"),
        "Arial"
    );
    assert!(
        restarted
            .store()
            .unwrap()
            .settings()
            .list(HOTKEYS_SETTING)
            .contains(&"GLOBAL_SAVE_SUBS G=Ctrl-Alt-S".to_owned())
    );
    assert!(
        !restarted
            .store()
            .unwrap()
            .settings()
            .is_set("program.theme")
    );
    assert!(restarted.can_roll_back());

    wizard.open();
    assert_eq!(wizard.step(), 1);
    assert_eq!(
        wizard.state_banner(&restarted),
        "The last import is in effect."
    );
    assert!(!restarted.pending());
    assert!(wizard.confirm_rollback(&mut restarted));
    assert!(restarted.pending());
    assert_eq!(
        wizard.state_banner(&restarted),
        "An import waits for the next start."
    );
    drop(restarted);

    let after_rollback = open_controller(home.path(), vec![]);
    assert_eq!(
        after_rollback.store().unwrap().settings().text("grid.font"),
        "Tahoma"
    );
    assert!(
        !after_rollback
            .store()
            .unwrap()
            .settings()
            .is_set(HOTKEYS_SETTING)
    );
    assert_eq!(fs::read(legacy.join("Config/Config.txt")).unwrap(), config);
}

// parity: ShellTest::settingsImportWizardSaysWhyAndWhatItRolledBack
#[test]
fn settings_import_wizard_says_why_and_what_it_rolled_back() {
    let home = TempDir::new("why-home");
    let legacy = TempDir::new("why-legacy");
    let empty = TempDir::new("why-empty");
    write_file(
        &legacy.join("Config/Config.txt"),
        &config_bytes("GRID_FONT=Arial\r\n"),
    );

    let mut ctrl = open_controller(home.path(), vec![]);
    let mut wizard = ImportWizardModel::new();
    wizard.open();
    assert!(wizard.visible());

    assert!(!wizard.add_folder(&mut ctrl, &file_url(empty.path())));
    assert_eq!(wizard.root_problem(), Some(ctrl.status()));
    assert!(!wizard.root_problem().unwrap().is_empty());

    assert!(wizard.add_folder(&mut ctrl, &file_url(legacy.path())));
    assert!(wizard.can_advance(&ctrl));
    assert!(wizard.root_problem().is_none());

    assert!(wizard.next(&ctrl));
    assert!(ctrl.chosen().contains("setting:grid.font"));
    assert!(wizard.import(&mut ctrl));
    assert_eq!(wizard.step(), 3);
    assert!(ctrl.pending());
    assert!(ctrl.can_roll_back());

    assert!(wizard.confirm_rollback(&mut ctrl));
    assert_eq!(
        wizard.result_headline(),
        "Rolled back to the settings before the last import."
    );
    drop(ctrl);

    let restarted = open_controller(home.path(), vec![]);
    assert_eq!(
        restarted.store().unwrap().settings().text("grid.font"),
        "Tahoma"
    );
}

// parity: ShellTest::startingLeavesTheRemovedFeaturesRulesAloneAndSaysSo
#[test]
fn starting_leaves_the_removed_features_rules_alone_and_says_so() {
    let home = TempDir::new("removed-rules");
    let rules =
        b"version = 1\n\n[[rule]]\ndescription = \"Mine\"\nfind = \"teh\"\nreplace = \"the\"\n";
    let legacy = b"#HikariSub rules file\r\n1\r\nMine\x0cteh\x0cthe\x0c1\r\n";
    write_file(&home.join("rules.toml"), rules);
    write_file(&home.join("Rules.txt"), legacy);

    let notice = check_removed_features_rules(home.path()).expect("removed rules notice");
    assert_eq!(notice.path, home.join("rules.toml"));
    assert_eq!(
        notice.message,
        format!(
            "Fix minor errors was removed. Your rules stay in {}, unused.",
            home.join("rules.toml").to_string_lossy()
        )
    );

    let _ctrl = open_controller(home.path(), vec![]);
    assert_eq!(fs::read(home.join("rules.toml")).unwrap(), rules);
    assert_eq!(fs::read(home.join("Rules.txt")).unwrap(), legacy);
    assert!(!home.join("Rules.txt.old").exists());
}
