use hikari_settings::{
    DefaultValue, MemoryStorage, OptionsControl, OptionsLists, OptionsPage, OptionsState,
    OutputDeviceChoice, OutputDeviceKind, SettingScope, SettingValue, Settings,
    choose_options_dialog_catalog, commit_options_dialog, find_options_binding, find_setting,
    legacy_atoi, num_ctrl_value, open_options_dialog, options_bindings, options_catalog_to_load,
    options_page_id, options_page_of_id, refresh_options_dialog_after_reset,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const LEGACY_BINDINGS: &[(&str, OptionsControl, OptionsPage)] = &[
    (
        "ASS_PROPERTIES_TITLE",
        OptionsControl::Text,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_TITLE_ON",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_SCRIPT",
        OptionsControl::Text,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_SCRIPT_ON",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_TRANSLATION",
        OptionsControl::Text,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_TRANSLATION_ON",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_EDITING",
        OptionsControl::Text,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_EDITING_ON",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_TIMING",
        OptionsControl::Text,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_TIMING_ON",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_UPDATE",
        OptionsControl::Text,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_UPDATE_ON",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "ASS_PROPERTIES_ASK_FOR_CHANGE",
        OptionsControl::Check,
        OptionsPage::SubtitleProperties,
    ),
    (
        "PROGRAM_LANGUAGE",
        OptionsControl::Language,
        OptionsPage::General,
    ),
    (
        "DICTIONARY_LANGUAGE",
        OptionsControl::Dictionary,
        OptionsPage::Spelling,
    ),
    (
        "GRID_LOAD_SORTED_SUBS",
        OptionsControl::Check,
        OptionsPage::General,
    ),
    (
        "SPELLCHECKER_ON",
        OptionsControl::Check,
        OptionsPage::Spelling,
    ),
    (
        "AUTO_SELECT_LINES_FROM_LAST_TAB",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "EDITBOX_SUGGESTIONS_ON_DOUBLE_CLICK",
        OptionsControl::Check,
        OptionsPage::Spelling,
    ),
    (
        "OPEN_SUBS_IN_NEW_TAB",
        OptionsControl::Check,
        OptionsPage::General,
    ),
    (
        "EDITBOX_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT",
        OptionsControl::Check,
        OptionsPage::LineEditor,
    ),
    (
        "DISABLE_LIVE_VIDEO_EDITING",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "GRID_CHANGE_ACTIVE_ON_SELECTION",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "TL_MODE_SHOW_ORIGINAL",
        OptionsControl::Check,
        OptionsPage::LineEditor,
    ),
    (
        "TL_MODE_HIDE_ORIGINAL_ON_VIDEO",
        OptionsControl::Check,
        OptionsPage::LineEditor,
    ),
    (
        "GRID_DUPLICATION_DONT_CHANGE_SELECTION",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "GRID_DONT_CENTER_ACTIVE_LINE",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "TEXT_FIELD_ALLOW_NUMPAD_HOTKEYS",
        OptionsControl::Check,
        OptionsPage::LineEditor,
    ),
    (
        "VIDEO_VISUAL_WARNINGS_OFF",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "DONT_ASK_FOR_BAD_RESOLUTION",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "AUTOMATION_OLD_SCRIPTS_COMPATIBILITY",
        OptionsControl::Check,
        OptionsPage::Automation,
    ),
    (
        "GRID_SAVE_AFTER_CHARACTER_COUNT",
        OptionsControl::Number,
        OptionsPage::General,
    ),
    (
        "AUTOSAVE_MAX_FILES",
        OptionsControl::Number,
        OptionsPage::General,
    ),
    (
        "AUTOMATION_TRACE_LEVEL",
        OptionsControl::Number,
        OptionsPage::Automation,
    ),
    (
        "TAB_TEXT_MAX_CHARS",
        OptionsControl::Number,
        OptionsPage::General,
    ),
    (
        "GRID_INSERT_START_OFFSET",
        OptionsControl::Number,
        OptionsPage::Grid,
    ),
    (
        "GRID_INSERT_END_OFFSET",
        OptionsControl::Number,
        OptionsPage::Grid,
    ),
    (
        "GRID_TAGS_SWAP_CHARACTER",
        OptionsControl::Text,
        OptionsPage::Grid,
    ),
    ("GRID_FONT", OptionsControl::Font, OptionsPage::Grid),
    (
        "PROGRAM_FONT",
        OptionsControl::Font,
        OptionsPage::Appearance,
    ),
    (
        "CALC_SPACES_AND_PUNCTATION_FOR_WRAPS",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "CALC_SPACES_AND_PUNCTATION_FOR_CPS",
        OptionsControl::Check,
        OptionsPage::Grid,
    ),
    (
        "AUTOMATION_LOADING_METHOD",
        OptionsControl::IndexChoice,
        OptionsPage::Automation,
    ),
    (
        "EXTERNAL_FONTS_DIRECTORY",
        OptionsControl::Text,
        OptionsPage::General,
    ),
    (
        "CONVERT_STYLE_CATALOG",
        OptionsControl::Catalog,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_STYLE",
        OptionsControl::Style,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_FPS",
        OptionsControl::ComboText,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_FPS_FROM_VIDEO",
        OptionsControl::Check,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_NEW_END_TIMES",
        OptionsControl::Check,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_SHOW_SETTINGS",
        OptionsControl::Check,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_TIME_PER_CHARACTER",
        OptionsControl::Number,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_RESOLUTION_WIDTH",
        OptionsControl::Number,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_RESOLUTION_HEIGHT",
        OptionsControl::Number,
        OptionsPage::Conversion,
    ),
    (
        "CONVERT_ASS_TAGS_TO_INSERT_IN_LINE",
        OptionsControl::Text,
        OptionsPage::Conversion,
    ),
    (
        "VIDEO_FULL_SCREEN_ON_START",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "VIDEO_PAUSE_ON_CLICK",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "OPEN_VIDEO_AT_ACTIVE_LINE",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "VIDEO_GPU_CONVERSION",
        OptionsControl::Check,
        OptionsPage::Video,
    ),
    (
        "ACCEPTED_AUDIO_STREAM",
        OptionsControl::Text,
        OptionsPage::Video,
    ),
    (
        "FFMS2_VIDEO_SEEKING",
        OptionsControl::IndexChoice,
        OptionsPage::Video,
    ),
    (
        "VIDEO_ZOOM_PERCENT",
        OptionsControl::ZoomText,
        OptionsPage::Video,
    ),
    (
        "VSFILTER_INSTANCE",
        OptionsControl::Renderer,
        OptionsPage::Video,
    ),
    (
        "AUDIO_DRAW_TIME_CURSOR",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_DRAW_SECONDARY_LINES",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_DRAW_SELECTION_BACKGROUND",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_DRAW_VIDEO_POSITION",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_DRAW_KEYFRAMES",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_LOCK_SCROLL_ON_CURSOR",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_AUTO_FOCUS",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_SNAP_TO_KEYFRAMES",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_SNAP_TO_OTHER_LINES",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_DONT_PLAY_WHEN_LINE_CHANGES",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_MERGE_EVERY_N_WITH_SYLLABLE",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_KARAOKE_MOVE_ON_CLICK",
        OptionsControl::Check,
        OptionsPage::Audio,
    ),
    ("AUDIO_RAM_CACHE", OptionsControl::Check, OptionsPage::Audio),
    ("AUDIO_DELAY", OptionsControl::Number, OptionsPage::Audio),
    (
        "AUDIO_MARK_PLAY_TIME",
        OptionsControl::Number,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_LINE_BOUNDARIES_THICKNESS",
        OptionsControl::Number,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_INACTIVE_LINES_DISPLAY_MODE",
        OptionsControl::IndexChoice,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_CACHE_FILES_LIMIT",
        OptionsControl::Number,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_LEAD_IN_VALUE",
        OptionsControl::Number,
        OptionsPage::Audio,
    ),
    (
        "AUDIO_LEAD_OUT_VALUE",
        OptionsControl::Number,
        OptionsPage::Audio,
    ),
];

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

// parity: OptionsDialog.BindsTheLegacyControlsInOrder
#[test]
fn binds_the_legacy_controls_in_order() {
    let all = options_bindings();
    let legacy_len = LEGACY_BINDINGS.len();
    assert!(all.len() > legacy_len + 33);

    assert_eq!(
        all[legacy_len].setting,
        "automation.scriptResolutionFromVideo"
    );
    assert_eq!(all[legacy_len].control, OptionsControl::Check);
    assert_eq!(all[legacy_len].page, OptionsPage::Video);
    assert_eq!(all[legacy_len + 1].setting, "grid.autoHideColumns");
    assert_eq!(all[legacy_len + 2].setting, "audio.outputDevice");
    assert_eq!(all[legacy_len + 2].control, OptionsControl::OutputDevice);
    assert_eq!(all[legacy_len + 2].page, OptionsPage::Audio);
    assert_eq!(all[legacy_len + 3].setting, "editor.timesToFramesSwitch");
    assert_eq!(all[legacy_len + 4].setting, "editor.hideTags");
    assert_eq!(all[legacy_len + 5].setting, "subtitles.layoutInFile");

    for (offset, id) in ["video.vectorClipSmoothing", "video.drawingSmoothing"]
        .into_iter()
        .enumerate()
    {
        let smoothing = all[legacy_len + 107 + offset];
        assert_eq!(smoothing.setting, id);
        assert_eq!(smoothing.control, OptionsControl::Number);
        assert_eq!(smoothing.page, OptionsPage::Video);
        assert_eq!(smoothing.min, 0);
        assert_eq!(smoothing.max, 100);
    }

    let keep_layout = all[legacy_len + 109];
    assert_eq!(keep_layout.setting, "grid.splitKaraokeKeepLayout");
    assert_eq!(keep_layout.control, OptionsControl::Check);
    assert_eq!(keep_layout.page, OptionsPage::Grid);
    assert_eq!(
        find_setting("grid.splitKaraokeKeepLayout").unwrap().default,
        DefaultValue::Bool(false)
    );

    let as_it_was = all[legacy_len + 110];
    assert_eq!(as_it_was.setting, "editor.showAsItWas");
    assert_eq!(as_it_was.control, OptionsControl::Check);
    assert_eq!(as_it_was.page, OptionsPage::LineEditor);
    assert_eq!(
        find_setting("editor.showAsItWas").unwrap().default,
        DefaultValue::Bool(false)
    );

    #[cfg(windows)]
    {
        assert_eq!(all.len(), legacy_len + 113);
        let host_api = all[legacy_len + 111];
        assert_eq!(host_api.setting, "audio.outputHostApi");
        assert_eq!(host_api.control, OptionsControl::IndexChoice);
        assert_eq!(host_api.page, OptionsPage::Audio);
        assert_eq!(host_api.entries, 2);
        let player = all.last().unwrap();
        assert_eq!(player.setting, "video.playbackPlayer");
        assert_eq!(player.control, OptionsControl::IndexChoice);
        assert_eq!(player.page, OptionsPage::Video);
        assert_eq!(player.entries, 2);
    }
    #[cfg(not(windows))]
    {
        assert_eq!(all.len(), legacy_len + 111);
        assert!(find_options_binding("audio.outputHostApi").is_none());
        assert!(find_options_binding("video.playbackPlayer").is_none());
    }

    for (i, (legacy_key, control, page)) in LEGACY_BINDINGS.iter().enumerate() {
        let binding = all[i];
        let setting = find_setting(binding.setting).expect(binding.setting);
        assert_eq!(setting.legacy_key, *legacy_key, "index {i}");
        assert_eq!(binding.control, *control, "{legacy_key}");
        assert_eq!(binding.page, *page, "{legacy_key}");
    }

    assert_eq!(find_options_binding("autosave.maxFiles").unwrap().min, 2);
    assert_eq!(
        find_options_binding("autosave.maxFiles").unwrap().max,
        1_000_000
    );
    assert_eq!(
        find_options_binding("autosave.intervalSeconds")
            .unwrap()
            .min,
        5
    );
    assert_eq!(
        find_options_binding("autosave.intervalSeconds")
            .unwrap()
            .max,
        3600
    );
    assert_eq!(
        find_options_binding("autosave.intervalSeconds")
            .unwrap()
            .page,
        OptionsPage::General
    );
    assert_eq!(find_options_binding("autosave.savedCopies").unwrap().min, 0);
    assert_eq!(
        find_options_binding("autosave.savedCopies").unwrap().max,
        100
    );
    assert_eq!(
        find_options_binding("autosave.savedCopies").unwrap().page,
        OptionsPage::General
    );
    assert_eq!(
        find_options_binding("audio.delay").unwrap().min,
        -50_000_000
    );
    assert_eq!(
        find_options_binding("program.tabTextMaxChars").unwrap().min,
        20
    );
    assert_eq!(
        find_options_binding("automation.loadingMethod")
            .unwrap()
            .entries,
        4
    );
    assert_eq!(
        find_options_binding("audio.inactiveLinesDisplayMode")
            .unwrap()
            .entries,
        3
    );
    assert_eq!(
        find_options_binding("grid.font").unwrap().size_setting,
        "grid.fontSize"
    );
    assert_eq!(
        find_options_binding("program.font").unwrap().size_setting,
        "program.fontSize"
    );
}

// parity: OptionsDialog.OpensWithTheControlsLegacyShows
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
    assert_eq!(text_of(s, "grid.font"), "Tahoma");
    assert_eq!(int_of(s, "grid.fontSize"), 10);
    assert_eq!(int_of(s, "convert.styleCatalog"), 0);
    assert_eq!(int_of(s, "convert.style"), 0);
    assert!(!open.catalog_missing);
    assert!(!open.style_missing);
    assert!(bool_of(s, "grid.changeActiveOnSelection"));
    assert!(!s.contains_key("updater.nextCheck"));
    assert!(!s.contains_key("recent.subtitles"));
}

