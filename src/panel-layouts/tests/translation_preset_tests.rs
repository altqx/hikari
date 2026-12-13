#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession};
use hikari_grid_core::{GridColumn, LineTableModel};
use hikari_hotkeys::{Hotkey, HotkeyKey, HotkeyMap, HotkeyWindow, hotkey_id_of};
use hikari_i18n::I18n;
use hikari_panel_layouts::{
    ActiveWindow, FocusField, OriginalTextSlot, PRESET_EDITING, PRESET_TIMING, PRESET_TRANSLATION,
    PRESET_TYPESETTING, PresetModeTracker, TRANSLATION_QUESTION_BUTTON_HEIGHT,
    TRANSLATION_QUESTION_WIDTH, TranslationModeController, TranslationQuestionKind, preset_mode,
};
use hikari_subtitle::{Document, SubtitleFormat};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

fn bundled_i18n() -> I18n {
    I18n::bundled()
}

// parity: TranslationPresetTest::aPresetCarriesItsMode
#[test]
fn a_preset_carries_its_mode() {
    assert_eq!(preset_mode(PRESET_TRANSLATION), Some(PRESET_TRANSLATION));
    for name in [PRESET_EDITING, PRESET_TIMING, PRESET_TYPESETTING, "Unknown"] {
        assert!(preset_mode(name).is_none(), "{name}");
    }
    let mut tracker = PresetModeTracker::new();
    tracker.apply_preset(PRESET_TIMING);
    assert!(tracker.chosen_modes().is_empty());

    tracker.apply_preset(PRESET_TRANSLATION);
    assert_eq!(tracker.chosen_modes(), vec![PRESET_TRANSLATION]);
    assert!(tracker.reset_current_layout());
    assert_eq!(tracker.chosen_modes().len(), 1);

    let _second = tracker.add_tab();
    tracker.select_tab(0);
    assert_eq!(tracker.chosen_modes().len(), 1);
    assert!(tracker.left_modes().is_empty());

    tracker.apply_preset(PRESET_TYPESETTING);
    assert_eq!(tracker.left_modes(), vec![PRESET_TRANSLATION]);

    tracker.apply_preset(PRESET_TRANSLATION);
    assert!(tracker.save_layout_as("My translation"));
    tracker.apply_preset(PRESET_EDITING);
    let before = tracker.chosen_modes().len();
    assert!(tracker.apply_saved_layout("My translation"));
    assert_eq!(tracker.chosen_modes().len(), before + 1);
}

// parity: TranslationPresetTest::aTranslationFileShowsTheOriginalTextPanel
#[test]
fn a_translation_file_shows_the_original_text_panel() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");

    assert_eq!(ctrl.tab().preset, PRESET_TRANSLATION);
    assert!(ctrl.tab().translation_mode);
    assert!(ctrl.question().is_none());
    assert!(ctrl.tab().original_panel_open);
    assert!(!ctrl.tab().original_floating);
    assert_eq!(ctrl.original_slot(), OriginalTextSlot::OriginalPanel);
    assert!(!ctrl.inline_translation_buttons_active());

    let (orig_rect, editor_rect) = ctrl.arrangement_rects(1280.0, 800.0);
    let orig_rect = orig_rect.unwrap();
    let editor_rect = editor_rect.unwrap();
    assert!(orig_rect.y < editor_rect.y);
    assert_eq!(orig_rect.x, editor_rect.x);

    let toolbar = ctrl.original_toolbar_layout(600.0);
    assert!(toolbar.buttons_visible);
    assert!(!toolbar.folded);

    ctrl.paste_all_to_translation();
    assert_eq!(ctrl.tab().translated_text, "line 1");
}

// parity: TranslationPresetTest::choosingTranslationAsksOnce
#[test]
fn choosing_translation_asks_once() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "line 1", "");
    assert_eq!(ctrl.tab().preset, PRESET_EDITING);

    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::TurnOnFromPreset)
    );
    ctrl.answer_preset_question(false);
    assert_eq!(ctrl.tab().preset, PRESET_TRANSLATION);
    assert!(!ctrl.tab().translation_mode);
    assert!(!ctrl.tab().original_panel_open);

    ctrl.apply_preset(PRESET_EDITING);
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert!(ctrl.question().is_none());
    assert!(!ctrl.tab().translation_mode);

    let tab1 = ctrl.add_tab();
    ctrl.open_tab(tab1, SubtitleFormat::Ass, false, "line 1", "");
    ctrl.apply_preset(PRESET_EDITING);
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::TurnOnFromPreset)
    );
    ctrl.answer_preset_question(true);
    assert!(ctrl.tab().translation_mode);
    assert!(ctrl.tab().original_panel_open);
    assert_eq!(ctrl.original_slot(), OriginalTextSlot::OriginalPanel);

    ctrl.apply_preset(PRESET_EDITING);
    assert!(ctrl.tab().translation_mode);
    assert!(ctrl.question().is_none());
    assert!(ctrl.tab().original_panel_open);

    ctrl.select_tab(0);
    assert!(!ctrl.tab().translation_mode);
    assert!(!ctrl.tab().original_panel_open);
    ctrl.select_tab(tab1);
    assert!(ctrl.tab().original_panel_open);
}

