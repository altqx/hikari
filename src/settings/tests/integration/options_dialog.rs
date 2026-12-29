use hikari_settings::{
    MemoryStorage, OptionsLists, OptionsPage, OptionsState, OutputDeviceChoice, OutputDeviceKind,
    SettingScope, SettingValue, Settings, commit_options_dialog, find_setting, legacy_atoi,
    num_ctrl_value, open_options_dialog, options_page_of_id,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn sample_lists() -> OptionsLists {
    OptionsLists {
        language_tags: vec!["en".into(), "pl".into()],
        language_names: vec!["English".into(), "Polski".into()],
        dictionary_symbols: vec!["en_GB".into(), "en_US".into(), "pl_PL".into()],
        dictionary_names: vec!["English".into(), "English".into(), "Polski".into()],
        catalogs: vec!["Default".into(), "Karaoke".into()],
        styles: vec!["Default".into(), "Sign".into()],
        current_catalog: "Default".into(),
        find_language: Some(Box::new(|tag| {
            if tag.starts_with("en") {
                "English".into()
            } else if tag.starts_with("pl") {
                "Polski".into()
            } else {
                tag.to_owned()
            }
        })),
        ..OptionsLists::default()
    }
}

fn int_of(state: &OptionsState, id: &str) -> i64 {
    match state.get(id) {
        Some(SettingValue::Int(v)) => *v,
        other => panic!("expected Int for {id}, got {other:?}"),
    }
}

fn text_of<'a>(state: &'a OptionsState, id: &str) -> &'a str {
    match state.get(id) {
        Some(SettingValue::Text(v)) => v.as_str(),
        other => panic!("expected Text for {id}, got {other:?}"),
    }
}

fn bool_of(state: &OptionsState, id: &str) -> bool {
    match state.get(id) {
        Some(SettingValue::Bool(v)) => *v,
        other => panic!("expected Bool for {id}, got {other:?}"),
    }
}

#[test]
fn opens_with_the_controls_legacy_shows() {
    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    settings.set("video.ffms2Seeking", 9i64).unwrap();
    settings.set("autosave.maxFiles", 1i64).unwrap();
    settings.set("automation.loadingMethod", 7i64).unwrap();
    settings
        .set("audio.inactiveLinesDisplayMode", -2i64)
        .unwrap();
    settings.set("program.language", "ko").unwrap();
    settings.set("editor.dictionaryLanguage", "en_US").unwrap();
    settings.set("convert.fps", "29.97").unwrap();

    let open = open_options_dialog(&mut settings, &l);
    let s = &open.state;
    assert_eq!(settings.integer("video.ffms2Seeking"), 2);
    assert_eq!(int_of(s, "video.ffms2Seeking"), 2);
    assert_eq!(int_of(s, "autosave.maxFiles"), 2);
    assert_eq!(int_of(s, "program.tabTextMaxChars"), 40);
    assert_eq!(text_of(s, "video.zoomPercent"), "200");
    assert_eq!(int_of(s, "convert.resolutionWidth"), 1280);
    assert_eq!(int_of(s, "automation.loadingMethod"), -1);
    assert_eq!(int_of(s, "audio.inactiveLinesDisplayMode"), -2);
    assert_eq!(int_of(s, "program.language"), 0);
    assert_eq!(int_of(s, "editor.dictionaryLanguage"), 1);
    assert_eq!(text_of(s, "convert.fps"), "29.97");
    assert_eq!(text_of(s, "grid.font"), "Noto Sans");
    assert_eq!(int_of(s, "grid.fontSize"), 10);
    assert_eq!(int_of(s, "convert.styleCatalog"), 0);
    assert_eq!(int_of(s, "convert.style"), 0);
    assert!(!open.catalog_missing);
    assert!(!open.style_missing);
    assert!(bool_of(s, "grid.changeActiveOnSelection"));
    assert!(!s.contains_key("updater.nextCheck"));
    assert!(!s.contains_key("recent.subtitles"));
}

