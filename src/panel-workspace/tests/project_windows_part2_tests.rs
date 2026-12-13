use hikari_i18n::I18n;
use hikari_panel_workspace::{
    InstalledPluginManifest, PluginManifestSetting, PluginSettingKind, ProjectWindowsCoordinator,
    ScriptInfoOnSaveAction, ShellWindowId, TierMenuKey, canonical_existing_dir,
    canonical_existing_path, document_style_names,
};
use hikari_settings::{ClashAction, ClashChoice, SettingValue, Tier, TieredName, ids};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDirGuard {
    root: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-project-windows-p2-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp dir");
        Self { root }
    }

    fn folder(&self, name: &str, with_project: bool) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).expect("mkdir");
        if with_project {
            fs::create_dir_all(dir.join(".hikari")).expect("mkdir .hikari");
        }
        dir
    }

    fn file(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_all(path: &Path, content: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir parent");
    }
    fs::write(path, content).expect("write file");
}

fn write_ass(path: &Path, text: &str) -> PathBuf {
    let body = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,{text}\n"
    );
    write_all(path, body);
    path.to_path_buf()
}

fn catalog_line(name: &str) -> String {
    format!(
        "Style: {name},Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n"
    )
}

fn row_keys(rows: &[TieredName]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let prefix = match r.tier {
                Tier::Project => "project",
                Tier::Mine => "mine",
            };
            if r.hidden {
                format!("{prefix}:{} (hidden)", r.name)
            } else {
                format!("{prefix}:{}", r.name)
            }
        })
        .collect()
}

fn set_my_script_info_defaults(coord: &mut ProjectWindowsCoordinator) {
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_TITLE, "Show"));
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_TITLE_ON, true));
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_TRANSLATION, "Mine"));
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_TRANSLATION_ON, true));
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_TIMING, "Unused"));
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_TIMING_ON, false));
}

// parity: ProjectWindowsTests::saveWritesScriptInfoFromTheWindowsProject
#[test]
fn save_writes_script_info_from_the_windows_project() {
    let dir = TempDirGuard::new("script-info-save");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    set_my_script_info_defaults(&mut coord);

    let loose = dir.folder("loose", false);
    let show = dir.folder("show", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[scriptProperties]\ntranslation = \"Team\"\n",
    );

    coord.open_folder(&loose, ShellWindowId(0));
    let mine = write_ass(&loose.join("mine.ass"), "a");
    let mine_id = coord.open_file(&mine).expect("open mine");

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(w.0 > 0);
    let team = write_ass(&show.join("ep01.ass"), "a");
    let team_id = coord.open_file(&team).expect("open team");

    assert!(coord.save_document_with_script_info(team_id));
    assert!(coord.save_document_with_script_info(mine_id));

    let team_text = fs::read_to_string(&team).expect("read team");
    let mine_text = fs::read_to_string(&mine).expect("read mine");
    assert!(team_text.contains("Title: Show\n"), "{team_text}");
    assert!(
        team_text.contains("Original Translation: Team\n"),
        "{team_text}"
    );
    assert!(!team_text.contains("Original Timing"), "{team_text}");
    assert!(
        mine_text.contains("Original Translation: Mine\n"),
        "{mine_text}"
    );
}

// parity: ProjectWindowsTests::askForChangeShowsTheChangesBeforeSaving
#[test]
fn ask_for_change_shows_the_changes_before_saving() {
    let dir = TempDirGuard::new("ask-for-change");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    set_my_script_info_defaults(&mut coord);
    assert!(coord.set_setting(ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE, true));

    let show = dir.folder("asked", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[scriptProperties]\ntranslation = \"Team\"\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let path = write_ass(&show.join("ep02.ass"), "a");
    coord.open_file(&path).expect("open");

    assert!(coord.request_save_subtitles(w));
    assert_eq!(
        coord
            .script_info_on_save_dialog()
            .expect("dialog")
            .rows
            .len(),
        2
    );
    assert!(coord.answer_script_info_dialog(ScriptInfoOnSaveAction::Cancel));
    assert!(coord.script_info_on_save_dialog().is_none());
    assert!(!fs::read_to_string(&path).unwrap().contains("Title: Show"));

    assert!(coord.request_save_subtitles(w));
    assert!(coord.script_info_on_save_dialog().is_some());
    assert!(coord.answer_script_info_dialog(ScriptInfoOnSaveAction::Skip));
    assert!(coord.script_info_on_save_dialog().is_none());
    let after_skip = fs::read_to_string(&path).unwrap();
    assert!(after_skip.contains("Dialogue"));
    assert!(!after_skip.contains("Title: Show"));
    assert!(coord.settings().boolean(
        ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE,
        hikari_settings::WindowId(0)
    ));

    assert!(coord.request_save_subtitles(w));
    assert!(coord.toggle_script_info_dialog_row(0, false));
    assert!(coord.answer_script_info_dialog(ScriptInfoOnSaveAction::Ok));
    assert!(coord.script_info_on_save_dialog().is_none());
    let after_ok = fs::read_to_string(&path).unwrap();
    assert!(
        after_ok.contains("Original Translation: Team\n"),
        "{after_ok}"
    );
    assert!(!after_ok.contains("Title: Show"), "{after_ok}");
}

// parity: ProjectWindowsTests::theProjectTabWritesOnlyProjectToml
#[test]
fn the_project_tab_writes_only_project_toml() {
    let dir = TempDirGuard::new("project-tab-writes");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    assert!(coord.set_setting(ids::EDITOR_SPELLCHECKER, true));

    let show = dir.folder("tabbed", true);
    let local = "version = 1\n[grammar]\nlanguage = 2\n";
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n# Shared by the team.\n[editor]\nspellchecker = false\n",
    );
    write_all(&show.join(".hikari/project.local.toml"), local);
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(!coord.project_needs_trust(w));

    assert_eq!(
        coord.settings_elsewhere(w, false, ids::EDITOR_SPELLCHECKER),
        "Set in this project"
    );
    assert_eq!(
        coord.settings_elsewhere(w, false, "grammar.language"),
        "Set in this project"
    );
    assert!(
        coord
            .settings_elsewhere(w, false, ids::EDITOR_DICTIONARY_LANGUAGE)
            .is_empty()
    );

    assert_eq!(
        coord.settings_elsewhere(w, true, ids::EDITOR_SPELLCHECKER),
        "Set in this project"
    );
    assert_eq!(
        coord.settings_elsewhere(w, true, "grammar.language"),
        "Set in project.local.toml"
    );
    assert!(!coord.project_setting_control_enabled(w, "grammar.language"));
    assert_eq!(
        coord.settings_elsewhere(w, true, ids::SCRIPT_PROPERTIES_TITLE),
        "Uses yours"
    );

    assert!(coord.project_put(
        w,
        ids::SCRIPT_PROPERTIES_TITLE,
        SettingValue::Text("Show".to_owned())
    ));
    assert!(coord.project_put(w, ids::SCRIPT_PROPERTIES_TITLE_ON, SettingValue::Bool(true)));
    assert!(coord.project_reset_setting(w, ids::EDITOR_SPELLCHECKER));

    let shared = fs::read_to_string(show.join(".hikari/project.toml")).unwrap();
    assert!(shared.contains("# Shared by the team."), "{shared}");
    assert!(!shared.contains("spellchecker"), "{shared}");
    assert!(shared.contains("title = \"Show\""), "{shared}");
    assert!(shared.contains("titleOn = true"), "{shared}");
    assert_eq!(
        fs::read_to_string(show.join(".hikari/project.local.toml")).unwrap(),
        local
    );

    let overrides = coord.project_overrides(w);
    assert!(overrides.contains(&ids::SCRIPT_PROPERTIES_TITLE.to_owned()));
    assert!(overrides.contains(&"grammar.language".to_owned()));
    assert!(!overrides.contains(&ids::EDITOR_SPELLCHECKER.to_owned()));
    assert_eq!(
        coord.settings_elsewhere(w, true, ids::SCRIPT_PROPERTIES_TITLE),
        "Set in this project"
    );
    assert_eq!(
        coord.settings_elsewhere(w, false, ids::SCRIPT_PROPERTIES_TITLE),
        "Set in this project"
    );
    assert!(
        coord
            .settings_elsewhere(w, false, ids::SCRIPT_PROPERTIES_SCRIPT)
            .is_empty()
    );
    assert!(
        coord
            .settings_elsewhere(w, false, ids::SCRIPT_PROPERTIES_ASK_FOR_CHANGE)
            .is_empty()
    );

    assert!(coord.project_put(w, ids::EDITOR_SPELLCHECKER, SettingValue::Bool(false)));
    let shared2 = fs::read_to_string(show.join(".hikari/project.toml")).unwrap();
    assert!(shared2.contains("spellchecker = false"), "{shared2}");
    assert!(coord.user_boolean(ids::EDITOR_SPELLCHECKER));
}

