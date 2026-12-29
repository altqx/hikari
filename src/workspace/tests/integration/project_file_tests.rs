use hikari_settings::{
    Defaults, Hub, SettingDefinition, SettingValue, SettingsStorage, WindowId, find_setting,
};
use hikari_workspace::project_file::{NotChanged, ProjectFile, ProjectFileKind};
use hikari_workspace::project_keys::KeyName;
use hikari_workspace::toml_file::{patch_toml_path, patch_toml_setting};
use std::fs;
use std::path::{Path, PathBuf};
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

#[test]
fn an_inline_table_is_patched_in_place_and_stays_inline() {
    let text = "version = 1\n# ours\neditor = { spellchecker = true, unknown = 1 } # kept\n";
    let changed = patch_toml_setting(
        text,
        "editor.spellchecker",
        Some(&SettingValue::Bool(false)),
    )
    .expect("changed inside the inline table");
    assert_eq!(changed, text.replacen("true", "false", 1));

    let added = patch_toml_setting(
        text,
        "editor.dictionaryLanguage",
        Some(&SettingValue::Text(String::from("x"))),
    )
    .expect("added to the inline table");
    assert_eq!(
        added,
        text.replacen("{ ", "{ dictionaryLanguage = \"x\", ", 1)
    );
}

#[test]
fn reading_the_plugins_leaves_a_file_with_conflict_marks_in_place() {
    let project = TempProject::new("conflict");
    let text = "<<<<<<< ours\n[plugins]\nenabled = [\"a\"]\n";
    let shared = project.write(".hikari/project.toml", text);
    project.write(
        ".hikari/project.local.toml",
        "version = 1\n[plugins]\ndisabled = [\"b\"]\n",
    );
    let plugins = ProjectFile::read_plugins(project.path());
    assert_eq!(
        (plugins.enabled, plugins.disabled),
        (vec![], vec!["b".to_owned()])
    );
    assert_eq!(fs::read_to_string(shared).unwrap(), text);
}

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

#[test]
fn ai_key_names_change_without_touching_the_rest_of_project_toml() {
    let root = TempProject::new("ai_key_names");
    let before = "version = 1\n\
        # Ask Kim before changing keys.\n\
        \n\
        [ai.keys.openai] # paid by the team\n\
        # rotated in May\n\
        env = \"TEAM_OPENAI\" # CI sets it\n\
        \n\
        [ai.keys.leaked]\n\
        key = \"sk-leaked-value\"\n\
        \n\
        # A provider this version doesn't know.\n\
        [ai.keys.mystery]\n\
        entry = 'mystery'\n\
        \n\
        [ai.keys]\n\
        anthropic = { env = \"TEAM_ANTHROPIC\" } # inline\n\
        gemini.env = \"TEAM_GEMINI\"\n\
        \n\
        [future]\n\
        table = { b = 0x10, a = [ 1, 2 ] }\n";
    let file = root.write(".hikari/project.toml", before);
    let name = |env: &str, entry: &str| KeyName {
        env: env.to_owned(),
        entry: entry.to_owned(),
    };
    let mut project = ProjectFile::open(root.path());

    assert!(project.set_ai_key_name("openai", &name("OUR_OPENAI", "openai")));
    assert!(project.set_ai_key_name("leaked", &name("", "leaked")));
    assert!(project.set_ai_key_name("anthropic", &name("", "anthropic")));
    assert!(project.set_ai_key_name("gemini", &name("TEAM_GEMINI", "gemini")));
    let renamed = before
        .replacen(
            "env = \"TEAM_OPENAI\" # CI sets it\n",
            "env = \"OUR_OPENAI\" # CI sets it\nentry = \"openai\"\n",
            1,
        )
        .replacen("key = \"sk-leaked-value\"", "entry = \"leaked\"", 1)
        .replacen(
            "{ env = \"TEAM_ANTHROPIC\" }",
            "{ entry = \"anthropic\" }",
            1,
        )
        .replacen(
            "gemini.env = \"TEAM_GEMINI\"",
            "gemini = { entry = \"gemini\", env = \"TEAM_GEMINI\" }",
            1,
        );
    assert_eq!(read_all(&file), renamed);

    assert!(project.set_ai_key_name("openai", &name("", "")));
    let removed = renamed
        .replacen("[ai.keys.openai] # paid by the team\n", "", 1)
        .replacen(
            "env = \"OUR_OPENAI\" # CI sets it\nentry = \"openai\"\n",
            "",
            1,
        );
    assert_eq!(read_all(&file), removed);
    assert!(!project.ai_key_names().by_provider.contains_key("openai"));
}