// parity: TranslationPresetTest::plainTextGetsTheArrangementOnly
#[test]
fn plain_text_gets_the_arrangement_only() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Srt, false, "line 1", "");
    assert!(!ctrl.mode_action_enabled());
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(ctrl.tab().preset, PRESET_TRANSLATION);
    assert!(ctrl.question().is_none());
    assert!(!ctrl.tab().translation_mode);
}

// parity: TranslationPresetTest::theMenuCommandSwitchesTheMode
#[test]
fn the_menu_command_switches_the_mode() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "line 1", "");
    assert!(ctrl.mode_action_enabled());
    assert!(!ctrl.tab().translation_mode);

    assert!(ctrl.trigger_mode_command());
    assert!(ctrl.tab().translation_mode);
    assert_eq!(ctrl.tab().preset, PRESET_EDITING);
    assert!(ctrl.tab().original_panel_open);
    assert!(!ctrl.tab().original_floating);

    assert!(ctrl.trigger_mode_command());
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::ConfirmTurnOff)
    );
    assert!(ctrl.tab().translation_mode);
    ctrl.answer_off_confirm(false);
    assert!(ctrl.question().is_none());
    assert!(ctrl.tab().translation_mode);

    assert!(ctrl.trigger_mode_command());
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::ConfirmTurnOff)
    );
    ctrl.answer_off_confirm(true);
    assert!(!ctrl.tab().translation_mode);
    assert!(!ctrl.tab().original_panel_open);
    assert_eq!(ctrl.original_slot(), OriginalTextSlot::LineEditor);
    assert_eq!(ctrl.tab().preset, PRESET_EDITING);
}

// parity: TranslationPresetTest::aClosedPanelPutsTheOriginalBackInTheLineEditor
#[test]
fn a_closed_panel_puts_the_original_back_in_the_line_editor() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    assert!(ctrl.tab().original_panel_open);

    ctrl.close_original_panel();
    assert!(!ctrl.tab().original_panel_open);
    assert_eq!(ctrl.original_slot(), OriginalTextSlot::LineEditor);
    assert!(ctrl.inline_translation_buttons_active());

    assert!(ctrl.show_original_panel());
    assert!(ctrl.tab().original_panel_open);
    assert!(!ctrl.tab().original_floating);
    assert_eq!(ctrl.original_slot(), OriginalTextSlot::OriginalPanel);
    assert!(!ctrl.inline_translation_buttons_active());
}

// parity: TranslationPresetTest::tabCrossesFromTheOriginalToTheTranslation
#[test]
fn tab_crosses_from_the_original_to_the_translation() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    ctrl.focus_field(FocusField::Original);
    assert_eq!(ctrl.handle_tab_navigation(false), FocusField::Translated);
    assert_eq!(ctrl.handle_tab_navigation(true), FocusField::Original);
    assert_eq!(ctrl.tab().original_text, "line 1");
    assert_eq!(ctrl.tab().translated_text, "linia 1");
}

// parity: TranslationPresetTest::tabCrossesIntoAnotherWindow
#[test]
fn tab_crosses_into_another_window() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    ctrl.set_original_floating(true);
    ctrl.focus_field(FocusField::Original);
    assert_eq!(ctrl.active_window(), ActiveWindow::FloatingOriginal);

    assert_eq!(ctrl.handle_tab_navigation(false), FocusField::Translated);
    assert_eq!(ctrl.active_window(), ActiveWindow::Main);

    assert_eq!(ctrl.handle_tab_navigation(true), FocusField::Original);
    assert_eq!(ctrl.active_window(), ActiveWindow::FloatingOriginal);
}