// parity: ProjectWindowsTests::theProjectTabSetsAPluginsProjectableSettingsOnly
#[test]
fn the_project_tab_sets_a_plugins_projectable_settings_only() {
    let dir = TempDirGuard::new("plugin-projectable");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    coord.install_plugin(InstalledPluginManifest {
        id: "com.example.kf".to_owned(),
        settings: vec![
            PluginManifestSetting {
                id: "size".to_owned(),
                title: "Size".to_owned(),
                kind: PluginSettingKind::Integer,
                default: json!(10),
                projectable: true,
            },
            PluginManifestSetting {
                id: "host".to_owned(),
                title: "Host".to_owned(),
                kind: PluginSettingKind::String,
                default: json!(""),
                projectable: false,
            },
            PluginManifestSetting {
                id: "mode".to_owned(),
                title: "Mode".to_owned(),
                kind: PluginSettingKind::Choice(vec![
                    ("fast".to_owned(), "Fast".to_owned()),
                    ("slow".to_owned(), "Slow".to_owned()),
                ]),
                default: json!("fast"),
                projectable: true,
            },
            PluginManifestSetting {
                id: "hosts".to_owned(),
                title: "Hosts".to_owned(),
                kind: PluginSettingKind::List,
                default: json!([]),
                projectable: true,
            },
            PluginManifestSetting {
                id: "token".to_owned(),
                title: "Token".to_owned(),
                kind: PluginSettingKind::Secret,
                default: json!(""),
                projectable: false,
            },
        ],
    });
    coord.set_keychain_secret("plugin/com.example.kf/token", "t0");

    let show = dir.folder("plugged", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n# Shared by the team.\n[plugins.\"com.example.kf\"]\nsize = 3\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(coord.trust_project(w));

    let rows = coord.project_plugin_settings(w, "com.example.kf");
    let keys: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(keys, vec!["hosts", "mode", "size"]);
    assert_eq!(
        rows.iter()
            .find(|r| r.id == "size")
            .and_then(|r| r.project.as_ref()),
        Some(&json!(3))
    );
    assert_eq!(
        coord
            .plugin_secret_value("com.example.kf", "token")
            .as_deref(),
        Some("t0")
    );

    assert_eq!(
        coord.set_project_plugin_setting(w, "com.example.kf", "mode", "\"slow\""),
        ""
    );
    assert_eq!(
        coord.set_project_plugin_setting(w, "com.example.kf", "mode", "\"Slow\""),
        "“mode” must be one of: Fast, Slow"
    );
    assert_eq!(
        coord.set_project_plugin_setting(w, "com.example.kf", "host", "\"a\""),
        "A project can’t set “Host”."
    );
    assert!(
        !coord
            .set_project_plugin_setting(w, "com.example.kf", "token", "\"t\"")
            .is_empty()
    );
    assert_eq!(
        coord.set_project_plugin_setting(w, "com.example.kf", "hosts", r#"["a.example"]"#),
        ""
    );

    let rows = coord.project_plugin_settings(w, "com.example.kf");
    assert_eq!(
        rows.iter()
            .find(|r| r.id == "mode")
            .and_then(|r| r.project.as_ref()),
        Some(&json!("slow"))
    );
    assert_eq!(
        rows.iter()
            .find(|r| r.id == "hosts")
            .and_then(|r| r.project.as_ref()),
        Some(&json!(["a.example"]))
    );

    assert_eq!(
        coord.settings_elsewhere(w, false, "plugin.com.example.kf.size"),
        "Set in this project"
    );
    assert!(
        coord
            .settings_elsewhere(w, false, "plugin.com.example.kf.host")
            .is_empty()
    );
    assert_eq!(
        coord.settings_elsewhere(w, true, "plugin.com.example.kf.size"),
        "Set in this project"
    );
    assert!(coord.project_reset_setting(w, "plugin.com.example.kf.size"));
    assert_eq!(
        coord.settings_elsewhere(w, true, "plugin.com.example.kf.size"),
        "Uses yours"
    );

    let shared = fs::read_to_string(show.join(".hikari/project.toml")).unwrap();
    assert!(shared.contains("# Shared by the team."), "{shared}");
    assert!(!shared.contains("size"), "{shared}");
    assert!(shared.contains("mode = \"slow\""), "{shared}");
    assert!(
        !shared.contains("token") && !shared.contains("host ="),
        "{shared}"
    );

    assert!(
        coord
            .set_user_plugin_setting("com.example.kf", "token", "\"t1\"")
            .is_ok()
    );
    assert_eq!(
        coord.keychain_secret("plugin/com.example.kf/token"),
        Some("t1")
    );
    coord.reset_user_plugin_setting("com.example.kf", "token");
    assert!(
        coord
            .keychain_secret("plugin/com.example.kf/token")
            .is_none()
    );
}

// parity: ProjectWindowsTests::aProjectWithScriptsAsksForTrust
#[test]
fn a_project_with_scripts_asks_for_trust() {
    let dir = TempDirGuard::new("trust-scripts");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("scripted", true);
    fs::create_dir_all(show.join(".hikari/automation")).expect("mkdir automation");
    let w = coord.open_folder(&show, ShellWindowId(0)).window;

    assert!(coord.project_trust_bar(w).visible);
    coord.dismiss_project_trust_bar(w);
    assert!(!coord.project_trust_bar(w).visible);
    assert!(coord.project_needs_trust(w));

    coord.clear_project_trust_bar_dismissed(w);
    assert!(coord.project_trust_bar(w).visible);
    assert!(coord.trust_project(w));
    assert!(!coord.project_trust_bar(w).visible);
    assert!(!coord.project_needs_trust(w));
    let trusted_list = coord
        .settings()
        .list(ids::TRUST_FOLDERS, hikari_settings::WindowId(0));
    let expected = canonical_existing_dir(&show)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(trusted_list.contains(&expected));

    let plugged = dir.folder("plugged", true);
    write_all(
        &plugged.join(".hikari/project.toml"),
        "version = 1\n[plugins]\nsample = true\n",
    );
    let other = coord.open_folder(&plugged, w).window;
    assert!(other != w);
    assert!(coord.project_needs_trust(other));
}

// parity: ProjectWindowsTests::aProjectsOwnAiKeysWaitForTrust
#[test]
fn a_projects_own_ai_keys_wait_for_trust() {
    let dir = TempDirGuard::new("ai-keys-trust");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    coord.set_env_override("HIKARI_PJ10_TEST_KEY", "sk-from-env");
    let show = dir.folder("keyed", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[ai.keys]\nopenai = { env = \"HIKARI_PJ10_TEST_KEY\", entry = \"openai\" }\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let root = coord.project_root(w).unwrap().to_path_buf();

    assert_eq!(coord.project_trust_reasons(w), vec!["keys"]);
    let bar = coord.project_trust_bar(w);
    assert!(bar.visible);
    assert!(bar.text.contains("AI keys"), "{}", bar.text);
    assert!(coord.project_ai_key(&root, "openai").is_none());

    let page = coord.project_ai_keys(w);
    assert_eq!(page.rows[0].id, "openai");
    assert_eq!(page.rows[0].used, "untrusted");

    assert!(coord.trust_project(w));
    assert!(!coord.project_trust_bar(w).visible);
    assert_eq!(
        coord.project_ai_key(&root, "openai").as_deref(),
        Some("sk-from-env")
    );
    assert!(coord.project_ai_key(&root, "anthropic").is_none());

    let page = coord.project_ai_keys(w);
    assert_eq!(page.rows[0].used, "env");
    assert_eq!(page.rows[0].from, "HIKARI_PJ10_TEST_KEY");
    assert!(!page.rows[0].id.contains("sk-from-env"));
    assert!(!page.rows[0].used.contains("sk-from-env"));
    assert!(!page.rows[0].from.contains("sk-from-env"));

    coord.clear_env_override("HIKARI_PJ10_TEST_KEY");
    write_all(
        &show.join(".hikari/credentials.toml"),
        "version = 1\n[keys]\nopenai = \"sk-from-file\"\n",
    );
    assert_eq!(
        coord.project_ai_key(&root, "openai").as_deref(),
        Some("sk-from-file")
    );
}

// parity: ProjectWindowsTests::aNamedKeyNobodyHasAsksNoTrust
#[test]
fn a_named_key_nobody_has_asks_no_trust() {
    let dir = TempDirGuard::new("unkeyed");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("unkeyed", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[ai.keys]\nopenai = { entry = \"openai\" }\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(!coord.project_needs_trust(w));
    assert!(!coord.project_trust_bar(w).visible);
    let page = coord.project_ai_keys(w);
    assert_eq!(page.rows[0].used, "untrusted");
}

// parity: ProjectWindowsTests::theCredentialsFileOpensThroughTheDesktopHandoff
#[test]
fn the_credentials_file_opens_through_the_desktop_handoff() {
    let dir = TempDirGuard::new("creds-handoff");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("credentialed", true);
    write_all(&show.join(".hikari/project.toml"), "version = 1\n");
    let w = coord.open_folder(&show, ShellWindowId(0)).window;

    assert!(!coord.open_project_credentials(w));
    assert!(coord.opened_external_urls().is_empty());

    let credentials = show.join(".hikari/credentials.toml");
    write_all(
        &credentials,
        "version = 1\n[keys]\nopenai = \"sk-handed-off\"\n",
    );
    assert!(coord.open_project_credentials(w));
    assert_eq!(coord.opened_external_urls().len(), 1);
    assert_eq!(
        coord.opened_external_urls()[0],
        canonical_existing_path(&credentials).unwrap()
    );
}

// parity: ProjectWindowsTests::aKeyInProjectTomlIsIgnoredAndMovesToTheCredentialsFile
#[test]
fn a_key_in_project_toml_is_ignored_and_moves_to_the_credentials_file() {
    let dir = TempDirGuard::new("leaky-key");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("leaky", true);
    let shared = show.join(".hikari/project.toml");
    write_all(
        &shared,
        "version = 1\n# Shared by the team.\n[ai.keys]\nopenrouter = \"sk-or-leaked\"\n",
    );
    let canon = canonical_existing_dir(&show).unwrap();
    assert!(coord.set_setting(
        ids::TRUST_FOLDERS,
        vec![canon.to_string_lossy().into_owned()]
    ));

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let root = coord.project_root(w).unwrap().to_path_buf();
    assert_eq!(coord.project_key_values_found(w), vec!["openrouter"]);
    assert!(coord.project_ai_key(&root, "openrouter").is_none());
    let bar = coord.project_key_values_bar(w);
    assert!(bar.visible);
    assert!(!bar.text.contains("sk-or"), "{}", bar.text);

    assert!(coord.move_project_keys_to_credentials(w));
    let after = fs::read_to_string(&shared).unwrap();
    assert!(!after.contains("sk-or-leaked"), "{after}");
    assert!(after.contains("# Shared by the team."), "{after}");
    assert!(
        after.contains("openrouter = { entry = \"openrouter\" }"),
        "{after}"
    );
    assert!(
        fs::read_to_string(show.join(".hikari/credentials.toml"))
            .unwrap()
            .contains("openrouter = \"sk-or-leaked\"")
    );
    assert!(
        fs::read_to_string(show.join(".hikari/.gitignore"))
            .unwrap()
            .contains("credentials.toml")
    );
    assert!(coord.project_key_values_found(w).is_empty());
    assert!(!coord.project_key_values_bar(w).visible);
    assert_eq!(
        coord.project_ai_key(&root, "openrouter").as_deref(),
        Some("sk-or-leaked")
    );
}

// parity: ProjectWindowsTests::createCredentialsFileFromTheProjectAiPage
#[test]
fn create_credentials_file_from_the_project_ai_page() {
    let dir = TempDirGuard::new("create-creds");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("fresh", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[ai.keys]\nanthropic = { entry = \"anthropic\" }\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;

    let before = coord.project_ai_keys(w);
    assert!(before.visible);
    assert!(before.credentials_create_visible);
    assert!(!before.credentials_open_visible);

    assert!(coord.create_project_credentials(w));
    let after = coord.project_ai_keys(w);
    assert!(!after.credentials_create_visible);
    assert!(after.credentials_open_visible);
    assert!(
        fs::read_to_string(show.join(".hikari/credentials.toml"))
            .unwrap()
            .contains("anthropic = \"\"")
    );
    assert_eq!(
        fs::read_to_string(show.join(".hikari/.gitignore")).unwrap(),
        "credentials.toml\nproject.local.toml\n"
    );
    assert!(!show.join(".gitignore").exists());
}

// parity: ProjectWindowsTests::projectScriptsLoadOnlyOnceTrustedAndOnlyInTheirWindow
#[test]
fn project_scripts_load_only_once_trusted_and_only_in_their_window() {
    let dir = TempDirGuard::new("autoload-scripts");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("autoloaded", true);
    let script_path = show.join(".hikari/automation/autoload/fx.lua");
    write_all(&script_path, "script_name = 'fx'\n");
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let script = canonical_existing_path(&script_path).unwrap();

    assert_eq!(coord.locked_scripts(w), vec![script.clone()]);
    assert!(!coord.autoload_scripts().contains(&script));

    assert!(coord.trust_project(w));
    assert!(coord.locked_scripts(w).is_empty());
    assert!(coord.autoload_scripts().contains(&script));
    assert!(coord.script_shown_in(&script, w));
    assert_eq!(coord.script_tier_of(&script, w), "project");

    let plain = dir.folder("plain", true);
    let other = coord.open_folder(&plain, w).window;
    assert_ne!(other, w);
    assert!(!coord.script_shown_in(&script, other));
    assert!(coord.script_tier_of(&script, other).is_empty());

    assert!(coord.review_close_project(w).is_empty());
    assert!(coord.finish_close_project(w));
    assert!(!coord.autoload_scripts().contains(&script));
}

// parity: ProjectWindowsTests::aTrustedProjectOffersItsMissingPlugins
#[test]
fn a_trusted_project_offers_its_missing_plugins() {
    let dir = TempDirGuard::new("missing-plugins");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("plugins", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[plugins]\nenabled = [\"not-installed\"]\n[plugins.\"kf\"]\nsize = 3\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;

    let before = coord.project_plugins(w);
    assert!(!before.trusted);
    assert_eq!(before.named, vec!["not-installed", "kf"]);
    assert!(before.missing.is_empty());

    assert!(coord.trust_project(w));
    let after = coord.project_plugins(w);
    assert!(after.trusted);
    assert_eq!(after.missing, vec!["not-installed"]);
}

// parity: ProjectWindowsTests::projectFontFoldersJoinTheWindowsFonts
#[test]
fn project_font_folders_join_the_windows_fonts() {
    let dir = TempDirGuard::new("project-fonts");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("fonted", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\nfonts = [\"fonts\", \"../missing-fonts\"]\n",
    );
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/attachments/HikariAttachedTest.ttf");
    fs::create_dir_all(show.join("fonts")).expect("mkdir fonts");
    fs::copy(&fixture, show.join("fonts/HikariAttachedTest.ttf")).expect("copy font fixture");

    assert_ne!(
        coord
            .resolve_font_family(ShellWindowId(0), "HikariAttachedTest")
            .kind,
        "requested"
    );
    assert!(
        !coord
            .all_fonts(Some(ShellWindowId(0)))
            .contains(&"HikariAttachedTest".to_owned())
    );

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let res = coord.resolve_font_family(w, "HikariAttachedTest");
    assert_eq!(res.kind, "requested");
    assert!(
        res.file
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some("HikariAttachedTest.ttf")
    );
    assert!(
        coord
            .all_fonts(Some(w))
            .contains(&"HikariAttachedTest".to_owned())
    );
    assert!(
        !coord
            .all_fonts(None)
            .contains(&"HikariAttachedTest".to_owned())
    );

    let ep = write_ass(&show.join("ep01.ass"), "{\\fnHikariAttachedTest}Abc");
    coord.open_file(&ep).expect("open ep01");
    let report = coord.font_collector_check(w);
    assert!(report.done);
    assert_eq!(
        report.directory,
        Some(canonical_existing_dir(&show.join("fonts")).unwrap())
    );
    assert!(
        report.log_text.contains("Found font “HikariAttachedTest”"),
        "{}",
        report.log_text
    );
    assert!(
        !report.log_text.contains("Cannot find"),
        "{}",
        report.log_text
    );
}

// parity: ProjectWindowsTests::styleCatalogsHaveAProjectTier
#[test]
fn style_catalogs_have_a_project_tier() {
    let dir = TempDirGuard::new("style-catalogs-tier");
    let user_dir = dir.file("user");
    write_all(
        &user_dir.join("Catalog/Default.sty"),
        catalog_line("Mine default"),
    );
    write_all(
        &user_dir.join("Catalog/Show.sty"),
        catalog_line("Mine show"),
    );

    let mut coord =
        ProjectWindowsCoordinator::new(&user_dir, dir.file("Dictionary"), I18n::bundled());
    assert!(!coord.style_manager_snapshot(ShellWindowId(0)).has_project);
    assert_eq!(
        row_keys(&coord.style_catalog_rows(ShellWindowId(0))),
        vec!["mine:Default", "mine:Show"]
    );

    let show = dir.folder("tiered", true);
    let project_catalogs = show.join(".hikari/catalogs");
    write_all(
        &project_catalogs.join("Show.sty"),
        catalog_line("Project show"),
    );

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    coord
        .open_file(write_ass(&show.join("ep.ass"), "a"))
        .expect("open ep");
    assert!(coord.style_manager_snapshot(w).has_project);
    assert_eq!(
        row_keys(&coord.style_catalog_rows(w)),
        vec!["project:Show", "mine:Default", "mine:Show (hidden)"]
    );

    assert!(coord.choose_style_catalog(w, "Show", None));
    let snap = coord.style_manager_snapshot(w);
    assert_eq!(snap.catalog_tier, "project");
    assert_eq!(snap.catalog_tier_label, "Project");
    assert_eq!(snap.store_styles, vec!["Project show"]);
    assert_eq!(
        coord
            .settings()
            .text(ids::STYLES_LAST_CATALOG, hikari_settings::WindowId(0)),
        "Show"
    );

    assert!(coord.choose_style_catalog(w, "Show", Some(Tier::Mine)));
    let hidden_snap = coord.style_manager_snapshot(w);
    assert!(hidden_snap.catalog_read_only);
    assert!(hidden_snap.catalog_hidden_banner);
    assert!(!hidden_snap.store_commands_enabled);
    assert_eq!(hidden_snap.store_styles, vec!["Mine show"]);
    assert!(coord.remove_styles_from_active_catalog(w, &[0]).is_empty());
    assert_eq!(
        coord.style_manager_snapshot(w).store_styles,
        vec!["Mine show"]
    );

    let clashes = coord.style_catalog_transfer_clashes(w);
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0].suggestion, "Show (2)");
    let landed = coord.transfer_active_style_catalog(
        w,
        false,
        &ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        },
    );
    assert_eq!(landed.as_deref(), Some("Show (2)"));
    assert!(project_catalogs.join("Show (2).sty").is_file());
    assert!(
        fs::read_to_string(project_catalogs.join("Show (2).sty"))
            .unwrap()
            .contains("Mine show")
    );
    assert!(
        fs::read_to_string(project_catalogs.join("Show.sty"))
            .unwrap()
            .contains("Project show")
    );

    assert!(coord.choose_style_catalog(w, "Show (2)", Some(Tier::Project)));
    assert_eq!(
        coord
            .transfer_active_style_catalog(w, true, &ClashChoice::default())
            .as_deref(),
        Some("Show (2)")
    );
    assert!(user_dir.join("Catalog/Show (2).sty").is_file());
    assert!(!project_catalogs.join("Show (2).sty").exists());
    assert_eq!(coord.style_manager_snapshot(w).catalog_tier, "mine");

    assert_eq!(coord.new_style_catalog_button_text(), "Save to project");
    assert!(coord.create_style_catalog(w, "Signs"));
    assert_eq!(coord.style_manager_snapshot(w).catalog, "Signs");
    assert_eq!(coord.style_manager_snapshot(w).catalog_tier, "project");
    assert!(project_catalogs.join("Signs.sty").is_file());

    coord.set_save_tier_choice("styleCatalogs", Tier::Mine);
    assert_eq!(coord.new_style_catalog_button_text(), "Save to yours");
    assert!(
        coord
            .settings()
            .list(ids::WORKSPACE_SAVE_TIERS, hikari_settings::WindowId(0))
            .contains(&"styleCatalogs\tmine".to_owned())
    );
    assert!(coord.create_style_catalog(w, "Personal"));
    assert_eq!(coord.style_manager_snapshot(w).catalog, "Personal");
    assert_eq!(coord.style_manager_snapshot(w).catalog_tier, "mine");
    assert!(user_dir.join("Catalog/Personal.sty").is_file());
    assert_eq!(coord.new_style_catalog_button_text(), "Save to yours");
}

// parity: ProjectWindowsTests::newFilesTakeTheirStylesFromTheWindowsCatalogue
#[test]
fn new_files_take_their_styles_from_the_windows_catalogue() {
    let dir = TempDirGuard::new("new-files-catalog");
    let user_dir = dir.file("user");
    write_all(
        &user_dir.join("Catalog/House.sty"),
        format!("{}{}", catalog_line("Mine house"), catalog_line("Default")),
    );
    write_all(&user_dir.join("Catalog/Empty.sty"), b"\xEF\xBB\xBF");

    let mut coord =
        ProjectWindowsCoordinator::new(&user_dir, dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("house", true);
    write_all(
        &show.join(".hikari/catalogs/Signs.sty"),
        catalog_line("Project sign"),
    );
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[new]\nstyleCatalog = \"Signs\"\n",
    );

    let inspect_new =
        |coord: &mut ProjectWindowsCoordinator, win: ShellWindowId| -> (Vec<String>, bool) {
            let id = coord.add_page(win);
            let session = coord.store().session(id).expect("session");
            let doc = session.document();
            let storage = doc
                .script_info(b"Last Style Storage")
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            let line_style = doc
                .lines()
                .next()
                .map(|l| String::from_utf8_lossy(&l.style).into_owned())
                .unwrap_or_default();
            let mut out = vec![storage, line_style];
            out.extend(document_style_names(doc));
            (out, session.is_dirty())
        };

    assert_eq!(
        inspect_new(&mut coord, ShellWindowId(0)).0,
        vec!["Default", "Default", "Default"]
    );
    assert!(coord.set_setting(ids::NEW_STYLE_CATALOG, "House"));
    let (house_out, dirty) = inspect_new(&mut coord, ShellWindowId(0));
    assert_eq!(house_out, vec!["House", "Default", "Mine house", "Default"]);
    assert!(!dirty);

    assert!(coord.set_setting(ids::NEW_STYLE_CATALOG, "Gone"));
    assert_eq!(
        inspect_new(&mut coord, ShellWindowId(0)).0,
        vec!["Default", "Default", "Default"]
    );
    assert!(coord.set_setting(ids::NEW_STYLE_CATALOG, "Empty"));
    assert_eq!(
        inspect_new(&mut coord, ShellWindowId(0)).0,
        vec!["Default", "Default", "Default"]
    );

    assert!(coord.set_setting(ids::NEW_STYLE_CATALOG, "House"));
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(w.0 > 0);
    assert!(
        coord
            .project_overrides(w)
            .contains(&ids::NEW_STYLE_CATALOG.to_owned())
    );
    assert_eq!(
        inspect_new(&mut coord, w).0,
        vec!["Signs", "Project sign", "Project sign"]
    );

    let (yours_cur, yours_opts) = coord.new_file_style_catalog_options(w, false);
    assert_eq!(yours_cur, "House");
    assert_eq!(yours_opts.len(), 4);
    let (proj_cur, _) = coord.new_file_style_catalog_options(w, true);
    assert_eq!(proj_cur, "Signs");

    coord.activate_window(ShellWindowId(0));
    assert_eq!(
        inspect_new(&mut coord, ShellWindowId(0)).0,
        vec!["House", "Default", "Mine house", "Default"]
    );
}

// parity: ProjectWindowsTests::styleCatalogueShowsItsNamesWithAProject
#[test]
fn style_catalogue_shows_its_names_with_a_project() {
    let dir = TempDirGuard::new("style-catalogue-names");
    let user_dir = dir.file("user");
    write_all(
        &user_dir.join("Catalog/Default.sty"),
        catalog_line("Mine default"),
    );
    write_all(
        &user_dir.join("Catalog/Film subtitles.sty"),
        catalog_line("Mine film"),
    );

    let mut coord =
        ProjectWindowsCoordinator::new(&user_dir, dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("named", true);
    write_all(
        &show.join(".hikari/catalogs/Sprite Fright.sty"),
        catalog_line("Project sign"),
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    coord
        .open_file(write_ass(&show.join("ep.ass"), "a"))
        .expect("open");
    assert!(coord.choose_style_catalog(w, "Sprite Fright", Some(Tier::Project)));

    for theme in ["light", "dark"] {
        assert!(coord.set_setting(ids::APPEARANCE_FOLLOW_SYSTEM, false));
        assert!(coord.set_setting(ids::APPEARANCE_THEME, theme));
        let snap = coord.style_manager_snapshot(w);
        assert!(snap.tier_menu_button_visible);
        assert!(snap.picker_width_px >= snap.max_label_width_px + snap.padding_px);
        assert!(!snap.any_row_truncated);
        assert_eq!(
            row_keys(&snap.rows),
            vec![
                "project:Sprite Fright",
                "mine:Default",
                "mine:Film subtitles",
            ]
        );
    }
}

// parity: ProjectWindowsTests::fontCatalogsAndLayoutsHaveAProjectTier
#[test]
fn font_catalogs_and_layouts_have_a_project_tier() {
    let dir = TempDirGuard::new("fonts-layouts-tier");
    let user_dir = dir.file("user");
    let mut coord =
        ProjectWindowsCoordinator::new(&user_dir, dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("tieredlists", true);
    let hikari_dir = show.join(".hikari");

    assert!(coord.font_catalog_add(ShellWindowId(0), "Signs", Tier::Mine));
    assert!(!coord.font_catalog_has_project(ShellWindowId(0)));

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(!hikari_dir.join("catalogs").exists());
    assert!(coord.font_catalog_has_project(w));

    assert!(coord.font_catalog_add(w, "signs", Tier::Project));
    assert!(coord.font_catalog_set_fonts("signs", Tier::Project, vec!["Arial".to_owned()]));
    assert_eq!(
        row_keys(&coord.font_catalog_rows(w)),
        vec!["project:signs", "mine:Signs (hidden)"]
    );
    assert_eq!(coord.font_catalog_names(w), vec!["signs"]);
    assert_eq!(coord.font_catalog_size(w, "signs", None), 1);
    assert_eq!(coord.font_catalog_size(w, "Signs", Some(Tier::Mine)), 0);
    assert!(coord.save_font_catalogs(w));

    let project_fonts = hikari_dir.join("catalogs/fonts.toml");
    let mine_fonts = user_dir.join("Catalog/fonts.toml");
    assert!(
        fs::read_to_string(&project_fonts)
            .unwrap()
            .contains("Arial")
    );
    assert!(!fs::read_to_string(&mine_fonts).unwrap().contains("Arial"));

    let clashes = coord.font_catalog_clashes("Signs", Tier::Mine);
    assert_eq!(clashes.len(), 1);
    assert_eq!(clashes[0].suggestion, "signs (2)");
    assert_eq!(
        coord
            .transfer_font_catalog(
                w,
                "Signs",
                Tier::Mine,
                false,
                &ClashChoice {
                    action: ClashAction::Rename,
                    new_name: String::new(),
                },
            )
            .as_deref(),
        Some("Signs (2)")
    );
    assert_eq!(
        coord
            .transfer_font_catalog(w, "Signs (2)", Tier::Project, true, &ClashChoice::default())
            .as_deref(),
        Some("Signs (2)")
    );
    assert_eq!(
        row_keys(&coord.font_catalog_rows(w)),
        vec!["project:signs", "mine:Signs (hidden)", "mine:Signs (2)"]
    );
    assert!(
        fs::read_to_string(&mine_fonts)
            .unwrap()
            .contains("Signs (2)")
    );
    assert!(
        !fs::read_to_string(&project_fonts)
            .unwrap()
            .contains("Signs (2)")
    );

    assert!(coord.save_layout_as(w, "Review", Tier::Mine));
    assert!(!hikari_dir.join("layouts.json").exists());
    assert!(coord.save_layout_as(w, "review", Tier::Project));
    assert_eq!(
        row_keys(&coord.saved_layout_rows(w)),
        vec!["project:review", "mine:Review (hidden)"]
    );

    let project_layouts = hikari_dir.join("layouts.json");
    let mine_layouts = user_dir.join("layouts.json");
    let proj_before = fs::read_to_string(&project_layouts).unwrap();
    let mine_before = fs::read_to_string(&mine_layouts).unwrap();
    assert!(proj_before.contains("review"));
    assert!(coord.apply_saved_layout(w, "Review"));
    assert_eq!(coord.active_layout(), "review");
    assert_eq!(fs::read_to_string(&project_layouts).unwrap(), proj_before);
    assert_eq!(fs::read_to_string(&mine_layouts).unwrap(), mine_before);

    assert_eq!(coord.layout_clashes("review", Tier::Project).len(), 1);
    assert_eq!(
        coord
            .move_layout(
                w,
                "review",
                Tier::Project,
                &ClashChoice {
                    action: ClashAction::Replace,
                    new_name: String::new(),
                },
            )
            .as_deref(),
        Some("review")
    );
    assert_eq!(row_keys(&coord.saved_layout_rows(w)), vec!["mine:review"]);
    assert!(
        !fs::read_to_string(&project_layouts)
            .unwrap()
            .contains("review")
    );

    assert!(coord.review_close_project(w).is_empty());
    assert!(coord.finish_close_project(w));
    assert!(coord.project_root(w).is_none());
    assert_eq!(row_keys(&coord.saved_layout_rows(w)), vec!["mine:review"]);
}

// parity: ProjectWindowsTests::theTierMenusOpenWithTheMenuKey
#[test]
fn the_tier_menus_open_with_the_menu_key() {
    let dir = TempDirGuard::new("tier-menus-key");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("tierkeys", true);
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(coord.font_catalog_add(w, "Signs", Tier::Mine));
    assert!(coord.save_layout_as(w, "Review", Tier::Mine));

    let mut layouts_dialog = coord.manage_layouts_tier_menu_state();
    assert_eq!(layouts_dialog.more_options_text, "More options");
    assert_eq!(layouts_dialog.rename_text, "Rename");
    assert!(layouts_dialog.more_options_tab_focus);
    layouts_dialog.focus_list();
    assert!(layouts_dialog.handle_key(TierMenuKey::ShiftF10));
    assert!(layouts_dialog.menu_visible);
    layouts_dialog.close_menu();
    assert!(!layouts_dialog.menu_visible);

    let mut catalogs_dialog = coord.font_catalog_tier_menu_state();
    assert_eq!(catalogs_dialog.more_options_text, "More options");
    catalogs_dialog.focus_list();
    assert!(catalogs_dialog.handle_key(TierMenuKey::ContextMenu));
    assert!(catalogs_dialog.menu_visible);
    catalogs_dialog.close_menu();
    assert!(!catalogs_dialog.menu_visible);
}

// parity: ProjectWindowsTests::shapesAndTagsReadTheProjectsLists
#[test]
fn shapes_and_tags_read_the_projects_lists() {
    let dir = TempDirGuard::new("shapes-tags");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("tieredtools", true);
    write_all(
        &show.join(".hikari/shapes.toml"),
        "version = 1\n[[shapes]]\nname = \"Star\"\npath = \"m 0 0 l 5 5\"\noriginX = 0\noriginY = 0\n[[shapes]]\nname = \"Circle\"\npath = \"m 0 0 l 9 9\"\noriginX = 0\noriginY = 0\n",
    );
    write_all(
        &show.join(".hikari/tags.toml"),
        "version = 1\n[[tags]]\nname = \"Blur\"\ntag = \"be\"\n",
    );

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let shapes = coord.shape_presets(w);
    assert!(shapes.len() >= 2);
    assert_eq!(shapes[0].name, "Star");
    assert_eq!(shapes[1].name, "Circle");
    assert_eq!(
        shapes
            .iter()
            .filter(|s| s.name.eq_ignore_ascii_case("circle"))
            .count(),
        1
    );

    let tags = coord.all_tags_settings(w);
    assert!(!tags.is_empty());
    assert_eq!(tags[0].name, "Blur");
    assert_eq!(tags[0].tag, "be");
    assert_eq!(tags.iter().filter(|t| t.name == "blur").count(), 0);
}

// parity: ProjectWindowsTests::shiftTimesPresetsHaveAProjectTier
#[test]
fn shift_times_presets_have_a_project_tier() {
    let dir = TempDirGuard::new("shift-presets");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("presets", true);
    let presets = show.join(".hikari/presets.toml");
    write_all(
        &presets,
        "version = 1\n[shiftTimes]\npresets = ['{\"name\":\"Late\",\"values\":{\"timeMs\":900}}']\n",
    );

    assert!(coord.save_shift_preset(ShellWindowId(0), "Late", 100, Some(Tier::Mine)));
    assert!(!coord.shift_preset_ui_state(ShellWindowId(0)).has_project);

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    coord
        .open_file(write_ass(&show.join("ep.ass"), "a"))
        .expect("open");
    assert!(coord.shift_preset_ui_state(w).has_project);
    assert_eq!(
        row_keys(&coord.shift_preset_rows(w)),
        vec!["project:Late", "mine:Late (hidden)"]
    );

    assert!(coord.apply_shift_preset(w, "Late", None));
    let proj_ui = coord.shift_preset_ui_state(w);
    assert_eq!(proj_ui.time_ms, 900);
    assert_eq!(proj_ui.tier_label, "Project");
    assert!(proj_ui.rename_enabled);

    assert!(coord.apply_shift_preset(w, "Late", Some("mine")));
    let mine_ui = coord.shift_preset_ui_state(w);
    assert_eq!(mine_ui.time_ms, 100);
    assert_eq!(mine_ui.tier_label, "Yours");
    assert!(!mine_ui.rename_enabled);
    assert!(!mine_ui.delete_enabled);
    assert_eq!(mine_ui.copy_to_tier_text, "Copy to project");
    assert_eq!(mine_ui.more_options_text, "More options");
    assert_eq!(
        mine_ui.menu_items.join(","),
        "shiftSavePreset,shiftRenamePreset,|,shiftCopyPresetToTier,shiftMovePresetToTier,|,shiftDeletePreset"
    );

    let clashes = coord.shift_preset_transfer_clashes(w);
    assert_eq!(clashes.len(), 1);
    assert_eq!(
        coord
            .transfer_active_shift_preset(
                w,
                false,
                &ClashChoice {
                    action: ClashAction::Rename,
                    new_name: String::new(),
                },
            )
            .as_deref(),
        Some("Late (2)")
    );
    assert!(fs::read_to_string(&presets).unwrap().contains("Late (2)"));

    assert_eq!(
        coord.shift_preset_ui_state(w).save_button_text,
        "Save to project"
    );
    assert!(coord.save_shift_preset(w, "House", 100, None));
    assert!(fs::read_to_string(&presets).unwrap().contains("House"));
    assert_eq!(coord.shift_preset_ui_state(w).tier_text, "project");

    coord.set_save_tier_choice("shiftPresets", Tier::Mine);
    assert_eq!(
        coord.shift_preset_ui_state(w).save_button_text,
        "Save to yours"
    );
    assert!(
        coord
            .settings()
            .list(ids::WORKSPACE_SAVE_TIERS, hikari_settings::WindowId(0))
            .contains(&"shiftPresets\tmine".to_owned())
    );
}

// parity: ProjectWindowsTests::userOnlyStoresIgnoreTheProjectsFiles
#[test]
fn user_only_stores_ignore_the_projects_files() {
    let dir = TempDirGuard::new("user-only-stores");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let recent = coord
        .settings()
        .list(ids::RECENT_SUBTITLES, hikari_settings::WindowId(0));
    let hotkeys = coord
        .settings()
        .list(ids::SHORTCUTS_HOTKEYS, hikari_settings::WindowId(0));

    let show = dir.folder("useronly", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[shortcuts]\nhotkeys = [\"Default\\tCtrl+Q\\tAPP_QUIT\"]\n[recent]\nsubtitles = [\"/x.ass\"]\n[workspace]\nwindowSize = \"10,10\"\n[ai.mcp]\nserver = true\n",
    );
    write_all(
        &show.join(".hikari/hotkeys.toml"),
        "[Default]\n\"Ctrl+Q\" = \"APP_QUIT\"\n",
    );
    write_all(
        &show.join(".hikari/state.json"),
        "{\"recent\": {\"subtitles\": [\"/y.ass\"]}}\n",
    );
    write_all(&show.join(".hikari/ai/providers.json"), "{}\n");
    write_all(&show.join(".hikari/dictionaries/en_US.dic"), "1\nzzz\n");

    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    let overrides = coord.project_overrides(w);
    for id in [
        ids::SHORTCUTS_HOTKEYS,
        ids::RECENT_SUBTITLES,
        ids::WORKSPACE_WINDOW_SIZE,
        ids::AI_MCP_SERVER,
    ] {
        assert!(
            !overrides.contains(&id.to_owned()),
            "unexpected override {id}"
        );
    }
    assert_eq!(
        coord
            .settings()
            .list(ids::RECENT_SUBTITLES, hikari_settings::WindowId(w.0 as u32)),
        recent
    );
    assert_eq!(
        coord.settings().list(
            ids::SHORTCUTS_HOTKEYS,
            hikari_settings::WindowId(w.0 as u32)
        ),
        hotkeys
    );
    assert!(
        !coord
            .settings()
            .boolean(ids::AI_MCP_SERVER, hikari_settings::WindowId(w.0 as u32))
    );
}

// parity: ProjectWindowsTests::recentProjectsDropMissingFolders
#[test]
fn recent_projects_drop_missing_folders() {
    let dir = TempDirGuard::new("recent-missing");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let kept = dir.folder("kept", false);
    let gone = dir.folder("gone", false);
    coord.open_folder(&gone, ShellWindowId(0));
    coord.open_folder(&kept, ShellWindowId(0));
    assert_eq!(coord.home_recent_projects().len(), 2);

    fs::remove_dir_all(&gone).expect("remove gone");
    let rows = coord.home_recent_projects();
    assert_eq!(rows[0].path, canonical_existing_dir(&kept).unwrap());
    assert!(rows.last().unwrap().missing);

    coord.remove_missing_recent_projects();
    assert_eq!(coord.home_recent_projects().len(), 1);
    coord.remove_recent_project(&canonical_existing_dir(&kept).unwrap());
    assert!(coord.home_recent_projects().is_empty());
}

// parity: ProjectWindowsTests::aHiddenWindowStillRunsItsIdleTasksOnceShown
#[test]
fn a_hidden_window_still_runs_its_idle_tasks_once_shown() {
    let dir = TempDirGuard::new("idle-hidden");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let ran = Arc::new(AtomicUsize::new(0));
    let ran_clone = Arc::clone(&ran);
    coord.queue_idle_task(ShellWindowId(0), move || {
        ran_clone.fetch_add(1, Ordering::Relaxed);
    });

    coord.hide_window(ShellWindowId(0));
    assert_eq!(coord.pump_idle_tasks(ShellWindowId(0)), 0);
    assert_eq!(ran.load(Ordering::Relaxed), 0);

    coord.show_window(ShellWindowId(0));
    assert_eq!(ran.load(Ordering::Relaxed), 1);
}

// parity: ProjectWindowsTests::aClosedWindowRunsNoMoreIdleTasks
#[test]
fn a_closed_window_runs_no_more_idle_tasks() {
    let dir = TempDirGuard::new("idle-closed");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let loose = dir.folder("loose", false);
    coord.open_folder(&loose, ShellWindowId(0));
    coord
        .open_file(write_ass(&loose.join("mine.ass"), "a"))
        .expect("open");

    let closing = dir.folder("closing", true);
    let w = coord.open_folder(&closing, ShellWindowId(0)).window;
    assert!(w.0 > 0);

    let ran = Arc::new(AtomicUsize::new(0));
    let ran_clone = Arc::clone(&ran);
    coord.queue_idle_task(w, move || {
        ran_clone.fetch_add(1, Ordering::Relaxed);
    });
    assert!(coord.idle_runner_running(w));

    assert!(coord.close_window(w));
    assert!(!coord.idle_runner_running(w));
    assert_eq!(coord.pump_idle_tasks(w), 0);
    assert_eq!(ran.load(Ordering::Relaxed), 0);
}

#[test]
fn style_catalog_path_rejects_path_traversal() {
    let dir = TempDirGuard::new("style-catalog-traversal");
    let user_dir = dir.file("user");
    let mut coord =
        ProjectWindowsCoordinator::new(&user_dir, dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("traversal", true);
    let w = coord.open_folder(&show, ShellWindowId(0)).window;

    for bad in ["", ".", "..", "../escape", "a/b", "a\\b", "nul\0name"] {
        assert!(!coord.create_style_catalog(w, bad), "should reject {bad:?}");
        assert!(
            !coord.create_style_catalog(ShellWindowId(0), bad),
            "should reject {bad:?} in user tier"
        );
    }
    assert!(!show.join(".hikari/escape.sty").exists());
    assert!(!user_dir.join("escape.sty").exists());
}

#[cfg(unix)]
#[test]
fn credentials_file_is_written_private_0600() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = TempDirGuard::new("creds-mode-0600");
    let mut coord =
        ProjectWindowsCoordinator::new(dir.file("user"), dir.file("Dictionary"), I18n::bundled());
    let show = dir.folder("private-creds", true);
    write_all(
        &show.join(".hikari/project.toml"),
        "version = 1\n[ai.keys]\nopenai = { entry = \"openai\" }\n",
    );
    let w = coord.open_folder(&show, ShellWindowId(0)).window;
    assert!(coord.create_project_credentials(w));

    let mode = fs::metadata(show.join(".hikari/credentials.toml"))
        .expect("credentials metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}
