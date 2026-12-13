#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_ass::load_ass;
use hikari_document::DocumentSession;
use hikari_grid_core::FoldState;
use hikari_i18n::I18n;
use hikari_panel_layouts::{
    FoldedGridController, KaraokeArrangement, KaraokeModeController, PRESET_EDITING,
    PRESET_KARAOKE, PRESET_NAMES, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING,
    PresetArrangement, TYPING_BURST_GAP_MS, preset_mode,
};
use hikari_settings::{FileStorage, Settings};
use hikari_subtitle::{Document, LineId};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "hikari-karaoke-preset-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SONG_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Romaji,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: English,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Comment: 0,0:00:00.00,0:00:01.00,Romaji,,0,0,0,template line,template one
Comment: 0,0:00:00.00,0:00:01.00,English,,0,0,0,template line,template two
Comment: 0,0:00:01.00,0:00:02.00,Romaji,,0,0,0,karaoke,{\\k50}ha{\\k50}ru
Comment: 0,0:00:02.00,0:00:03.00,English,,0,0,0,karaoke,{\\k50}sp{\\k50}ring
Dialogue: 0,0:00:00.50,0:00:00.80,Default,,0,0,0,,plain intro
Dialogue: 0,0:00:00.80,0:00:01.50,Romaji,,0,0,0,fx,gen one
Dialogue: 0,0:00:01.50,0:00:02.20,Romaji,,0,0,0,fx,gen two
Dialogue: 0,0:00:02.20,0:00:02.90,English,,0,0,0,fx,needle word
Dialogue: 0,0:00:02.90,0:00:03.60,English,,0,0,0,fx,gen four
Dialogue: 0,0:00:03.60,0:00:04.20,English,,0,0,0,fx,gen five
Dialogue: 0,0:00:05.00,0:00:06.00,Romaji,,0,0,0,,{\\k50}ha{\\k50}ru
Dialogue: 0,0:00:06.00,0:00:07.00,Romaji,,0,0,0,fx,second run a
Dialogue: 0,0:00:07.00,0:00:08.00,Romaji,,0,0,0,Effector [fx],second run b
";

const SONG_ROW: usize = 10;

fn open_song() -> DocumentSession {
    let loaded = load_ass(SONG_ASS.as_bytes());
    DocumentSession::new(Document::new(loaded.document), false)
}

fn line_id(session: &DocumentSession, row: usize) -> LineId {
    session.document().lines().nth(row).unwrap().id
}

fn line_text(session: &DocumentSession, row: usize) -> String {
    String::from_utf8_lossy(&session.document().lines().nth(row).unwrap().text).into_owned()
}

fn ids_set(session: &DocumentSession, rows: &[usize]) -> BTreeSet<LineId> {
    rows.iter().map(|&r| line_id(session, r)).collect()
}

fn bundled_i18n() -> I18n {
    I18n::bundled()
}

// parity: KaraokePresetTest::karaokeIsAPresetWithAMode
#[test]
fn karaoke_is_a_preset_with_a_mode() {
    assert_eq!(
        PRESET_NAMES,
        [
            PRESET_EDITING,
            PRESET_TIMING,
            PRESET_TRANSLATION,
            PRESET_TYPESETTING,
            PRESET_KARAOKE
        ]
    );
    assert_eq!(preset_mode(PRESET_KARAOKE), Some(PRESET_KARAOKE));
}

// parity: KaraokePresetTest::karaokeIsAnArrangementOfItsOwn
#[test]
fn karaoke_is_an_arrangement_of_its_own() {
    let editing = PresetArrangement::for_preset(PRESET_EDITING, 1280.0, 800.0);
    assert_eq!(
        editing.open_panels,
        vec!["Video", "Audio", "Editor", "Grid"]
    );
    let editing_audio = editing.rects["Audio"];

    let mut karaoke = KaraokeArrangement::build(1280.0, 800.0);
    assert_eq!(karaoke.inner.preset, PRESET_KARAOKE);
    assert!(karaoke.is_valid_shipped_geometry());

    karaoke.inner.close_panel("Template");
    karaoke.inner.show_panel("Timing");
    assert!(karaoke.inner.is_open("Timing"));

    let reset = KaraokeArrangement::build(1280.0, 800.0);
    assert!(reset.is_valid_shipped_geometry());

    let back_to_editing = PresetArrangement::for_preset(PRESET_EDITING, 1280.0, 800.0);
    assert_eq!(back_to_editing.rects["Audio"], editing_audio);

    let env_json = reset.inner.to_envelope().to_json().unwrap();
    let roundtrip = hikari_dock::WorkspaceEnvelope::parse_and_validate(&env_json, 64);
    assert!(matches!(
        roundtrip,
        hikari_dock::RestoreOutcome::Restored(env) if env.preset == PRESET_KARAOKE
    ));
}

