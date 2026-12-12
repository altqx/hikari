#![forbid(unsafe_code)]

use hikari_onboarding::{
    getting_started_page_of, getting_started_page_settings, getting_started_settings,
    getting_started_state,
};
use hikari_settings::{
    MemoryStorage, OptionsLists, OutputDeviceChoice, OutputDeviceKind, SettingValue, Settings,
    find_setting,
};
use std::collections::BTreeMap;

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
        find_language: Some(Box::new(|tag: &str| {
            if tag.starts_with("en") {
                "English".to_owned()
            } else if tag.starts_with("pl") {
                "Polski".to_owned()
            } else {
                String::new()
            }
        })),
        ..OptionsLists::default()
    }
}

// parity: GettingStarted.SetsTheCrucialSettingsInPageOrder
#[test]
fn getting_started_sets_the_crucial_settings_in_page_order() {
    let all = getting_started_settings();
    assert_eq!(all.first().copied(), Some("program.language"));
    assert_eq!(all.last().copied(), Some("privacy.discordPresence"));
    for &id in all {
        assert!(find_setting(id).is_some(), "{id}");
        assert_eq!(all.iter().filter(|&&x| x == id).count(), 1, "{id}");
    }
}

// parity: GettingStarted.PagesShowTheLiveValuesAsTheSettingsWindowDoes
#[test]
fn getting_started_pages_show_the_live_values_as_the_settings_window_does() {
    let mut live = Settings::new(MemoryStorage::default());
    let _ = live.set(
        "editor.dictionaryLanguage",
        SettingValue::Text("pl_PL".into()),
    );
    let _ = live.set("appearance.theme", SettingValue::Text("light".into()));
    let state = getting_started_state(&live, &sample_lists(), &BTreeMap::new());
    assert_eq!(state["program.language"], SettingValue::Int(0));
    assert_eq!(state["editor.dictionaryLanguage"], SettingValue::Int(2));
    assert_eq!(
        state["appearance.theme"],
        SettingValue::Text("light".into())
    );
    assert_eq!(
        state["appearance.titleBar"],
        SettingValue::Text("auto".into())
    );
    assert_eq!(state["updater.autoCheck"], SettingValue::Bool(false));
    assert_eq!(state["privacy.usageData"], SettingValue::Bool(true));
    assert_eq!(
        state["appearance.iconTheme"],
        SettingValue::Text("hikarisub".into())
    );
    assert_eq!(state["ai.off"], SettingValue::Bool(true));
    assert_eq!(state["privacy.discordPresence"], SettingValue::Bool(false));
    assert_eq!(state.len(), getting_started_settings().len());
}

// parity: GettingStarted.ImportedValuesFillThePagesWithoutWriting
#[test]
fn getting_started_imported_values_fill_the_pages_without_writing() {
    let live = Settings::new(MemoryStorage::default());
    let imported = BTreeMap::from([
        ("program.language".into(), SettingValue::Text("pl".into())),
        (
            "appearance.theme".into(),
            SettingValue::Text("light".into()),
        ),
        (
            "audio.outputDevice".into(),
            SettingValue::Text("{0.0.0.00000000}.{C244E1FF}".into()),
        ),
        (
            "audio.outputDeviceName".into(),
            SettingValue::Text("Speakers".into()),
        ),
        ("autosave.maxFiles".into(), SettingValue::Int(10)),
        ("grid.font".into(), SettingValue::Text("Tahoma".into())),
    ]);
    let state = getting_started_state(&live, &sample_lists(), &imported);
    assert_eq!(state["program.language"], SettingValue::Int(1));
    assert_eq!(
        state["appearance.theme"],
        SettingValue::Text("light".into())
    );
    assert_eq!(state["audio.outputDevice"], SettingValue::Int(1));
    assert_eq!(state["autosave.maxFiles"], SettingValue::Int(10));
    assert!(!state.contains_key("grid.font"));
    assert!(!live.is_set("program.language"));
    assert!(!live.is_set("appearance.theme"));
    assert!(!live.is_set("grid.font"));
}

