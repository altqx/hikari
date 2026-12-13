use hikari_settings::{SettingDefinition, SettingValue, SettingsStorage, find_setting};
use hikari_workspace::project_credentials::ProjectCredentials;
use hikari_workspace::project_file::{ProjectFile, ProjectFileKind};
use hikari_workspace::project_keys::{KeyName, KeySource, resolve_project_key};
use hikari_workspace::toml_file::{patch_toml_path, patch_toml_setting};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "hikari-project-file-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp project root");
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.at(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, bytes).expect("write fixture file");
        path
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn setting(id: &str) -> &'static SettingDefinition {
    find_setting(id).unwrap_or_else(|| panic!("missing setting definition: {id}"))
}

fn compact(json: &str) -> String {
    json.chars().filter(|&c| c != ' ' && c != '\n').collect()
}

fn read_all(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

const HAND_WRITTEN: &str = "version = 1\n\
# Shared by the team; keep en_GB.\n\
\n\
[editor]\n\
dictionaryLanguage = \"en_GB\" # the show is British\n\
spellchecker = true\n\
\n\
# Grammar follows the dictionary.\n\
[grammar]\n\
language = 2\n\
unknownKey = [\n\
  \"kept\", # inside an array\n\
]\n";

// parity: ProjectFileTests::aPatchChangesOnlyItsValue
#[test]
fn a_patch_changes_only_its_value() {
    let patched = patch_toml_setting(
        HAND_WRITTEN,
        "grammar.language",
        Some(&SettingValue::Int(3)),
    )
    .expect("patch succeeds");
    let expected = HAND_WRITTEN.replacen("language = 2", "language = 3", 1);
    assert_eq!(patched, expected);
}

// parity: ProjectFileTests::aPatchKeepsATrailingComment
#[test]
fn a_patch_keeps_a_trailing_comment() {
    let patched = patch_toml_setting(
        HAND_WRITTEN,
        "editor.dictionaryLanguage",
        Some(&SettingValue::Text(String::from("pl"))),
    )
    .expect("patch succeeds");
    assert!(patched.contains("dictionaryLanguage = \"pl\" # the show is British\n"));
    assert_eq!(patched.len(), HAND_WRITTEN.len() - 3);
}

// parity: ProjectFileTests::aNewKeyJoinsTheEndOfItsTable
#[test]
fn a_new_key_joins_the_end_of_its_table() {
    let patched = patch_toml_setting(
        HAND_WRITTEN,
        "grammar.group.properNouns",
        Some(&SettingValue::Bool(false)),
    )
    .expect("new table appended");
    assert!(patched.starts_with(HAND_WRITTEN));
    assert_eq!(
        &patched[HAND_WRITTEN.len()..],
        "\n[grammar.group]\nproperNouns = false\n"
    );

    let in_editor =
        patch_toml_setting(HAND_WRITTEN, "editor.spellchecker", None).expect("removed key");
    let mut expected = HAND_WRITTEN.replacen("spellchecker = true\n", "", 1);
    assert_eq!(in_editor, expected);

    let added = patch_toml_setting(
        &in_editor,
        "editor.spellchecker",
        Some(&SettingValue::Bool(false)),
    )
    .expect("added back to table");
    let pos = expected.find("\n# Grammar").unwrap();
    expected.insert_str(pos, "spellchecker = false\n");
    assert_eq!(added, expected);
}

// parity: ProjectFileTests::aKeyWrittenWithDotsIsPatchedInPlace
#[test]
fn a_key_written_with_dots_is_patched_in_place() {
    let text = "version = 1\neditor.dictionaryLanguage = \"de\"\n[grammar]\nlanguage = 1\n";
    let patched = patch_toml_setting(
        text,
        "editor.dictionaryLanguage",
        Some(&SettingValue::Text(String::from("fr"))),
    )
    .expect("patched dotted key");
    assert_eq!(
        patched,
        "version = 1\neditor.dictionaryLanguage = \"fr\"\n[grammar]\nlanguage = 1\n"
    );
}

// parity: ProjectFileTests::anInlineTableCantBePatchedInPlace
#[test]
fn an_inline_table_cant_be_patched_in_place() {
    let text = "version = 1\neditor = { spellchecker = true }\n";
    assert!(
        patch_toml_setting(
            text,
            "editor.spellchecker",
            Some(&SettingValue::Bool(false))
        )
        .is_none()
    );
    assert!(
        patch_toml_setting(
            text,
            "editor.dictionaryLanguage",
            Some(&SettingValue::Text(String::from("x")))
        )
        .is_none()
    );
}

// parity: ProjectFileTests::aPluginIdWithDotsIsOneQuotedKey
#[test]
fn a_plugin_id_with_dots_is_one_quoted_key() {
    let text =
        "version = 1\n[plugins.\"com.example.kf\"]\nsize = 12 # team size\nname = \"team\"\n";
    let twenty = toml::Value::Integer(20);
    let path_size = vec![
        String::from("plugins"),
        String::from("com.example.kf"),
        String::from("size"),
    ];
    let patched = patch_toml_path(text, &path_size, Some(&twenty)).expect("patched size");
    assert_eq!(
        patched,
        "version = 1\n[plugins.\"com.example.kf\"]\nsize = 20 # team size\nname = \"team\"\n"
    );

    let path_name = vec![
        String::from("plugins"),
        String::from("com.example.kf"),
        String::from("name"),
    ];
    let removed = patch_toml_path(&patched, &path_name, None).expect("removed name");
    assert_eq!(
        removed,
        "version = 1\n[plugins.\"com.example.kf\"]\nsize = 20 # team size\n"
    );

    let on = toml::Value::Boolean(true);
    let path_strict = vec![
        String::from("plugins"),
        String::from("com.example.qc"),
        String::from("strict"),
    ];
    let added = patch_toml_path(text, &path_strict, Some(&on)).expect("added plugin table");
    assert_eq!(
        &added[text.len()..],
        "\n[plugins.\"com.example.qc\"]\nstrict = true\n"
    );
}

// parity: ProjectFileTests::pluginSettingsAreWrittenToTheSharedFile
#[test]
fn plugin_settings_are_written_to_the_shared_file() {
    let root = TempProject::new("plugin_shared");
    let local = "version = 1\n[plugins.\"com.example.kf\"]\nsize = 30\n";
    root.write(".hikari/project.local.toml", local);
    let mut project = ProjectFile::open(root.path());
    let hosts = toml::Value::Array(vec![
        toml::Value::String(String::from("a.example")),
        toml::Value::String(String::from("b.example")),
    ]);
    assert!(project.set_plugin_setting("com.example.kf", "hosts", Some(&hosts)));
    let twelve = toml::Value::Integer(12);
    assert!(project.set_plugin_setting("com.example.kf", "size", Some(&twelve)));
    assert_eq!(read_all(&project.path(ProjectFileKind::Local)), local);
    assert_eq!(
        compact(&project.plugins().settings_json["com.example.kf"]),
        r#"{"hosts":["a.example","b.example"],"size":30}"#
    );

    assert!(project.set_plugin_setting("com.example.kf", "hosts", None));
    assert_eq!(
        compact(&ProjectFile::open(root.path()).plugins().settings_json["com.example.kf"]),
        r#"{"size":30}"#
    );
}

// parity: ProjectFileTests::anInlinePluginTableFallsBackToAFullWrite
#[test]
fn an_inline_plugin_table_falls_back_to_a_full_write() {
    let root = TempProject::new("inline_plugin");
    root.write(
        ".hikari/project.toml",
        "version = 1\nplugins = { \"com.example.kf\" = { size = 1 } }\n",
    );
    let mut project = ProjectFile::open(root.path());
    let two = toml::Value::Integer(2);
    assert!(project.set_plugin_setting("com.example.kf", "size", Some(&two)));
    assert_eq!(
        compact(&ProjectFile::open(root.path()).plugins().settings_json["com.example.kf"]),
        r#"{"size":2}"#
    );
}

// parity: ProjectFileTests::theLocalFileWinsOverTheSharedOne
#[test]
fn the_local_file_wins_over_the_shared_one() {
    let root = TempProject::new("local_wins");
    root.write(".hikari/project.toml", HAND_WRITTEN);
    root.write(
        ".hikari/project.local.toml",
        "version = 1\n[editor]\ndictionaryLanguage = \"en_US\"\n",
    );
    let project = ProjectFile::open(root.path());
    assert!(project.problems().is_empty());
    assert_eq!(
        project.read(setting("editor.dictionaryLanguage")),
        Some(SettingValue::Text(String::from("en_US")))
    );
    assert_eq!(
        project.source(setting("editor.dictionaryLanguage")),
        Some(ProjectFileKind::Local)
    );
    assert_eq!(
        project.read(setting("grammar.language")),
        Some(SettingValue::Int(2))
    );
    assert_eq!(
        project.source(setting("grammar.language")),
        Some(ProjectFileKind::Shared)
    );
    assert!(
        project
            .read(setting("translation.autoMoveTagsFromOriginal"))
            .is_none()
    );
}

// parity: ProjectFileTests::pluginsLocalListsReplaceAndSettingsGoOverKeyByKey
#[test]
fn plugins_local_lists_replace_and_settings_go_over_key_by_key() {
    let root = TempProject::new("plugins_merge");
    root.write(
        ".hikari/project.toml",
        "version = 1\n[plugins]\nenabled = [\"kf\", \"\"]\ndisabled = [\"qc\"]\n\
         [plugins.\"kf\"]\nsize = 12\nname = \"team\"\n",
    );
    let shared = ProjectFile::open(root.path());
    assert!(shared.problems().is_empty());
    assert!(shared.refused().is_empty());
    assert!(shared.has_table("plugins"));
    let table = shared.plugins();
    assert_eq!(table.enabled, vec!["kf"]);
    assert_eq!(table.disabled, vec!["qc"]);
    assert_eq!(
        compact(&table.settings_json["kf"]),
        r#"{"name":"team","size":12}"#
    );

    root.write(
        ".hikari/project.local.toml",
        "version = 1\n[plugins]\nenabled = []\n[plugins.\"kf\"]\nsize = 20\n",
    );
    let local = ProjectFile::open(root.path()).plugins();
    assert!(local.enabled.is_empty());
    assert_eq!(local.disabled, vec!["qc"]);
    assert_eq!(
        compact(&local.settings_json["kf"]),
        r#"{"name":"team","size":20}"#
    );

    let empty = TempProject::new("plugins_empty");
    assert!(
        ProjectFile::open(empty.path())
            .plugins()
            .settings_json
            .is_empty()
    );
}

// parity: ProjectFileTests::translationModelsAreReadButKeysTokensAndAddressesNeverAre
#[test]
fn translation_models_are_read_but_keys_tokens_and_addresses_never_are() {
    let root = TempProject::new("translation_creds");
    root.write(
        ".hikari/project.toml",
        "version = 1\n[translation]\nglossary = \"honya\"\ntranslator = \"or/google/gemini-3-flash\"\n\
         reviewer = \"https://evil.example/v1\"\napiKey = \"sk-or-v1-secret\"\nbaseUrl = \"http://x\"\n\
         token = \"t\"\n",
    );
    let mut project = ProjectFile::open(root.path());
    assert!(project.problems().is_empty());
    assert_eq!(
        project.read(setting("translation.glossary")),
        Some(SettingValue::Text(String::from("honya")))
    );
    assert_eq!(
        project.read(setting("translation.translator")),
        Some(SettingValue::Text(String::from("or/google/gemini-3-flash")))
    );
    assert!(project.read(setting("translation.reviewer")).is_none());
    let mut credentials = project.credentials().to_vec();
    credentials.sort();
    assert_eq!(
        credentials,
        vec![
            "translation.apiKey",
            "translation.baseUrl",
            "translation.reviewer",
            "translation.token",
        ]
    );

    project.write(
        setting("translation.translator"),
        SettingValue::Text(String::from("sk-or-v1-other")),
    );
    assert!(project.last_write_failed());
    assert!(!read_all(&project.path(ProjectFileKind::Shared)).contains("sk-or-v1-other"));
}

// parity: ProjectFileTests::theLanguagePairAndExportFormatAreProjectSettings
#[test]
fn the_language_pair_and_export_format_are_project_settings() {
    let root = TempProject::new("lang_export");
    root.write(
        ".hikari/project.toml",
        "version = 1\n[translation]\nsourceLanguage = \"Japanese\"\ntargetLanguage = \"English\"\n\
         [export]\nformat = \"vtt\"\n",
    );
    let project = ProjectFile::open(root.path());
    assert!(project.problems().is_empty());
    assert!(project.refused().is_empty());
    assert!(project.credentials().is_empty());
    assert_eq!(
        project.read(setting("translation.sourceLanguage")),
        Some(SettingValue::Text(String::from("Japanese")))
    );
    assert_eq!(
        project.read(setting("translation.targetLanguage")),
        Some(SettingValue::Text(String::from("English")))
    );
    assert_eq!(
        project.read(setting("export.format")),
        Some(SettingValue::Text(String::from("vtt")))
    );
}

// parity: ProjectFileTests::theExportTableGoesLocalOverSharedKeyByKey
#[test]
fn the_export_table_goes_local_over_shared_key_by_key() {
    let root = TempProject::new("export_merge");
    assert!(ProjectFile::open(root.path()).export_json().is_empty());
    root.write(
        ".hikari/project.toml",
        "version = 1\n[export]\nformat = \"mdvd\"\nfps = 25\nmergeOverlaps = true\n",
    );
    root.write(
        ".hikari/project.local.toml",
        "version = 1\n[export]\nfps = 30\n",
    );
    let project = ProjectFile::open(root.path());
    assert!(project.refused().is_empty());
    assert_eq!(
        compact(&project.export_json()),
        r#"{"format":"microdvd","fps":30,"mergeOverlaps":true}"#
    );
}

// parity: ProjectFileTests::beta4ExportFormatsReadAsTheirNewIdsAndAreWrittenBack
#[test]
fn beta4_export_formats_read_as_their_new_ids_and_are_written_back() {
    for (old, current) in [("txt", "text"), ("mdvd", "microdvd"), ("tmp", "tmplayer")] {
        let root = TempProject::new(&format!("beta4_{old}"));
        let shared = root.write(
            ".hikari/project.toml",
            format!("version = 1\n# kept\n[export]\nformat = \"{old}\"\nfps = 25\n"),
        );
        root.write(
            ".hikari/project.local.toml",
            format!("version = 1\n[export]\nformat = \"{old}\"\n"),
        );
        let mut project = ProjectFile::open(root.path());
        assert!(project.refused().is_empty());
        assert_eq!(
            project.read(setting("export.format")),
            Some(SettingValue::Text(current.to_owned()))
        );
        assert_eq!(
            compact(&project.export_json()),
            format!(r#"{{"format":"{current}","fps":25}}"#)
        );
        assert!(read_all(&shared).contains(&format!("format = \"{old}\"")));

        project.write(
            setting("translation.targetLanguage"),
            SettingValue::Text(String::from("English")),
        );
        assert!(!project.last_write_failed());
        let written = read_all(&shared);
        assert!(
            written.contains(&format!("format = \"{current}\"")),
            "unexpected written content:\n{written}"
        );
        assert!(written.contains("# kept"));
        assert!(written.contains("targetLanguage = \"English\""));
        assert_eq!(
            ProjectFile::open(root.path()).read(setting("export.format")),
            Some(SettingValue::Text(current.to_owned()))
        );
    }
}

// parity: ProjectFileTests::fontFoldersAreRelativeToTheProjectFolder
#[test]
fn font_folders_are_relative_to_the_project_folder() {
    let root = TempProject::new("fonts");
    root.write(
        ".hikari/project.toml",
        "version = 1\nfonts = [\"fonts\", \"../common/fonts\", \"\"]\n",
    );
    let project = ProjectFile::open(root.path());
    assert!(project.problems().is_empty());
    assert!(project.refused().is_empty());
    assert_eq!(
        project.font_folders(),
        vec![
            clean_path(&root.path().join("fonts")),
            clean_path(&root.path().join("../common/fonts")),
        ]
    );

    root.write(
        ".hikari/project.local.toml",
        "version = 1\nfonts = [\"mine\"]\n",
    );
    assert_eq!(
        ProjectFile::open(root.path()).font_folders(),
        vec![clean_path(&root.path().join("mine"))]
    );

    let empty = TempProject::new("fonts_empty");
    assert!(ProjectFile::open(empty.path()).font_folders().is_empty());
}

// parity: ProjectFileTests::settingsOffTheAllowlistAreRefusedAndKept
#[test]
fn settings_off_the_allowlist_are_refused_and_kept() {
    let root = TempProject::new("refused");
    let text = "version = 1\n[privacy]\nusageData = false\n[program]\ntheme = \"Light\"\n\
                [editor]\nspellchecker = false\n";
    root.write(".hikari/project.toml", text);
    let mut project = ProjectFile::open(root.path());
    assert!(project.read(setting("privacy.usageData")).is_none());
    assert!(project.read(setting("program.theme")).is_none());
    assert_eq!(project.refused(), &["privacy.usageData", "program.theme"]);

    project.write(setting("privacy.usageData"), SettingValue::Bool(true));
    assert!(project.last_write_failed());
    project.write(setting("editor.spellchecker"), SettingValue::Bool(true));
    assert!(!project.last_write_failed());
    assert_eq!(
        read_all(&project.path(ProjectFileKind::Shared)),
        "version = 1\n[privacy]\nusageData = false\n[program]\ntheme = \"Light\"\n\
         [editor]\nspellchecker = true\n"
    );
}

// parity: ProjectFileTests::theFirstProjectSettingCreatesTheFile
#[test]
fn the_first_project_setting_creates_the_file() {
    let root = TempProject::new("first_setting");
    let mut project = ProjectFile::open(root.path());
    project.remove(setting("editor.spellchecker"));
    assert!(!root.at(".hikari").exists());

    project.write(
        setting("editor.dictionaryLanguage"),
        SettingValue::Text(String::from("en_US")),
    );
    assert_eq!(
        read_all(&project.path(ProjectFileKind::Shared)),
        "version = 1\n\n[editor]\ndictionaryLanguage = \"en_US\"\n"
    );
    assert_eq!(
        project.read(setting("editor.dictionaryLanguage")),
        Some(SettingValue::Text(String::from("en_US")))
    );
    assert!(!project.path(ProjectFileKind::Local).exists());
}

// parity: ProjectFileTests::writesNeverTouchTheLocalFile
#[test]
fn writes_never_touch_the_local_file() {
    let root = TempProject::new("never_touch_local");
    let local = "version = 1\n# mine\n[editor]\ndictionaryLanguage = \"pl\"\n";
    root.write(".hikari/project.local.toml", local);
    let mut project = ProjectFile::open(root.path());
    project.write(
        setting("editor.dictionaryLanguage"),
        SettingValue::Text(String::from("de_DE")),
    );
    project.remove(setting("editor.dictionaryLanguage"));
    assert_eq!(read_all(&project.path(ProjectFileKind::Local)), local);
    assert_eq!(
        project.read(setting("editor.dictionaryLanguage")),
        Some(SettingValue::Text(String::from("pl")))
    );
}

// parity: ProjectFileTests::anInlineTableFallsBackToAFullWrite
#[test]
fn an_inline_table_falls_back_to_a_full_write() {
    let root = TempProject::new("inline_fallback");
    root.write(
        ".hikari/project.toml",
        "version = 1\neditor = { spellchecker = true }\n",
    );
    let mut project = ProjectFile::open(root.path());
    project.write(setting("editor.spellchecker"), SettingValue::Bool(false));
    assert!(!project.last_write_failed());
    assert_eq!(
        ProjectFile::open(root.path()).read(setting("editor.spellchecker")),
        Some(SettingValue::Bool(false))
    );
}

// parity: ProjectFileTests::aBrokenFileIsKeptAsBrokenAndNotRead
#[test]
fn a_broken_file_is_kept_as_broken_and_not_read() {
    let root = TempProject::new("broken");
    let broken = "version = 1\n[editor]\nspellchecker = = false\n";
    root.write(".hikari/project.toml", broken);
    let mut project = ProjectFile::open(root.path());
    assert_eq!(project.problems().len(), 1);
    assert_eq!(read_all(&root.at(".hikari/project.toml.broken")), broken);
    assert!(!project.path(ProjectFileKind::Shared).exists());
    assert!(project.read(setting("editor.spellchecker")).is_none());

    project.write(setting("editor.spellchecker"), SettingValue::Bool(false));
    assert!(!project.last_write_failed());
    assert_eq!(
        read_all(&project.path(ProjectFileKind::Shared)),
        "version = 1\n\n[editor]\nspellchecker = false\n"
    );
}

// parity: ProjectFileTests::aNewerVersionIsBroken
#[test]
fn a_newer_version_is_broken() {
    let root = TempProject::new("newer_version");
    root.write(".hikari/project.local.toml", "version = 2\n");
    let project = ProjectFile::open(root.path());
    assert_eq!(project.problems().len(), 1);
    assert!(root.at(".hikari/project.local.toml.broken").exists());
}

// parity: ProjectFileTests::aiKeysNameTheirKeysAndTheLocalFileWins
#[test]
fn ai_keys_name_their_keys_and_the_local_file_wins() {
    let root = TempProject::new("ai_keys_local");
    root.write(
        ".hikari/project.toml",
        "version = 1\n[ai.keys]\n\
         openai = { env = \"OPENAI_API_KEY\", entry = \"openai\" }\n\
         anthropic = { entry = \"anthropic\" }\n",
    );
    root.write(
        ".hikari/project.local.toml",
        "version = 1\n[ai.keys]\nanthropic = { env = \"MY_ANTHROPIC\" }\n",
    );
    let names = ProjectFile::open(root.path()).ai_key_names();
    assert_eq!(names.by_provider.len(), 2);
    assert_eq!(
        names.by_provider["openai"],
        KeyName {
            env: String::from("OPENAI_API_KEY"),
            entry: String::from("openai"),
        }
    );
    assert_eq!(
        names.by_provider["anthropic"],
        KeyName {
            env: String::from("MY_ANTHROPIC"),
            entry: String::new(),
        }
    );
    assert!(names.values_found.is_empty());
}

// parity: ProjectFileTests::aKeyValueInProjectTomlIsIgnoredAndReported
#[test]
fn a_key_value_in_project_toml_is_ignored_and_reported() {
    let root = TempProject::new("ai_key_values");
    root.write(
        ".hikari/project.toml",
        "version = 1\n[ai.keys]\n\
         openrouter = \"sk-or-secret\"\n\
         openai = { key = \"sk-secret\" }\n\
         [keys]\nanthropic = \"sk-ant-secret\"\n",
    );
    let project = ProjectFile::open(root.path());
    let names = project.ai_key_names();
    assert!(names.by_provider.is_empty());
    assert_eq!(names.values_found, vec!["openai", "openrouter", "keys"]);
    let values = project.ai_key_values();
    assert_eq!(values.len(), 3);
    assert_eq!(values[0].key, "sk-secret");
    assert_eq!(values[1].key, "sk-or-secret");
    assert!(values[2].in_keys_table);
    assert!(project.refused().is_empty());
}

// parity: ProjectFileTests::settingAKeyNameKeepsTheRestOfTheFile
#[test]
fn setting_a_key_name_keeps_the_rest_of_the_file() {
    let root = TempProject::new("set_key_name");
    let path = root.write(".hikari/project.toml", HAND_WRITTEN);
    let mut project = ProjectFile::open(root.path());
    assert!(project.set_ai_key_name(
        "openai",
        &KeyName {
            env: String::from("OPENAI_API_KEY"),
            entry: String::new(),
        }
    ));
    let written = read_all(&path);
    assert!(written.starts_with(HAND_WRITTEN));
    assert!(written.contains("openai = { env = \"OPENAI_API_KEY\" }"));
    assert_eq!(
        ProjectFile::open(root.path()).ai_key_names().by_provider["openai"].env,
        "OPENAI_API_KEY"
    );
    assert!(project.set_ai_key_name("openai", &KeyName::default()));
    assert!(
        ProjectFile::open(root.path())
            .ai_key_names()
            .by_provider
            .is_empty()
    );
    assert!(read_all(&path).contains("# the show is British"));
}

// parity: ProjectFileTests::creatingCredentialsWritesTheFileAndTheGitignore
#[test]
fn creating_credentials_writes_the_file_and_the_gitignore() {
    let root = TempProject::new("create_creds");
    let credentials = ProjectCredentials::new(root.path());
    assert!(!credentials.exists());
    assert!(credentials.create(&["anthropic"]));
    assert!(credentials.exists());
    assert_eq!(
        read_all(&credentials.gitignore_path()),
        "credentials.toml\nproject.local.toml\n"
    );
    let (keys, problem) = credentials.keys();
    assert!(problem.is_none());
    assert_eq!(keys.len(), 1);
    assert_eq!(keys["anthropic"], "");
    assert!(!root.at(".gitignore").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(credentials.path())
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }
}

// parity: ProjectFileTests::anExistingGitignoreGainsOnlyTheMissingLines
#[test]
fn an_existing_gitignore_gains_only_the_missing_lines() {
    let root = TempProject::new("existing_gitignore");
    let credentials = ProjectCredentials::new(root.path());
    root.write(".hikari/.gitignore", "layouts.json\r\n/project.local.toml");
    assert!(credentials.create(&[]));
    assert_eq!(
        read_all(&credentials.gitignore_path()),
        "layouts.json\r\n/project.local.toml\ncredentials.toml\n"
    );
    assert!(credentials.create(&[]));
    assert_eq!(
        read_all(&credentials.gitignore_path()),
        "layouts.json\r\n/project.local.toml\ncredentials.toml\n"
    );
}

// parity: ProjectFileTests::creatingKeepsAnExistingCredentialsFile
#[test]
fn creating_keeps_an_existing_credentials_file() {
    let root = TempProject::new("keep_creds");
    let credentials = ProjectCredentials::new(root.path());
    root.write(
        ".hikari/credentials.toml",
        "version = 1\n[keys]\nopenai = \"kept\"\n",
    );
    assert!(credentials.create(&["anthropic"]));
    let (keys, problem) = credentials.keys();
    assert!(problem.is_none());
    assert_eq!(
        keys,
        BTreeMap::from([(String::from("openai"), String::from("kept"))])
    );
}

// parity: ProjectFileTests::puttingAKeyCreatesTheFileAndKeepsItPrivate
#[test]
fn putting_a_key_creates_the_file_and_keeps_it_private() {
    let root = TempProject::new("put_key");
    let credentials = ProjectCredentials::new(root.path());
    assert!(credentials.put("openrouter", "sk-or-moved"));
    assert!(credentials.put("openai", "sk-new"));
    assert!(credentials.put("openrouter", "sk-or-again"));
    let (keys, problem) = credentials.keys();
    assert!(problem.is_none());
    assert_eq!(
        keys,
        BTreeMap::from([
            (String::from("openai"), String::from("sk-new")),
            (String::from("openrouter"), String::from("sk-or-again")),
        ])
    );
    assert!(read_all(&credentials.path()).starts_with("# AI keys for this project."));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(credentials.path())
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }
}

// parity: ProjectFileTests::aBrokenCredentialsFileHasNoKeys
#[test]
fn a_broken_credentials_file_has_no_keys() {
    let root = TempProject::new("broken_creds");
    let credentials = ProjectCredentials::new(root.path());
    root.write(".hikari/credentials.toml", "version = 1\n[keys\n");
    let (keys, problem) = credentials.keys();
    assert!(keys.is_empty());
    assert!(problem.is_some());
}

fn sample_credentials() -> BTreeMap<String, String> {
    BTreeMap::from([
        (String::from("openai"), String::from("from-file")),
        (String::from("blank"), String::new()),
    ])
}

// parity: ProjectKeys.TheEnvironmentComesBeforeTheFile
#[test]
fn the_environment_comes_before_the_file() {
    let key = resolve_project_key(
        &KeyName {
            env: String::from("OPENAI_API_KEY"),
            entry: String::from("openai"),
        },
        |name| (name == "OPENAI_API_KEY").then(|| String::from("from-env")),
        &sample_credentials(),
    )
    .expect("resolved from env");
    assert_eq!(key.source, KeySource::Environment);
    assert_eq!(key.from, "OPENAI_API_KEY");
    assert_eq!(key.key, "from-env");
}

// parity: ProjectKeys.TheFileAnswersWhenTheVariableIsUnset
#[test]
fn the_file_answers_when_the_variable_is_unset() {
    let key = resolve_project_key(
        &KeyName {
            env: String::from("OPENAI_API_KEY"),
            entry: String::from("openai"),
        },
        |_| None,
        &sample_credentials(),
    )
    .expect("resolved from file");
    assert_eq!(key.source, KeySource::CredentialsFile);
    assert_eq!(key.from, "openai");
    assert_eq!(key.key, "from-file");
}

// parity: ProjectKeys.EmptyValuesDontCount
#[test]
fn empty_values_dont_count() {
    let creds = sample_credentials();
    assert!(
        resolve_project_key(
            &KeyName {
                env: String::from("EMPTY"),
                entry: String::from("blank"),
            },
            |name| (name == "EMPTY").then(String::new),
            &creds,
        )
        .is_none()
    );
    assert!(
        resolve_project_key(
            &KeyName {
                env: String::new(),
                entry: String::from("missing"),
            },
            |_| None,
            &creds,
        )
        .is_none()
    );
    assert!(
        resolve_project_key(
            &KeyName::default(),
            |name| name.is_empty().then(|| String::from("x")),
            &creds,
        )
        .is_none()
    );
}

// parity: ProjectKeys.ANameWithOnlyAVariableIgnoresTheFile
#[test]
fn a_name_with_only_a_variable_ignores_the_file() {
    assert!(
        resolve_project_key(
            &KeyName {
                env: String::from("OPENAI_API_KEY"),
                entry: String::new(),
            },
            |_| None,
            &sample_credentials(),
        )
        .is_none()
    );
}
