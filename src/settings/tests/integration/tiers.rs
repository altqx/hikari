use hikari_settings::{
    ClashAction, ClashChoice, HasTierMark, NamedPreset, PresetsFile, Tier, TierMark, TierRule,
    TieredName, TieredPresets, combine_tiers, hide_by_name, items_in, landing_name,
    other_tier_clash, presets_of_rows, project_path_of, remember_save_tier, remembered_save_tier,
    resolve_by_name, resolve_item, rows_of, send_to_other_tier, tier_clash_suggestion,
    tier_from_text, tier_store, tier_text, visible_items, write_in_project,
};
use serde_json::{Map as JsonMap, Value as JsonValue, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "hikari-settings-tiers-{}-{tag}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

#[test]
fn hide_by_name_lists_the_project_first_and_mutes_mine() {
    let rows = hide_by_name(&["B", "A"], &["A", "C"]);
    assert_eq!(
        rows,
        vec![
            TieredName {
                name: "B".into(),
                tier: Tier::Project,
                hidden: false,
            },
            TieredName {
                name: "A".into(),
                tier: Tier::Project,
                hidden: false,
            },
            TieredName {
                name: "A".into(),
                tier: Tier::Mine,
                hidden: true,
            },
            TieredName {
                name: "C".into(),
                tier: Tier::Mine,
                hidden: false,
            },
        ]
    );
    assert_eq!(
        resolve_by_name(&["A"], &["A", "C"], "A"),
        Some(Tier::Project)
    );
    assert_eq!(resolve_by_name(&["A"], &["A", "C"], "C"), Some(Tier::Mine));
    assert_eq!(resolve_by_name(&["A"], &["C"], "D"), None);
}

#[test]
fn landing_name_follows_the_clash_choice() {
    let taken = ["A", "A2", "A2 (2)"];
    assert_eq!(
        landing_name(&taken, "B", &ClashChoice::default()).as_deref(),
        Some("B")
    );
    assert_eq!(
        landing_name(
            &taken,
            "A",
            &ClashChoice {
                action: ClashAction::Skip,
                new_name: String::new(),
            }
        ),
        None
    );
    assert_eq!(
        landing_name(
            &taken,
            "A",
            &ClashChoice {
                action: ClashAction::Replace,
                new_name: String::new(),
            }
        )
        .as_deref(),
        Some("A")
    );
    assert_eq!(
        landing_name(
            &taken,
            "A",
            &ClashChoice {
                action: ClashAction::Rename,
                new_name: "New".into(),
            }
        )
        .as_deref(),
        Some("New")
    );
    assert_eq!(
        landing_name(
            &taken,
            "A",
            &ClashChoice {
                action: ClashAction::Rename,
                new_name: "A2".into(),
            }
        )
        .as_deref(),
        Some("A2 (3)")
    );
    assert_eq!(
        landing_name(
            &taken,
            "A",
            &ClashChoice {
                action: ClashAction::Rename,
                new_name: String::new(),
            }
        )
        .as_deref(),
        Some("A (2)")
    );
}

#[test]
fn user_only_stores_have_no_project_path() {
    let root = Path::new("/show");
    for id in [
        "hotkeys",
        "aiProviders",
        "aiThreads",
        "recentFiles",
        "windowState",
        "hunspellDictionaries",
    ] {
        let store = tier_store(id).unwrap_or_else(|| panic!("missing store {id}"));
        assert_eq!(store.rule, None, "{id}");
        assert_eq!(project_path_of(id, root), None, "{id}");
    }
    assert_eq!(
        tier_store("styleCatalogs").and_then(|s| s.rule),
        Some(TierRule::HiddenByName)
    );
    assert_eq!(
        project_path_of("styleCatalogs", root),
        Some(root.join(".hikari/catalogs"))
    );
    assert_eq!(project_path_of("styleCatalogs", Path::new("")), None);
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    value: i32,
    mark: TierMark,
}

impl Entry {
    fn new(name: &str, value: i32) -> Self {
        Self {
            name: name.to_owned(),
            value,
            mark: TierMark::default(),
        }
    }
}

impl HasTierMark for Entry {
    fn tier_mark(&self) -> TierMark {
        self.mark
    }

    fn tier_mark_mut(&mut self) -> &mut TierMark {
        &mut self.mark
    }
}

fn name_of(e: &Entry) -> &str {
    &e.name
}

fn rename_to(e: &mut Entry, n: &str) {
    e.name = n.to_owned();
}

fn same_ascii(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn listed(all: &[Entry]) -> Vec<String> {
    all.iter()
        .map(|e| {
            let prefix = if e.mark.tier == Tier::Project {
                "P:"
            } else {
                "M:"
            };
            let star = if e.mark.hidden { "*" } else { "" };
            format!("{prefix}{}{star}", e.name)
        })
        .collect()
}

#[test]
fn combine_marks_the_hidden_mine_items_ignoring_case() {
    let all = combine_tiers(
        vec![Entry::new("Logo", 1)],
        vec![Entry::new("logo", 2), Entry::new("Arrow", 3)],
        name_of,
        same_ascii,
    );
    assert_eq!(listed(&all), vec!["P:Logo", "M:logo*", "M:Arrow"]);
    assert_eq!(items_in(&all, Tier::Mine).len(), 2);
    assert_eq!(items_in(&all, Tier::Project)[0].value, 1);
    assert_eq!(resolve_item(&all, "LOGO", name_of, same_ascii), Some(0));
    assert_eq!(resolve_item(&all, "arrow", name_of, same_ascii), Some(2));
    assert_eq!(resolve_item(&all, "none", name_of, same_ascii), None);
    assert_eq!(other_tier_clash(&all, 0, name_of, same_ascii), Some(1));
    assert_eq!(other_tier_clash(&all, 2, name_of, same_ascii), None);
    assert_eq!(visible_items(&all).len(), 2);
}

#[test]
fn send_copies_and_moves_across_tiers() {
    let mut all = combine_tiers(
        vec![Entry::new("Logo", 1)],
        vec![Entry::new("Arrow", 3)],
        name_of,
        same_ascii,
    );
    assert_eq!(
        send_to_other_tier(
            &mut all,
            1,
            &ClashChoice::default(),
            false,
            name_of,
            rename_to,
            same_ascii,
        ),
        Some(1)
    );
    assert_eq!(listed(&all), vec!["P:Logo", "P:Arrow", "M:Arrow*"]);

    assert_eq!(
        send_to_other_tier(
            &mut all,
            0,
            &ClashChoice::default(),
            true,
            name_of,
            rename_to,
            same_ascii,
        ),
        Some(2)
    );
    assert_eq!(listed(&all), vec!["P:Arrow", "M:Arrow*", "M:Logo"]);
    assert_eq!(all[2].value, 1);
}

fn preset_row(name: &str, values: JsonValue) -> String {
    let map = values.as_object().cloned().unwrap_or_else(JsonMap::new);
    rows_of(&[NamedPreset {
        name: name.to_owned(),
        values: map,
    }])
    .into_iter()
    .next()
    .expect("serialized preset row")
}

fn preset_names(rows: &[String]) -> Vec<String> {
    presets_of_rows(rows).into_iter().map(|p| p.name).collect()
}

#[test]
fn the_presets_file_reads_the_settings_files_form() {
    let dir = temp_dir("presets-file");
    let project = dir.join("show");
    let presets_path = project.join(".hikari/presets.toml");
    fs::create_dir_all(presets_path.parent().unwrap()).unwrap();
    fs::write(
        &presets_path,
        "version = 1\n[automation.dialogPresets]\nk1 = [{name = \"Soft\", values = {blur = 2.5}}]\n\
         [shiftTimes]\npresets = ['{\"name\":\"Late\",\"values\":{\"timeMs\":900}}']\n",
    )
    .unwrap();

    let mut file = PresetsFile::open(&project);
    assert_eq!(
        file.list("automation.dialogPresets"),
        vec!["k1\t[{\"name\":\"Soft\",\"values\":{\"blur\":2.5}}]"]
    );
    assert_eq!(preset_names(&file.list("shiftTimes.presets")), vec!["Late"]);
    assert!(file.list("postprocessor.presets").is_empty());

    assert!(file.set(
        "postprocessor.presets",
        &[preset_row("Snap", json!({"leadIn": 100}))]
    ));
    let text = fs::read_to_string(&presets_path).unwrap();
    assert!(text.contains("automation.dialogPresets"), "{text}");
    let reopened = PresetsFile::open(&project);
    assert_eq!(
        reopened.list("automation.dialogPresets"),
        vec!["k1\t[{\"name\":\"Soft\",\"values\":{\"blur\":2.5}}]"]
    );
    assert_eq!(
        preset_names(&reopened.list("postprocessor.presets")),
        vec!["Snap"]
    );
    assert_eq!(
        preset_names(&reopened.list("shiftTimes.presets")),
        vec!["Late"]
    );
    let mut other = reopened.clone();
    assert!(other.set("export.recipes", &[preset_row("TV", json!({}))]));
    assert!(file.set("shiftTimes.presets", &[preset_row("Early", json!({}))]));
    assert_eq!(
        preset_names(&PresetsFile::open(&project).list("export.recipes")),
        vec!["TV"]
    );

    fs::write(&presets_path, "not toml [").unwrap();
    let mut broken = PresetsFile::open(&project);
    assert!(!broken.is_readable());
    assert!(!broken.set("export.recipes", &[preset_row("TV", json!({}))]));
    assert_eq!(fs::read_to_string(&presets_path).unwrap(), "not toml [");
    assert!(!PresetsFile::empty().set("shiftTimes.presets", &[preset_row("Late", json!({}))]));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tiered_presets_round_trip_and_clash_handling() {
    let mut presets = TieredPresets::default();
    presets.save(
        Tier::Mine,
        NamedPreset {
            name: "Late".into(),
            values: json!({"timeMs": 100}).as_object().unwrap().clone(),
        },
    );
    presets.save(
        Tier::Project,
        NamedPreset {
            name: "Late".into(),
            values: json!({"timeMs": 900}).as_object().unwrap().clone(),
        },
    );
    assert!(presets.hidden("Late", Tier::Mine));
    assert!(!presets.hidden("Late", Tier::Project));
    assert_eq!(presets.find("Late", None), Some(Tier::Project));
    assert_eq!(
        presets.clash("Late", Tier::Mine).as_deref(),
        Some("Late (2)")
    );
    assert_eq!(
        presets
            .send(
                "Late",
                Tier::Mine,
                &ClashChoice {
                    action: ClashAction::Rename,
                    new_name: String::new(),
                },
                true
            )
            .as_deref(),
        Some("Late (2)")
    );
    assert!(presets.of(Tier::Mine).is_empty());
    assert_eq!(presets.of(Tier::Project).len(), 2);
    assert!(presets.rename(Tier::Project, "Late (2)", "Early"));
    assert!(!presets.rename(Tier::Project, "Early", "Late"));
    assert_eq!(
        tier_from_text(tier_text(Tier::Project)),
        Some(Tier::Project)
    );
    assert_eq!(tier_from_text(tier_text(Tier::Mine)), Some(Tier::Mine));
    assert_eq!(tier_from_text("other"), None);

    let all = combine_tiers(
        vec![Entry::new("Logo", 1)],
        vec![Entry::new("logo", 2)],
        name_of,
        same_ascii,
    );
    assert_eq!(
        tier_clash_suggestion(&all, &all[1], name_of, same_ascii),
        "logo (2)"
    );
}

#[test]
fn save_tier_rows_keep_one_row_per_bucket() {
    let rows = |list: &[&str]| list.iter().map(|r| (*r).to_owned()).collect::<Vec<_>>();
    let stored = rows(&[
        "styleCatalogs\tmine",
        "dictionary\tproject",
        "shiftPresets\tsideways",
    ]);

    assert_eq!(
        remembered_save_tier(&stored, "styleCatalogs"),
        Some(Tier::Mine)
    );
    assert_eq!(
        remembered_save_tier(&stored, "dictionary"),
        Some(Tier::Project)
    );
    assert_eq!(remembered_save_tier(&stored, "shiftPresets"), None);
    assert_eq!(remembered_save_tier(&stored, "dialogPresets"), None);
    assert_eq!(remembered_save_tier(&stored, "dictionar"), None);

    let replaced = remember_save_tier(stored.clone(), "dictionary", Tier::Mine);
    assert_eq!(
        replaced,
        rows(&[
            "styleCatalogs\tmine",
            "shiftPresets\tsideways",
            "dictionary\tmine"
        ])
    );
    let added = remember_save_tier(replaced, "dialogPresets", Tier::Project);
    assert_eq!(
        remembered_save_tier(&added, "dialogPresets"),
        Some(Tier::Project)
    );
    assert_eq!(
        remembered_save_tier(&added, "styleCatalogs"),
        Some(Tier::Mine)
    );
    assert_eq!(added.len(), 4);
}

#[test]
fn project_writes_replace_the_file_and_never_leave_the_project() {
    let dir = temp_dir("write-in-project");
    let root = dir.join("project");
    let elsewhere = dir.join("elsewhere");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    let file = project_path_of("fontCatalogs", &root).unwrap();

    write_in_project(&root, &file, b"one").unwrap();
    write_in_project(&root, &file, b"two").unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"two");
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);

    assert!(write_in_project(&root, &elsewhere.join("fonts.toml"), b"x").is_err());
    assert!(write_in_project(&root, &root.join("../elsewhere/fonts.toml"), b"x").is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        fs::remove_dir_all(root.join(".hikari")).unwrap();
        symlink(&elsewhere, root.join(".hikari")).unwrap();
        assert!(write_in_project(&root, &file, b"x").is_err());

        fs::remove_file(root.join(".hikari")).unwrap();
        fs::create_dir_all(root.join("shared")).unwrap();
        symlink(root.join("shared"), root.join(".hikari")).unwrap();
        write_in_project(&root, &file, b"kept inside").unwrap();
        assert_eq!(
            fs::read(root.join("shared/catalogs/fonts.toml")).unwrap(),
            b"kept inside"
        );

        let secret = elsewhere.join("secret");
        fs::write(&secret, b"mine").unwrap();
        fs::remove_file(&file).unwrap();
        symlink(&secret, &file).unwrap();
        assert!(write_in_project(&root, &file, b"x").is_err());
        assert_eq!(fs::read(&secret).unwrap(), b"mine");
    }
    assert!(!elsewhere.join("catalogs").exists());
    assert!(!elsewhere.join("fonts.toml").exists());
    let _ = fs::remove_dir_all(&dir);
}