// parity: GettingStarted.WhatTheSettingsWindowDoesNotOfferIsLeftOut
#[test]
fn getting_started_what_the_settings_window_does_not_offer_is_left_out() {
    let live = Settings::new(MemoryStorage::default());
    let mut one = sample_lists();
    one.renderers = vec!["libass".into()];
    let imported = BTreeMap::from([(
        "video.subtitleProvider".into(),
        SettingValue::Text("xy-VSFilter".into()),
    )]);
    let state = getting_started_state(&live, &one, &imported);
    assert!(!state.contains_key("video.subtitleProvider"));
    assert_eq!(state.len(), getting_started_settings().len() - 1);
    assert_eq!(
        getting_started_state(&live, &sample_lists(), &imported)["video.subtitleProvider"],
        SettingValue::Int(1)
    );
}

// parity: GettingStarted.AChoiceThePagesCannotShowStaysTheImports
#[test]
fn getting_started_a_choice_the_pages_cannot_show_stays_the_imports() {
    let live = Settings::new(MemoryStorage::default());
    let imported = BTreeMap::from([
        (
            "editor.dictionaryLanguage".into(),
            SettingValue::Text("de_DE".into()),
        ),
        ("autosave.maxFiles".into(), SettingValue::Int(10)),
    ]);
    let mut state = getting_started_state(&live, &sample_lists(), &imported);
    assert_eq!(state["editor.dictionaryLanguage"], SettingValue::Int(-1));
    let pages = getting_started_page_settings(&state);
    assert!(!pages.contains("editor.dictionaryLanguage"));
    assert!(pages.contains("autosave.maxFiles"));
    assert!(pages.contains("appearance.theme"));
    assert!(pages.contains("audio.outputDevice"));
    assert!(pages.contains("audio.outputDeviceName"));
    state.insert("editor.dictionaryLanguage".into(), SettingValue::Int(2));
    assert!(getting_started_page_settings(&state).contains("editor.dictionaryLanguage"));
}

// parity: GettingStarted.EditingOffersGrammarCheck
#[test]
fn getting_started_editing_offers_grammar_check() {
    let all = getting_started_settings();
    let idx = all.iter().position(|&id| id == "grammar.language").unwrap();
    assert_eq!(all[idx - 1], "editor.dictionaryLanguage");
    let mut live = Settings::new(MemoryStorage::default());
    assert_eq!(
        getting_started_state(&live, &sample_lists(), &BTreeMap::new())["grammar.language"],
        SettingValue::Int(0)
    );
    let _ = live.set("grammar.language", SettingValue::Int(2));
    let state = getting_started_state(&live, &sample_lists(), &BTreeMap::new());
    assert_eq!(state["grammar.language"], SettingValue::Int(2));
    assert!(getting_started_page_settings(&state).contains("grammar.language"));
}

// parity: GettingStarted.EachSettingHasItsPage
#[test]
fn getting_started_each_setting_has_its_page() {
    for &id in getting_started_settings() {
        assert!(!getting_started_page_of(id).is_empty(), "{id}");
    }
    assert_eq!(getting_started_page_of("program.language"), "language");
    assert_eq!(getting_started_page_of("appearance.accents"), "look");
    assert_eq!(getting_started_page_of("audio.outputDevice"), "media");
    assert_eq!(getting_started_page_of("editor.spellchecker"), "editing");
    assert_eq!(getting_started_page_of("autosave.maxFiles"), "editing");
    assert_eq!(getting_started_page_of("privacy.usageData"), "updates");
    assert_eq!(
        getting_started_page_of("privacy.discordPresence"),
        "updates"
    );
    assert_eq!(getting_started_page_of("ai.off"), "ai");
    assert_eq!(getting_started_page_of("appearance.iconTheme"), "look");
}