#[test]
fn a_full_rewrite_keeps_every_unknown_key() {
    let root = TempProject::new("full_rewrite");
    let before = "version = 1\n\
        ai.keys.openai.env = \"TEAM_OPENAI\"\n\
        \"odd key\" = 1979-05-27T07:32:00Z\n\
        mixed = [ 1.5, { a = 1 }, [] ]\n\
        \n\
        [empty]\n\
        \n\
        [[steps]]\n\
        name = \"one\"\n\
        \n\
        [steps.nested]\n\
        deep = [ { b = \"q\\\"\" } ]\n\
        \n\
        [[steps]]\n\
        \n\
        [[outer.inner]]\n\
        x = 0x1\n";
    let file = root.write(".hikari/project.toml", before);
    let value: toml::Value =
        toml::Table::from_iter([(String::from("env"), "TEAM_GEMINI".into())]).into();
    let mut expected: toml::Table = before.parse().unwrap();
    let keys = expected["ai"]["keys"].as_table_mut().unwrap();
    keys.insert(String::from("gemini"), value.clone());

    let path = ["ai", "keys", "gemini"].map(String::from);
    assert!(patch_toml_path(before, &path, Some(&value)).is_none());
    let name = KeyName {
        env: String::from("TEAM_GEMINI"),
        entry: String::new(),
    };
    assert!(ProjectFile::open(root.path()).set_ai_key_name("gemini", &name));
    assert_eq!(read_all(&file).parse::<toml::Table>().unwrap(), expected);
}

#[test]
fn a_value_where_a_table_belongs_is_never_overwritten() {
    let root = TempProject::new("value_in_the_way");
    let before = "version = 1\nai = \"from another tool\"\n";
    let file = root.write(".hikari/project.toml", before);
    let name = KeyName {
        env: String::from("TEAM_GEMINI"),
        entry: String::new(),
    };
    assert!(!ProjectFile::open(root.path()).set_ai_key_name("gemini", &name));
    assert_eq!(read_all(&file), before);
}

#[test]
fn a_file_that_cant_be_read_stays_byte_for_byte_the_same() {
    let conflict = b"version = 1\n<<<<<<< HEAD\n[editor]\nspellchecker = false\n=======\n\
        [ai]\nexclude = [\"notes/*\"]\n>>>>>>> theirs\n";
    let table = toml::Table::from_iter([("title".to_owned(), toml::Value::from("BD"))]);
    for unreadable in [
        &conflict[..],
        b"version = 1\n# caf\xe9\n",
        b"version = 99\n",
    ] {
        let root = TempProject::new("unreadable");
        for name in ["project.toml", "project.local.toml"] {
            root.write(
                &format!(".hikari/{name}"),
                "version = 1\n[mux.files.\"a.ass\"]\n",
            );
        }
        let files = [ProjectFileKind::Shared, ProjectFileKind::Local];
        let mut opened_before = ProjectFile::open(root.path());
        for file in files {
            fs::write(opened_before.path(file), unreadable).unwrap();
        }
        let mut opened_after = ProjectFile::open(root.path());
        let problems = opened_after.problems().iter();
        let named: Vec<&Path> = problems.map(|problem| problem.file.as_path()).collect();
        assert_eq!(named, files.map(|file| opened_after.path(file)));

        for project in [&mut opened_before, &mut opened_after] {
            let spelling = setting("editor.spellchecker");
            project.write(spelling, SettingValue::Bool(true));
            assert!(project.last_write_failed());
            project.remove(spelling);
            assert!(project.last_write_failed());
            assert!(project.set_mux_preset(Some("BD"), &table).is_err());
            let written = project.set_mux_file("a.ass", &table);
            assert_eq!(written, Err(NotChanged::NotWritten));
        }
        for file in files {
            assert_eq!(fs::read(opened_after.path(file)).unwrap(), unreadable);
        }
        let folder = fs::read_dir(root.path().join(".hikari")).unwrap();
        assert_eq!(folder.count(), 2);
    }
}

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