// parity: TranslationPresetTest::tabRaisesTheOtherTabOfTheGroup
#[test]
fn tab_raises_the_other_tab_of_the_group() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    assert!(ctrl.tab_original_with_editor());
    assert!(ctrl.tab().active_tab_is_original);

    ctrl.focus_field(FocusField::Original);
    assert_eq!(ctrl.handle_tab_navigation(false), FocusField::Translated);
    assert!(!ctrl.tab().active_tab_is_original);

    assert_eq!(ctrl.handle_tab_navigation(true), FocusField::Original);
    assert!(ctrl.tab().active_tab_is_original);
}

// parity: TranslationPresetTest::tagButtonsActOnTheTranslationWhileTheOriginalIsInItsPanel
#[test]
fn tag_buttons_act_on_the_translation_while_the_original_is_in_its_panel() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    ctrl.set_original_floating(true);
    ctrl.focus_field(FocusField::Original);
    assert_eq!(ctrl.active_window(), ActiveWindow::FloatingOriginal);

    ctrl.apply_tag_button("{\\b1}");
    assert_ne!(ctrl.tab().translated_text, "linia 1");
    assert_eq!(ctrl.tab().original_text, "line 1");
}

// parity: TranslationPresetTest::tagButtonsActOnTheOriginalFocusedLastInTheLineEditor
#[test]
fn tag_buttons_act_on_the_original_focused_last_in_the_line_editor() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    ctrl.close_original_panel();
    assert!(!ctrl.original_read_only());
    ctrl.focus_field(FocusField::Original);

    ctrl.apply_tag_button("{\\b1}");
    assert_ne!(ctrl.tab().original_text, "line 1");
    assert_eq!(ctrl.tab().translated_text, "linia 1");
}

// parity: TranslationPresetTest::theOriginalTextPanelShowsTheOriginalReadOnly
#[test]
fn the_original_text_panel_shows_the_original_read_only() {
    let i18n = bundled_i18n();
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");

    assert!(ctrl.original_read_only());
    let roles = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default()).roles;
    assert_eq!(
        ctrl.original_frame_colours(),
        (roles.background(), roles.line())
    );

    ctrl.focus_field(FocusField::Original);
    assert!(!ctrl.type_char('z'));
    assert_eq!(ctrl.tab().original_text, "line 1");
    assert_eq!(ctrl.editor_panel_title(&i18n), "Line editor · Translated");

    ctrl.close_original_panel();
    assert!(!ctrl.original_read_only());
    assert_eq!(ctrl.editor_panel_title(&i18n), "Line editor");
}

// parity: TranslationPresetTest::anUntranslatedLineNamesPasteAll
#[test]
fn an_untranslated_line_names_paste_all() {
    let i18n = bundled_i18n();
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "");
    let mut hotkeys = HotkeyMap::new();
    assert_eq!(
        ctrl.untranslated_placeholder(&hotkeys, &i18n),
        "Type the translation."
    );

    let id = hotkey_id_of("EDITBOX_PASTE_ALL_TO_TRANSLATION").unwrap();
    hotkeys.insert(
        HotkeyKey {
            id,
            window: HotkeyWindow::Editor,
        },
        Hotkey {
            name: "Paste all".into(),
            accel: "Ctrl-Alt-J".into(),
        },
    );
    assert_eq!(
        ctrl.untranslated_placeholder(&hotkeys, &i18n),
        "Type the translation. Ctrl+Alt+J pastes the original."
    );
}

// parity: TranslationPresetTest::theGridShowsUntranslatedLinesAndTheProgress
#[test]
fn the_grid_shows_untranslated_lines_and_the_progress() {
    let i18n = bundled_i18n();
    let half = "\
[Script Info]
ScriptType: v4.00+
TLMode: Yes
TLMode Style: TLMode Original

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:01.00,0:00:02.00,TLMode Original,,0,0,0,,Wall
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Mur
Comment: 0,0:00:02.00,0:00:03.00,TLMode Original,,0,0,0,,Door
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,
";
    let loaded = load_ass(half.as_bytes());
    let mut session = DocumentSession::new(Document::new(loaded.document), false);
    let mut model = LineTableModel::new();
    model.set_document(session.document(), None);
    assert_eq!(model.row_count(), 2);
    assert_eq!(model.display_text(0, GridColumn::Text), "Mur");
    assert!(!model.is_untranslated(0));
    assert_eq!(model.display_text(1, GridColumn::Text), "Door");
    assert!(model.is_untranslated(1));

    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "Door", "");
    let p1 = ctrl.grid_progress(&session, &model, &i18n);
    assert!(p1.visible);
    assert_eq!((p1.translated, p1.total), (1, 2));
    assert_eq!(p1.text, "1 of 2 lines translated");
    assert_eq!(
        p1.colour,
        builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default())
            .roles
            .muted()
    );

    let second_id = model.line_at(1).unwrap();
    let rev = session.revision();
    session
        .run(Command::new(
            "Translate",
            rev,
            BTreeSet::from([second_id]),
            false,
            move |doc| {
                let mut next = (**doc.line(second_id).unwrap()).clone();
                next.translation = b"Porte".to_vec();
                doc.replace_line(next.into())
            },
        ))
        .unwrap();
    model.set_document(session.document(), None);
    let p2 = ctrl.grid_progress(&session, &model, &i18n);
    assert_eq!((p2.translated, p2.total), (2, 2));
    assert_eq!(p2.text, "2 of 2 lines translated");
    assert!(!model.is_untranslated(1));

    ctrl.undo_turn_on_without_prompt();
    let p3 = ctrl.grid_progress(&session, &model, &i18n);
    assert!(!p3.visible);
}

