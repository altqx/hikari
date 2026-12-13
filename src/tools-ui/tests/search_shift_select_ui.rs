#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;

use common::{open_ass_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, BorrowAppContext as _, TestAppContext};
use hikari_document::Selection;
use hikari_seams::{EditorField, Timecodes, VideoMetadata};
use hikari_settings::{SettingsStorage as _, WindowId, find_setting};
use hikari_shell::{CommandRegistry, MenuItem, default_menu_bar};
use hikari_tools::centered_time;
use hikari_tools::find_replace::{FindAnswer, FindField, FindLines, FindScope};
use hikari_tools::select_lines::{
    SelectAction, SelectField, SelectLinesSettings, SelectMatch, SelectMode,
};
use hikari_tools::timebase::LegacyTimebase;
use hikari_tools_ui::{
    FindReplacePanelView, SHIFT_TIMES_HOTKEY_COMMAND_ID, SelectLinesDialogView,
    ShiftTimesPanelView, ShiftTimesStateGlobal, TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID,
    run_shift_command, select_line_from_video, select_lines_visible_on_video,
};
use serde_json::Value;

const K_EPISODE: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
";

fn menu_contains_command(items: &[MenuItem], target: &str) -> bool {
    for item in items {
        match item {
            MenuItem::Command { command_id, .. } if command_id.as_ref() == target => return true,
            MenuItem::Submenu { items, .. } if menu_contains_command(items, target) => return true,
            _ => {}
        }
    }
    false
}

// parity: ShellTest::shiftTimesRunsFromItsHotkeyWithoutAMenuItem
#[gpui::test]
fn shift_times_runs_from_its_hotkey_without_a_menu_item(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-hotkey");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");

        let menu = default_menu_bar();
        assert!(
            !menu
                .menus
                .iter()
                .any(|m| menu_contains_command(&m.items, SHIFT_TIMES_HOTKEY_COMMAND_ID))
        );

        cx.update_global::<ShiftTimesStateGlobal, _>(|state, _| {
            state.settings.which_times = 1;
            state.settings.time_ms = 2000;
            state.settings.forward = true;
        });

        let steps_before = session_entity.read(cx).history_steps().len();
        let res =
            CommandRegistry::dispatch_global(SHIFT_TIMES_HOTKEY_COMMAND_ID, &Value::Null, None, cx);
        assert!(res.is_ok());
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Shift times"
        );

        let pp = CommandRegistry::dispatch_global(
            TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID,
            &Value::Null,
            None,
            cx,
        );
        assert!(pp.is_ok());
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
    });
}

// parity: ShellTest::shiftTimesPanelPreviewsAndShiftsInOneStep
#[gpui::test]
fn shift_times_panel_previews_and_shifts_in_one_step(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-panel");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                Some(env.media.clone()),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            assert!(!p.is_open());
            p.open_shift(cx);
            assert!(p.is_open());
            assert_eq!(p.shift_settings(cx).time_ms, 2000);
            assert!(!p.shift_settings(cx).forward);
            p.update_shift_settings(|s| s.forward = true, cx);
            assert!(p.set_time_text("0:00:01.50", cx));
            assert_eq!(p.shift_settings(cx).time_ms, 1500);

            let plan = p.preview_plan(cx).expect("plan");
            assert_eq!(plan.lines.iter().filter(|l| l.changed()).count(), 2);
            assert_eq!(p.preview_status_text(cx), "Changes 2 line(s)");
            assert_eq!(p.apply_button_text(cx), "Shift 2 line(s)");
            assert_eq!(plan.lines[0].start_before, 1000);
            assert_eq!(plan.lines[0].start, 2500);
        });

        let ms = |cx: &gpui::App, row: usize, start: bool| -> i64 {
            let doc = session_entity.read(cx).document();
            let line = doc.lines().nth(row).unwrap();
            let t = if start {
                line.start.value
            } else {
                line.end.value
            };
            t.microseconds() / 1000
        };
        assert_eq!(ms(cx, 0, true), 1000);
        let steps_before = session_entity.read(cx).history_steps().len();

        panel.update(cx, |p, cx| assert!(p.apply(cx).is_ok()));
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Shift times"
        );
        assert_eq!(ms(cx, 0, true), 2500);
        assert_eq!(ms(cx, 1, false), 5500);

        assert!(session_entity.update(cx, |doc, cx| doc.undo(cx)));
        assert_eq!(ms(cx, 0, true), 1000);
        assert!(session_entity.read(cx).can_redo());

        panel.update(cx, |p, cx| {
            p.update_shift_settings(|s| s.which_times = 1, cx);
            assert!(p.apply(cx).is_ok());
        });
        assert_eq!(ms(cx, 0, true), 2500);
        assert_eq!(ms(cx, 0, false), 2000);
    });
}