// parity: KaraokePresetTest::karaokeModeCommitsTypingInOneUndoStepPerBurst
#[test]
fn karaoke_mode_commits_typing_in_one_undo_step_per_burst() {
    let mut session = open_song();
    let mut mode = KaraokeModeController::new();
    mode.apply_preset(PRESET_KARAOKE);
    let song_id = line_id(&session, SONG_ROW);
    let original = line_text(&session, SONG_ROW);
    let steps = session.history_size();

    mode.type_text(&mut session, song_id, "ne", 1000);
    assert_eq!(line_text(&session, SONG_ROW), original);
    assert!(mode.tick(&mut session, 1500));
    assert_eq!(line_text(&session, SONG_ROW), format!("{original}ne"));
    assert!(session.draft_line().is_none());
    assert_eq!(session.history_size(), steps + 1);

    mode.type_text(&mut session, song_id, "!", 2000);
    assert!(mode.tick(&mut session, 2400));
    assert_eq!(line_text(&session, SONG_ROW), format!("{original}ne!"));
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(line_text(&session, SONG_ROW), original);

    mode.type_text(&mut session, song_id, "a", 5000);
    assert!(mode.tick(&mut session, 5400));
    assert_eq!(line_text(&session, SONG_ROW), format!("{original}a"));

    let after_gap = 5400 + TYPING_BURST_GAP_MS + 300;
    mode.type_text(&mut session, song_id, "b", after_gap);
    assert!(mode.tick(&mut session, after_gap + 400));
    assert_eq!(line_text(&session, SONG_ROW), format!("{original}ab"));
    assert_eq!(session.history_size(), steps + 2);
    assert!(session.undo());
    assert_eq!(line_text(&session, SONG_ROW), format!("{original}a"));
}

// parity: KaraokePresetTest::karaokeModeCommitsTypingWhenTheFieldLosesFocus
#[test]
fn karaoke_mode_commits_typing_when_the_field_loses_focus() {
    let mut session = open_song();
    let mut mode = KaraokeModeController::new();
    mode.apply_preset(PRESET_KARAOKE);
    let song_id = line_id(&session, SONG_ROW);
    let original = line_text(&session, SONG_ROW);

    mode.type_text(&mut session, song_id, "x", 100);
    assert_eq!(line_text(&session, SONG_ROW), original);
    assert!(mode.on_focus_lost(&mut session, 150));
    assert_eq!(line_text(&session, SONG_ROW), format!("{original}x"));
}

// parity: KaraokePresetTest::karaokeBarFollowsTheTypedSyllables
#[test]
fn karaoke_bar_follows_the_typed_syllables() {
    let mut session = open_song();
    let mut mode = KaraokeModeController::new();
    mode.apply_preset(PRESET_KARAOKE);
    assert!(mode.audio_karaoke());

    let song_id = line_id(&session, SONG_ROW);
    mode.sync_audio_line(session.document().line(song_id).unwrap());
    let last_syl = |m: &KaraokeModeController| -> String {
        let last = m.audio_model().count() - 1;
        String::from_utf16_lossy(&m.audio_model().stripped(last))
    };
    assert_eq!(last_syl(&mode), "ru");
    assert_eq!(mode.audio_model().count(), 2);

    mode.type_text(&mut session, song_id, "ne", 100);
    assert!(mode.tick(&mut session, 600));
    assert_eq!(last_syl(&mode), "rune");
    assert_eq!(mode.audio_model().count(), 2);

    mode.type_text(&mut session, song_id, "ko", 800);
    assert!(mode.tick(&mut session, 1200));
    assert_eq!(last_syl(&mode), "runeko");
}