// parity: TranslationPresetTest::theQuestionHangsFromTheLayoutSwitcher
#[test]
fn the_question_hangs_from_the_layout_switcher() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "line 1", "");
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::TurnOnFromPreset)
    );
    assert_eq!(ctrl.question_anchor(), "layoutSwitcher");
    assert_eq!(TRANSLATION_QUESTION_WIDTH, 360.0);
    assert_eq!(TRANSLATION_QUESTION_BUTTON_HEIGHT, 24.0);
    ctrl.answer_preset_question(false);
    assert!(ctrl.question().is_none());
    assert!(!ctrl.tab().translation_mode);

    let tab1 = ctrl.add_tab();
    ctrl.open_tab(tab1, SubtitleFormat::Ass, false, "line 1", "");
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::TurnOnFromPreset)
    );
    ctrl.answer_preset_question(true);
    assert!(ctrl.question().is_none());
    assert!(ctrl.tab().translation_mode);
}

// parity: TranslationPresetTest::onlyTheCommandAsksBeforeOff
#[test]
fn only_the_command_asks_before_off() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "a", "");
    let tab1 = ctrl.add_tab();
    ctrl.open_tab(tab1, SubtitleFormat::Ass, true, "tl", "tr");
    assert!(ctrl.tab().translation_mode);

    ctrl.select_tab(0);
    assert!(!ctrl.tab().translation_mode);
    assert!(ctrl.question().is_none());

    assert!(ctrl.trigger_mode_command());
    assert!(ctrl.tab().translation_mode);
    ctrl.undo_turn_on_without_prompt();
    assert!(!ctrl.tab().translation_mode);
    assert!(ctrl.question().is_none());
}

// parity: TranslationPresetTest::movingTagsFocusReachesTheMainWindow
#[test]
fn moving_tags_focus_reaches_the_main_window() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "{\\i1}Wall", "Mur");
    ctrl.set_original_floating(true);
    ctrl.focus_field(FocusField::Original);
    assert_eq!(ctrl.active_window(), ActiveWindow::FloatingOriginal);

    ctrl.set_move_tags(true);
    assert_eq!(ctrl.active_window(), ActiveWindow::Main);
    assert_eq!(ctrl.tab().last_focused_field, FocusField::Translated);
    ctrl.set_move_tags(false);
}

// parity: TranslationPresetTest::movingTagsFocusRaisesTheLineEditorTab
#[test]
fn moving_tags_focus_raises_the_line_editor_tab() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "{\\i1}Wall", "Mur");
    assert!(ctrl.tab_original_with_editor());
    ctrl.focus_field(FocusField::Original);
    assert!(ctrl.tab().active_tab_is_original);

    ctrl.set_move_tags(true);
    assert!(!ctrl.tab().active_tab_is_original);
    assert_eq!(ctrl.tab().last_focused_field, FocusField::Translated);
    ctrl.set_move_tags(false);
}

// parity: TranslationPresetTest::alignmentFocusReachesTheFloatingOriginal
#[test]
fn alignment_focus_reaches_the_floating_original() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "Wall", "");
    ctrl.set_original_floating(true);
    ctrl.focus_field(FocusField::Translated);
    assert_eq!(ctrl.active_window(), ActiveWindow::Main);

    ctrl.choose_alignment();
    assert_eq!(ctrl.active_window(), ActiveWindow::FloatingOriginal);
    assert_eq!(ctrl.tab().last_focused_field, FocusField::Original);
}

