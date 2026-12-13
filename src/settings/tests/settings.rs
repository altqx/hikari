use hikari_settings::{
    Defaults, LayeredStorage, MemoryStorage, SETTING_DEFINITIONS, SetError, SettingDefinition,
    SettingDisposition, SettingScope, SettingType, SettingValue, Settings, SettingsStorage,
    UNREAD_SETTINGS, find_legacy_setting, find_setting, migrations, parse_colour, project_may_set,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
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

// parity: Settings.TheOldPreviewTextDefaultReadsAsTheNewOne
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

// parity: Settings.StableOnlyDefaultsOnForAStableBuildAndOffForAPrerelease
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

// parity: Settings.AnExplicitStableOnlyChoiceOutlivesTheBuild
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

// parity: SettingsRegistry.UnreadSettingsAreMappedLegacySettingsTheStoreStillKeeps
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

// parity: SettingsRegistry.EverySettingRoundTripsAndResets, SettingsStoreTests::withoutAFileValuesStayInMemory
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

// parity: SettingsRegistry.ValuesAreConvertedToTheSettingsType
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

// parity: ProjectSettings.AProjectOverridesTheUserPerKey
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

// parity: ProjectSettings.AProjectNeverSetsWhatIsOffTheAllowlist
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

// parity: ProjectSettings.AWideningValueWaitsForTrust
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

// parity: ProjectSettings.WritesGoToTheUsersTier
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

// parity: SettingsRegistry.NoColourSettingOutsideThemeColours
#[test]
fn no_colour_setting_outside_theme_colours() {
    let mut colour_settings = BTreeSet::new();
    for s in SETTING_DEFINITIONS {
        let lower = s.id.to_ascii_lowercase();
        let colour_default = match s.default.to_value() {
            SettingValue::Text(ref text) if !text.is_empty() => parse_colour(text).is_some(),
            _ => false,
        };
        let is_text = matches!(
            s.setting_type,
            SettingType::String | SettingType::StringList
        );
        let colour_name = is_text && (lower.contains("colour") || lower.contains("color"));
        if colour_default || colour_name {
            colour_settings.insert(s.id);
        }
    }
    assert_eq!(
        colour_settings,
        BTreeSet::from(["appearance.colours", "colourPicker.recentColours"])
    );
    let colours = setting("appearance.colours");
    assert!(colours.legacy_key.is_empty());
    assert_eq!(colours.scope, SettingScope::Profile);

    let mut settings = Settings::new(MemoryStorage::default());
    assert_eq!(migrations::RETIRED_SETTINGS.len(), 16);
    assert!(find_legacy_setting("EDITOR_ON").is_none());
    for &id in migrations::RETIRED_SETTINGS {
        assert!(find_setting(id).is_none(), "{id}");
        assert_eq!(settings.set(id, "#123456"), Err(SetError::NotFound), "{id}");
    }
}

// parity: SettingsRegistry.AppearanceSettingsAndDefaults
#[test]
fn appearance_settings_and_defaults() {
    let settings = Settings::new(MemoryStorage::default());
    assert_eq!(settings.text("appearance.theme"), "dark");
    assert!(settings.boolean("appearance.followSystem"));
    assert_eq!(settings.text("appearance.lightTheme"), "light");
    assert_eq!(settings.text("appearance.darkTheme"), "dark");
    assert_eq!(
        settings.text("appearance.highContrastLightTheme"),
        "highContrastWhite"
    );
    assert_eq!(
        settings.text("appearance.highContrastDarkTheme"),
        "highContrastBlack"
    );
    assert!(settings.list("appearance.accents").is_empty());
    assert!(settings.list("appearance.colours").is_empty());
    for folded in migrations::FOLDED_SETTINGS {
        assert!(find_setting(folded.from).is_none(), "{}", folded.from);
        assert!(find_setting(folded.to).is_some(), "{}", folded.to);
    }
    assert_eq!(settings.text("appearance.titleBar"), "auto");
    assert_eq!(settings.text("appearance.aiSideBar"), "start");
    assert_eq!(settings.text("appearance.iconTheme"), "hikarisub");

    let mut count = 0usize;
    for s in SETTING_DEFINITIONS {
        if s.id.starts_with("appearance.") {
            count += 1;
            assert!(s.legacy_key.is_empty(), "{}", s.id);
            assert_eq!(s.scope, SettingScope::Profile, "{}", s.id);
        }
    }
    assert_eq!(count, 11);
}

// parity: SettingsRegistry.TheOldHideTagsFlagIsATagsMode
#[test]
fn the_old_hide_tags_flag_is_a_tags_mode() {
    use migrations::{GridTagsMode, grid_tags_mode_of_hide_tags};

    assert!(find_setting(migrations::RETIRED_HIDE_TAGS_SETTING).is_none());
    let mode = find_legacy_setting("GRID_HIDE_TAGS").expect("GRID_HIDE_TAGS");
    assert_eq!(mode.id, migrations::GRID_TAGS_MODE_SETTING);
    assert_eq!(mode.setting_type, SettingType::Int);
    assert_eq!(
        mode.default.to_value(),
        SettingValue::Int(GridTagsMode::Show as i64)
    );
    assert_eq!(grid_tags_mode_of_hide_tags(false, None), GridTagsMode::Show);
    assert_eq!(
        grid_tags_mode_of_hide_tags(false, Some("")),
        GridTagsMode::Show
    );
    assert_eq!(
        grid_tags_mode_of_hide_tags(true, None),
        GridTagsMode::ReplaceWithSymbol
    );
    assert_eq!(
        grid_tags_mode_of_hide_tags(true, Some("*")),
        GridTagsMode::ReplaceWithSymbol
    );
    assert_eq!(
        grid_tags_mode_of_hide_tags(true, Some("")),
        GridTagsMode::Hide
    );
}

// parity: SettingsRegistry.GridMarksTheCurrentFrameByDefaultAsAegisubDoes
#[test]
fn grid_marks_the_current_frame_by_default() {
    let mark = setting("grid.markCurrentFrame");
    assert_eq!(mark.setting_type, SettingType::Bool);
    assert_eq!(mark.scope, SettingScope::Profile);
    assert!(mark.legacy_key.is_empty());
    assert_eq!(mark.default.to_value(), SettingValue::Bool(true));
}

// parity: SettingsRegistry.FoldingKeepsAnEntryAlreadyInTheList
#[test]
fn folding_keeps_an_entry_already_in_the_list() {
    let dark = &migrations::FOLDED_SETTINGS[1];
    assert_eq!(
        migrations::fold_into(vec![], dark, "purple"),
        vec!["dark=purple"]
    );
    assert_eq!(
        migrations::fold_into(vec!["light=blue".to_owned()], dark, "purple"),
        vec!["light=blue", "dark=purple"]
    );
    assert_eq!(
        migrations::fold_into(vec!["dark=red".to_owned()], dark, "purple"),
        vec!["dark=red"]
    );
    assert_eq!(
        migrations::fold_into(vec!["dark=red".to_owned()], dark, ""),
        vec!["dark=red"]
    );
}

// parity: SettingsRegistry.ThemesAreExcludedAndUnresolvedOnesKept
#[test]
fn themes_are_excluded_and_unresolved_ones_kept() {
    let theme = find_legacy_setting("PROGRAM_THEME").expect("PROGRAM_THEME");
    assert_eq!(theme.disposition, SettingDisposition::Excluded);
    let mut settings = Settings::new(MemoryStorage::default());
    assert_eq!(
        settings.set(theme.id, "LightSentro"),
        Err(SetError::Excluded)
    );
    assert!(!settings.is_set(theme.id));

    for key in [
        "AUDIO_DRAW_TIME_CURSOR",
        "COLORPICKER_RECENT_COLORS",
        "FFMS2_VIDEO_SEEKING",
        "SHIFT_TIMES_BY_TIME",
        "SHIFT_TIMES_MOVE_FORWARD",
        "SHIFT_TIMES_PROFILES",
        "VIDEO_GPU_CONVERSION",
        "VSFILTER_INSTANCE",
        "DONT_SHOW_CRASH_INFO",
    ] {
        let s = find_legacy_setting(key).unwrap_or_else(|| panic!("missing {key}"));
        assert_eq!(s.disposition, SettingDisposition::Unresolved, "{key}");
        let sample = sample_for(s);
        assert_eq!(settings.set(s.id, sample.clone()), Ok(()), "{key}");
        assert_eq!(settings.value(s.id), sample, "{key}");
    }
}

// parity: SettingsRegistry.InterimKeysNameSettingsOfTheirType
#[test]
fn interim_keys_name_settings_of_their_type() {
    for entry in migrations::INTERIM_KEYS {
        let s = find_setting(entry.setting).unwrap_or_else(|| panic!("missing {}", entry.setting));
        assert!(entry.key.contains('/'), "{}", entry.key);
        assert_ne!(
            s.disposition,
            SettingDisposition::Excluded,
            "{}",
            entry.setting
        );
    }
    let options = setting("shiftTimes.options");
    assert_eq!(options.setting_type, SettingType::Int);
    for bit in migrations::INTERIM_SHIFT_OPTION_BITS {
        assert!(bit.key.starts_with("ShiftTimes/"), "{}", bit.key);
        assert!(bit.bit > 0 && (bit.bit & (bit.bit - 1)) == 0, "{}", bit.key);
    }
    let auto = setting(migrations::AUTOMATION_HOTKEYS_SETTING);
    assert!(auto.legacy_key.is_empty());
}

// parity: ProjectSettings.TheAllowlistCoversTheProjectDataSettings
#[test]
fn the_allowlist_covers_the_project_data_settings() {
    for id in [
        "editor.dictionaryLanguage",
        "editor.spellchecker",
        "grammar.language",
        "grammar.group.properNouns",
        "scriptProperties.title",
        "scriptProperties.updateOn",
        "scriptProperties.askForChange",
        "translation.autoMoveTagsFromOriginal",
        "ai.exclude",
        "translation.sourceLanguage",
        "translation.targetLanguage",
        "export.format",
        "explorer.exclude",
        "new.styleCatalog",
    ] {
        assert!(setting(id).projectable(), "{id}");
    }
    for id in [
        "privacy.usageData",
        "updater.autoInstall",
        "ai.off",
        "ai.webSearch",
        "plugins.network",
        "trust.folders",
        "program.theme",
        "program.font",
        "shortcuts.hotkeys",
        "scriptProperties.linkResolutions",
        "translation.showOriginal",
        "export.choices",
        "ai.inline.translateTo",
        "explorer.allFiles",
        "explorer.groupByName",
    ] {
        assert!(!setting(id).projectable(), "{id}");
    }
    let widening: Vec<&str> = SETTING_DEFINITIONS
        .iter()
        .filter(|s| s.widens())
        .map(|s| s.id)
        .collect();
    assert_eq!(
        widening,
        vec![
            "privacy.discordDetails",
            "privacy.discordState",
            "privacy.discordShow",
            "translation.translator",
            "translation.reviewer",
        ]
    );
}

// parity: ProjectSettings.NoProjectValueWidensWhatTheAiMayDo
#[test]
fn no_project_value_widens_what_the_ai_may_do() {
    for s in SETTING_DEFINITIONS {
        if !s.id.starts_with("ai.") && !s.id.starts_with("trust.") && !s.id.starts_with("privacy.")
        {
            continue;
        }
        let narrows = s.id == "ai.exclude" || s.id == "privacy.discordProject";
        let presence_text = matches!(
            s.id,
            "privacy.discordShow" | "privacy.discordDetails" | "privacy.discordState"
        );
        assert_eq!(project_may_set(s, false), narrows, "{}", s.id);
        assert_eq!(
            project_may_set(s, true),
            narrows || presence_text,
            "{}",
            s.id
        );
    }
}

// parity: ProjectSettings.AProjectReplacesListsWholesale
#[test]
fn a_project_replaces_lists_wholesale() {
    let mut layered = LayeredStorage::new(MemoryStorage::default());
    let list_setting = setting("ai.exclude");
    layered.user_mut().write(
        list_setting,
        vec!["mine".to_owned(), "shared".to_owned()].into(),
    );
    let project = project_with(&[("ai.exclude", vec!["theirs".to_owned()].into())]);
    layered.set_project(project, false);
    assert_eq!(
        layered.read(list_setting),
        Some(SettingValue::List(vec!["theirs".to_owned()]))
    );
}

// parity: SettingsRegistry.AudioOptionsAreTheFirstOrdinals
#[test]
fn audio_options_are_the_first_ordinals() {
    const LEGACY_ORDER: &[&str] = &[
        "AUDIO_AUTO_COMMIT",
        "AUDIO_AUTO_FOCUS",
        "AUDIO_AUTO_SCROLL",
        "AUDIO_CACHE_FILES_LIMIT",
        "AUDIO_DELAY",
        "AUDIO_DONT_PLAY_WHEN_LINE_CHANGES",
        "AUDIO_DRAW_KEYFRAMES",
        "AUDIO_DRAW_SECONDARY_LINES",
        "AUDIO_DRAW_SELECTION_BACKGROUND",
        "AUDIO_DRAW_TIME_CURSOR",
        "AUDIO_DRAW_VIDEO_POSITION",
        "AUDIO_GRAB_TIMES_ON_SELECT",
        "AUDIO_HORIZONTAL_ZOOM",
        "AUDIO_INACTIVE_LINES_DISPLAY_MODE",
        "AUDIO_KARAOKE",
        "AUDIO_KARAOKE_MOVE_ON_CLICK",
        "AUDIO_KARAOKE_SPLIT_MODE",
        "AUDIO_LEAD_IN_VALUE",
        "AUDIO_LEAD_OUT_VALUE",
        "AUDIO_LINE_BOUNDARIES_THICKNESS",
        "AUDIO_LINK",
        "AUDIO_LOCK_SCROLL_ON_CURSOR",
        "AUDIO_MARK_PLAY_TIME",
        "AUDIO_MERGE_EVERY_N_WITH_SYLLABLE",
        "AUDIO_NEXT_LINE_ON_COMMIT",
        "AUDIO_RAM_CACHE",
        "AUDIO_SNAP_TO_KEYFRAMES",
        "AUDIO_SNAP_TO_OTHER_LINES",
        "AUDIO_SPECTRUM_ON",
        "AUDIO_SPECTRUM_NON_LINEAR_ON",
        "AUDIO_START_DRAG_SENSITIVITY",
        "AUDIO_VERTICAL_ZOOM",
        "AUDIO_VOLUME",
        "AUDIO_WHEEL_DEFAULT_TO_ZOOM",
    ];
    assert!(SETTING_DEFINITIONS.len() >= LEGACY_ORDER.len());
    for (i, &legacy_key) in LEGACY_ORDER.iter().enumerate() {
        assert_eq!(SETTING_DEFINITIONS[i].legacy_key, legacy_key);
        assert!(SETTING_DEFINITIONS[i].legacy_audio_file, "{legacy_key}");
    }
    for s in &SETTING_DEFINITIONS[LEGACY_ORDER.len()..] {
        assert!(!s.legacy_audio_file, "{}", s.id);
    }
    assert!(
        !find_legacy_setting("AUDIO_BOX_HEIGHT")
            .unwrap()
            .legacy_audio_file
    );
    assert!(
        !find_legacy_setting("AUDIO_RECENT_FILES")
            .unwrap()
            .legacy_audio_file
    );
}

// parity: SettingsRegistry.DefaultsAreLegacyDefaults
#[test]
fn defaults_are_legacy_defaults() {
    use std::collections::HashMap;

    let explicit: HashMap<&str, SettingValue> = HashMap::from([
        ("AUDIO_BOX_HEIGHT", SettingValue::Int(170)),
        ("SHIFT_TIMES_TIME", SettingValue::Int(2000)),
        ("SHIFT_TIMES_WHICH_LINES", SettingValue::Int(0)),
        (
            "CONVERT_RESOLUTION_WIDTH",
            SettingValue::Text("1280".into()),
        ),
        (
            "CONVERT_RESOLUTION_HEIGHT",
            SettingValue::Text("720".into()),
        ),
        ("CONVERT_FPS", SettingValue::Text("23.976".into())),
        ("CONVERT_STYLE", SettingValue::Text("Default".into())),
        (
            "CONVERT_STYLE_CATALOG",
            SettingValue::Text("Default".into()),
        ),
        ("DICTIONARY_LANGUAGE", SettingValue::Text("en_US".into())),
        ("SPELLCHECKER_ON", SettingValue::Bool(true)),
        (
            "STYLE_EDIT_FILTER_TEXT",
            SettingValue::Text("ĄĆĘŁŃÓŚŹŻąćęłńóśźż".into()),
        ),
        ("FFMS2_VIDEO_SEEKING", SettingValue::Int(2)),
        ("SHIFT_TIMES_BY_TIME", SettingValue::Bool(false)),
        ("GRID_FONT", SettingValue::Text("Tahoma".into())),
        ("GRID_FONT_SIZE", SettingValue::Int(10)),
        ("PROGRAM_FONT", SettingValue::Text("Tahoma".into())),
        ("PROGRAM_FONT_SIZE", SettingValue::Int(10)),
        ("GRID_SAVE_AFTER_CHARACTER_COUNT", SettingValue::Int(1)),
        ("GRID_TAGS_SWAP_CHARACTER", SettingValue::Text("☀".into())),
        ("SHIFT_TIMES_MOVE_FORWARD", SettingValue::Bool(true)),
        ("CONVERT_NEW_END_TIMES", SettingValue::Bool(false)),
        ("GRID_INSERT_START_OFFSET", SettingValue::Int(0)),
        ("GRID_INSERT_END_OFFSET", SettingValue::Int(0)),
        ("VIDEO_PLAY_AFTER_SELECTION", SettingValue::Int(0)),
        ("STYLE_PREVIEW_TEXT", SettingValue::Text("Podgląd".into())),
        ("PROGRAM_THEME", SettingValue::Text("DarkSentro".into())),
        ("EDITOR_ON", SettingValue::Bool(true)),
        ("CONVERT_SHOW_SETTINGS", SettingValue::Bool(false)),
        ("SHIFT_TIMES_ON", SettingValue::Bool(true)),
        ("SHIFT_TIMES_WHICH_TIMES", SettingValue::Int(0)),
        ("SHIFT_TIMES_STYLES", SettingValue::Text(String::new())),
        ("CONVERT_TIME_PER_CHARACTER", SettingValue::Int(110)),
        ("VIDEO_INDEX", SettingValue::Bool(true)),
        ("VIDEO_GPU_CONVERSION", SettingValue::Bool(true)),
        ("VIDEO_PROGRESS_BAR", SettingValue::Bool(true)),
        ("VIDEO_WINDOW_SIZE", SettingValue::Text("500,350".into())),
        ("WINDOW_SIZE", SettingValue::Text("1000,700".into())),
        ("AUTOMATION_TRACE_LEVEL", SettingValue::Int(3)),
        ("AUTOSAVE_MAX_FILES", SettingValue::Int(3)),
        ("GRID_CHANGE_ACTIVE_ON_SELECTION", SettingValue::Bool(true)),
        ("UPDATER_CHECK_FOR_STABLE", SettingValue::Bool(true)),
        ("AUDIO_AUTO_COMMIT", SettingValue::Bool(true)),
        ("AUDIO_AUTO_FOCUS", SettingValue::Bool(true)),
        ("AUDIO_AUTO_SCROLL", SettingValue::Bool(true)),
        ("AUDIO_CACHE_FILES_LIMIT", SettingValue::Int(10)),
        ("AUDIO_DELAY", SettingValue::Int(0)),
        ("AUDIO_DRAW_TIME_CURSOR", SettingValue::Bool(true)),
        ("AUDIO_DRAW_KEYFRAMES", SettingValue::Bool(true)),
        ("AUDIO_DRAW_SECONDARY_LINES", SettingValue::Bool(true)),
        ("AUDIO_DRAW_SELECTION_BACKGROUND", SettingValue::Bool(true)),
        ("AUDIO_DRAW_VIDEO_POSITION", SettingValue::Bool(true)),
        ("AUDIO_GRAB_TIMES_ON_SELECT", SettingValue::Bool(true)),
        ("AUDIO_HORIZONTAL_ZOOM", SettingValue::Int(50)),
        ("AUDIO_INACTIVE_LINES_DISPLAY_MODE", SettingValue::Int(1)),
        ("AUDIO_KARAOKE", SettingValue::Bool(false)),
        ("AUDIO_KARAOKE_SPLIT_MODE", SettingValue::Bool(true)),
        ("AUDIO_LEAD_IN_VALUE", SettingValue::Int(200)),
        ("AUDIO_LEAD_OUT_VALUE", SettingValue::Int(300)),
        ("AUDIO_LINE_BOUNDARIES_THICKNESS", SettingValue::Int(2)),
        ("AUDIO_LINK", SettingValue::Bool(false)),
        ("AUDIO_LOCK_SCROLL_ON_CURSOR", SettingValue::Bool(false)),
        ("AUDIO_MARK_PLAY_TIME", SettingValue::Int(1000)),
        ("AUDIO_NEXT_LINE_ON_COMMIT", SettingValue::Bool(true)),
        ("AUDIO_RAM_CACHE", SettingValue::Bool(false)),
        ("AUDIO_SNAP_TO_KEYFRAMES", SettingValue::Bool(false)),
        ("AUDIO_SNAP_TO_OTHER_LINES", SettingValue::Bool(false)),
        ("AUDIO_SPECTRUM_ON", SettingValue::Bool(false)),
        ("AUDIO_START_DRAG_SENSITIVITY", SettingValue::Int(6)),
        ("AUDIO_VERTICAL_ZOOM", SettingValue::Int(50)),
        ("AUDIO_VOLUME", SettingValue::Int(50)),
        ("AUDIO_WHEEL_DEFAULT_TO_ZOOM", SettingValue::Bool(false)),
    ]);

    let empty_of = |ty: SettingType| match ty {
        SettingType::Bool => SettingValue::Bool(false),
        SettingType::Int => SettingValue::Int(0),
        SettingType::String => SettingValue::Text(String::new()),
        SettingType::StringList => SettingValue::List(Vec::new()),
    };

    for s in SETTING_DEFINITIONS {
        if s.legacy_key.is_empty() {
            continue;
        }
        let expected = if s.legacy_key == "AUTO_MOVE_TAGS_FROM_ORIGINAL"
            || s.legacy_key == "AUDIO_LOCK_SCROLL_ON_CURSOR"
        {
            SettingValue::Bool(true)
        } else if s.legacy_key == "STYLE_PREVIEW_TEXT" {
            SettingValue::Text("光 Hikari 日本".into())
        } else {
            explicit
                .get(s.legacy_key)
                .cloned()
                .unwrap_or_else(|| empty_of(s.setting_type))
        };
        assert_eq!(s.default.to_value(), expected, "{}", s.legacy_key);
    }
    assert_eq!(
        setting("autosave.maxFiles").legacy_key,
        "AUTOSAVE_MAX_FILES"
    );
    assert_eq!(
        setting("autosave.intervalSeconds").default.to_value(),
        SettingValue::Int(20)
    );
    assert_eq!(
        setting("autosave.savedCopies").default.to_value(),
        SettingValue::Int(3)
    );
    assert_eq!(
        setting("subtitles.saveWithVideoName").legacy_key,
        "SUBS_AUTONAMING"
    );
}