// parity: OptionsDialog.MissingCatalogOrStyleFallsBackAndWarns
#[test]
fn missing_catalog_or_style_falls_back_and_warns() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    settings.set("convert.styleCatalog", "karaoke").unwrap();
    assert_eq!(
        options_catalog_to_load(&settings, &l).as_deref(),
        Some("Karaoke")
    );
    settings.set("convert.styleCatalog", "Gone").unwrap();
    settings.set("convert.style", "Gone").unwrap();
    l.current_catalog = "Karaoke".into();
    assert_eq!(options_catalog_to_load(&settings, &l), None);

    let open = open_options_dialog(&mut settings, &l);
    assert!(open.catalog_missing);
    assert!(open.style_missing);
    assert_eq!(int_of(&open.state, "convert.styleCatalog"), 1);
    assert_eq!(int_of(&open.state, "convert.style"), 0);
    commit_options_dialog(&mut settings, &l, &open.state);
    assert_eq!(settings.text("convert.styleCatalog"), "Karaoke");
    assert_eq!(settings.text("convert.style"), "Default");
}

// parity: OptionsDialog.ChoicesFindEntriesWithoutCaseAsTheLocaleFolds
#[test]
fn choices_find_entries_without_case_as_the_locale_folds() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    l.catalogs = vec!["Default".into(), "\u{0106}wiczenia".into()];
    settings
        .set("convert.styleCatalog", "\u{0107}wiczenia")
        .unwrap();
    assert_eq!(options_catalog_to_load(&settings, &l), None);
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
    assert_eq!(
        options_catalog_to_load(&settings, &l).as_deref(),
        Some("\u{0106}wiczenia")
    );
    let open = open_options_dialog(&mut settings, &l);
    assert!(!open.catalog_missing);
    assert_eq!(int_of(&open.state, "convert.styleCatalog"), 1);
    assert!(calls.load(Ordering::Relaxed) > 0);
}

