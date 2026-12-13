use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hikari_automation::{
    AutomationRegistry, AutomationReset, AutomationResetOutcome, AutomationRuns,
    AutomationServiceRouter, BUILTIN_KARAOKE_TEMPLATER, BackupScript, ClipboardPort,
    FilePickerMode, FilePickerPort, FilePickerRequest, RegisteredScript, ReinstallPlan,
    RunLineLevel, TextMeasurePort,
};
use hikari_automation_ui::{
    AutomationClipboardPort, AutomationFilePickerController, AutomationHotkeysController,
    AutomationPanelController, AutomationProgressController, AutomationResetPopupController,
    FontFaceMetrics, MAX_TASK_CHARS, MacroCheckOutcome, MacroFinishKind, PackageState,
    ProgressCardState, RecommendedScript, ScaledTextMeasurePort, ScriptPackagesController,
    ScriptRow, ScriptRowState, dependency_control_scripts, describe_macro_menu,
    install_error_reason, name_filters_of, recommended_script_groups, recommended_scripts,
};
use hikari_lua_protocol::{
    HostService, HostServiceRequest, ScriptFilter, ScriptInfo, ScriptMacro, ScriptState,
    ScriptStatus,
};
use hikari_settings::{FileStorage, MemoryStorage, Settings, ids};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hikari-automation-panel-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn fixture_status(path: &str, name: &str, macros: &[&str]) -> ScriptStatus {
    ScriptStatus {
        path: path.to_owned(),
        state: ScriptState::Ready,
        info: ScriptInfo {
            name: name.to_owned(),
            macros: macros
                .iter()
                .map(|m| ScriptMacro {
                    name: (*m).to_owned(),
                    description: String::new(),
                    has_validate: false,
                    has_is_active: false,
                })
                .collect(),
            ..Default::default()
        },
        error: String::new(),
        generation: 1,
        force_stop_offered: false,
    }
}

fn style_fields(font: &str, scale_x: &str, scale_y: &str, spacing: &str) -> Vec<String> {
    [
        "Default",
        font,
        "40",
        "&H00FFFFFF",
        "&H000000FF",
        "&H00000000",
        "&H00000000",
        "0",
        "0",
        "0",
        "0",
        scale_x,
        scale_y,
        spacing,
        "0",
        "1",
        "2",
        "2",
        "2",
        "10",
        "10",
        "10",
        "1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

// parity: AutomationManagerUiTests::scriptsAndMacrosAppearWithTheirAliases
#[test]
fn scripts_and_macros_appear_with_their_aliases() {
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&fixture_status(
        "/fixtures/host-fixture.lua",
        "Host fixture",
        &["First", "Second", "Count"],
    ));
    let script = &panel.scripts()[0];
    assert_eq!(script.name, "Host fixture");
    assert_eq!(script.state, ScriptRowState::Ready);
    assert!(!script.state.badge_visible());
    assert_eq!(script.macros[2].name, "Count");
    assert_eq!(script.macros[2].alias, "host-fixture.lua:2");
}

// parity: AutomationManagerUiTests::scriptAndMacroMenusReadInTheirOrder
#[test]
fn script_and_macro_menus_read_in_their_order() {
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&fixture_status(
        "/fixtures/host-fixture.lua",
        "Host fixture",
        &["Count"],
    ));
    assert_eq!(
        ScriptRow::macro_menu_row_ids(),
        vec![
            "macroMenuRun",
            "|",
            "macroMenuSetShortcut",
            "macroMenuClearShortcut"
        ]
    );
    assert_eq!(
        panel.scripts()[0].script_menu_row_ids(),
        vec![
            "scriptMenuReload",
            "scriptMenuEdit",
            "|",
            "scriptMenuUnload"
        ]
    );
}

// parity: AutomationManagerUiTests::theBuiltinTemplaterReloadsButIsNeitherEditedNorUnloaded
#[test]
fn the_builtin_templater_reloads_but_is_neither_edited_nor_unloaded() {
    let mut panel = AutomationPanelController::new();
    panel.add_builtin_templater(vec![ScriptMacro {
        name: "Apply karaoke template".into(),
        ..Default::default()
    }]);
    let row = panel.script(BUILTIN_KARAOKE_TEMPLATER).expect("builtin");
    assert!(row.built_in);
    assert!(!row.show_enabled_checkbox());
    assert!(row.show_reload_button());
    assert!(row.can_reload());
    assert!(!row.can_edit());
    assert!(!row.can_unload());
    assert!(panel.begin_reload(BUILTIN_KARAOKE_TEMPLATER));
    assert!(!panel.unload(BUILTIN_KARAOKE_TEMPLATER));
}

// parity: AutomationManagerUiTests::aFailedLoadSaysWhy
#[test]
fn a_failed_load_says_why() {
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&ScriptStatus {
        path: "/fixtures/syntax-error.lua".into(),
        state: ScriptState::LoadFailed,
        info: ScriptInfo::default(),
        error: "syntax-error.lua:2: '=' expected near 'end'".into(),
        generation: 1,
        force_stop_offered: false,
    });
    let row = &panel.scripts()[0];
    assert_eq!(row.state, ScriptRowState::Failed);
    assert!(row.state.badge_visible());
    assert!(row.error.starts_with("syntax-error.lua:"));
    assert!(row.error.contains("expected"));
}

// parity: AutomationManagerUiTests::autoloadScriptsHaveAnEnabledBox
#[test]
fn autoload_scripts_have_an_enabled_box() {
    let on = "/scripts/host-fixture.lua".to_owned();
    let off = "/scripts/off.lua".to_owned();
    let mut panel = AutomationPanelController::new();
    panel.set_autoload(vec![on.clone()], vec![off.clone()]);
    panel.upsert_status(&fixture_status(&on, "Host fixture", &["Count"]));

    assert_eq!(panel.script(&on).unwrap().state, ScriptRowState::Ready);
    assert_eq!(panel.script(&off).unwrap().state, ScriptRowState::Disabled);
    assert!(panel.script(&off).unwrap().show_enabled_checkbox());
    assert!(!panel.script(&off).unwrap().autoload_enabled);
    assert!(!panel.script(&off).unwrap().show_reload_button());
    assert!(!panel.script(&off).unwrap().state.badge_visible());
    assert!(panel.script(&on).unwrap().autoload_enabled);

    assert_eq!(panel.toggle_autoload(&off), Some(true));
    assert_eq!(panel.toggle_autoload(&on), Some(false));
    assert_eq!(
        panel.toggled_events(),
        &[(off.clone(), true), (on.clone(), false)]
    );

    panel.toggle_autoload(&on);
    panel.finish_reload(&on, ScriptState::Ready, String::new());
    assert!(panel.begin_reload(&on));
    assert_eq!(panel.script(&on).unwrap().state, ScriptRowState::Loading);
    assert!(!panel.script(&on).unwrap().enabled_checkbox_interactive());
    panel.finish_reload(&on, ScriptState::Ready, String::new());
    assert!(panel.script(&on).unwrap().enabled_checkbox_interactive());
}