// parity: ShellTest::shiftTimesPanelShowsTheTargetForToVideo
#[gpui::test]
fn shift_times_panel_shows_the_target_for_to_video(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-video");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                Some(env.media.clone()),
                cx,
            )
        });
        assert!(!panel.read(cx).video_target_enabled(cx));

        env.media.update(cx, |m, cx| {
            m.set_video(
                None,
                VideoMetadata {
                    width: 1920,
                    height: 1080,
                    frame_count: 500,
                    duration_ms: 20_000,
                    ..VideoMetadata::default()
                },
                Timecodes::cfr(25, 1, 500),
                vec![0, 50, 100],
                cx,
            );
            m.set_current_frame(Some(25), cx);
        });

        panel.update(cx, |p, cx| {
            assert!(p.video_target_enabled(cx));
            p.update_shift_settings(
                |s| {
                    s.time_ms = 0;
                    s.move_to_video_time = true;
                },
                cx,
            );
            let label = p.video_target_label(cx).expect("video target");
            assert!(label.starts_with("To the video at "), "got {label}");
        });
    });
}

// parity: ShellTest::shiftPresetsSaveApplyRenameAndDelete
#[gpui::test]
fn shift_presets_save_apply_rename_and_delete(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-presets");
    cx.update(|cx| {
        let _env = setup_env(cx, dir.join("styles"));
        cx.update_global::<ShiftTimesStateGlobal, _>(|state, _| {
            assert_eq!(state.preset_display_text(false), "Preset: last used");
            state.settings.which_times = 1;
            assert!(state.save_preset(false, "Start only"));
            assert_eq!(state.active_shift_preset, "Start only");
            assert_eq!(state.preset_display_text(false), "Preset: Start only");

            state.settings.which_times = 0;
            state.active_shift_preset.clear();
            assert!(state.apply_preset(false, "Start only"));
            assert_eq!(state.settings.which_times, 1);

            assert!(state.rename_preset(false, "Start only", "Starts"));
            assert_eq!(state.shift_preset_names(), vec!["Starts"]);
            assert!(state.postprocessor_preset_names().is_empty());

            assert!(state.delete_preset(false, "Starts"));
            assert!(state.shift_preset_names().is_empty());
        });
    });
}

// parity: ShellTest::shiftTimesNewTimesTakeTheTimePerLetter
#[gpui::test]
fn shift_times_new_times_take_the_time_per_letter(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-tpc");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:00.50,Default,,0,0,0,,a
Dialogue: 0,0:00:01.00,0:00:05.00,Default,,0,0,0,,abcdefghij
Dialogue: 0,0:00:06.00,0:00:07.50,Default,,0,0,0,,b
Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,c
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "shift-new-times.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        env.media.update(cx, |m, cx| {
            m.set_video(
                None,
                VideoMetadata {
                    width: 1920,
                    height: 1080,
                    frame_count: 500,
                    duration_ms: 20_000,
                    ..VideoMetadata::default()
                },
                Timecodes::cfr(25, 1, 500),
                vec![0],
                cx,
            );
        });
        cx.update_global::<ShiftTimesStateGlobal, _>(|state, _| {
            state.settings.time_ms = 0;
            state.settings.which_lines = 0;
            state.settings.which_times = 0;
            state.settings.correct_end_times = 2;
        });
        let _ = env
            .settings
            .update(cx, |s, cx| s.set("convert.timePerCharacter", 200i64, cx));
        assert!(run_shift_command(false, cx).is_ok());

        let doc = session_entity.read(cx).document();
        let lines: Vec<_> = doc.lines().collect();
        assert_eq!(lines[1].end.value.microseconds() / 1000, 3000);
        assert_eq!(lines[2].end.value.microseconds() / 1000, 7000);
    });
}