// parity: OptionsDialog.OkWritesOnlyBoundControlsThatDiffer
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

// parity: OptionsDialog.OneControlWritesOnlyItsOwnSetting
#[test]
fn one_control_writes_only_its_own_setting() {
    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    assert_eq!(
        commit_options_dialog(
            &mut settings,
            &l,
            &BTreeMap::from([("program.fontSize".into(), SettingValue::Int(14))])
        ),
        vec!["program.fontSize"]
    );
    assert_eq!(settings.integer("program.fontSize"), 14);
    assert!(!settings.is_set("program.font"));

    assert_eq!(
        commit_options_dialog(
            &mut settings,
            &l,
            &BTreeMap::from([(
                "program.font".into(),
                SettingValue::Text("Noto Sans".into())
            )])
        ),
        vec!["program.font"]
    );
    assert_eq!(settings.integer("program.fontSize"), 14);

    assert_eq!(
        commit_options_dialog(
            &mut settings,
            &l,
            &BTreeMap::from([(
                "grid.changeActiveOnSelection".into(),
                SettingValue::Bool(false)
            )])
        ),
        vec!["grid.changeActiveOnSelection"]
    );
    for untouched in [
        "program.language",
        "program.tabTextMaxChars",
        "video.zoomPercent",
    ] {
        assert!(!settings.is_set(untouched), "{untouched}");
    }
}