// parity: AutomationManagerUiTests::reloadIsVisible
#[test]
fn reload_is_visible() {
    let path = "/fixtures/host-fixture.lua";
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&fixture_status(path, "Host fixture", &["Count"]));
    assert!(panel.begin_reload(path));
    assert_eq!(panel.script(path).unwrap().state, ScriptRowState::Loading);
    assert_eq!(panel.script(path).unwrap().generation, 2);
    panel.finish_reload(path, ScriptState::Ready, String::new());
    assert_eq!(panel.script(path).unwrap().state, ScriptRowState::Ready);
}

// parity: AutomationManagerUiTests::theNarrowestPanelKeepsEveryRowsControlsInside
#[test]
fn the_narrowest_panel_keeps_every_rows_controls_inside() {
    let mut panel = AutomationPanelController::new();
    panel.set_autoload(vec!["/fixtures/host-fixture.lua".into()], vec![]);
    panel.upsert_status(&fixture_status(
        "/fixtures/host-fixture.lua",
        "A very long script title that must ellipsize inside the narrowest panel",
        &["Count"],
    ));
    let narrowest = panel.minimum_width();
    assert!(narrowest > 0.0);
    for row in panel.measure_row_layout(narrowest) {
        assert!(row.fits_inside());
    }
}

// parity: AutomationManagerUiTests::runningOneMacroDisablesTheOthers
#[test]
fn running_one_macro_disables_the_others() {
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&fixture_status("/s/a.lua", "A", &["One", "Two"]));
    panel.upsert_status(&fixture_status("/s/b.lua", "B", &["Three"]));

    assert!(panel.begin_macro_run("/s/a.lua", 0));
    assert!(panel.is_macro_running());
    assert!(!panel.begin_macro_run("/s/b.lua", 0));
    for script in panel.scripts() {
        for m in &script.macros {
            assert!(!m.enabled);
        }
    }
    panel.finish_macro_run();
    assert!(!panel.is_macro_running());
    for script in panel.scripts() {
        for m in &script.macros {
            assert!(m.enabled);
        }
    }
}

// parity: AutomationManagerUiTests::anExportFilterRunsWhileNoMacroDoes
#[test]
fn an_export_filter_runs_while_no_macro_does() {
    let mut panel = AutomationPanelController::new();
    let mut st = fixture_status("/s/filter.lua", "Filter", &["M"]);
    st.info.filters.push(ScriptFilter {
        name: "Clean tags".into(),
        description: String::new(),
        priority: 0,
        has_config: false,
    });
    panel.upsert_status(&st);

    assert!(panel.begin_macro_run("/s/filter.lua", 0));
    assert!(!panel.begin_filter_run("/s/filter.lua", 0));
    panel.finish_macro_run();

    assert!(panel.begin_filter_run("/s/filter.lua", 0));
    assert!(panel.is_filter_running());
    panel.finish_filter_run();
    assert!(!panel.is_filter_running());
}

