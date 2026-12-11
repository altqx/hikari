use hikari_i18n::I18n;
use hikari_settings::{
    CATALOGUE_PAGES, CATALOGUE_ROWS, CATALOGUE_SECTIONS, Defaults, Hub, PluginCatalogueRow,
    SettingDisposition, SettingValue, WindowId, apply_settings_batch, catalogue_description,
    catalogue_label, catalogue_page_of, catalogue_pages, catalogue_section_of, catalogue_settings,
    find_setting, search_catalogue, settings_window_extras,
};
use std::collections::{BTreeMap, BTreeSet};

fn bundled_i18n() -> I18n {
    I18n::bundled()
}

// parity: SettingsCatalogue.EveryRowOnTheSettingsPagesIsCatalogued
#[test]
fn every_row_on_the_settings_pages_is_catalogued() {
    let i18n = bundled_i18n();
    let tr = |id: &'static str| i18n.get(id);

    assert!(CATALOGUE_ROWS.len() > 100);
    for page in CATALOGUE_PAGES {
        assert!(
            i18n.try_get(page.name_ftl).is_some(),
            "missing FTL key {} for page {}",
            page.name_ftl,
            page.id
        );
    }
    for section in CATALOGUE_SECTIONS {
        assert!(
            i18n.try_get(section.title_ftl).is_some(),
            "missing FTL key {} for section {}",
            section.title_ftl,
            section.id
        );
        if let Some(kw) = section.keywords_ftl {
            assert!(
                i18n.try_get(kw).is_some(),
                "missing FTL key {kw} for section {}",
                section.id
            );
        }
    }
    for row in CATALOGUE_ROWS {
        assert!(
            i18n.try_get(row.label_ftl).is_some(),
            "missing FTL key {} for setting {}",
            row.label_ftl,
            row.setting
        );
        assert!(
            !catalogue_label(row.setting, &tr).is_empty(),
            "empty label for {}",
            row.setting
        );
        if let Some(desc) = row.description_ftl {
            assert!(
                i18n.try_get(desc).is_some(),
                "missing FTL key {desc} for setting {}",
                row.setting
            );
        }
    }

    assert_eq!(
        catalogue_label("editor.spellchecker", &tr),
        "Check spelling"
    );
    assert_eq!(
        catalogue_label("program.tabTextMaxChars", &tr),
        "Tab name length"
    );
    assert_eq!(
        catalogue_label("ai.agent.dailyCapCents", &tr),
        "Cost cap per day"
    );
    assert_eq!(catalogue_label("video.playbackPlayer", &tr), "Player");
    assert_eq!(
        catalogue_description("notices.toasts", &tr),
        "Off: notices go to the Log only."
    );
    assert_eq!(catalogue_section_of("grid.autoHideColumns"), "grid.columns");
    assert_eq!(catalogue_page_of("grid.autoHideColumns"), "grid");
    assert_eq!(
        catalogue_section_of("grammar.group.properNouns"),
        "spelling.ruleGroups"
    );
    assert!(catalogue_label("audio.autoScroll", &tr).is_empty());
}

// parity: SettingsCatalogue.TheAudioRowsReadOnlyWhenAudioOpensSaySo
#[test]
fn the_audio_rows_read_only_when_audio_opens_say_so() {
    let i18n = bundled_i18n();
    let tr = |id: &'static str| i18n.get(id);
    for id in [
        "audio.delay",
        "audio.ramCache",
        "audio.cacheFilesLimit",
        "video.acceptedAudioStream",
    ] {
        let desc = catalogue_description(id, &tr);
        assert!(
            desc.ends_with("Applies when the audio opens again."),
            "{id}: {desc:?}"
        );
    }
}