// parity: OptionsDialog.ExternalFontsFolderGetsItsSeparator
#[test]
fn external_fonts_folder_gets_its_separator() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    let mut state = open_options_dialog(&mut settings, &l).state;
    state.insert(
        "fonts.externalDirectory".into(),
        SettingValue::Text("C:\\fonts".into()),
    );
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("fonts.externalDirectory"), "C:/fonts/");

    l.path_separator = '\\';
    l.slashes_for_backslashes = false;
    state.insert(
        "fonts.externalDirectory".into(),
        SettingValue::Text("C:\\other".into()),
    );
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("fonts.externalDirectory"), "C:\\other\\");

    state = open_options_dialog(&mut settings, &l).state;
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("fonts.externalDirectory"), "C:\\other\\");
}

// parity: OptionsDialog.SetDefaultRefreshesTheControlsAsLegacyDoes
#[test]
fn set_default_refreshes_the_controls_as_legacy_does() {
    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    settings.set("program.language", "pl").unwrap();
    settings.set("video.zoomPercent", 300i64).unwrap();
    settings.set("program.tabTextMaxChars", 60i64).unwrap();
    settings.set("grid.loadSortedSubs", true).unwrap();

    let mut state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "program.language"), 1);
    settings.reset_all();
    state = refresh_options_dialog_after_reset(&settings, &l, state, None);

    assert!(!bool_of(&state, "grid.loadSortedSubs"));
    assert_eq!(text_of(&state, "convert.fps"), "23.976");
    assert_eq!(text_of(&state, "grid.font"), "Tahoma");
    assert_eq!(int_of(&state, "automation.loadingMethod"), -1);
    assert_eq!(int_of(&state, "video.ffms2Seeking"), -1);
    assert_eq!(int_of(&state, "audio.inactiveLinesDisplayMode"), -1);
    assert_eq!(int_of(&state, "program.language"), 0);
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), 1);
    assert_eq!(int_of(&state, "convert.styleCatalog"), 0);
    assert_eq!(int_of(&state, "convert.style"), 0);
    assert_eq!(int_of(&state, "program.tabTextMaxChars"), 20);
    assert_eq!(int_of(&state, "autosave.maxFiles"), 3);
    assert_eq!(text_of(&state, "video.zoomPercent"), "");

    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.integer("automation.loadingMethod"), -1);
    assert_eq!(settings.integer("video.ffms2Seeking"), -1);
    assert_eq!(settings.integer("audio.inactiveLinesDisplayMode"), -1);
    assert_eq!(settings.text("program.language"), "en");
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_US");
    assert_eq!(settings.integer("program.tabTextMaxChars"), 20);
    assert!(!settings.is_set("video.zoomPercent"));
    assert!(!settings.is_set("autosave.maxFiles"));
    assert!(!settings.is_set("convert.styleCatalog"));
    assert_eq!(
        int_of(
            &open_options_dialog(&mut settings, &l).state,
            "video.ffms2Seeking"
        ),
        2
    );
}