// parity: KaraokePresetTest::otherModesLeaveTypingAsADraft
#[test]
fn other_modes_leave_typing_as_a_draft() {
    let mut session = open_song();
    let mut mode = KaraokeModeController::new();
    let song_id = line_id(&session, SONG_ROW);
    let original = line_text(&session, SONG_ROW);

    for preset in [
        PRESET_EDITING,
        PRESET_TIMING,
        PRESET_TRANSLATION,
        PRESET_TYPESETTING,
    ] {
        mode.apply_preset(preset);
        mode.type_text(&mut session, song_id, "z", 100);
        assert_eq!(mode.draft_text(), Some(format!("{original}z").as_str()));
        assert!(!mode.tick(&mut session, 1500));
        assert_eq!(line_text(&session, SONG_ROW), original);
        assert_eq!(session.draft_line(), Some(song_id));
        mode.discard_draft(&mut session);
        assert!(session.draft_line().is_none());
    }
}

// parity: KaraokePresetTest::choosingKaraokeTurnsItsModeOn
#[test]
fn choosing_karaoke_turns_its_mode_on() {
    let mut mode = KaraokeModeController::new();
    assert!(!mode.audio_karaoke());
    assert!(!mode.fold_generated());
    mode.apply_preset(PRESET_KARAOKE);
    assert!(mode.audio_karaoke());
    assert!(mode.fold_generated());
    mode.apply_preset(PRESET_TIMING);
    assert!(!mode.audio_karaoke());
    assert!(!mode.fold_generated());
}

// parity: KaraokePresetTest::leavingKeepsWhatTheUserChose
#[test]
fn leaving_keeps_what_the_user_chose() {
    let mut mode = KaraokeModeController::new();
    mode.toggle_audio_karaoke();
    mode.apply_preset(PRESET_KARAOKE);
    assert!(mode.audio_karaoke());
    mode.apply_preset(PRESET_EDITING);
    assert!(mode.audio_karaoke());
    assert!(!mode.fold_generated());

    mode.toggle_audio_karaoke();
    mode.apply_preset(PRESET_KARAOKE);
    mode.toggle_audio_karaoke();
    mode.toggle_audio_karaoke();
    mode.set_fold_generated(false);
    mode.apply_preset(PRESET_EDITING);
    assert!(mode.audio_karaoke());
    assert!(!mode.fold_generated());

    mode.toggle_audio_karaoke();
    mode.apply_preset(PRESET_KARAOKE);
    mode.apply_preset(PRESET_KARAOKE);
    mode.apply_preset(PRESET_EDITING);
    assert!(!mode.audio_karaoke());
    assert!(!mode.fold_generated());
}

// parity: KaraokePresetTest::leavingFromAnotherTab
#[test]
fn leaving_from_another_tab() {
    let mut mode = KaraokeModeController::new();
    let second = mode.add_tab();
    mode.select_tab(0);
    mode.apply_preset(PRESET_KARAOKE);
    assert!(mode.audio_karaoke());
    assert!(mode.fold_generated());
    mode.select_tab(second);
    assert!(mode.audio_karaoke());
    mode.apply_preset(PRESET_TIMING);
    assert!(!mode.audio_karaoke());
    assert!(!mode.fold_generated());
}

// parity: KaraokePresetTest::leavingAfterARestart
#[test]
fn leaving_after_a_restart() {
    let tmp = TempDir::new("restart");
    {
        let mut store = Settings::new(FileStorage::open(&tmp.0));
        let mut mode = KaraokeModeController::new();
        mode.apply_preset(PRESET_KARAOKE);
        assert!(mode.audio_karaoke());
        assert!(mode.fold_generated());
        mode.save_to_store(&mut store);
    }
    {
        let mut store = Settings::new(FileStorage::open(&tmp.0));
        let mut mode = KaraokeModeController::from_store(&store, PRESET_KARAOKE);
        assert!(mode.audio_karaoke());
        assert!(mode.fold_generated());
        mode.apply_preset(PRESET_TIMING);
        assert!(!mode.audio_karaoke());
        assert!(!mode.fold_generated());
        mode.save_to_store(&mut store);
    }
    {
        let mut store = Settings::new(FileStorage::open(&tmp.0));
        let mut mode = KaraokeModeController::from_store(&store, PRESET_TIMING);
        assert!(!mode.audio_karaoke());
        mode.toggle_audio_karaoke();
        mode.apply_preset(PRESET_KARAOKE);
        mode.save_to_store(&mut store);
    }
    {
        let store = Settings::new(FileStorage::open(&tmp.0));
        let mut mode = KaraokeModeController::from_store(&store, PRESET_KARAOKE);
        mode.apply_preset(PRESET_EDITING);
        assert!(mode.audio_karaoke());
        assert!(!mode.fold_generated());
    }
}