// parity: AutomationMenuChecksTests::openingTheMenuGreysOutMacrosThatCantRunAndMarksActiveOnes
#[test]
fn opening_the_menu_greys_out_macros_that_cant_run_and_marks_active_ones() {
    let mut panel = AutomationPanelController::new();
    let script = "/s/checked-macros.lua";
    panel.upsert_status(&ScriptStatus {
        path: script.into(),
        state: ScriptState::Ready,
        info: ScriptInfo {
            name: "Checked macros".into(),
            macros: vec![
                ScriptMacro {
                    name: "Ready".into(),
                    has_validate: true,
                    ..Default::default()
                },
                ScriptMacro {
                    name: "Blocked".into(),
                    has_validate: true,
                    ..Default::default()
                },
                ScriptMacro {
                    name: "Silent no".into(),
                    has_validate: true,
                    ..Default::default()
                },
                ScriptMacro {
                    name: "Broken".into(),
                    has_validate: true,
                    ..Default::default()
                },
                ScriptMacro {
                    name: "On".into(),
                    has_is_active: true,
                    ..Default::default()
                },
                ScriptMacro {
                    name: "Off".into(),
                    has_is_active: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        ..Default::default()
    });

    let scripts_snapshot = panel.scripts().to_vec();
    let pending = panel.menu_checker_mut().open_surface(&scripts_snapshot);
    assert_eq!(pending.len(), 1);
    assert!(panel.menu_checker().check_of(script, 0).checking);

    let generation = panel.menu_checker().generation();
    panel.menu_checker_mut().apply_check_answer(
        generation,
        script,
        &[
            (
                0,
                MacroCheckOutcome::Allowed {
                    note: "Turns the line around".into(),
                    active: false,
                },
            ),
            (
                1,
                MacroCheckOutcome::Blocked {
                    reason: "Select a karaoke line".into(),
                },
            ),
            (
                2,
                MacroCheckOutcome::Blocked {
                    reason: String::new(),
                },
            ),
            (3, MacroCheckOutcome::ValidationError),
            (
                4,
                MacroCheckOutcome::Allowed {
                    note: String::new(),
                    active: true,
                },
            ),
            (
                5,
                MacroCheckOutcome::Allowed {
                    note: String::new(),
                    active: false,
                },
            ),
        ],
    );

    let ready = panel.menu_checker().check_of(script, 0);
    assert!(ready.enabled);
    assert_eq!(ready.note, "Turns the line around");
    let blocked = panel.menu_checker().check_of(script, 1);
    assert!(!blocked.enabled);
    assert_eq!(blocked.note, "Select a karaoke line");
    let silent = panel.menu_checker().check_of(script, 2);
    assert!(!silent.enabled);
    assert_eq!(silent.note, "Can’t run on this selection");
    let broken = panel.menu_checker().check_of(script, 3);
    assert!(!broken.enabled);
    assert_eq!(broken.note, "Its validation function stopped with an error");
    assert!(panel.menu_checker().check_of(script, 4).active);
    assert!(!panel.menu_checker().check_of(script, 5).active);
}

// parity: AutomationMenuChecksTests::aMacroChosenWhileTheMenuChecksRunsAndTheNextOpeningChecksAgain
#[test]
fn a_macro_chosen_while_the_menu_checks_runs_and_the_next_opening_checks_again() {
    let mut panel = AutomationPanelController::new();
    let script = "/s/checked-macros.lua";
    panel.upsert_status(&ScriptStatus {
        path: script.into(),
        state: ScriptState::Ready,
        info: ScriptInfo {
            name: "Checked".into(),
            macros: vec![
                ScriptMacro {
                    name: "Forever".into(),
                    has_validate: true,
                    ..Default::default()
                },
                ScriptMacro {
                    name: "Plain".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        ..Default::default()
    });

    let snap = panel.scripts().to_vec();
    let pending = panel.menu_checker_mut().open_surface(&snap);
    assert_eq!(pending.len(), 1);
    let old_gen = panel.menu_checker().generation();

    assert!(panel.begin_macro_run(script, 1));
    assert!(!panel.menu_checker().is_checking());
    assert!(!panel.menu_checker_mut().apply_check_answer(
        old_gen,
        script,
        &[(0, MacroCheckOutcome::TimedOut)]
    ));
    panel.finish_macro_run();

    let snap2 = panel.scripts().to_vec();
    let pending2 = panel.menu_checker_mut().open_surface(&snap2);
    assert_eq!(pending2.len(), 1);
    assert!(panel.menu_checker().generation() > old_gen);
}

// parity: AutomationMenuChecksTests::thePaletteChecksMacrosWhenItOpensAndShowsTheMenusAnswers
#[test]
fn the_palette_checks_macros_when_it_opens_and_shows_the_menus_answers() {
    let mut panel = AutomationPanelController::new();
    let script = "/s/checked-macros.lua";
    panel.upsert_status(&ScriptStatus {
        path: script.into(),
        state: ScriptState::Ready,
        info: ScriptInfo {
            name: "Checked".into(),
            macros: vec![ScriptMacro {
                name: "Blocked".into(),
                has_validate: true,
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    });
    let snap = panel.scripts().to_vec();
    let _ = panel.menu_checker_mut().open_surface(&snap);
    let g = panel.menu_checker().generation();
    panel.menu_checker_mut().apply_check_answer(
        g,
        script,
        &[(
            0,
            MacroCheckOutcome::Blocked {
                reason: "Needs active line".into(),
            },
        )],
    );

    let palette_requests = panel.menu_checker_mut().open_surface(&snap);
    assert!(palette_requests.is_empty());
    let ans = panel.menu_checker().check_of(script, 0);
    assert!(!ans.enabled);
    assert_eq!(ans.note, "Needs active line");
}

// parity: AutomationSubmenusTests::nestedNamesMakeSubmenus
#[test]
fn nested_names_make_submenus() {
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&fixture_status(
        "/fixtures/nested-macros.lua",
        "Nested",
        &["Flat", "Group/First", "Group/Sub/Deep", "Group/Second"],
    ));
    let lines = describe_macro_menu(&panel.macro_menu_tree());
    assert_eq!(
        lines,
        vec![
            r#"item "Flat" (macro_Flat)"#,
            r#"menu "Group" (macroMenu_Group)"#,
            r#"  item "First" (macro_Group/First)"#,
            r#"  menu "Sub" (macroMenu_Group/Sub)"#,
            r#"    item "Deep" (macro_Group/Sub/Deep)"#,
            r#"  item "Second" (macro_Group/Second)"#,
        ]
    );
}

// parity: AutomationSubmenusTests::aHotkeyRunsANestedMacro
#[test]
fn a_hotkey_runs_a_nested_macro() {
    let mut panel = AutomationPanelController::new();
    panel.upsert_status(&fixture_status(
        "/fixtures/nested-macros.lua",
        "Nested",
        &["Flat", "Group/Sub/Deep"],
    ));
    let mut hotkeys = AutomationHotkeysController::default();
    hotkeys.set_registry(panel.registry());
    hotkeys.map_macro("Script nested-macros.lua-1", "Ctrl-Shift-D", false);

    let resolved = hotkeys
        .resolve_macro_for_accel("Ctrl-Shift-D")
        .expect("nested macro hotkey resolves");
    assert_eq!(resolved.name, "Group/Sub/Deep");
    assert_eq!(resolved.ordinal, 1);
}

// parity: AutomationPackagesTests::theListIsInTheThirdPartyCorpus
#[test]
fn the_list_is_in_the_third_party_corpus() {
    let groups = recommended_script_groups();
    let scripts = recommended_scripts();
    assert!(!scripts.is_empty());
    let mut namespaces = BTreeSet::new();
    let mut prev: Option<(usize, String)> = None;
    for s in &scripts {
        assert!(s.file_name.starts_with(&format!("{}.", s.namespace)));
        assert!(namespaces.insert(s.namespace.clone()));
        assert!(!s.name.is_empty() && !s.line.is_empty() && !s.about.is_empty());
        assert!(!s.author.is_empty() && !s.licence.is_empty());
        assert!(s.project.starts_with("https://") && s.feed.starts_with("https://"));
        let g_idx = groups
            .iter()
            .position(|g| g == &s.group)
            .expect("known group");
        let cur = (g_idx, s.name.clone());
        if let Some(p) = &prev {
            assert!(p < &cur, "scripts must be ordered by group then name");
        }
        prev = Some(cur);
    }
}

fn test_package(ns: &str, name: &str) -> RecommendedScript {
    RecommendedScript {
        namespace: ns.into(),
        file_name: format!("{ns}.lua"),
        name: name.into(),
        group: "Typesetting".into(),
        line: "Test".into(),
        about: "Test".into(),
        author: "Tester".into(),
        licence: "MIT".into(),
        requirement: String::new(),
        project: "https://example.invalid/project".into(),
        feed: "https://example.invalid/feed.json".into(),
    }
}

// parity: AutomationPackagesTests::installsLoadsAndUninstallsThroughDependencyControl
#[test]
fn installs_loads_and_uninstalls_through_dependency_control() {
    let dir = temp_dir("pkg-install");
    std::fs::create_dir_all(dir.join("automation/autoload")).unwrap();
    let mut progress = AutomationProgressController::new();
    let mut packages =
        ScriptPackagesController::new(&dir, vec![test_package("test.Hello", "Hello")]);
    assert_eq!(packages.state_of("test.Hello"), PackageState::Install);

    assert!(packages.install("test.Hello", &mut progress));
    assert_eq!(packages.state_of("test.Hello"), PackageState::Installing);
    assert!(progress.running());

    let installed_file = packages.autoload_dir().join("test.Hello.lua");
    std::fs::write(&installed_file, "-- hello").unwrap();
    packages.complete_current_job(Ok(Some(installed_file.clone())), &mut progress);

    assert_eq!(packages.state_of("test.Hello"), PackageState::Installed);
    let install_run = progress.run(progress.run_id()).expect("install run");
    assert_eq!(install_run.state, "applied");
    assert_eq!(install_run.message, "Hello is installed.");
    assert_eq!(
        packages.installed_events(),
        &[("test.Hello".into(), "Hello".into())]
    );
    assert_eq!(
        packages.entry("test.Hello").unwrap().path,
        Some(installed_file.clone())
    );

    assert!(packages.uninstall("test.Hello", &mut progress));
    assert_eq!(packages.state_of("test.Hello"), PackageState::Uninstalling);
    packages.complete_current_job(Ok(None), &mut progress);

    assert_eq!(packages.state_of("test.Hello"), PackageState::Install);
    assert_eq!(
        progress.run(progress.run_id()).unwrap().message,
        "Hello is uninstalled."
    );
    assert!(!installed_file.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationPackagesTests::aFailedInstallKeepsItsReasonAndRun
#[test]
fn a_failed_install_keeps_its_reason_and_run() {
    let dir = temp_dir("pkg-fail");
    let mut progress = AutomationProgressController::new();
    let mut packages =
        ScriptPackagesController::new(&dir, vec![test_package("test.Hello", "Hello")]);
    assert!(packages.install("test.Hello", &mut progress));
    packages.complete_current_job(Err(-140), &mut progress);

    let entry = packages.entry("test.Hello").unwrap();
    assert_eq!(entry.state, PackageState::Failed);
    assert_eq!(entry.error, install_error_reason(-140));
    assert_eq!(entry.error, "A file couldn’t be downloaded.");
    assert_eq!(entry.run_id, Some(progress.run_id()));
    assert_eq!(progress.run(progress.run_id()).unwrap().state, "failed");
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationPackagesTests::aCopyPutThereByHandIsInstalledButNotUninstalled
#[test]
fn a_copy_put_there_by_hand_is_installed_but_not_uninstalled() {
    let dir = temp_dir("pkg-manual");
    let autoload = dir.join("automation/autoload");
    std::fs::create_dir_all(&autoload).unwrap();
    std::fs::write(autoload.join("test.Hello.lua"), "-- manual").unwrap();

    let mut progress = AutomationProgressController::new();
    let mut packages =
        ScriptPackagesController::new(&dir, vec![test_package("test.Hello", "Hello")]);
    let entry = packages.entry("test.Hello").unwrap();
    assert_eq!(entry.state, PackageState::Manual);
    assert!(!entry.can_uninstall);
    assert_eq!(
        entry.manual_note,
        "Not installed by DependencyControl. Remove the file from your autoload folder."
    );
    assert!(!packages.uninstall("test.Hello", &mut progress));
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationPackagesTests::installsWaitForARunningInstall
#[test]
fn installs_wait_for_a_running_install() {
    let dir = temp_dir("pkg-queue");
    let mut progress = AutomationProgressController::new();
    let mut packages = ScriptPackagesController::new(
        &dir,
        vec![
            test_package("test.First", "First"),
            test_package("test.Second", "Second"),
        ],
    );

    assert!(packages.install("test.First", &mut progress));
    assert!(packages.install("test.Second", &mut progress));
    assert_eq!(packages.state_of("test.First"), PackageState::Installing);
    assert_eq!(packages.state_of("test.Second"), PackageState::Queued);

    packages.complete_current_job(Ok(None), &mut progress);
    assert_eq!(packages.state_of("test.First"), PackageState::Installed);
    assert_eq!(packages.state_of("test.Second"), PackageState::Installing);

    packages.complete_current_job(Ok(None), &mut progress);
    assert_eq!(packages.state_of("test.Second"), PackageState::Installed);
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationResetUiTests::thePopupSaysWhyListsTheMoveAndReinstalls
#[test]
fn the_popup_says_why_lists_the_move_and_reinstalls() {
    let dir = temp_dir("reset-moved");
    let reset = AutomationReset {
        outcome: AutomationResetOutcome::Moved,
        backup: dir.join("automation-backup-2026-11-12"),
        moved: vec!["Hello".into(), "custom.lua".into()],
        reason: String::new(),
    };
    let plan = ReinstallPlan {
        queued: vec![BackupScript {
            namespace: "test.Hello".into(),
            name: "Hello".into(),
            feed: "https://example.invalid/feed.json".into(),
        }],
        built_in: Vec::new(),
    };
    let mut popup = AutomationResetPopupController::from_reset(&reset, Some(&plan));
    assert!(popup.is_visible());
    assert!(!popup.is_failed());
    assert_eq!(popup.title(), "Automation folder reset");
    assert!(popup.body().contains("built into HikariSub"));
    assert!(popup.moved_files().iter().any(|f| f == "Hello"));
    assert!(popup.moved_files().iter().any(|f| f == "custom.lua"));
    assert!(popup.show_reinstall_button());
    assert_eq!(popup.reinstall_button_label(), "Reinstall 1 script");

    let mut progress = AutomationProgressController::new();
    let mut packages =
        ScriptPackagesController::new(&dir, vec![test_package("test.Hello", "Hello")]);
    assert_eq!(popup.queue_reinstall(&mut packages, &mut progress), 1);
    packages.complete_current_job(Ok(None), &mut progress);
    popup.sync_from_packages(&packages);
    assert_eq!(popup.reinstall_rows()[0].state, PackageState::Installed);
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationResetUiTests::withNothingToReinstallTheButtonIsHidden
#[test]
fn with_nothing_to_reinstall_the_button_is_hidden() {
    let reset = AutomationReset {
        outcome: AutomationResetOutcome::Moved,
        backup: PathBuf::from("/tmp/backup"),
        moved: Vec::new(),
        reason: String::new(),
    };
    let plan = ReinstallPlan::default();
    let popup = AutomationResetPopupController::from_reset(&reset, Some(&plan));
    assert!(popup.is_visible());
    assert!(!popup.show_reinstall_button());
}

// parity: AutomationResetUiTests::aFailedResetSaysWhy
#[test]
fn a_failed_reset_says_why() {
    let reset = AutomationReset {
        outcome: AutomationResetOutcome::Failed,
        backup: PathBuf::new(),
        moved: Vec::new(),
        reason: "permission denied".into(),
    };
    let popup = AutomationResetPopupController::from_reset(&reset, None);
    assert!(popup.is_visible());
    assert!(popup.is_failed());
    assert_eq!(popup.title(), "Automation folder not reset");
    assert!(popup.body().contains("permission denied"));
    assert!(!popup.show_reinstall_button());
}

// parity: AutomationResetUiTests::noResetNoPopup
#[test]
fn no_reset_no_popup() {
    let reset = AutomationReset::default();
    let popup = AutomationResetPopupController::from_reset(&reset, None);
    assert!(!popup.is_visible());
}

// parity: AutomationProgressTests::aShortRunShowsOnlyTheNotice
#[test]
fn a_short_run_shows_only_the_notice() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(1_000);
    let id = p.begin_run("Quick", "progress-fixture.lua", "episode.ass");
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.advance_ms(200);
    p.finish_run(MacroFinishKind::Applied, "");
    assert_eq!(p.card_state(), ProgressCardState::Hidden);
    assert_eq!(p.run(id).unwrap().state, "applied");
    assert!(p.run(id).unwrap().lines.is_empty());
}

// parity: AutomationProgressTests::theMacrosOwnSecondOpensTheCard
#[test]
fn the_macros_own_second_opens_the_card() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(300);
    let id = p.begin_run("Busy", "progress-fixture.lua", "episode.ass");
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.advance_ms(300);
    assert_eq!(p.card_state(), ProgressCardState::Running);
    p.set_progress(45.0);
    p.set_task("Working");
    assert!(p.progress_known());
    assert_eq!(p.task(), "Working");
    p.cancel_run();
    assert!(p.cancelling());
    p.finish_run(MacroFinishKind::Cancelled, "");
    assert!(!p.cancelling());
    assert_eq!(p.card_state(), ProgressCardState::Cancelled);
    assert_eq!(p.run(id).unwrap().state, "cancelled");
}

// parity: AutomationProgressTests::outputOpensTheCardAtOnce
#[test]
fn output_opens_the_card_at_once() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(60_000);
    let id = p.begin_run("Talk", "progress-fixture.lua", "episode.ass");
    p.log_output("started\n", RunLineLevel::Debug(2));
    assert_eq!(p.card_state(), ProgressCardState::Running);
    p.cancel_run();
    p.finish_run(MacroFinishKind::Cancelled, "");
    assert_eq!(p.card_state(), ProgressCardState::Cancelled);
    let texts: Vec<&str> = p
        .run(id)
        .unwrap()
        .lines
        .iter()
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(
        texts,
        vec!["started", "The macro was cancelled; nothing was changed."]
    );
}

// parity: AutomationProgressTests::theLevelFilterIsAThreshold
#[test]
fn the_level_filter_is_a_threshold() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(60_000);
    let id = p.begin_run("Levels", "progress-fixture.lua", "episode.ass");
    p.log_output("level 0\n", RunLineLevel::Debug(0));
    p.log_output("level 1\n", RunLineLevel::Debug(1));
    p.log_output("level 2\n", RunLineLevel::Debug(2));
    p.log_output("level 3\n", RunLineLevel::Debug(3));
    p.log_output("no level\n", RunLineLevel::Unlevelled);
    p.log_output("first part, ", RunLineLevel::Unlevelled);
    p.log_output("second part\n", RunLineLevel::Unlevelled);
    p.finish_run(MacroFinishKind::Applied, "");
    assert_eq!(p.card_state(), ProgressCardState::Applied);

    let all = p.filtered_lines(id, 5, "");
    assert_eq!(all.count(), 6);
    assert_eq!(all.total(p.runs()), 6);

    let limit1 = p.filtered_lines(id, 1, "");
    assert_eq!(limit1.count(), 4);
    let limit0 = p.filtered_lines(id, 0, "");
    assert_eq!(limit0.count(), 3);
    let search = p.filtered_lines(id, 5, "PART");
    assert_eq!(search.count(), 1);
}

// parity: AutomationProgressTests::anErrorKeepsTheLog
#[test]
fn an_error_keeps_the_log() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(60_000);
    let id = p.begin_run("Fail", "progress-fixture.lua", "episode.ass");
    p.log_output("about to fail\n", RunLineLevel::Debug(1));
    p.finish_run(MacroFinishKind::Failed, "boom");
    assert_eq!(p.card_state(), ProgressCardState::Failed);
    assert!(p.card_text().contains("boom"));
    assert_eq!(p.run(id).unwrap().state, "failed");
    assert_eq!(p.run(id).unwrap().lines[1].level, RunLineLevel::HostError);
    let lvl0 = p.filtered_lines(id, 0, "");
    assert!(lvl0.count() >= 1);
}

// parity: AutomationProgressTests::clearingTheRunsTakesItsCard
#[test]
fn clearing_the_runs_takes_its_card() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(60_000);
    p.begin_run("Fail", "progress-fixture.lua", "episode.ass");
    p.finish_run(MacroFinishKind::Failed, "boom");
    assert_eq!(p.card_state(), ProgressCardState::Failed);
    p.clear_runs();
    assert_eq!(p.card_state(), ProgressCardState::Hidden);

    p.begin_run("Talk then wait", "progress-fixture.lua", "episode.ass");
    p.log_output("hi\n", RunLineLevel::Unlevelled);
    assert_eq!(p.card_state(), ProgressCardState::Running);
    p.clear_runs();
    assert_eq!(p.card_state(), ProgressCardState::Running);
}

// parity: AutomationProgressTests::aMacroThatIsNotValidFails
#[test]
fn a_macro_that_is_not_valid_fails() {
    let mut p = AutomationProgressController::new();
    p.begin_run("Never", "progress-fixture.lua", "episode.ass");
    p.finish_run(MacroFinishKind::ValidationRefused, "");
    assert_eq!(p.card_state(), ProgressCardState::Failed);
    assert_eq!(
        p.card_text(),
        "Its validation did not let it run; nothing was changed."
    );
}

// parity: AutomationProgressTests::dialogTimeDoesNotCount
#[test]
fn dialog_time_does_not_count() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(300);
    p.begin_run("Ask", "progress-fixture.lua", "episode.ass");
    p.enter_dialog();
    p.advance_ms(800);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.leave_dialog();
    p.finish_run(MacroFinishKind::Applied, "");
    assert_eq!(p.card_state(), ProgressCardState::Hidden);
}

// parity: AutomationProgressTests::theSecondResumesAfterADialog
#[test]
fn the_second_resumes_after_a_dialog() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(1_000);
    p.begin_run("Work, ask, work", "progress-fixture.lua", "episode.ass");
    p.advance_ms(400);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.enter_dialog();
    p.advance_ms(5_000);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.leave_dialog();
    p.advance_ms(500);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.advance_ms(100);
    assert_eq!(p.card_state(), ProgressCardState::Running);
}

// parity: AutomationProgressTests::anEmptyWriteLeavesNoCard
#[test]
fn an_empty_write_leaves_no_card() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(60_000);
    p.begin_run("Silent", "progress-fixture.lua", "episode.ass");
    p.log_output("", RunLineLevel::Unlevelled);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.finish_run(MacroFinishKind::Applied, "");
    assert_eq!(p.card_state(), ProgressCardState::Hidden);
}

// parity: AutomationProgressTests::validationTimeDoesNotCount
#[test]
fn validation_time_does_not_count() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(300);
    p.begin_run("Slow validate", "progress-fixture.lua", "episode.ass");
    p.enter_validation();
    p.advance_ms(2_000);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.leave_validation();
    p.advance_ms(100);
    assert_eq!(p.card_state(), ProgressCardState::Notice);
    p.finish_run(MacroFinishKind::Applied, "");
    assert_eq!(p.card_state(), ProgressCardState::Hidden);
}

// parity: AutomationProgressTests::cancellingDuringValidationOpensTheCard
#[test]
fn cancelling_during_validation_opens_the_card() {
    let mut p = AutomationProgressController::new();
    p.set_card_delay_ms(60_000);
    p.begin_run("Slow validate", "progress-fixture.lua", "episode.ass");
    p.enter_validation();
    p.cancel_run();
    assert_eq!(p.card_state(), ProgressCardState::Running);
    p.finish_run(MacroFinishKind::Cancelled, "");
    assert_eq!(p.card_state(), ProgressCardState::Cancelled);
}

// parity: AutomationProgressTests::aFirstProgressOfZeroIsKnown
#[test]
fn a_first_progress_of_zero_is_known() {
    let mut p = AutomationProgressController::new();
    p.begin_run("Zero", "progress-fixture.lua", "episode.ass");
    assert!(!p.progress_known());
    p.set_progress(0.0);
    assert!(p.progress_known());
    assert_eq!(p.progress_percent(), 0.0);
}

// parity: AutomationProgressTests::aTaskIsBounded
#[test]
fn a_task_is_bounded() {
    let mut p = AutomationProgressController::new();
    p.begin_run("Long task", "progress-fixture.lua", "episode.ass");
    let huge = "x".repeat(MAX_TASK_CHARS + 500);
    p.set_task(&huge);
    assert_eq!(p.task().chars().count(), MAX_TASK_CHARS);
}

// parity: AutomationProgressTests::runsKeepTheLastTwenty
#[test]
fn runs_keep_the_last_twenty() {
    let mut p = AutomationProgressController::new();
    for i in 0..25 {
        p.begin_run(&format!("Run {i}"), "script.lua", "ep.ass");
        p.finish_run(MacroFinishKind::Applied, "");
    }
    assert_eq!(p.runs().count(), AutomationRuns::KEPT);
}

// parity: AutomationProgressTests::aClosedDocumentSaysWhy
#[test]
fn a_closed_document_says_why() {
    let mut p = AutomationProgressController::new();
    p.begin_run("Slow", "progress-fixture.lua", "episode.ass");
    p.finish_run(MacroFinishKind::DocumentClosed, "");
    assert_eq!(p.card_state(), ProgressCardState::Failed);
    assert_eq!(
        p.card_text(),
        "Its document was closed while the macro ran; nothing was changed."
    );
}

fn sample_hotkey_registry() -> AutomationRegistry {
    let mut reg = AutomationRegistry::new();
    reg.set_script(RegisteredScript {
        path: "/autoload/macro-1-edgeblur.lua".into(),
        sha256: "sha-edge".into(),
        macros: vec!["Add edgeblur".into()],
    });
    reg.set_script(RegisteredScript {
        path: "/fixtures/shell-fixture.lua".into(),
        sha256: "sha-shell".into(),
        macros: vec!["Prefix from dialog".into(), "Wait for cancel".into()],
    });
    reg
}

// parity: AutomationHotkeysUiTests::mapPersistAndRun
#[test]
fn map_persist_and_run() {
    let dir = temp_dir("hk-persist");
    let edgeblur = "Script macro-1-edgeblur.lua-0";
    let prefix = "Script shell-fixture.lua-0";
    let wait = "Script shell-fixture.lua-1";

    {
        let mut hk = AutomationHotkeysController::new(Settings::new(FileStorage::open(&dir)));
        hk.set_registry(sample_hotkey_registry());
        assert!(
            hk.map_macro(prefix, "Ctrl-Shift-J", false)
                .holders
                .is_empty()
        );
        assert_eq!(hk.keys_of(prefix), "Ctrl+Shift+J");
        assert_eq!(hk.shortcuts().len(), 1);

        let conflict = hk.map_macro(edgeblur, "Ctrl-Shift-J", true);
        assert!(!conflict.holders.is_empty());
        assert_eq!(hk.keys_of(prefix), "");
        assert_eq!(hk.keys_of(edgeblur), "Ctrl+Shift+J");
        assert_eq!(
            hk.holders_of("Ctrl-Shift-J", Some(prefix)),
            vec!["Add edgeblur"]
        );
        assert_eq!(hk.global_holder("Ctrl+S"), "Save");
        assert_eq!(hk.global_holder("Ctrl+Shift+J"), "");

        hk.map_macro(edgeblur, "Ctrl-Shift-Y", false);
        hk.replace_committed(&[(edgeblur, "Ctrl+Shift+Y"), ("Script gone.lua-0", "F8")]);
        hk.save();
        assert_eq!(hk.shortcuts().len(), 1);
        hk.map_macro(wait, "Ctrl-Alt-Q", false);
        assert_eq!(hk.keys_of(wait), "Ctrl+Alt+Q");
        hk.clear_keys(wait);
        assert_eq!(hk.keys_of(wait), "");
        assert!(hk.settings_mut().storage_mut().flush());
    }

    let mut again = AutomationHotkeysController::new(Settings::new(FileStorage::open(&dir)));
    again.set_registry(sample_hotkey_registry());
    assert_eq!(again.shortcuts().len(), 1);
    assert_eq!(again.keys_of(edgeblur), "Ctrl+Shift+Y");
    assert_eq!(
        again.resolve_macro_for_accel("Ctrl-Shift-Y").unwrap().name,
        "Add edgeblur"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// parity: AutomationHotkeysUiTests::rerecordingAChangedMacroBindsItAgain
#[test]
fn rerecording_a_changed_macro_binds_it_again() {
    let edgeblur = "Script macro-1-edgeblur.lua-0";
    let prefix = "Script shell-fixture.lua-0";
    let wait = "Script shell-fixture.lua-1";

    let mut settings = Settings::new(MemoryStorage::default());
    let _ = settings.set(
        ids::SHORTCUTS_AUTOMATION_MACROS,
        vec![
            format!("{prefix}\tCtrl+Alt+M\tOld name\tsha-shell"),
            format!("{wait}\tCtrl+Alt+L\tWait for cancel\told-sha"),
            format!("{edgeblur}\tCtrl+Alt+E\tAdd edgeblur\tearlier"),
        ],
    );
    let mut hk = AutomationHotkeysController::new(settings);
    hk.set_registry(sample_hotkey_registry());

    assert!(
        hk.missing()
            .iter()
            .any(|m| m.legacy_name == prefix && m.problem == "The script or its macro changed")
    );
    assert!(hk.shortcuts().is_empty());

    hk.map_macro(prefix, "Ctrl-Alt-M", false);
    assert_eq!(hk.keys_of(prefix), "Ctrl+Alt+M");
    let before = hk.committed_count();
    hk.map_macro(wait, "Ctrl-Alt-L", false);
    assert_eq!(hk.committed_count(), before + 1);
    hk.map_macro(wait, "Ctrl-Alt-L", false);
    assert_eq!(hk.committed_count(), before + 1);

    hk.begin_options();
    hk.options_map(edgeblur, "Ctrl-Alt-E");
    hk.commit_options();
    assert_eq!(hk.keys_of(edgeblur), "Ctrl+Alt+E");
    assert!(hk.missing().is_empty());
    assert_eq!(hk.shortcuts().len(), 3);

    hk.begin_options();
    hk.options_reset_defaults();
    let listed: Vec<String> = hk
        .options_rows()
        .into_iter()
        .map(|r| format!("{} = {}", r.macro_name, r.accel))
        .collect();
    assert!(listed.contains(&"Add edgeblur = ".to_owned()));
}

// parity: AutomationHotkeysUiTests::aMacroRegisteredWhileSettingsIsOpenIsListed
#[test]
fn a_macro_registered_while_settings_is_open_is_listed() {
    let mut hk = AutomationHotkeysController::default();
    let mut reg = AutomationRegistry::new();
    reg.set_script(RegisteredScript {
        path: "/autoload/macro-1-edgeblur.lua".into(),
        sha256: "sha1".into(),
        macros: vec!["Add edgeblur".into()],
    });
    hk.set_registry(reg.clone());
    hk.begin_options();
    assert_eq!(hk.options_rows().len(), 1);
    hk.options_map("Script macro-1-edgeblur.lua-0", "Ctrl-Alt-E");

    reg.set_script(RegisteredScript {
        path: "/fixtures/shell-fixture.lua".into(),
        sha256: "sha2".into(),
        macros: vec!["Prefix from dialog".into(), "Wait for cancel".into()],
    });
    hk.set_registry(reg);
    let rows = hk.options_rows();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter()
            .find(|r| r.macro_name == "Add edgeblur")
            .unwrap()
            .accel,
        "Ctrl-Alt-E"
    );
    hk.options_map("Script shell-fixture.lua-1", "Ctrl-Alt-W");
    hk.commit_options();
    assert_eq!(hk.keys_of("Script macro-1-edgeblur.lua-0"), "Ctrl+Alt+E");
    assert_eq!(hk.keys_of("Script shell-fixture.lua-1"), "Ctrl+Alt+W");
}

// parity: AutomationHotkeysUiTests::aBoundMacroLoadedWhileSettingsIsOpenResolves
#[test]
fn a_bound_macro_loaded_while_settings_is_open_resolves() {
    let edgeblur = "Script macro-1-edgeblur.lua-0";
    let mut hk = AutomationHotkeysController::default();
    hk.replace_committed(&[(edgeblur, "Ctrl+Alt+E")]);
    hk.begin_options();
    assert_eq!(hk.missing().len(), 1);

    hk.set_registry(sample_hotkey_registry());
    let row = hk
        .options_rows()
        .into_iter()
        .find(|r| r.legacy_name == edgeblur)
        .expect("resolved row");
    assert_eq!(row.macro_name, "Add edgeblur");
    assert!(hikari_hotkeys::same_chord(&row.accel, "Ctrl-Alt-E"));
    assert!(hk.missing().is_empty());
}

// parity: AutomationHotkeysUiTests::aSearchFindsAMacroLoadedWhileSettingsIsOpen
#[test]
fn a_search_finds_a_macro_loaded_while_settings_is_open() {
    let mut hk = AutomationHotkeysController::default();
    hk.begin_options();
    hk.set_options_search("edgeblur");
    assert!(hk.options_rows().is_empty());

    hk.set_registry(sample_hotkey_registry());
    let rows = hk.options_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].macro_name, "Add edgeblur");
}

// parity: AutomationHotkeysUiTests::aMacroUnloadedWhileSettingsIsOpenLeavesTheList
#[test]
fn a_macro_unloaded_while_settings_is_open_leaves_the_list() {
    let mut hk = AutomationHotkeysController::default();
    let mut reg = sample_hotkey_registry();
    hk.set_registry(reg.clone());
    hk.begin_options();
    assert_eq!(hk.options_rows().len(), 3);

    reg.remove_script("/autoload/macro-1-edgeblur.lua");
    hk.set_registry(reg);
    assert_eq!(hk.options_rows().len(), 2);
    assert!(
        hk.options_rows()
            .iter()
            .all(|r| r.macro_name != "Add edgeblur")
    );
}

// parity: AutomationHotkeysUiTests::aNameTwoScriptsShareTakesNoKeysInSettings
#[test]
fn a_name_two_scripts_share_takes_no_keys_in_settings() {
    let mut hk = AutomationHotkeysController::default();
    let mut reg = AutomationRegistry::new();
    reg.set_script(RegisteredScript {
        path: "/dir-a/dup.lua".into(),
        sha256: "a".into(),
        macros: vec!["Dup macro".into()],
    });
    reg.set_script(RegisteredScript {
        path: "/dir-b/dup.lua".into(),
        sha256: "b".into(),
        macros: vec!["Dup macro".into()],
    });
    hk.set_registry(reg);
    hk.begin_options();
    for row in hk.options_rows() {
        assert!(!row.assignable);
        assert!(row.note.contains("Several loaded scripts"));
    }
    hk.options_map("Script dup.lua-0", "Ctrl-Alt-D");
    hk.commit_options();
    assert!(hk.keys_of("Script dup.lua-0").is_empty());
}

// parity: AutomationHotkeysUiTests::aMacroOnAltF4SaysCloseWindowTakesIt
#[test]
fn a_macro_on_alt_f4_says_close_window_takes_it() {
    let mut hk = AutomationHotkeysController::default();
    hk.set_registry(sample_hotkey_registry());
    let info = hk.check_conflict("Script macro-1-edgeblur.lua-0", "Alt-F4");
    assert!(info.blocked_by_close_window);
    assert!(info.holders.iter().any(|h| h == "Close Window"));
    assert!(info.warning.contains("Close Window"));
}

// parity: AutomationHotkeysUiTests::retiredWindowAudioBindingIsDropped
#[test]
fn retired_window_audio_binding_is_dropped() {
    let kept = AutomationHotkeysController::<MemoryStorage>::drop_retired_bindings(vec![
        (5015, "Ctrl-1".into()),
        (5022, "Ctrl-2".into()),
        (5100, "Ctrl-O".into()),
    ]);
    assert_eq!(kept, vec![(5100, "Ctrl-O".into())]);
}

// parity: AutomationHotkeysUiTests::legacyImportAddsOnlyWhatIsFree
#[test]
fn legacy_import_adds_only_what_is_free() {
    let mut hk = AutomationHotkeysController::default();
    hk.set_registry(sample_hotkey_registry());
    hk.map_macro("Script macro-1-edgeblur.lua-0", "Ctrl-Shift-K", false);

    let ini = "\
[Global]
Script shell-fixture.lua-0=Ctrl-S
Script shell-fixture.lua-1=Ctrl-Shift-K
Script extra.lua-0=Ctrl-Alt-P
";
    let imported = hk.import_legacy_script_hotkeys(ini);
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].legacy_name, "Script extra.lua-0");
}

// parity: AutomationHotkeysUiTests::settingsHotkeysPageImportsLegacyScripts
#[test]
fn settings_hotkeys_page_imports_legacy_scripts() {
    let mut hk = AutomationHotkeysController::default();
    hk.set_registry(sample_hotkey_registry());
    let ini = "\
[Global]
Script macro-1-edgeblur.lua-0=Ctrl-Alt-Shift-B
";
    let imported = hk.import_legacy_script_hotkeys(ini);
    assert_eq!(imported.len(), 1);
    assert_eq!(
        hk.keys_of("Script macro-1-edgeblur.lua-0"),
        "Ctrl+Alt+Shift+B"
    );
}

// parity: AutomationServicesUiTests::clipboardRoundTrips
#[test]
fn clipboard_round_trips() {
    let mut clipboard = AutomationClipboardPort::new();
    assert!(clipboard.set_text("zażółć"));
    assert_eq!(clipboard.host_text(), "zażółć");
    clipboard.set_host_text("from the app");
    assert_eq!(clipboard.text(), "from the app");
}

// parity: AutomationServicesUiTests::clipboardThroughTheHelper
#[test]
fn clipboard_through_the_helper() {
    let mut clipboard = AutomationClipboardPort::new();
    let shared = clipboard.shared_buffer();
    let mut router = AutomationServiceRouter::new();
    router.set_clipboard(Some(&mut clipboard));

    let set_reply = Arc::new(Mutex::new(None));
    let set_cb = Arc::clone(&set_reply);
    router.handle(
        &HostServiceRequest {
            service: HostService::ClipboardSet,
            strings: vec!["copied".into()],
            ..Default::default()
        },
        Box::new(move |r| *set_cb.lock().unwrap() = Some(r)),
    );
    assert_eq!(
        set_reply.lock().unwrap().as_ref().unwrap().integers,
        vec![1]
    );
    assert_eq!(*shared.lock().unwrap(), "copied");

    let get_reply = Arc::new(Mutex::new(None));
    let get_cb = Arc::clone(&get_reply);
    router.handle(
        &HostServiceRequest {
            service: HostService::ClipboardGet,
            ..Default::default()
        },
        Box::new(move |r| *get_cb.lock().unwrap() = Some(r)),
    );
    assert_eq!(
        get_reply.lock().unwrap().as_ref().unwrap().strings,
        vec!["copied".to_owned()]
    );
}

// parity: AutomationServicesUiTests::textExtentsFollowTheLegacyScaling
#[test]
fn text_extents_follow_the_legacy_scaling() {
    let mut measure = ScaledTextMeasurePort::new();
    let plain = measure
        .measure(&style_fields("Titillium Web", "100", "100", "0"), "Hello")
        .unwrap();
    assert!(plain.width > 0.0 && plain.height > 0.0 && plain.descent > 0.0);

    let empty = measure
        .measure(&style_fields("Titillium Web", "100", "100", "0"), "")
        .unwrap();
    assert_eq!(empty.width, 0.0);
    assert_eq!(empty.height, 0.0);

    let wide = measure
        .measure(&style_fields("Titillium Web", "200", "50", "0"), "Hello")
        .unwrap();
    assert!((wide.width - plain.width * 2.0).abs() < 1e-6);
    assert!((wide.height - plain.height * 0.5).abs() < 1e-6);

    let spaced = measure
        .measure(&style_fields("Titillium Web", "100", "100", "5"), "Hello")
        .unwrap();
    assert!((spaced.width - (plain.width + 20.0)).abs() < 1e-6);
}

// parity: AutomationServicesUiTests::textExtentsAgainstTheLegacyLinuxMeasure
#[test]
fn text_extents_against_the_legacy_linux_measure() {
    let mut measure = ScaledTextMeasurePort::new();
    let s1 = measure
        .measure(&style_fields("DejaVu Sans", "40", "100", "0"), "Subtitle")
        .unwrap();
    let s2 = measure
        .measure(&style_fields("DejaVu Sans", "150", "125", "2"), "Subtitle")
        .unwrap();
    assert!(s1.height > 0.0 && s1.descent > 0.0);
    assert!((s2.height - s1.height * 1.25).abs() < 1e-6);
    assert!(s2.width > s1.width);
    assert_eq!(s1.ext_lead, 0.0);
}

// parity: AutomationServicesUiTests::textExtentsOfAFaceAddedAfterAMeasure
#[test]
fn text_extents_of_a_face_added_after_a_measure() {
    let mut measure = ScaledTextMeasurePort::new();
    let mut st = style_fields("OCRA", "100", "100", "0");
    st[2] = "60".into();
    let before = measure.measure(&st, "Hello world").unwrap();
    measure.register_face(
        "OCRA",
        FontFaceMetrics {
            advance_ratio: 0.72,
            descent_ratio: 0.25,
            ext_lead_ratio: 0.0,
        },
    );
    let after = measure.measure(&st, "Hello world").unwrap();
    assert_eq!(after.height, 60.0);
    assert!((after.width - before.width).abs() > 1.0);
}

// parity: AutomationServicesUiTests::wildcardsBecomeNameFilters
#[test]
fn wildcards_become_name_filters() {
    assert_eq!(
        name_filters_of("Text files (*.txt)|*.txt|All files|*.*;*"),
        vec!["Text files (*.txt)", "All files (*.* *)"]
    );
    assert!(name_filters_of("").is_empty());
}

// parity: AutomationServicesUiTests::pickerAnswersOnceAndDropsAfterWithdraw
#[test]
fn picker_answers_once_and_drops_after_withdraw() {
    let mut picker = AutomationFilePickerController::new();
    let answers: Arc<Mutex<Vec<Option<Vec<String>>>>> = Arc::new(Mutex::new(Vec::new()));
    let push = |slot: Arc<Mutex<Vec<Option<Vec<String>>>>>| {
        Box::new(move |a: Option<Vec<String>>| slot.lock().unwrap().push(a))
    };

    let req = FilePickerRequest {
        mode: FilePickerMode::OpenMultiple,
        title: "Pick".into(),
        dir: "/tmp".into(),
        file: "a.txt".into(),
        wildcard: "Text|*.txt".into(),
        ..Default::default()
    };
    picker.pick(req.clone(), push(Arc::clone(&answers)));
    assert!(picker.is_open());
    assert!(picker.is_multiple());
    assert_eq!(picker.title(), "Pick");
    assert_eq!(picker.folder(), PathBuf::from("/tmp"));
    assert_eq!(picker.name_filters(), vec!["Text (*.txt)"]);

    picker.accept(vec![PathBuf::from("/tmp/b.txt")]);
    picker.accept(vec![PathBuf::from("/tmp/b.txt")]);
    assert_eq!(answers.lock().unwrap().len(), 1);
    assert_eq!(
        answers.lock().unwrap()[0],
        Some(vec!["/tmp/b.txt".to_owned()])
    );

    picker.pick(req.clone(), push(Arc::clone(&answers)));
    picker.reject();
    assert_eq!(answers.lock().unwrap().len(), 2);
    assert_eq!(answers.lock().unwrap()[1], None);

    picker.pick(req, push(Arc::clone(&answers)));
    picker.withdraw();
    assert!(!picker.is_open());
    picker.accept(vec![PathBuf::from("/tmp/b.txt")]);
    assert_eq!(answers.lock().unwrap().len(), 2);
}

// parity: AutomationServicesUiTests::qmlPickerAcceptsTheChosenFile
#[test]
fn gpui_picker_accepts_the_chosen_file() {
    let mut picker = AutomationFilePickerController::new();
    let chosen: Arc<Mutex<Option<Vec<String>>>> = Arc::new(Mutex::new(None));
    let cb = Arc::clone(&chosen);
    picker.pick(
        FilePickerRequest {
            mode: FilePickerMode::Open,
            title: "Choose subtitle".into(),
            dir: "/tmp".into(),
            file: "ep.ass".into(),
            wildcard: "ASS|*.ass".into(),
            ..Default::default()
        },
        Box::new(move |res| *cb.lock().unwrap() = res),
    );
    picker.accept(vec![PathBuf::from("/tmp/ep.ass")]);
    assert!(!picker.is_open());
    assert_eq!(
        *chosen.lock().unwrap(),
        Some(vec!["/tmp/ep.ass".to_owned()])
    );
}

#[test]
fn package_manager_bounds_config_reads_and_guards_uninstall_paths() {
    let dir = temp_dir("pkg-fs-guards");
    let config_dir = dir.join("config");
    let autoload_dir = dir.join("automation").join("autoload");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::create_dir_all(&autoload_dir).unwrap();

    let oversized = config_dir.join("oversized.json");
    let mut payload = vec![b' '; 4 * 1024 * 1024 + 32];
    payload[0] = b'{';
    *payload.last_mut().unwrap() = b'}';
    std::fs::write(&oversized, payload).unwrap();
    assert!(dependency_control_scripts(&oversized).is_empty());

    let outside = dir.join("keep-outside.lua");
    std::fs::write(&outside, "-- keep").unwrap();
    let mut packages = ScriptPackagesController::new(dir.clone(), recommended_scripts());
    let mut progress = AutomationProgressController::new();
    let ns = recommended_scripts()[0].namespace.clone();
    assert!(packages.install(&ns, &mut progress));
    packages.complete_current_job(Ok(Some(outside.clone())), &mut progress);
    assert!(packages.uninstall(&ns, &mut progress));
    packages.complete_current_job(Ok(None), &mut progress);
    assert!(outside.exists());

    #[cfg(unix)]
    {
        let real_cfg = config_dir.join("real.json");
        std::fs::write(&real_cfg, r#"{"macros":{"a.b":{}}}"#).unwrap();
        let cfg_link = config_dir.join("link.json");
        std::os::unix::fs::symlink(&real_cfg, &cfg_link).unwrap();
        assert!(dependency_control_scripts(&cfg_link).is_empty());

        let file_name = &recommended_scripts()[0].file_name;
        let auto_link = autoload_dir.join(file_name);
        std::os::unix::fs::symlink(&outside, &auto_link).unwrap();
        packages.refresh();
        assert_eq!(packages.state_of(&ns), PackageState::Install);
    }

    let _ = std::fs::remove_dir_all(&dir);
}