// parity: OptionsDialog.TheFollowListsShowAndKeepTheirChoices
#[test]
fn the_follow_lists_show_and_keep_their_choices() {
    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    settings.set("video.moveToActiveLine", 3i64).unwrap();
    settings.set("video.playAfterSelection", 2i64).unwrap();
    let mut state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "video.moveToActiveLine"), 3);
    assert_eq!(int_of(&state, "video.playAfterSelection"), 2);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.integer("video.moveToActiveLine"), 3);
    assert_eq!(settings.integer("video.playAfterSelection"), 2);

    state.insert("video.playAfterSelection".into(), SettingValue::Int(1));
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.integer("video.playAfterSelection"), 1);

    settings.reset_all();
    state = refresh_options_dialog_after_reset(&settings, &l, state, None);
    assert_eq!(int_of(&state, "video.moveToActiveLine"), 0);
    assert_eq!(int_of(&state, "video.playAfterSelection"), 0);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.integer("video.moveToActiveLine"), 0);
    assert_eq!(settings.integer("video.playAfterSelection"), 0);
}

// parity: OptionsDialog.SetDefaultKeepsAChoiceWhoseIndexIsPastItsList
#[test]
fn set_default_keeps_a_choice_whose_index_is_past_its_list() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    l.dictionary_symbols.clear();
    l.dictionary_names =
        vec!["Put .dic and .aff files in the \u{201c}Dictionary\u{201d} folder".into()];
    let mut state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), -1);

    state.insert("program.language".into(), SettingValue::Int(1));
    settings.reset_all();
    settings.set("program.language", "12").unwrap();
    state = refresh_options_dialog_after_reset(&settings, &l, state, None);
    assert_eq!(int_of(&state, "program.language"), 1);
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), -1);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("program.language"), "pl");
    assert!(!settings.is_set("editor.dictionaryLanguage"));
}