#[test]
fn a_mux_preset_replaces_a_hand_written_one_and_leaves_the_rest() {
    let dir = TempProject::new("mux-preset");
    let shared = dir.write(
        ".hikari/project.toml",
        "version = 1\n# Ours\nfonts = [\"fonts\"]\n\n[mux]\ntitle = \"{video}\"\noptions = \"--no-cues\"\n\n\
         [[mux.rule]]\ntype = \"audio\"\nkeep = false\n\n[mux.preset.BD]\ntitle = \"BD\"\n\n\
         [mux.files.\"ep04.ass\"]\ntitle = \"Four\"\n",
    );
    let preset: toml::Table = "title = \"New\"\nrule = [ { type = \"video\", keep = true } ]\n"
        .parse()
        .unwrap();
    let mut project = ProjectFile::open(dir.path());
    assert_eq!(project.set_mux_preset(None, &preset), Ok(()));
    assert_eq!(project.set_mux_preset(Some("Web 1080p"), &preset), Ok(()));

    let mux = ProjectFile::open(dir.path()).mux();
    assert_eq!(mux["title"].as_str(), Some("New"));
    assert!(!mux.contains_key("options"));
    assert_eq!(mux["rule"], preset["rule"]);
    assert_eq!(mux["preset"]["BD"]["title"].as_str(), Some("BD"));
    assert_eq!(mux["preset"]["Web 1080p"].as_table(), Some(&preset));
    assert_eq!(mux["files"]["ep04.ass"]["title"].as_str(), Some("Four"));
    assert!(read_all(&shared).contains("# Ours\nfonts = ["));

    let local = dir.write(
        ".hikari/project.local.toml",
        "version = 1\n[mux]\ntitle = \"Mine\"\noptions = \"--no-date\"\n\n\
         [mux.preset.BD]\ntitle = \"My BD\"\noutput = \"bd.mkv\"\n",
    );
    let newer: toml::Table = "title = \"Newer\"\nchapters = \"none\"\n".parse().unwrap();
    let before = read_all(&shared);
    let mut project = ProjectFile::open(dir.path());
    assert_eq!(project.set_mux_preset(Some("BD"), &newer), Ok(()));
    assert_eq!(read_all(&shared), before);
    assert_eq!(project.set_mux_preset(None, &newer), Ok(()));
    assert!(read_all(&shared).contains("title = \"New\""));
    assert!(read_all(&local).contains("title = \"Newer\""));

    let mux = ProjectFile::open(dir.path()).mux();
    assert_eq!(mux["preset"]["BD"].as_table(), Some(&newer));
    assert_eq!(mux["preset"]["Web 1080p"].as_table(), Some(&preset));
    let mut picks: toml::Table = "title = \"4\"\ntrack = [ { key = \"this\" } ]\n"
        .parse()
        .unwrap();
    assert_eq!(project.set_mux_file("subs/ep 05.ass", &picks), Ok(()));
    picks.remove("title");
    assert_eq!(project.set_mux_file("subs/ep 05.ass", &picks), Ok(()));
    let none = toml::Table::new();
    assert_eq!(project.set_mux_file("ep04.ass", &none), Ok(()));
    let files = ProjectFile::open(dir.path()).mux()["files"].clone();
    assert_eq!(files["subs/ep 05.ass"].as_table(), Some(&picks));
    let ep04 = files.get("ep04.ass").and_then(toml::Value::as_table);
    assert!(ep04.is_none_or(toml::Table::is_empty));

    let own_keys: toml::Table = mux
        .into_iter()
        .filter(|(key, _)| !["preset", "files"].contains(&key.as_str()))
        .collect();
    assert_eq!(own_keys, newer);
}