// parity: ShellTest::findPanelFindsReplacesAndListsResults
#[gpui::test]
fn find_panel_finds_replaces_and_lists_results(cx: &mut TestAppContext) {
    let dir = temp_dir("find-panel");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Alpha beta
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,beta
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,gamma beta
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "find.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();
        let line_text = |cx: &gpui::App, row: usize| -> String {
            String::from_utf8_lossy(
                &session_entity
                    .read(cx)
                    .document()
                    .lines()
                    .nth(row)
                    .unwrap()
                    .text,
            )
            .into_owned()
        };

        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let steps_before = session_entity.read(cx).history_steps().len();
        panel.update(cx, |p, cx| {
            assert!(!p.is_open());
            p.open_find(true, None, cx);
            assert!(p.is_open());
            assert!(p.find_focused());
            assert!(p.replace_shown());
            assert!(!p.options_shown());
            assert!(!p.results_pane_visible());

            p.set_find_text("BETA", cx);
            assert_eq!(p.count_text(), "3 match(es)");
            p.set_replace_text("B", cx);
            p.replace_all(cx);
            assert_eq!(p.questions().last().unwrap(), "Replaced 3 times.");
            assert_eq!(p.count_text(), "No matches");
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Replace all"
        );
        assert_eq!(line_text(cx, 0), "Alpha B");
        assert_eq!(line_text(cx, 2), "gamma B");

        assert!(session_entity.update(cx, |doc, cx| doc.undo(cx)));
        assert_eq!(line_text(cx, 0), "Alpha beta");
        assert_eq!(
            env.settings.read(cx).list("find.recentFinds", WindowId(0)),
            vec!["BETA"]
        );

        panel.update(cx, |p, cx| {
            p.refresh_probe(cx);
            assert_eq!(p.count_text(), "3 match(es)");
            p.set_find_text("zzz", cx);
            p.open_find(true, None, cx);
            assert!(!p.is_open());
            p.open_find(false, Some("beta"), cx);
            assert!(p.is_open());
            assert_eq!(p.find_text(), "beta");

            p.find(cx);
            assert_eq!(p.count_text(), "1 of 3");
            assert_eq!(p.count_a11y_name(), "1 of 3 match(es)");
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[0]));
        assert_eq!(
            env.editor_focus.read(cx).latest().unwrap().byte_range,
            Some(6..10)
        );

        panel.update(cx, |p, cx| {
            p.find_next(cx);
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[1]));
        panel.update(cx, |p, cx| {
            p.find_next(cx);
            assert_eq!(p.count_text(), "3 of 3");
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[2]));
        panel.update(cx, |p, cx| {
            p.find_next(cx);
            assert_eq!(p.count_text(), "1 of 3");
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[0]));

        panel.update(cx, |p, cx| {
            p.find_previous(cx);
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[2]));
        panel.update(cx, |p, cx| {
            p.find_previous(cx);
            assert_eq!(p.count_text(), "2 of 3");
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[1]));

        panel.update(cx, |p, cx| {
            p.replace(cx);
        });
        assert_eq!(line_text(cx, 1), "B");
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Replace"
        );
        assert!(session_entity.update(cx, |doc, cx| doc.undo(cx)));
        assert_eq!(line_text(cx, 1), "beta");

        panel.update(cx, |p, cx| {
            p.find_all(cx);
            assert!(p.results_pane_visible());
            assert_eq!(p.results().len(), 4);
            assert_eq!(p.results_summary(), "3 match(es) in 3 line(s)");
            p.show_result(3, cx);
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[2]));

        panel.update(cx, |p, cx| {
            p.toggle_result(2, cx);
            assert_eq!(p.replace_checked_label(), "Replace 2 checked");
            p.set_replace_text("x", cx);
            p.replace_checked(cx);
            assert!(!p.can_replace_checked());
            p.close_results(cx);
            assert!(!p.results_pane_visible());
        });
        assert_eq!(line_text(cx, 0), "Alpha x");
        assert_eq!(line_text(cx, 1), "beta");
        assert_eq!(line_text(cx, 2), "gamma x");

        panel.update(cx, |p, cx| {
            p.set_auto_answer(Some(FindAnswer::Ok));
            let infos = p.info_log_count();
            p.set_find_text("zzz", cx);
            p.find(cx);
            assert_eq!(p.info_log_count(), infos + 1);
            assert_eq!(p.questions().last().unwrap(), "Could not find “zzz”.");
            p.escape_focus(cx);
            assert!(!p.find_focused());
            assert!(p.is_open());
        });
    });
}

// parity: ShellTest::findPanelShowsRegexErrorsUnderTheField
#[gpui::test]
fn find_panel_shows_regex_errors_under_the_field(cx: &mut TestAppContext) {
    let dir = temp_dir("find-regex-err");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello hello
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,hello
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "regex.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_find(false, None, cx);
            assert!(!p.replace_shown());
            p.toggle_regex(cx);
            assert!(p.settings().regex);
            p.toggle_match_case(cx);
            assert!(p.settings().match_case);
            p.toggle_match_case(cx);
            assert!(!p.settings().match_case);

            p.set_find_text("(hel+o", cx);
            assert!(p.pattern_error_visible());
            assert_eq!(p.pattern_error(), "Missing closing parenthesis");
            assert_eq!(p.count_text(), "No matches");
            assert!(!p.find_enabled());
            let active_before = session_entity.read(cx).selection().active;
            let errs_before = p.error_log_count();
            p.find(cx);
            p.find_all(cx);
            assert_eq!(session_entity.read(cx).selection().active, active_before);
            assert_eq!(p.error_log_count(), errs_before);
            assert!(!p.results_pane_visible());

            p.set_find_text("(hel+o)", cx);
            assert!(!p.pattern_error_visible());
            assert_eq!(p.count_text(), "3 match(es)");
            assert!(p.find_enabled());

            p.toggle_regex(cx);
            assert!(!p.settings().regex);
            assert_eq!(p.count_text(), "No matches");
            assert!(!p.pattern_error_visible());
        });
    });
}