// parity: OptionsDialog.TwoDictionariesOfOneLanguageKeepTheChosenOne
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

    settings.set("editor.dictionaryLanguage", "en_GB").unwrap();
    settings.reset_all();
    state = refresh_options_dialog_after_reset(&settings, &l, state, None);
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), 1);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_US");

    settings.set("editor.dictionaryLanguage", "en_AU").unwrap();
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "editor.dictionaryLanguage"), -1);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("editor.dictionaryLanguage"), "en_AU");
}

// parity: OptionsDialog.TheSubtitleDisplayFilterChoosesARendererByName
#[test]
fn the_subtitle_display_filter_chooses_a_renderer_by_name() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    l.renderers = vec!["libass".into()];
    let mut state = open_options_dialog(&mut settings, &l).state;
    assert!(!state.contains_key("video.subtitleProvider"));
    assert!(
        !commit_options_dialog(&mut settings, &l, &state)
            .iter()
            .any(|id| id == "video.subtitleProvider")
    );
    assert!(!settings.is_set("video.subtitleProvider"));
    settings.reset_all();
    assert!(
        !refresh_options_dialog_after_reset(&settings, &l, state.clone(), None)
            .contains_key("video.subtitleProvider")
    );
    settings
        .set("video.subtitleProvider", "xy-vsfilter_textsub")
        .unwrap();
    state = open_options_dialog(&mut settings, &l).state;
    assert!(!state.contains_key("video.subtitleProvider"));
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(
        settings.text("video.subtitleProvider"),
        "xy-vsfilter_textsub"
    );
    settings.reset_all();

    l.renderers = vec!["libass".into(), "vsfiltermod_textsub".into()];
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "video.subtitleProvider"), 0);
    assert!(
        commit_options_dialog(&mut settings, &l, &state)
            .iter()
            .any(|id| id == "video.subtitleProvider")
    );
    assert_eq!(settings.text("video.subtitleProvider"), "libass");

    settings
        .set("video.subtitleProvider", "vsfiltermod_textsub")
        .unwrap();
    assert_eq!(
        int_of(
            &open_options_dialog(&mut settings, &l).state,
            "video.subtitleProvider"
        ),
        1
    );
    settings.set("video.subtitleProvider", "LIBASS").unwrap();
    state = open_options_dialog(&mut settings, &l).state;
    assert_eq!(int_of(&state, "video.subtitleProvider"), 0);
    state.insert("video.subtitleProvider".into(), SettingValue::Int(1));
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(
        settings.text("video.subtitleProvider"),
        "vsfiltermod_textsub"
    );

    settings.reset_all();
    state = refresh_options_dialog_after_reset(&settings, &l, state, None);
    assert_eq!(int_of(&state, "video.subtitleProvider"), 0);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("video.subtitleProvider"), "libass");

    l.renderers = vec!["other_textsub".into(), "libass".into()];
    settings.reset_all();
    let opened = open_options_dialog(&mut settings, &l).state;
    state = refresh_options_dialog_after_reset(&settings, &l, opened, None);
    assert_eq!(int_of(&state, "video.subtitleProvider"), 1);

    l.renderers = vec!["libass".into(), "vsfiltermod_textsub".into()];
    for stale in ["removed_textsub", "xy-vsfilter_textsub"] {
        settings.set("video.subtitleProvider", stale).unwrap();
        state = open_options_dialog(&mut settings, &l).state;
        assert_eq!(int_of(&state, "video.subtitleProvider"), 0, "{stale}");
        commit_options_dialog(&mut settings, &l, &state);
        assert_eq!(settings.text("video.subtitleProvider"), "libass", "{stale}");
    }
}