// parity: TranslationPresetTest::theOffQuestionActivatesTheMainWindow
#[test]
fn the_off_question_activates_the_main_window() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    ctrl.set_original_floating(true);
    ctrl.focus_field(FocusField::Original);
    assert_eq!(ctrl.active_window(), ActiveWindow::FloatingOriginal);

    assert!(ctrl.trigger_mode_command());
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::ConfirmTurnOff)
    );
    assert_eq!(ctrl.active_window(), ActiveWindow::OffConfirmDialog);

    ctrl.answer_off_confirm(false);
    assert!(ctrl.question().is_none());
    assert_eq!(ctrl.active_window(), ActiveWindow::Main);
    assert!(ctrl.tab().translation_mode);
}

// parity: TranslationPresetTest::theOriginalPanelOpensInTranslationModeOnly
#[test]
fn the_original_panel_opens_in_translation_mode_only() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "line 1", "");
    assert!(!ctrl.tab().translation_mode);
    assert!(!ctrl.can_place_original_panel());
    assert!(!ctrl.show_original_panel());
    assert!(!ctrl.tab().original_panel_open);
}

// parity: TranslationPresetTest::anotherTabClosesTheModeQuestions
#[test]
fn another_tab_closes_the_mode_questions() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "a", "");
    let tab1 = ctrl.add_tab();
    ctrl.open_tab(tab1, SubtitleFormat::Ass, true, "tl", "tr");

    assert!(ctrl.trigger_mode_command());
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::ConfirmTurnOff)
    );
    ctrl.select_tab(0);
    assert!(ctrl.question().is_none());
    ctrl.select_tab(tab1);
    assert!(ctrl.tab().translation_mode);

    ctrl.select_tab(0);
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::TurnOnFromPreset)
    );
    ctrl.select_tab(tab1);
    assert!(ctrl.question().is_none());

    ctrl.select_tab(0);
    assert!(!ctrl.tab().translation_mode);
    ctrl.apply_preset(PRESET_EDITING);
    ctrl.apply_preset(PRESET_TRANSLATION);
    assert_eq!(
        ctrl.question(),
        Some(TranslationQuestionKind::TurnOnFromPreset)
    );
    ctrl.answer_preset_question(false);
}

// parity: TranslationPresetTest::theOriginalJoinsAFloatingLineEditor
#[test]
fn the_original_joins_a_floating_line_editor() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");
    ctrl.close_original_panel();
    ctrl.set_editor_floating(true);
    assert!(ctrl.tab().editor_floating);

    assert!(ctrl.show_original_panel());
    assert!(ctrl.tab().original_panel_open);
    assert!(ctrl.tab().original_floating);
    assert!(ctrl.tab().original_joined_floating_editor);
    assert!(ctrl.tab().original_above_editor);
}

// parity: TranslationPresetTest::anotherTabKeepsItsOriginalPanel
#[test]
fn another_tab_keeps_its_original_panel() {
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, false, "a", "");
    let tab1 = ctrl.add_tab();
    ctrl.open_tab(tab1, SubtitleFormat::Ass, true, "tl", "tr");
    ctrl.set_original_floating(true);

    ctrl.select_tab(0);
    assert!(!ctrl.tab().original_panel_open);
    ctrl.select_tab(tab1);
    assert!(ctrl.tab().original_panel_open);
    assert!(ctrl.tab().original_floating);
    assert!(ctrl.tab().original_open_changes.iter().all(|&open| open));
}

// parity: TranslationPresetTest::aNarrowHeaderFoldsTheButtons
#[test]
fn a_narrow_header_folds_the_buttons() {
    let i18n = bundled_i18n();
    let mut ctrl = TranslationModeController::new();
    ctrl.open_tab(0, SubtitleFormat::Ass, true, "line 1", "linia 1");

    let wide = ctrl.original_toolbar_layout(480.0);
    assert!(!wide.folded);
    assert!(wide.buttons_visible);
    assert!(!wide.more_button_visible);

    let narrow = ctrl.original_toolbar_layout(220.0);
    assert!(narrow.folded);
    assert!(!narrow.buttons_visible);
    assert!(narrow.more_button_visible);
    assert_eq!(narrow.more_menu_count, 6);
    assert!(narrow.more_button_tab_focus);
    assert_eq!(ctrl.more_button_label(&i18n), "More options");

    let mut hotkeys = HotkeyMap::new();
    let id = hotkey_id_of("EDITBOX_PASTE_ALL_TO_TRANSLATION").unwrap();
    hotkeys.insert(
        HotkeyKey {
            id,
            window: HotkeyWindow::Editor,
        },
        Hotkey {
            name: "Paste all".into(),
            accel: "Ctrl-Alt-J".into(),
        },
    );
    assert_eq!(ctrl.paste_all_shortcut_text(&hotkeys), "Ctrl+Alt+J");
}
