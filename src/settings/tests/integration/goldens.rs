use hikari_settings::migrations::{
    FOLDED_SETTINGS, INTERIM_KEYS, INTERIM_SHIFT_OPTION_BITS, RENAMED_SETTINGS, RETIRED_SETTINGS,
    fold_into, grid_tags_mode_of_hide_tags,
};
use hikari_settings::{
    LayeredStorage, MemoryStorage, SETTING_DEFINITIONS, SettingDefinition, SettingDisposition,
    SettingType, SettingValue, Settings, SettingsStorage, convert, find_legacy_setting,
    find_setting, parse_colour,
};
use std::cell::RefCell;
use std::fmt::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

fn golden(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/settings")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn escaped(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ',' => out.push_str("\\,"),
            c => out.push(c),
        }
    }
    out
}

fn unescaped_items(text: &str) -> Vec<String> {
    let mut items = vec![String::new()];
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => items.last_mut().unwrap().push(match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(other) => other,
                None => panic!("a trailing backslash in {text:?}"),
            }),
            ',' => items.push(String::new()),
            c => items.last_mut().unwrap().push(c),
        }
    }
    items
}

fn encoded(value: &SettingValue) -> String {
    match value {
        SettingValue::Bool(b) => format!("bool:{b}"),
        SettingValue::Int(i) => format!("int:{i}"),
        SettingValue::Text(s) => format!("str:{}", escaped(s)),
        SettingValue::List(l) => {
            format!(
                "list{}:{}",
                l.len(),
                l.iter()
                    .map(String::as_str)
                    .map(escaped)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
    }
}

fn decoded(text: &str) -> SettingValue {
    let (kind, rest) = text
        .split_once(':')
        .unwrap_or_else(|| panic!("no kind in {text:?}"));
    match kind {
        "bool" => SettingValue::Bool(rest == "true"),
        "int" => SettingValue::Int(rest.parse().unwrap()),
        "str" => SettingValue::Text(unescaped_items(rest).concat()),
        list => {
            let count: usize = list.strip_prefix("list").unwrap().parse().unwrap();
            SettingValue::List(if count == 0 {
                Vec::new()
            } else {
                unescaped_items(rest)
            })
        }
    }
}

fn type_named(name: &str) -> SettingType {
    match name {
        "Bool" => SettingType::Bool,
        "Int" => SettingType::Int,
        "String" => SettingType::String,
        "StringList" => SettingType::StringList,
        other => panic!("no type {other}"),
    }
}

fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().skip(1).map(|line| line.split('\t').collect())
}

#[test]
fn every_conversion_matches_the_cxx() {
    let frozen = golden("conversions.tsv");
    let mut checked = 0;
    for row in rows(&frozen) {
        let input = decoded(row[0]);
        assert_eq!(encoded(&input), row[0], "the golden codec round-trips");
        assert_eq!(
            encoded(&convert(&input, type_named(row[1]))),
            row[2],
            "{} as {}",
            row[0],
            row[1]
        );
        checked += 1;
    }
    assert!(checked > 100, "only {checked} conversions");
}

#[test]
fn every_colour_matches_the_cxx() {
    let frozen = golden("colours.tsv");
    for row in rows(&frozen) {
        let input = unescaped_items(row[0]).join(",");
        let now = parse_colour(&input).map_or("none".to_owned(), |c| c.to_string());
        assert_eq!(now, row[1], "{input:?}");
    }
}

#[test]
fn the_migration_tables_match_the_cxx() {
    let mut now = String::from("table\tfrom\tto\textra\n");
    for k in INTERIM_KEYS {
        writeln!(now, "interim\t{}\t{}\t", k.key, k.setting).unwrap();
    }
    for b in INTERIM_SHIFT_OPTION_BITS {
        writeln!(now, "interimBit\t{}\t\t{}", b.key, b.bit).unwrap();
    }
    for r in RENAMED_SETTINGS {
        writeln!(now, "renamed\t{}\t{}\t", r.from, r.to).unwrap();
    }
    for f in FOLDED_SETTINGS {
        writeln!(now, "folded\t{}\t{}\t{}", f.from, f.to, f.entry_key).unwrap();
    }
    for id in RETIRED_SETTINGS {
        writeln!(now, "retired\t{id}\t\t").unwrap();
    }
    for hide in [false, true] {
        for swap in [None, Some(""), Some("*")] {
            let shown = swap.map_or("none".to_owned(), |s| format!("str:{}", escaped(s)));
            let mode = grid_tags_mode_of_hide_tags(hide, swap) as i64;
            writeln!(now, "gridTagsMode\t{}\t{shown}\t{mode}", u8::from(hide)).unwrap();
        }
    }
    for f in FOLDED_SETTINGS {
        for list in [
            Vec::new(),
            vec![format!("{}=old", f.entry_key)],
            vec!["other=1".to_owned()],
        ] {
            let before = encoded(&SettingValue::List(list.clone()));
            let after = encoded(&SettingValue::List(fold_into(list, f, "new")));
            writeln!(now, "foldInto\t{}\t{before}\t{after}", f.from).unwrap();
        }
    }
    assert_eq!(now, golden("migrations.tsv"));
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

#[test]
fn every_definition_matches_the_cxx() {
    let mut now = String::from(
        "id\tlegacyKey\ttype\tscope\tdisposition\tlegacyAudioFile\tdefault\tprojectable\twidens\taccess\n",
    );
    for d in SETTING_DEFINITIONS {
        writeln!(
            now,
            "{}\t{}\t{:?}\t{}\t{:?}\t{}\t{}\t{}\t{}\t{}",
            d.id,
            d.legacy_key,
            d.setting_type,
            d.scope.name(),
            d.disposition,
            flag(d.legacy_audio_file),
            encoded(&d.default.to_value()),
            flag(d.projectable()),
            flag(d.widens()),
            d.guard()
                .map_or("Anyone".to_owned(), |guard| format!("{guard:?}"))
        )
        .unwrap();
    }
    assert_eq!(now, golden("definitions.tsv"));
}

#[test]
fn every_setting_is_found_by_its_id_and_legacy_key() {
    for d in SETTING_DEFINITIONS {
        assert_eq!(find_setting(d.id), Some(d));
        if !d.legacy_key.is_empty() {
            assert_eq!(find_legacy_setting(d.legacy_key), Some(d));
        }
    }
    assert_eq!(find_setting("no.such.setting"), None);
    assert_eq!(find_legacy_setting(""), None);
}

const DEFINITIONS_HEADER: &str = "use crate::schema::SettingAccess::{Anyone, UserOnly};
use crate::schema::SettingGuard::{
    AiRights, Network, Plugins, Privacy, Programs, Trust, Updates, Warnings,
};
use crate::schema::{
    DefaultValue, SettingAccess, SettingDefinition, SettingDisposition, SettingScope,
};
use crate::value::SettingType;

#[allow(clippy::too_many_arguments)]
const fn setting(
    id: &'static str,
    legacy_key: &'static str,
    setting_type: SettingType,
    scope: SettingScope,
    disposition: SettingDisposition,
    legacy_audio_file: bool,
    default: DefaultValue,
    access: SettingAccess,
) -> SettingDefinition {
    SettingDefinition {
        id,
        legacy_key,
        setting_type,
        scope,
        disposition,
        legacy_audio_file,
        default,
        access,
    }
}

/// HikariSub legacy's settings first, then HikariSub's own.
#[rustfmt::skip]
pub static SETTING_DEFINITIONS: &[SettingDefinition] = &[
";

fn default_literal(code: &str) -> String {
    match decoded(code) {
        SettingValue::Bool(b) => format!("DefaultValue::Bool({b})"),
        SettingValue::Int(i) => format!("DefaultValue::Int({i})"),
        SettingValue::Text(s) => format!("DefaultValue::Text({s:?})"),
        SettingValue::List(l) => format!(
            "DefaultValue::List(&[{}])",
            l.iter()
                .map(|s| format!("{s:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn scope_variant(name: &str) -> &'static str {
    match name {
        "profile" => "Profile",
        "collections" => "Collection",
        "workspace" => "Workspace",
        other => panic!("no scope {other}"),
    }
}

fn access_literal(name: &str) -> String {
    match name {
        "Anyone" => name.to_owned(),
        guard => format!("UserOnly({guard})"),
    }
}

fn definitions_rs(tsv: &str) -> String {
    let mut out = String::from(DEFINITIONS_HEADER);
    for row in rows(tsv) {
        writeln!(
            out,
            "    setting({:?}, {:?}, SettingType::{}, SettingScope::{}, SettingDisposition::{}, {}, {}, {}),",
            row[0],
            row[1],
            row[2],
            scope_variant(row[3]),
            row[4],
            row[5] == "1",
            default_literal(row[6]),
            access_literal(row[9])
        )
        .unwrap();
    }
    out.push_str("];\n");
    out
}

#[test]
fn definitions_rs_is_the_cxx_golden_rendered() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/definitions.rs");
    let rendered = definitions_rs(&golden("definitions.tsv"));
    if std::env::var_os("HIKARI_WRITE_SETTINGS_DEFINITIONS").is_some() {
        std::fs::write(&path, &rendered).unwrap();
        return;
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        rendered,
        "src/definitions.rs no longer matches tests/fixtures/settings/definitions.tsv; \
         HIKARI_WRITE_SETTINGS_DEFINITIONS=1 cargo test -p hikari-settings rewrites it"
    );
}

fn first_with(projectable: bool, widens: bool) -> Option<&'static SettingDefinition> {
    SETTING_DEFINITIONS.iter().find(|d| {
        d.projectable() == projectable
            && d.widens() == widens
            && d.disposition == SettingDisposition::Mapped
    })
}

fn sample(d: &SettingDefinition, which: i64) -> SettingValue {
    let text = if which == 1 { "user" } else { "project" };
    match d.setting_type {
        SettingType::Bool => SettingValue::Bool(which == 1),
        SettingType::Int => SettingValue::Int(100 + which),
        SettingType::String => SettingValue::Text(text.to_owned()),
        SettingType::StringList => SettingValue::List(vec![text.to_owned()]),
    }
}

fn encoded_or_none(value: Option<SettingValue>) -> String {
    value.as_ref().map_or("none".to_owned(), encoded)
}

#[test]
fn every_layering_matches_the_cxx() {
    let mut now = String::from(
        "id\tprojectable\twidens\ttrusted\tuser\tproject\thasProject\tread\tfromProject\twaitsForTrust\tvalue\n",
    );
    for (projectable, widens) in [(false, false), (true, false), (true, true)] {
        let Some(d) = first_with(projectable, widens) else {
            continue;
        };
        for trusted in [false, true] {
            for user in [false, true] {
                for project in [false, true] {
                    for has_project in [false, true] {
                        let mut user_storage = MemoryStorage::default();
                        if user {
                            user_storage.write(d, sample(d, 1));
                        }
                        let mut project_storage = MemoryStorage::default();
                        if project {
                            project_storage.write(d, sample(d, 2));
                        }
                        let mut layered = LayeredStorage::new(user_storage);
                        if has_project {
                            layered.set_project(Arc::new(project_storage), trusted);
                        }
                        let settings = Settings::new(layered);
                        let layered = settings.storage();
                        writeln!(
                            now,
                            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                            d.id,
                            flag(projectable),
                            flag(widens),
                            flag(trusted),
                            flag(user),
                            flag(project),
                            flag(has_project),
                            encoded_or_none(layered.read(d)),
                            flag(layered.from_project(d)),
                            flag(layered.waits_for_trust(d)),
                            encoded(&settings.value(d.id))
                        )
                        .unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(now, golden("layers.tsv"));
}

struct Operations {
    settings: Settings<MemoryStorage>,
    heard: Rc<RefCell<Vec<&'static str>>>,
    out: String,
}

impl Operations {
    fn new() -> Self {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let mut settings = Settings::new(MemoryStorage::default());
        let sink = Rc::clone(&heard);
        settings.set_observer(move |d| sink.borrow_mut().push(d.id));
        Self {
            settings,
            heard,
            out: String::from("op\tid\targ\treturn\theard\tvalue\tisSet\n"),
        }
    }

    fn row(&mut self, op: &str, id: &str, arg: &str, result: &str) {
        let calls = self
            .heard
            .borrow_mut()
            .drain(..)
            .collect::<Vec<_>>()
            .join(",");
        writeln!(
            self.out,
            "{op}\t{id}\t{arg}\t{result}\t{calls}\t{}\t{}",
            encoded(&self.settings.value(id)),
            flag(self.settings.is_set(id))
        )
        .unwrap();
    }

    fn set(&mut self, id: &str, value: impl Into<SettingValue>) {
        let value = value.into();
        let kept = self.settings.set(id, value.clone()).is_ok();
        self.row("set", id, &encoded(&value), flag(kept));
    }

    fn reset(&mut self, id: &str) {
        self.settings.reset(id);
        self.row("reset", id, "", "");
    }
}

#[test]
fn every_operation_matches_the_cxx() {
    let mut o = Operations::new();
    o.set("grid.copyColumns", 0i64);
    o.set("grid.copyColumns", 3i64);
    o.set("grid.copyColumns", 3i64);
    o.set("grid.copyColumns", "7");
    o.set("grid.copyColumns", "seven");
    o.set("grid.copyColumns", true);
    o.reset("grid.copyColumns");
    o.reset("grid.copyColumns");
    o.set("program.theme", "LightSentro");
    o.set("video.ffms2Seeking", 1i64);
    o.set("no.such.setting", true);
    o.set("styles.previewText", "Podgląd");
    o.set("styles.previewText", "Mine");
    o.set("editor.spellchecker", "false");
    o.set("editor.spellchecker", vec!["1".to_owned()]);
    o.set("recent.subtitles", "one");
    o.set("recent.subtitles", vec!["a".to_owned(), "b".to_owned()]);
    o.set("audio.lockScrollOnCursor", false);
    o.reset("no.such.setting");
    o.reset("program.theme");
    o.row("value", "no.such.setting", "", "");
    o.settings.reset_all();
    o.row("resetAll", "grid.copyColumns", "", "");
    assert_eq!(o.out, golden("operations.tsv"));
}