// parity: OptionsDialog.TheOutputDeviceIsChosenByIdWithItsName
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
    assert!(
        !refresh_options_dialog_after_reset(&settings, &l, state, None)
            .contains_key("audio.outputDevice")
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

    settings
        .set("audio.outputDevice", "{0.0.0.00000000}.{F2906D39}")
        .unwrap();
    state.insert("audio.outputDevice".into(), SettingValue::Int(1));
    settings.reset_all();
    assert_eq!(
        int_of(
            &refresh_options_dialog_after_reset(&settings, &l, state, None),
            "audio.outputDevice"
        ),
        0
    );
    let definition = find_setting("audio.outputDevice").expect("definition");
    assert_eq!(definition.scope, SettingScope::Profile);
    assert!(find_setting("audio.outputDeviceName").is_some());
}

// parity: OptionsDialog.ChangingTheCatalogListsItsStyles
#[test]
fn changing_the_catalog_lists_its_styles() {
    let mut settings = Settings::new(MemoryStorage::default());
    let mut l = sample_lists();
    let mut state = open_options_dialog(&mut settings, &l).state;
    state.insert("convert.style".into(), SettingValue::Int(1));
    l.styles = vec!["Karaoke".into()];
    choose_options_dialog_catalog(&l, &mut state, 1);
    assert_eq!(int_of(&state, "convert.styleCatalog"), 1);
    assert_eq!(int_of(&state, "convert.style"), 0);

    state.insert("convert.style".into(), SettingValue::Int(1));
    l.styles.clear();
    choose_options_dialog_catalog(&l, &mut state, 0);
    assert_eq!(int_of(&state, "convert.style"), 1);
    commit_options_dialog(&mut settings, &l, &state);
    assert_eq!(settings.text("convert.style"), "");
    assert_eq!(settings.text("convert.styleCatalog"), "Default");
}

// parity: OptionsDialog.NumbersReadAsLegacyReadsThem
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

// parity: OptionsDialog.PagesHaveIdsAndAPageResetsAlone
#[test]
fn pages_have_ids_and_a_page_resets_alone() {
    for page in [
        OptionsPage::General,
        OptionsPage::Appearance,
        OptionsPage::LineEditor,
        OptionsPage::Spelling,
        OptionsPage::Grid,
        OptionsPage::Video,
        OptionsPage::Audio,
        OptionsPage::Conversion,
        OptionsPage::SubtitleProperties,
        OptionsPage::Automation,
        OptionsPage::Updates,
        OptionsPage::Ai,
        OptionsPage::Editing,
    ] {
        assert_eq!(options_page_of_id(options_page_id(page)), Some(page));
    }
    assert_eq!(options_page_id(OptionsPage::LineEditor), "lineEditor");
    assert_eq!(options_page_id(OptionsPage::Editing), "editing");
    assert_eq!(options_page_id(OptionsPage::Updates), "updates");
    assert_eq!(options_page_id(OptionsPage::Spelling), "spelling");
    assert_eq!(options_page_id(OptionsPage::Ai), "ai");
    assert_eq!(options_page_of_id("hotkeys"), None);
    assert_eq!(options_page_of_id(""), None);

    let mut settings = Settings::new(MemoryStorage::default());
    let l = sample_lists();
    settings.set("grid.loadSortedSubs", true).unwrap();
    settings.set("grid.dontCenterActiveLine", true).unwrap();
    let mut state = open_options_dialog(&mut settings, &l).state;
    let defaults = Settings::new(MemoryStorage::default());
    state = refresh_options_dialog_after_reset(&defaults, &l, state, Some(OptionsPage::General));
    assert!(!bool_of(&state, "grid.loadSortedSubs"));
    assert!(bool_of(&state, "grid.dontCenterActiveLine"));
    assert!(settings.boolean("grid.loadSortedSubs"));
}