// parity: KaraokePresetTest::foldingIsTheGridsSetting
#[test]
fn folding_is_the_grids_setting() {
    let tmp = TempDir::new("grid-setting");
    let i18n = bundled_i18n();
    {
        let mut store = Settings::new(FileStorage::open(&tmp.0));
        let mut mode = KaraokeModeController::new();
        assert_eq!(mode.grid_fold_menu_label(&i18n), "Fold generated lines");
        assert!(!mode.fold_generated());
        mode.set_fold_generated(true);
        assert!(mode.fold_generated());
        mode.save_to_store(&mut store);
    }
    let store = Settings::new(FileStorage::open(&tmp.0));
    let mode = KaraokeModeController::from_store(&store, PRESET_EDITING);
    assert!(mode.fold_generated());
}

// parity: KaraokePresetTest::generatedLinesFoldIntoOneRowPerRun
#[test]
fn generated_lines_fold_into_one_row_per_run() {
    let i18n = bundled_i18n();
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.sync(&session);
    assert_eq!(grid.visible_doc_rows().len(), 13);
    let unfolded_width = grid.number_column_width();

    grid.set_fold_generated(&mut session, true);
    assert_eq!(grid.visible_doc_rows(), vec![0, 1, 2, 3, 4, 5, 10, 11]);
    assert!(grid.number_column_width() > unfolded_width);
    assert_eq!(grid.fold_state(5), FoldState::Folded);
    assert_eq!(grid.fold_state(11), FoldState::Folded);
    assert_eq!(grid.fold_state(4), FoldState::NotRunFirst);

    let first = grid.folded_summary(5, &i18n).unwrap();
    assert_eq!(first.number, "6–10");
    assert_eq!(first.start, "0:00:00.80");
    assert_eq!(first.end, "0:00:04.20");
    assert_eq!(first.style, "Romaji, English");
    assert_eq!(first.effect, "fx");
    assert_eq!(first.summary_text, "5 generated lines");
    assert_eq!(first.count, 5);

    let second = grid.folded_summary(11, &i18n).unwrap();
    assert_eq!(second.number, "12–13");
    assert_eq!(second.effect, "fx, Effector [fx]");
    assert_eq!(second.summary_text, "2 generated lines");

    assert_eq!(session.document().lines().count(), 13);
    assert!(!session.can_undo());
    grid.set_fold_generated(&mut session, false);
    assert_eq!(grid.visible_doc_rows().len(), 13);
    assert_eq!(grid.fold_state(5), FoldState::NotRunFirst);
}

// parity: KaraokePresetTest::aFoldedRowIsSelectedWhole
#[test]
fn a_folded_row_is_selected_whole() {
    let i18n = bundled_i18n();
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.set_fold_generated(&mut session, true);

    grid.click_row(&mut session, 5, false, false);
    assert_eq!(session.selection().active, Some(line_id(&session, 5)));
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[5, 6, 7, 8, 9])
    );
    assert_eq!(grid.selection_status(&session, &i18n), "5 lines selected");

    grid.click_row(&mut session, 4, true, false);
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[4, 5, 6, 7, 8, 9])
    );

    grid.click_row(&mut session, 11, false, true);
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[4, 5, 6, 7, 8, 9, 11, 12])
    );

    grid.click_row(&mut session, 5, false, true);
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[4, 11, 12])
    );

    grid.click_row(&mut session, 4, false, false);
    grid.arrow_down(&mut session);
    assert_eq!(session.selection().active, Some(line_id(&session, 5)));
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[5, 6, 7, 8, 9])
    );

    grid.arrow_down(&mut session);
    assert_eq!(session.selection().active, Some(line_id(&session, 10)));
    assert_eq!(session.selection().selected, ids_set(&session, &[10]));

    grid.click_row(&mut session, 11, false, false);
    assert!(grid.delete_selected_lines(&mut session));
    assert_eq!(session.document().lines().count(), 11);
    assert_eq!(grid.visible_doc_rows(), vec![0, 1, 2, 3, 4, 5, 10]);
}