// parity: ShellTest::findPanelFoldsItsOptionsBehindChips
#[gpui::test]
fn find_panel_folds_its_options_behind_chips(cx: &mut TestAppContext) {
    let dir = temp_dir("find-chips");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "chips.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_find(false, None, cx);
            assert!(!p.options_shown());
            assert!(!p.option_chips_visible());

            p.set_field(FindField::Actor, cx);
            p.set_lines(FindLines::Selected, cx);
            p.set_include_comments(true, cx);
            assert!(p.option_chips_visible());
            assert_eq!(
                p.non_default_option_chips(),
                vec!["Actor", "Selected lines", "Comments too"]
            );

            p.toggle_options(cx);
            assert!(p.options_shown());
            assert!(!p.option_chips_visible());
            assert!(p.lines_controls_visible());
            assert!(!p.folder_controls_visible());

            p.set_scope(FindScope::Folder, cx);
            assert!(p.folder_controls_visible());
            assert!(!p.lines_controls_visible());
        });
    });
}

// parity: ShellTest::findSelectsActorAndEffectMatches
#[gpui::test]
fn find_selects_actor_and_effect_matches(cx: &mut TestAppContext) {
    let dir = temp_dir("find-actor-effect");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,Narrator,0,0,0,,first
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,fade-in,second
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "find.ass", ass, cx);
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.set_field(FindField::Actor, cx);
            p.set_find_text("rat", cx);
            p.find(cx);
        });
        let req1 = env
            .editor_focus
            .read(cx)
            .latest()
            .cloned()
            .expect("focus 1");
        assert_eq!(req1.field, EditorField::Actor);
        assert_eq!(req1.byte_range, Some(3..6));

        panel.update(cx, |p, cx| {
            p.set_field(FindField::Effect, cx);
            p.set_find_text("in", cx);
            p.find(cx);
        });
        let req2 = env
            .editor_focus
            .read(cx)
            .latest()
            .cloned()
            .expect("focus 2");
        assert_eq!(req2.field, EditorField::Effect);
        assert_eq!(req2.byte_range, Some(5..7));
    });
}

// parity: ShellTest::findFolderBoxesTakeTypingAfterAClick
#[gpui::test]
fn find_folder_boxes_take_typing_after_a_click(cx: &mut TestAppContext) {
    let dir = temp_dir("find-folder-typing");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "find-typing.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_find(false, None, cx);
            p.set_scope(FindScope::Folder, cx);
            p.toggle_options(cx);
            assert!(p.folder_controls_visible());
            p.click_folder_arrow_and_type("/tmp/subs", cx);
            assert_eq!(p.folder_text(), "/tmp/subs");
            p.click_filters_arrow_and_type("*.ass", cx);
            assert_eq!(p.filters_text(), "*.ass");
        });
    });
}

