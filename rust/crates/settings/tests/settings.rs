use hikari_settings::{
    Defaults, LayeredStorage, MemoryStorage, SETTING_DEFINITIONS, SetError, SettingDefinition,
    SettingDisposition, SettingType, SettingValue, Settings, SettingsStorage, UNREAD_SETTINGS,
    find_setting,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

fn setting(id: &str) -> &'static SettingDefinition {
    find_setting(id).unwrap_or_else(|| panic!("no setting {id}"))
}

fn sample_for(setting: &SettingDefinition) -> SettingValue {
    match (setting.setting_type, setting.default.to_value()) {
        (SettingType::Bool, SettingValue::Bool(b)) => SettingValue::Bool(!b),
        (SettingType::Int, SettingValue::Int(i)) => SettingValue::Int(i + 7),
        (SettingType::String, SettingValue::Text(s)) => SettingValue::Text(s + "ż;x"),
        (SettingType::StringList, _) => {
            SettingValue::List(vec!["a, b".to_owned(), String::new(), "c".to_owned()])
        }
        (ty, default) => panic!("{} is {ty:?} with default {default:?}", setting.id),
    }
}

#[test]
fn the_old_preview_text_default_reads_as_the_new_one() {
    let fresh = "光 Hikari 日本";
    let mut settings = Settings::new(MemoryStorage::default());
    assert_eq!(settings.text("styles.previewText"), fresh);
    settings.set("styles.previewText", "Podgląd").unwrap();
    assert_eq!(settings.text("styles.previewText"), fresh);
    settings.set("styles.previewText", "Mine").unwrap();
    assert_eq!(settings.text("styles.previewText"), "Mine");
    settings.set("styles.editFilterText", "Podgląd").unwrap();
    assert_eq!(settings.text("styles.editFilterText"), "Podgląd");
}

#[test]
fn stable_only_defaults_on_for_a_stable_build_and_off_for_a_prerelease() {
    let mut settings = Settings::new(MemoryStorage::default());
    assert!(settings.boolean("updater.checkForStable"));
    settings.set_defaults(Defaults::for_build(true));
    assert!(!settings.boolean("updater.checkForStable"));
    assert_eq!(
        Defaults::for_build(true).value(setting("updater.checkForStable")),
        SettingValue::Bool(false)
    );
    settings.set_defaults(Defaults::for_build(false));
    assert!(settings.boolean("updater.checkForStable"));
    assert_eq!(Defaults::default(), Defaults::for_build(false));
    assert_eq!(
        Defaults::for_build(true).value(setting("audio.volume")),
        SettingValue::Int(50)
    );
}

#[test]
fn an_explicit_stable_only_choice_outlives_the_build() {
    let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::for_build(true));
    settings.set("updater.checkForStable", true).unwrap();
    assert!(settings.boolean("updater.checkForStable"));
    settings.set_defaults(Defaults::for_build(false));
    settings.set("updater.checkForStable", false).unwrap();
    settings.set_defaults(Defaults::for_build(true));
    assert!(!settings.boolean("updater.checkForStable"));
}

#[test]
fn unread_settings_are_mapped_legacy_settings_the_store_still_keeps() {
    let mut settings = Settings::new(MemoryStorage::default());
    assert_eq!(UNREAD_SETTINGS.len(), 26);
    for id in UNREAD_SETTINGS {
        let s = setting(id);
        assert_eq!(s.disposition, SettingDisposition::Mapped, "{id}");
        assert!(!s.legacy_key.is_empty(), "{id}");
        assert_eq!(settings.set(id, sample_for(s)), Ok(()), "{id}");
        assert_eq!(settings.value(id), sample_for(s), "{id}");
    }
}

#[test]
fn every_setting_round_trips_and_resets() {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let mut settings = Settings::new(MemoryStorage::default());
    let sink = Rc::clone(&heard);
    settings.set_observer(move |s| sink.borrow_mut().push(s.id));
    for s in SETTING_DEFINITIONS {
        if s.disposition == SettingDisposition::Excluded {
            continue;
        }
        assert!(!settings.is_set(s.id), "{}", s.id);
        assert_eq!(settings.value(s.id), s.default.to_value(), "{}", s.id);
        let sample = sample_for(s);
        assert_eq!(settings.set(s.id, sample.clone()), Ok(()), "{}", s.id);
        assert!(settings.is_set(s.id), "{}", s.id);
        assert_eq!(settings.value(s.id), sample, "{}", s.id);
        assert_eq!(heard.borrow().last(), Some(&s.id));
    }
    heard.borrow_mut().clear();
    let columns = settings.value("grid.hideColumns");
    settings.set("grid.hideColumns", columns).unwrap();
    assert!(heard.borrow().is_empty());
    settings.reset_all();
    for s in SETTING_DEFINITIONS {
        assert!(!settings.is_set(s.id), "{}", s.id);
        assert_eq!(settings.value(s.id), s.default.to_value(), "{}", s.id);
    }
    assert!(!heard.borrow().is_empty());
}