// parity: KaraokePresetTest::aFoldedRowActsOnAllItsLines
#[test]
fn a_folded_row_acts_on_all_its_lines() {
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.set_fold_generated(&mut session, true);

    grid.click_row(&mut session, 5, false, false);
    assert_eq!(session.selection().selected.len(), 5);
    assert!(grid.delete_text_on_selected(&mut session));
    for row in 5..=9 {
        assert!(line_text(&session, row).is_empty(), "row {row} cleared");
    }
    assert_eq!(line_text(&session, 10), "{\\k50}ha{\\k50}ru");
}

// parity: KaraokePresetTest::foldingSelectsTheRunAsItsFirstLine
#[test]
fn folding_selects_the_run_as_its_first_line() {
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.set_fold_generated(&mut session, true);

    assert!(grid.toggle_fold(&mut session, 5));
    assert_eq!(grid.fold_state(5), FoldState::Unfolded);
    grid.click_row(&mut session, 5, false, false);
    grid.click_row(&mut session, 7, false, true);
    assert!(grid.toggle_fold(&mut session, 5));
    assert_eq!(grid.fold_state(5), FoldState::Folded);
    assert_eq!(session.selection().active, Some(line_id(&session, 5)));
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[5, 6, 7, 8, 9])
    );
}

// parity: KaraokePresetTest::turningFoldingOnSelectsRunsWhole
#[test]
fn turning_folding_on_selects_runs_whole() {
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.sync(&session);

    grid.click_row(&mut session, 7, false, false);
    assert_eq!(session.selection().selected, ids_set(&session, &[7]));
    grid.set_fold_generated(&mut session, true);
    assert_eq!(session.selection().active, Some(line_id(&session, 5)));
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[5, 6, 7, 8, 9])
    );
}

// parity: KaraokePresetTest::arrowsFoldAndUnfold
#[test]
fn arrows_fold_and_unfold() {
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.set_fold_generated(&mut session, true);

    grid.click_row(&mut session, 5, false, false);
    assert_eq!(grid.fold_state(5), FoldState::Folded);
    assert!(grid.arrow_fold(&mut session, true));
    assert_eq!(grid.fold_state(5), FoldState::Unfolded);
    assert!(grid.arrow_fold(&mut session, false));
    assert_eq!(grid.fold_state(5), FoldState::Folded);
    assert_eq!(session.selection().active, Some(line_id(&session, 5)));
    assert_eq!(
        session.selection().selected,
        ids_set(&session, &[5, 6, 7, 8, 9])
    );
}

// parity: KaraokePresetTest::findUnfoldsTheRunItLandsIn
#[test]
fn find_unfolds_the_run_it_lands_in() {
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.set_fold_generated(&mut session, true);
    assert_eq!(grid.fold_state(5), FoldState::Folded);

    let hit = grid.find_next(&mut session, "needle word");
    assert_eq!(hit, Some(7));
    assert_eq!(grid.fold_state(5), FoldState::Unfolded);
    assert_eq!(session.selection().active, Some(line_id(&session, 7)));
    assert_eq!(grid.fold_state(11), FoldState::Folded);
}

// parity: KaraokePresetTest::aSelectionOfPartOfARunUnfoldsIt
#[test]
fn a_selection_of_part_of_a_run_unfolds_it() {
    let mut session = open_song();
    let mut grid = FoldedGridController::new();
    grid.set_fold_generated(&mut session, true);
    assert_eq!(grid.fold_state(5), FoldState::Folded);

    grid.select_exact_rows(&mut session, &[5]);
    assert_eq!(session.selection().selected, ids_set(&session, &[5]));
    assert_eq!(grid.fold_state(5), FoldState::Unfolded);
    assert_eq!(
        grid.visible_doc_rows(),
        vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
    );
    assert_eq!(grid.fold_state(11), FoldState::Folded);
}