// parity: SettingsCatalogue.EachCataloguedSettingIsOneTheAppKeepsInOneKnownSection
#[test]
fn each_catalogued_setting_is_one_the_app_keeps_in_one_known_section() {
    let i18n = bundled_i18n();
    let tr = |id: &'static str| i18n.get(id);
    let sections: BTreeSet<&str> = catalogue_pages(&tr)
        .into_iter()
        .flat_map(|page| page.sections.into_iter().map(|sec| sec.id))
        .collect();
    let mut seen = BTreeSet::new();
    for setting in catalogue_settings() {
        let def = find_setting(setting).unwrap_or_else(|| panic!("unknown setting {setting}"));
        assert_ne!(def.disposition, SettingDisposition::Excluded, "{setting}");
        assert!(
            sections.contains(catalogue_section_of(setting)),
            "unknown section for {setting}"
        );
        assert!(
            seen.insert(setting),
            "duplicate catalogued setting {setting}"
        );
    }
}

// parity: SettingsCatalogue.ThePagesKeepTheirOrderAndTheProjectTabShowsOnlyProjectSections
#[test]
fn the_pages_keep_their_order_and_the_project_tab_shows_only_project_sections() {
    let i18n = bundled_i18n();
    let tr = |id: &'static str| i18n.get(id);
    let pages = catalogue_pages(&tr);
    assert_eq!(pages.len(), 14);
    assert_eq!(pages.first().unwrap().id, "general");
    assert_eq!(pages.last().unwrap().id, "updates");

    let project: Vec<&str> = pages
        .iter()
        .flat_map(|p| p.sections.iter())
        .filter(|s| s.project)
        .map(|s| s.id)
        .collect();
    assert_eq!(
        project,
        vec![
            "lineEditor.translationMode",
            "spelling.spelling",
            "spelling.grammar",
            "spelling.ruleGroups",
            "conversion.export",
            "subtitleProperties.credits",
            "subtitleProperties.files",
            "ai.models",
            "ai.privacy",
            "ai.keys",
            "updates.discord",
        ]
    );
}

// parity: SettingsCatalogue.SearchMatchesLabelsDescriptionsIdsAndSectionNames
#[test]
fn search_matches_labels_descriptions_ids_and_section_names() {
    let i18n = bundled_i18n();
    let tr = |id: &'static str| i18n.get(id);
    let empty_changed: [&str; 0] = [];

    assert!(
        search_catalogue("spelling", &[], &empty_changed, false, &tr)
            .settings
            .contains("editor.spellchecker")
    );
    let exact: Vec<String> =
        search_catalogue("grid.autoHideColumns", &[], &empty_changed, false, &tr)
            .settings
            .into_iter()
            .collect();
    assert_eq!(exact, vec!["grid.autoHideColumns"]);

    assert!(
        search_catalogue("log only", &[], &empty_changed, false, &tr)
            .settings
            .contains("notices.toasts")
    );

    let cache = search_catalogue("CACHE files", &[], &empty_changed, false, &tr);
    assert!(cache.settings.contains("audio.cacheFilesLimit"));
    assert_eq!(cache.pages.get("audio"), Some(&1));

    let accent = search_catalogue("accent", &[], &empty_changed, false, &tr);
    assert_eq!(accent.sections.get("appearance.accentColour"), Some(&1));

    assert_eq!(
        search_catalogue("kara zzz", &[], &empty_changed, false, &tr).count,
        0
    );
}