#[test]
fn choices_find_entries_without_case_as_the_locale_folds() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    l.catalogs = vec!["Default".into(), "\u{0106}wiczenia".into()];
    settings
        .set("convert.styleCatalog", "\u{0107}wiczenia")
        .unwrap();
    assert!(open_options_dialog(&mut settings, &l).catalog_missing);

    settings.set("convert.style", "sIGN").unwrap();
    assert_eq!(
        int_of(
            &open_options_dialog(&mut settings, &l).state,
            "convert.style"
        ),
        1
    );

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    l.same_ignoring_case = Some(Box::new(move |a, b| {
        calls_ref.fetch_add(1, Ordering::Relaxed);
        a.to_lowercase() == b.to_lowercase()
    }));
    let open = open_options_dialog(&mut settings, &l);
    assert!(!open.catalog_missing);
    assert_eq!(int_of(&open.state, "convert.styleCatalog"), 1);
    assert!(calls.load(Ordering::Relaxed) > 0);
}

#[test]
fn ok_writes_only_bound_controls_that_differ() {
    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    settings.set("automation.loadingMethod", 7i64).unwrap();
    settings
        .set("audio.inactiveLinesDisplayMode", -2i64)
        .unwrap();
    settings.set("editor.dictionaryLanguage", "en_US").unwrap();
    settings.set("program.language", "ko").unwrap();
    settings.set("updater.nextCheck", 100i64).unwrap();

    let mut state = open_options_dialog(&mut settings, &l).state;
    settings.set("updater.nextCheck", 200i64).unwrap();
    settings
        .set("recent.subtitles", vec!["a.ass".to_owned()])
        .unwrap();
    let written = commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.integer("updater.nextCheck"), 200);
    assert_eq!(settings.list("recent.subtitles"), vec!["a.ass"]);
    assert_eq!(settings.integer("automation.loadingMethod"), -1);
    assert_eq!(settings.integer("audio.inactiveLinesDisplayMode"), -2);
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_US");
    assert_eq!(settings.text("program.language"), "en");
    assert_eq!(settings.integer("program.tabTextMaxChars"), 40);
    assert_eq!(settings.integer("video.zoomPercent"), 200);
    assert!(!settings.is_set("autosave.maxFiles"));
    assert!(!settings.is_set("grid.loadSortedSubs"));
    assert!(!settings.is_set("grid.font"));
    assert_eq!(
        written,
        vec![
            "program.language",
            "program.tabTextMaxChars",
            "automation.loadingMethod",
            "video.zoomPercent",
        ]
    );

    state.insert("autosave.maxFiles".into(), SettingValue::Int(1));
    state.insert("video.zoomPercent".into(), SettingValue::Text("50".into()));
    state.insert("grid.fontSize".into(), SettingValue::Int(12));
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.integer("autosave.maxFiles"), 2);
    assert_eq!(settings.integer("video.zoomPercent"), 50);
    assert_eq!(settings.integer("grid.fontSize"), 12);
    assert!(!settings.is_set("grid.font"));

    state.insert(
        "video.zoomPercent".into(),
        SettingValue::Text(String::new()),
    );
    commit_options_dialog(&mut settings, &l, &state);
    assert!(!settings.is_set("video.zoomPercent"));
}

#[test]
fn two_dictionaries_of_one_language_keep_the_chosen_one() {
    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    settings.set("editor.dictionaryLanguage", "en_US").unwrap();
    let mut state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), 1);
    state.insert("notices.toasts".into(), SettingValue::Bool(false));
    assert!(
        !commit_options_dialog(&mut settings, &l, &state)
            .iter()
            .any(|id| id == "editor.dictionaryLanguage")
    );
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_US");

    settings.set("editor.dictionaryLanguage", "en_AU").unwrap();
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), -1);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_AU");
}