// parity: ShellTest::selectLinesDialogSelectsAndActs
#[gpui::test]
fn select_lines_dialog_selects_and_acts(cx: &mut TestAppContext) {
    let dir = temp_dir("select-acts");
    let ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Alpha
Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,beta
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ALPHABET
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "select.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();

        let dialog = cx
            .new(|cx| SelectLinesDialogView::new(env.workspace.clone(), env.settings.clone(), cx));
        dialog.update(cx, |d, cx| {
            d.open(cx);
            assert!(d.is_visible());
            assert!(d.is_non_modal());
            assert_eq!(d.title(), "Select lines");
            d.set_find_text("alpha", cx);
            let res = d.run(cx).expect("run");
            assert_eq!(res.count, 2);
            assert_eq!(d.last_message(), "2 lines selected.");
            assert!(d.is_visible());
            assert_eq!(d.recent(), &["alpha".to_owned()]);
        });
        let expected: BTreeSet<_> = [lines[0], lines[2]].into_iter().collect();
        assert_eq!(session_entity.read(cx).selection().selected, expected);
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[0]));

        dialog.update(cx, |d, cx| {
            assert!(d.open_style_chooser(cx));
            let first_style = d.style_chooser().names[0].clone();
            d.toggle_style_in_chooser(&first_style, cx);
            assert_ne!(d.find_text(), "alpha");
            assert_eq!(d.options().match_kind, SelectMatch::Regex);
            assert_eq!(d.options().field, SelectField::Style);
            d.toggle_style_in_chooser(&first_style, cx);
            assert_eq!(d.find_text(), "^$");
            d.revert_style_chooser(cx);
            assert!(!d.style_chooser().opened);
            assert_eq!(d.find_text(), "alpha");
            assert_eq!(d.options().match_kind, SelectMatch::Contains);
            assert_eq!(d.options().field, SelectField::Text);
            d.close(cx);
            assert!(!d.is_visible());
        });

        let steps_before = session_entity.read(cx).history_steps().len();
        dialog.update(cx, |d, cx| {
            let del = SelectLinesSettings {
                find: b"Sign".to_vec(),
                field: SelectField::Style,
                action: SelectAction::Delete,
                ..SelectLinesSettings::default()
            };
            let res = d.run_with_settings(del, cx).expect("delete");
            assert_eq!(res.count, 1);
            assert_eq!(d.last_message(), "1 lines selected.");
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Selecting lines"
        );
        assert_eq!(session_entity.read(cx).document().lines().count(), 2);
        assert_eq!(
            env.settings
                .read(cx)
                .list("selectLines.recentSelections", WindowId(0)),
            vec!["Sign", "alpha"]
        );

        dialog.update(cx, |d, cx| {
            let copy = SelectLinesSettings {
                find: b"BET".to_vec(),
                action: SelectAction::Copy,
                ..SelectLinesSettings::default()
            };
            assert!(d.run_with_settings(copy, cx).is_some());
            assert_eq!(
                d.last_clipboard(),
                Some("Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ALPHABET\r\n")
            );
        });
    });
}

// parity: ShellTest::selectLinesDialogExactAndIntersect
#[gpui::test]
fn select_lines_dialog_exact_and_intersect(cx: &mut TestAppContext) {
    let dir = temp_dir("select-exact");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Alpha
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,beta
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,ALPHABET
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "select-exact.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();
        let dialog = cx
            .new(|cx| SelectLinesDialogView::new(env.workspace.clone(), env.settings.clone(), cx));
        dialog.update(cx, |d, cx| {
            d.open(cx);
            d.set_find_text("alpha", cx);
            d.set_match_kind(SelectMatch::Exact, cx);
            d.set_mode(SelectMode::Select, cx);
            assert!(d.run(cx).is_some());
            assert_eq!(d.last_message(), "1 lines selected.");
        });
        assert_eq!(
            session_entity.read(cx).selection().selected,
            BTreeSet::from([lines[0]])
        );

        session_entity.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(lines[1]),
                    selected: BTreeSet::from([lines[0], lines[1], lines[2]]),
                    anchor: Some(lines[1]),
                    extent: Some(lines[1]),
                },
                cx,
            );
        });
        dialog.update(cx, |d, cx| {
            d.set_match_kind(SelectMatch::Contains, cx);
            d.set_mode(SelectMode::Intersect, cx);
            assert!(d.run(cx).is_some());
            assert_eq!(d.last_message(), "1 lines removed from selection.");
            d.close(cx);
        });
        assert_eq!(
            session_entity.read(cx).selection().selected,
            BTreeSet::from([lines[0], lines[2]])
        );
    });
}

// parity: ShellTest::selectLinesFindBoxTakesTypingAfterAClick
#[gpui::test]
fn select_lines_find_box_takes_typing_after_a_click(cx: &mut TestAppContext) {
    let dir = temp_dir("select-typing");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "select-typing.ass", K_EPISODE, cx);
        let dialog = cx
            .new(|cx| SelectLinesDialogView::new(env.workspace.clone(), env.settings.clone(), cx));
        dialog.update(cx, |d, cx| {
            d.open(cx);
            d.click_find_box_arrow_and_type("abc", cx);
            assert!(d.find_focused());
            assert_eq!(d.find_text(), "abc");
        });
    });
}

#[cfg(unix)]
#[gpui::test]
fn folder_find_skips_symlink_loops_and_symlink_files(cx: &mut TestAppContext) {
    let dir = temp_dir("find-symlink-loop");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).expect("sub dir");
    std::fs::write(
        dir.join("real.ass"),
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,needle\n",
    )
    .expect("real file");
    let outside = temp_dir("find-symlink-outside");
    let secret = outside.join("outside.ass");
    std::fs::write(&secret, "needle outside\n").expect("outside file");
    std::os::unix::fs::symlink(&dir, sub.join("loop")).expect("dir loop symlink");
    std::os::unix::fs::symlink(&secret, dir.join("linked.ass")).expect("file symlink");

    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_find(true, None, cx);
            p.set_find_text("needle", cx);
            p.set_replace_text("replaced", cx);
            p.set_scope(FindScope::Folder, cx);
            p.click_folder_arrow_and_type(&dir.to_string_lossy(), cx);
            p.click_filters_arrow_and_type("*.ass", cx);
            p.find_all(cx);
            let match_rows: Vec<_> = p.results().iter().filter(|r| !r.header).collect();
            assert_eq!(match_rows.len(), 1);
            p.replace_all(cx);
        });
    });
    assert_eq!(
        std::fs::read_to_string(&secret).expect("outside untouched"),
        "needle outside\n"
    );
}