// parity: SettingsCatalogue.ModifiedAndPluginTokensAndTheProjectTabNarrowTheResults
#[test]
fn modified_and_plugin_tokens_and_the_project_tab_narrow_the_results() {
    let i18n = bundled_i18n();
    let tr = |id: &'static str| i18n.get(id);
    let empty_changed: [&str; 0] = [];
    let changed = ["grid.autoHideColumns", "editor.spellchecker"];

    let modified: Vec<String> = search_catalogue("@modified", &[], &changed, false, &tr)
        .settings
        .into_iter()
        .collect();
    assert_eq!(
        modified,
        vec!["editor.spellchecker", "grid.autoHideColumns"]
    );

    let modified_grid: Vec<String> = search_catalogue("@modified grid", &[], &changed, false, &tr)
        .settings
        .into_iter()
        .collect();
    assert_eq!(modified_grid, vec!["grid.autoHideColumns"]);

    let modified_project: Vec<String> = search_catalogue("@modified", &[], &changed, true, &tr)
        .settings
        .into_iter()
        .collect();
    assert_eq!(modified_project, vec!["editor.spellchecker"]);

    assert!(
        !search_catalogue("show", &[], &empty_changed, true, &tr)
            .settings
            .contains("audio.drawKeyframes")
    );

    let plugins = vec![
        PluginCatalogueRow {
            setting: "plugin.line-tools.width".into(),
            plugin: "line-tools".into(),
            plugin_name: "Line tools".into(),
            label: "Width".into(),
            description: String::new(),
            keywords: vec!["columns".into()],
            projectable: true,
        },
        PluginCatalogueRow {
            setting: "plugin.other.width".into(),
            plugin: "other".into(),
            plugin_name: "Other".into(),
            label: "Width".into(),
            description: String::new(),
            keywords: Vec::new(),
            projectable: false,
        },
    ];

    let one = search_catalogue("@plugin:line-tools", &plugins, &empty_changed, false, &tr);
    let one_ids: Vec<String> = one.settings.into_iter().collect();
    assert_eq!(one_ids, vec!["plugin.line-tools.width"]);
    assert_eq!(one.plugin, "line-tools");
    let one_sections: Vec<String> = one.sections.keys().cloned().collect();
    assert_eq!(one_sections, vec!["plugins.line-tools"]);

    assert!(
        search_catalogue("columns", &plugins, &empty_changed, false, &tr)
            .settings
            .contains("plugin.line-tools.width")
    );
    let proj_width: Vec<String> = search_catalogue("width", &plugins, &empty_changed, true, &tr)
        .settings
        .into_iter()
        .collect();
    assert_eq!(proj_width, vec!["plugin.line-tools.width"]);
}

// parity: SettingsApplyTests::theWindowsReloadKeepsEveryValueItOpenedWith
#[test]
fn the_windows_reload_keeps_every_value_it_opened_with() {
    let mut hub = Hub::new(Defaults::default());
    let activities = vec!["typesetting".to_owned(), "timing".to_owned()];
    hub.set("privacy.discordActivities", activities.clone())
        .unwrap();

    let opened = settings_window_extras(&hub, WindowId(0));
    let reloaded = settings_window_extras(&hub, WindowId(0));
    for key in opened.keys() {
        assert!(reloaded.contains_key(key), "missing key {key}");
    }
    assert_eq!(
        reloaded.get("privacy.discordActivities"),
        Some(&SettingValue::List(activities))
    );
}

// parity: SettingsApplyTests::theAiSideBarChoiceIsStored
#[test]
fn the_ai_side_bar_choice_is_stored() {
    let mut hub = Hub::new(Defaults::default());
    apply_settings_batch(
        &mut hub,
        &BTreeMap::from([(
            "appearance.aiSideBar".into(),
            SettingValue::Text("end".into()),
        )]),
        false,
    );
    assert_eq!(hub.text("appearance.aiSideBar", WindowId(0)), "end");

    apply_settings_batch(
        &mut hub,
        &BTreeMap::from([(
            "appearance.aiSideBar".into(),
            SettingValue::Text("start".into()),
        )]),
        false,
    );
    assert_eq!(hub.text("appearance.aiSideBar", WindowId(0)), "start");
}

// parity: SettingsApplyTests::anUnknownAiSideBarEdgeIsIgnored
#[test]
fn an_unknown_ai_side_bar_edge_is_ignored() {
    let mut hub = Hub::new(Defaults::default());
    apply_settings_batch(
        &mut hub,
        &BTreeMap::from([(
            "appearance.aiSideBar".into(),
            SettingValue::Text("end".into()),
        )]),
        false,
    );
    apply_settings_batch(
        &mut hub,
        &BTreeMap::from([(
            "appearance.aiSideBar".into(),
            SettingValue::Text("middle".into()),
        )]),
        false,
    );
    assert_eq!(hub.text("appearance.aiSideBar", WindowId(0)), "end");
}