#[test]
fn choices_for_a_file_change_only_what_differs_and_lose_no_comment() {
    let dir = TempProject::new("mux-file");
    let text = "version = 1
# Ours
[mux.files.\"ep04.ass\"] # The first cut
title = \"Four\" # ask Kana
note = \"later\"

# Director's commentary, do not drop
[[mux.files.\"ep04.ass\".track]]
key = \"extra/more.mka#1\"

[mux.files.\"ep05.ass\"]
track = [
  { key = \"this\" }, # signs only
]
";
    let shared = dir.write(".hikari/project.toml", text);
    let mut project = ProjectFile::open(dir.path());
    let files = project.mux()["files"].clone();
    let table = |file: &str| files[file].as_table().unwrap().clone();

    let mut ep04 = table("ep04.ass");
    ep04.insert("title".into(), "4".into());
    assert_eq!(project.set_mux_file("ep04.ass", &ep04), Ok(()));
    assert_eq!(read_all(&shared), text.replace("\"Four\"", "\"4\""));
    ep04.remove("title");
    assert_eq!(project.set_mux_file("ep04.ass", &ep04), Ok(()));
    let without_title = text.replace("title = \"Four\" # ask", "# ask");
    assert_eq!(read_all(&shared), without_title);

    let no_rules = toml::Table::new();
    let rules = "[mux]\ntitle = \"T\"\n\n[[mux.rule]]\n{}keep = false\n\n[plugins]\n";
    let with_rules = |comment: &str| format!("{without_title}\n{}", rules.replace("{}", comment));
    dir.write(".hikari/project.toml", with_rules("# the dub\n"));
    let mut project = ProjectFile::open(dir.path());
    let refused = Err(NotChanged::WouldLoseText);
    assert_eq!(project.set_mux_preset(None, &no_rules), refused);
    assert_eq!(read_all(&shared), with_rules("# the dub\n"));
    dir.write(".hikari/project.toml", with_rules(""));
    let mut project = ProjectFile::open(dir.path());
    let new_rules: toml::Table = "title = \"T\"\nrule = [{ keep = true }, { keep = false }]"
        .parse()
        .unwrap();
    assert_eq!(project.set_mux_preset(None, &new_rules), Ok(()));
    let two_rules = with_rules("keep = true\n\n[[mux.rule]]\n");
    assert_eq!(read_all(&shared), two_rules);

    ep04.insert("track".into(), toml::Value::Array(Vec::new()));
    let mut ep05 = table("ep05.ass");
    ep05.insert("track".into(), toml::Value::Array(Vec::new()));
    for (file, picks) in [("ep04.ass", ep04), ("ep05.ass", ep05)] {
        let refused = Err(NotChanged::WouldLoseText);
        assert_eq!(project.set_mux_file(file, &picks), refused, "{file}");
    }
    assert_eq!(read_all(&shared), two_rules);
}

#[test]
fn a_name_with_quotes_or_backslashes_costs_no_comment() {
    let dir = TempProject::new("quoted-names");
    let text = r#"version = 1
note = """say "hello""""
# Ours
[mux.preset."The \"BD\" cut"] # the discs
title = "{title}"

[mux.files.'C:\subs\ep03.ass'] # old
title = "Three"

[editor]
spellchecker = true # keep on
"#;
    let shared = dir.write(".hikari/project.toml", text);
    let mut project = ProjectFile::open(dir.path());
    let mut picks = toml::Table::new();
    picks.insert("title".into(), "Four".into());
    picks.insert("output".into(), "ep04.mkv".into());
    let file = r#"subs/ep04 "final" \ é.ass"#;
    assert_eq!(project.set_mux_file(file, &picks), Ok(()));
    let with_file = read_all(&shared);
    assert!(with_file.starts_with(text));
    assert_eq!(project.mux()["files"][file].as_table(), Some(&picks));

    let off = SettingValue::Bool(false);
    let changed = patch_toml_setting(&with_file, "editor.spellchecker", Some(&off));
    let wanted = with_file.replace("spellchecker = true", "spellchecker = false");
    assert_eq!(changed, Some(wanted));
    let path = ["mux", "preset", "The \"BD\" cut", "title"].map(str::to_owned);
    let changed = patch_toml_path(&with_file, &path, Some(&"4".into()));
    assert_eq!(changed, Some(with_file.replace("{title}", "4")));
}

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

#[test]
fn a_project_window_reads_its_tier_over_yours_and_widening_values_wait_for_trust() {
    let root = TempProject::new("tier");
    root.write(
        ".hikari/project.toml",
        "version = 1\n[editor]\nspellchecker = false\ndictionaryLanguage = \"en_AU\"\n\
         [translation]\ntranslator = \"team-model\"\n",
    );
    root.write(
        ".hikari/project.local.toml",
        "version = 1\n[editor]\ndictionaryLanguage = \"en_GB\"\n",
    );
    let tier = ProjectFile::open(root.path()).settings_tier();
    let mut hub = Hub::new(Defaults::default());
    hub.set("editor.spellchecker", true).expect("set yours");
    let project = WindowId(1);
    hub.open_window(project, Some(tier.clone()), false);
    assert!(!hub.boolean("editor.spellchecker", project));
    assert_eq!(hub.text("editor.dictionaryLanguage", project), "en_GB");
    assert_eq!(hub.text("translation.translator", project), "");
    assert!(hub.boolean("editor.spellchecker", WindowId(0)));
    hub.open_window(project, Some(tier), true);
    assert_eq!(hub.text("translation.translator", project), "team-model");
}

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