// parity: ShellTest::findPanelTabOrderFollowsTheSheet
#[gpui::test]
fn find_panel_tab_order_follows_the_sheet(cx: &mut TestAppContext) {
    let dir = temp_dir("find-tab-order");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "order.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            FindReplacePanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_find(true, None, cx);
            assert!(p.find_focused());
            p.toggle_options(cx);
            p.set_find_text("one", cx);
            assert!(p.options_shown());
            assert_eq!(
                p.focus_chain_order(true),
                vec![
                    "findReplaceToggle",
                    "findText",
                    "findMatchCase",
                    "findRegex",
                    "findPreviousButton",
                    "findButton",
                    "findAllButton",
                    "findOptionsButton",
                    "findReplaceText",
                    "replaceNextButton",
                    "replaceAllButton",
                    "findScopeDocument",
                ]
            );
            assert_eq!(
                p.focus_chain_order(false).last().copied(),
                Some("findScopeList")
            );
            assert_eq!(p.replace_toggle_a11y_name(cx), "Show replace");
            assert_eq!(p.match_case_a11y_name(cx), "Match case");
            assert_eq!(p.regex_a11y_name(cx), "Regular expression");
        });
    });
}

// parity: ShellTest::shiftTimesPanelPicksStylesFromTheDocument
#[gpui::test]
fn shift_times_panel_picks_styles_from_the_document(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-styles");
    let ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,first
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "styles.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let first_id = session_entity
            .read(cx)
            .document()
            .lines()
            .next()
            .expect("first line")
            .id;
        session_entity.update(cx, |s, cx| {
            let mut sel = Selection {
                active: Some(first_id),
                anchor: Some(first_id),
                ..Selection::default()
            };
            sel.selected.insert(first_id);
            s.set_selection(sel, cx);
        });
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                Some(env.media.clone()),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_shift(cx);
            assert!(!p.choose_styles_visible(cx));
            p.update_shift_settings(|s| s.which_lines = 5, cx);
            assert!(p.choose_styles_visible(cx));

            p.open_styles_popup(cx);
            assert!(p.styles_popup().opened);
            assert_eq!(p.styles_popup().names, vec!["Default", "Sign"]);
            assert!(p.styles_popup().checked.is_empty());
            p.toggle_style_choice("Sign", cx);
            assert_eq!(p.styles_text(cx), "Sign");
            p.keep_styles_popup(cx);
            assert!(!p.styles_popup().opened);
            assert_eq!(p.styles_text(cx), "Sign");

            p.open_styles_popup(cx);
            p.toggle_style_choice("Default", cx);
            assert_eq!(p.styles_text(cx), "Default,Sign");
            p.revert_styles_popup(cx);
            assert!(!p.styles_popup().opened);
            assert_eq!(p.styles_text(cx), "Sign");

            p.open_styles_popup(cx);
            p.toggle_style_choice("Sign", cx);
            p.keep_styles_popup(cx);
            assert_eq!(p.styles_text(cx), "");
            assert_eq!(p.shift_settings(cx).which_lines, 5);

            p.open_styles_popup(cx);
            p.toggle_style_choice("Sign", cx);
            p.keep_styles_popup(cx);
            p.update_shift_settings(
                |s| {
                    s.forward = true;
                    s.time_ms = 1000;
                },
                cx,
            );
            let plan = p.preview_plan(cx).expect("plan");
            assert_eq!(plan.lines.iter().filter(|l| l.changed()).count(), 1);
            assert_eq!(plan.lines.len(), 1);
            assert!(p.apply(cx).is_ok());
        });
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Shift times"
        );
        let doc = session_entity.read(cx).document();
        assert_eq!(
            doc.lines().next().unwrap().start.value.microseconds() / 1000,
            2000
        );
        assert_eq!(
            doc.lines().nth(1).unwrap().start.value.microseconds() / 1000,
            3000
        );
    });
}