#[test]
fn set_refuses_an_unknown_or_excluded_id() {
    let mut settings = Settings::new(MemoryStorage::default());
    assert_eq!(
        settings.set("no.such.setting", true),
        Err(SetError::NotFound)
    );
    assert_eq!(
        settings.set("program.theme", "LightSentro"),
        Err(SetError::Excluded)
    );
    assert!(!settings.is_set("program.theme"));
    assert_eq!(settings.value("no.such.setting"), SettingValue::Bool(false));
}

#[test]
fn values_are_converted_to_the_settings_type() {
    let mut settings = Settings::new(MemoryStorage::default());
    settings.set("grid.copyColumns", "7").unwrap();
    assert_eq!(settings.integer("grid.copyColumns"), 7);
    assert_eq!(settings.text("grid.copyColumns"), "7");
    assert_eq!(settings.list("grid.copyColumns"), vec!["7".to_owned()]);
    assert!(settings.boolean("grid.copyColumns"));
}

fn project_with(values: &[(&str, SettingValue)]) -> Arc<MemoryStorage> {
    let mut project = MemoryStorage::default();
    for (id, value) in values {
        project.write(setting(id), value.clone());
    }
    Arc::new(project)
}

#[test]
fn a_project_overrides_the_user_per_key() {
    let mut settings = Settings::new(LayeredStorage::new(MemoryStorage::default()));
    settings.set("editor.dictionaryLanguage", "pl").unwrap();
    settings.set("grammar.language", 1i64).unwrap();
    assert_eq!(settings.text("editor.dictionaryLanguage"), "pl");

    let project = project_with(&[("editor.dictionaryLanguage", "en_GB".into())]);
    settings.storage_mut().set_project(project, false);
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_GB");
    assert!(
        settings
            .storage()
            .from_project(setting("editor.dictionaryLanguage"))
    );
    assert_eq!(settings.integer("grammar.language"), 1);
    assert!(!settings.storage().from_project(setting("grammar.language")));

    settings.storage_mut().clear_project();
    assert_eq!(settings.text("editor.dictionaryLanguage"), "pl");
    assert!(!settings.storage().trusted());
}

#[test]
fn a_project_never_sets_what_is_off_the_allowlist() {
    let mut layered = LayeredStorage::new(MemoryStorage::default());
    layered.set_project(
        project_with(&[
            ("privacy.usageData", false.into()),
            ("shortcuts.hotkeys", vec!["x".to_owned()].into()),
        ]),
        true,
    );
    let settings = Settings::new(layered);
    assert_eq!(
        settings.value("privacy.usageData"),
        setting("privacy.usageData").default.to_value()
    );
    assert!(!settings.is_set("shortcuts.hotkeys"));
}

#[test]
fn a_widening_value_waits_for_trust() {
    let translator = setting("translation.translator");
    let mut layered = LayeredStorage::new(MemoryStorage::default());
    let project = project_with(&[("translation.translator", "them".into())]);
    layered.set_project(project.clone(), false);
    assert_eq!(layered.read(translator), None);
    assert!(layered.waits_for_trust(translator));
    layered.set_project(project, true);
    assert_eq!(layered.read(translator), Some("them".into()));
    assert!(!layered.waits_for_trust(translator));
}

#[test]
fn writes_go_to_the_users_tier() {
    let project = project_with(&[]);
    let mut layered = LayeredStorage::new(MemoryStorage::default());
    layered.set_project(project.clone(), true);
    let mut settings = Settings::new(layered);
    settings.set("editor.dictionaryLanguage", "de_DE").unwrap();
    let id = setting("editor.dictionaryLanguage");
    assert_eq!(settings.storage().user().read(id), Some("de_DE".into()));
    assert_eq!(project.read(id), None);
}