#[test]
fn the_output_device_is_chosen_by_id_with_its_name() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    let mut state = open_options_dialog(&mut settings, &l).state;
    assert!(!state.contains_key("audio.outputDevice"));
    assert!(
        !commit_options_dialog(&mut settings, &l, &state)
            .iter()
            .any(|id| id == "audio.outputDevice")
    );

    l.output_devices = vec![
        OutputDeviceChoice {
            kind: OutputDeviceKind::SystemDefault,
            id: String::new(),
            name: String::new(),
        },
        OutputDeviceChoice {
            kind: OutputDeviceKind::Device,
            id: "{0.0.0.00000000}.{F2906D39}".into(),
            name: "Headphones".into(),
        },
        OutputDeviceChoice {
            kind: OutputDeviceKind::Device,
            id: "{0.0.0.00000000}.{C244E1FF}".into(),
            name: "Speakers (Razer BlackShark V2 X USB)".into(),
        },
    ];
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "audio.outputDevice"), 0);
    assert!(commit_options_dialog(&mut settings, &l, &state).is_empty());
    assert!(!settings.is_set("audio.outputDevice"));

    state.insert("audio.outputDevice".into(), SettingValue::Int(2));
    assert_eq!(
        commit_options_dialog(&mut settings, &l, &state),
        vec!["audio.outputDevice", "audio.outputDeviceName"]
    );
    assert_eq!(
        settings.text("audio.outputDevice"),
        "{0.0.0.00000000}.{C244E1FF}"
    );
    assert_eq!(
        settings.text("audio.outputDeviceName"),
        "Speakers (Razer BlackShark V2 X USB)"
    );
    assert_eq!(
        int_of(
            &open_options_dialog(&mut settings, &l).state,
            "audio.outputDevice"
        ),
        2
    );

    l.output_devices.remove(2);
    l.output_devices.push(OutputDeviceChoice {
        kind: OutputDeviceKind::Missing,
        id: "{0.0.0.00000000}.{C244E1FF}".into(),
        name: "Speakers (Razer BlackShark V2 X USB)".into(),
    });
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "audio.outputDevice"), 2);
    assert!(commit_options_dialog(&mut settings, &l, &state).is_empty());
    assert_eq!(
        settings.text("audio.outputDevice"),
        "{0.0.0.00000000}.{C244E1FF}"
    );

    l.output_devices.pop();
    assert_eq!(
        int_of(
            &open_options_dialog(&mut settings, &l).state,
            "audio.outputDevice"
        ),
        0
    );
    state.insert("audio.outputDevice".into(), SettingValue::Int(0));
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("audio.outputDevice"), "");
    assert_eq!(settings.text("audio.outputDeviceName"), "");

    let definition = find_setting("audio.outputDevice").expect("definition");
    assert_eq!(definition.scope, SettingScope::Profile);
    assert!(find_setting("audio.outputDeviceName").is_some());
}

#[test]
fn the_subtitle_renderer_is_kept_by_name_and_written_only_when_changed() {
    let id = "video.subtitleProvider";
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    l.renderers = vec!["libass".into(), "vsfiltermod_textsub".into()];

    let mut state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, id), 0);
    let written = commit_options_dialog(&mut settings, &l, &state);
    assert!(!written.iter().any(|w| w == id));

    state.insert(id.into(), SettingValue::Int(1));
    assert_eq!(commit_options_dialog(&mut settings, &l, &state), vec![id]);
    assert_eq!(settings.text(id), "vsfiltermod_textsub");

    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, id), 1);
    state.insert(id.into(), SettingValue::Int(0));
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text(id), "libass");

    settings.set(id, "not_installed").unwrap();
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, id), 0);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text(id), "not_installed");
}

#[test]
fn numbers_read_as_legacy_reads_them() {
    assert_eq!(legacy_atoi("12abc"), 12);
    assert_eq!(legacy_atoi("  -7"), -7);
    assert_eq!(legacy_atoi("en_US"), 0);
    assert_eq!(legacy_atoi(""), 0);
    assert_eq!(num_ctrl_value("12.7", 0, 100), 12);
    assert_eq!(num_ctrl_value("12,7", 0, 100), 12);
    assert_eq!(num_ctrl_value("wide", 1, 3000), 1);
    assert_eq!(num_ctrl_value("", 2, 10), 2);
    assert_eq!(num_ctrl_value("5000000", 2, 1_000_000), 1_000_000);
}

#[test]
fn page_ids_name_their_options_page() {
    assert_eq!(
        options_page_of_id("lineEditor"),
        Some(OptionsPage::LineEditor)
    );
    assert_eq!(options_page_of_id("hotkeys"), None);
}