// parity: ShellTest::shiftTimesPanelSaysWhyItCannotShift
#[gpui::test]
fn shift_times_panel_says_why_it_cannot_shift(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-cannot");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                Some(env.media.clone()),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_shift(cx);
            p.update_shift_settings(
                |s| {
                    s.which_lines = 5;
                    s.styles.clear();
                },
                cx,
            );
            assert_eq!(
                p.preview_status_text(cx),
                "No styles selected for time shifting"
            );
            assert!(p.preview_status_is_error(cx));
            assert!(!p.can_apply(cx));

            p.update_shift_settings(|s| s.which_lines = 0, cx);
            assert!(p.can_apply(cx));
            assert!(!p.frames_need_video_visible(cx));

            p.update_shift_settings(|s| s.by_frames = true, cx);
            assert!(p.frames_need_video_visible(cx));
            assert_eq!(p.open_video_label(cx), "Open video…");

            p.update_shift_settings(
                |s| {
                    s.by_frames = false;
                    s.correct_end_times = 1;
                },
                cx,
            );
            assert!(p.end_need_video_visible(cx));
        });
    });
}

// parity: ShellTest::shiftTimesCentresTimesWithinFrames
#[gpui::test]
fn shift_times_centres_times_within_frames(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-center");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.41,0:00:01.20,Default,,0,0,0,,a
Dialogue: 0,0:00:01.53,0:00:01.91,Default,,0,0,0,,b
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "fa16-shift-center.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                Some(env.media.clone()),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_shift(cx);
            p.update_shift_settings(
                |s| {
                    s.forward = true;
                    s.time_ms = 100;
                },
                cx,
            );
            assert_eq!(p.center_times_label(cx), "Centre times within frames");
            assert!(!p.shift_settings(cx).center_times);
            assert!(!p.center_need_video_visible(cx));

            p.update_shift_settings(|s| s.center_times = true, cx);
            assert!(p.shift_settings(cx).center_times);
            assert_eq!(
                env.settings
                    .read(cx)
                    .integer("shiftTimes.options", WindowId(0))
                    & 64,
                64
            );
            assert!(p.center_need_video_visible(cx));
        });

        let cfr_pts: Vec<i64> = (0..100).map(|f| (f * 1001) / 24).collect();
        let legacy_tb = LegacyTimebase::new(
            cfr_pts.iter().map(|&ms| ms as i32).collect(),
            24000.0 / 1001.0,
        );
        env.media.update(cx, |m, cx| {
            m.set_video(
                None,
                VideoMetadata {
                    width: 640,
                    height: 360,
                    frame_count: cfr_pts.len() as i64,
                    duration_ms: 4200,
                    ..VideoMetadata::default()
                },
                Timecodes::vfr(cfr_pts.clone(), 1001.0 / 24.0),
                Vec::new(),
                cx,
            );
        });

        let expected_first = (
            i64::from(centered_time(&legacy_tb, 510)),
            i64::from(centered_time(&legacy_tb, 1300)),
        );
        let expected_second = (
            i64::from(centered_time(&legacy_tb, 1630)),
            i64::from(centered_time(&legacy_tb, 2010)),
        );
        assert_ne!(expected_first, (510, 1300));

        let steps_before = session_entity.read(cx).history_steps().len();
        panel.update(cx, |p, cx| {
            assert!(!p.center_need_video_visible(cx));
            assert!(p.apply(cx).is_ok());
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Shift times"
        );
        let pair = |cx: &gpui::App, idx: usize| {
            let doc = session_entity.read(cx).document();
            let line = doc.lines().nth(idx).unwrap();
            (
                line.start.value.microseconds() / 1000,
                line.end.value.microseconds() / 1000,
            )
        };
        assert_eq!(pair(cx, 0), expected_first);
        assert_eq!(pair(cx, 1), expected_second);
        assert!(session_entity.update(cx, |d, cx| d.undo(cx)));
        assert_eq!(pair(cx, 0), (410, 1200));
    });
}

// parity: ShellTest::shiftTimesFitsANarrowPanel
#[gpui::test]
fn shift_times_fits_a_narrow_panel(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-narrow");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                Some(env.media.clone()),
                cx,
            )
        });
        panel.update(cx, |p, cx| {
            p.open_shift(cx);
            p.update_shift_settings(|s| s.which_lines = 0, cx);
            let report = p.narrow_layout_report(340.0, cx);
            assert!(!report.any_mode_truncated);
            for right in report.mode_choice_right_edges {
                assert!(right <= 340.0);
            }
            assert_eq!(report.preview_row_count, 2);
            assert!(!report.preview_more_visible);
            assert_eq!(report.preview_end_right_edges.len(), 2);
            for right in report.preview_end_right_edges {
                assert!(right <= 340.0);
            }
        });
    });
}

// parity: SettingsStoreTests::shiftTimesPanelStartsFromTheLegacyOptions
#[gpui::test]
fn shift_times_panel_starts_from_the_legacy_options(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-legacy-start");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                None,
                cx,
            )
        });
        let has_user = |cx: &gpui::App, key: &str| {
            find_setting(key)
                .and_then(|def| env.settings.read(cx).hub().user().read(def))
                .is_some()
        };
        assert_eq!(panel.read(cx).shift_settings(cx).time_ms, 2000);
        assert!(!panel.read(cx).shift_settings(cx).forward);
        assert!(!has_user(cx, "shiftTimes.time"));
        assert!(!has_user(cx, "shiftTimes.options"));
        assert!(!has_user(cx, "postprocessor.on"));
        assert!(!has_user(cx, "shiftTimes.profiles"));

        panel.update(cx, |p, cx| {
            p.update_shift_settings(|s| s.forward = true, cx);
        });
        assert_eq!(
            env.settings
                .read(cx)
                .integer("shiftTimes.options", WindowId(0)),
            1
        );
        assert_eq!(
            env.settings
                .read(cx)
                .integer("shiftTimes.time", WindowId(0)),
            2000
        );
    });
}

// parity: SettingsStoreTests::shiftTimesKeepsBitsLegacyDoesNotKnow
#[gpui::test]
fn shift_times_keeps_bits_legacy_does_not_know(cx: &mut TestAppContext) {
    let dir = temp_dir("shift-unknown-bits");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        env.settings.update(cx, |s, cx| {
            let _ = s.set("shiftTimes.options", 128 | 1, cx);
        });
        let panel = cx.new(|cx| {
            ShiftTimesPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                None,
                cx,
            )
        });
        assert!(panel.read(cx).shift_settings(cx).forward);
        panel.update(cx, |p, cx| {
            p.update_shift_settings(
                |s| {
                    s.forward = false;
                    s.move_to_video_time = true;
                },
                cx,
            );
        });
        assert_eq!(
            env.settings
                .read(cx)
                .integer("shiftTimes.options", WindowId(0)),
            128 | 4
        );
    });
}

// parity: ShellTest::selectLinesFromTheVideo
#[gpui::test]
fn select_lines_from_the_video(cx: &mut TestAppContext) {
    let dir = temp_dir("select-from-video");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:00.50,Default,,0,0,0,,a
Dialogue: 0,0:00:00.40,0:00:01.20,Default,,0,0,0,,b
Comment: 0,0:00:00.40,0:00:01.20,Default,,0,0,0,,note
Dialogue: 0,0:00:01.50,0:00:01.90,Default,,0,0,0,,c
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "v6-select.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();
        let no_hidden = BTreeSet::new();
        assert!(!select_line_from_video(
            &env.workspace,
            &env.media,
            &no_hidden,
            cx
        ));

        let cfr_pts: Vec<i64> = (0..60).map(|f| f * 42).collect();
        env.media.update(cx, |m, cx| {
            m.set_video(
                None,
                VideoMetadata {
                    width: 640,
                    height: 360,
                    frame_count: cfr_pts.len() as i64,
                    duration_ms: 2520,
                    ..VideoMetadata::default()
                },
                Timecodes::vfr(cfr_pts, 42.0),
                Vec::new(),
                cx,
            );
            m.set_current_frame(Some(36), cx);
        });
        assert!(select_line_from_video(
            &env.workspace,
            &env.media,
            &no_hidden,
            cx
        ));
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[3]));
        assert_eq!(
            session_entity.read(cx).selection().selected,
            BTreeSet::from([lines[3]])
        );

        env.media
            .update(cx, |m, cx| m.set_current_frame(Some(10), cx));
        assert!(select_line_from_video(
            &env.workspace,
            &env.media,
            &no_hidden,
            cx
        ));
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[0]));
        assert!(select_lines_visible_on_video(
            &env.workspace,
            &env.media,
            &no_hidden,
            cx
        ));
        assert_eq!(
            session_entity.read(cx).selection().selected,
            BTreeSet::from([lines[0], lines[1]])
        );
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[0]));

        env.media
            .update(cx, |m, cx| m.set_current_frame(Some(50), cx));
        assert!(select_lines_visible_on_video(
            &env.workspace,
            &env.media,
            &no_hidden,
            cx
        ));
        assert!(session_entity.read(cx).selection().selected.is_empty());
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[0]));

        let hidden = BTreeSet::from([lines[0]]);
        env.media
            .update(cx, |m, cx| m.set_current_frame(Some(10), cx));
        assert!(select_line_from_video(
            &env.workspace,
            &env.media,
            &hidden,
            cx
        ));
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[1]));
        assert_eq!(
            session_entity.read(cx).selection().selected,
            BTreeSet::from([lines[1]])
        );

        env.media
            .update(cx, |m, cx| m.set_current_frame(Some(2), cx));
        assert!(select_line_from_video(
            &env.workspace,
            &env.media,
            &hidden,
            cx
        ));
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[1]));
    });
}
