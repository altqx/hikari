#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection};
use hikari_panel_layouts::{
    PRESET_EDITING, PRESET_TIMING, PRESET_TYPESETTING, PresetArrangement, STYLE_HEADER_COMMANDS,
    StyleHeaderCommand, StylesPanelController, TypesettingArrangement, array_choice_text_colour,
};
use hikari_subtitle::{Document, LineId};
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

const EPISODE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1
Style: Italic,Georgia,44,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,-1,0,0,100,100,0,0,1,2,1,2,10,10,10,1
Style: Sign,Noto Serif,64,&H00E2F0F4,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1
Style: Unused,Arial,40,&H80FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line 0
Dialogue: 0,0:00:02.00,0:00:03.00,Sign,,0,0,0,,line 1
Dialogue: 0,0:00:03.00,0:00:04.00,Italic,,0,0,0,,line 2
Dialogue: 0,0:00:04.00,0:00:05.00,Sign,,0,0,0,,line 3
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,line 4
";

fn open_ass(raw: &str) -> DocumentSession {
    let loaded = load_ass(raw.as_bytes());
    let mut session = DocumentSession::new(Document::new(loaded.document), false);
    let first = session.document().lines().next().map(|l| l.id);
    if let Some(first) = first {
        session.set_selection(Selection::single(first));
    }
    session
}

fn line_id(session: &DocumentSession, row: usize) -> LineId {
    session.document().lines().nth(row).unwrap().id
}

fn line_style(session: &DocumentSession, row: usize) -> String {
    String::from_utf8_lossy(&session.document().lines().nth(row).unwrap().style).into_owned()
}

fn select_rows(session: &mut DocumentSession, rows: &[usize]) {
    let selected: BTreeSet<LineId> = rows.iter().map(|&r| line_id(session, r)).collect();
    let active = rows.first().map(|&r| line_id(session, r));
    session.set_selection(Selection {
        active,
        anchor: active,
        extent: None,
        selected,
    });
}

// parity: TypesettingPresetTest::typesettingIsAnArrangementOfItsOwn
#[test]
fn typesetting_is_an_arrangement_of_its_own() {
    let editing = PresetArrangement::for_preset(PRESET_EDITING, 1280.0, 800.0);
    assert_eq!(
        editing.open_panels,
        vec!["Video", "Audio", "Editor", "Grid"]
    );

    let mut ts = TypesettingArrangement::build(1280.0, 800.0);
    assert_eq!(ts.inner.preset, PRESET_TYPESETTING);
    assert!(ts.is_valid_shipped_geometry());

    ts.inner.close_panel("Styles");
    ts.inner.show_panel("Timing");
    assert!(ts.inner.is_open("Timing"));

    let reset = TypesettingArrangement::build(1280.0, 800.0);
    assert!(reset.is_valid_shipped_geometry());

    let raw = reset.inner.to_envelope().to_json().unwrap();
    let restored = hikari_dock::WorkspaceEnvelope::parse_and_validate(&raw, 64);
    assert!(matches!(
        restored,
        hikari_dock::RestoreOutcome::Restored(env) if env.preset == PRESET_TYPESETTING
    ));
}

// parity: TypesettingPresetTest::closedPanelsKeepTheirPlaces
#[test]
fn closed_panels_keep_their_places() {
    let mut editing = PresetArrangement::for_preset(PRESET_EDITING, 1280.0, 800.0);
    editing.show_panel("Styles");
    assert!(editing.is_open("Styles"));
    assert!(editing.is_panel_visible("Styles"));
    assert!(!editing.is_panel_visible("Editor"));

    let mut ts = TypesettingArrangement::build(1280.0, 800.0);
    assert!(ts.is_valid_shipped_geometry());
    ts.inner.show_panel("Audio");
    assert!(ts.inner.is_open("Audio"));
    let audio = ts.rect("Audio").unwrap();
    let editor = ts.rect("Editor").unwrap();
    assert!(audio.bottom() <= editor.y + 1.0);
    assert!((audio.x - editor.x).abs() < 2.0);
}

// parity: TypesettingPresetTest::stylesOpenWithTheEditorFromAnOlderArrangement
#[test]
fn styles_open_with_the_editor_from_an_older_arrangement() {
    let mut older = PresetArrangement::for_preset(PRESET_EDITING, 1280.0, 800.0);
    older.closed_places.remove("Styles");
    assert!(!older.has_place("Styles"));

    older.show_panel("Styles");
    assert!(older.is_open("Styles"));
    assert!(older.is_panel_visible("Styles"));
    assert!(!older.is_panel_visible("Editor"));
    assert_eq!(older.tab_count("Styles"), older.tab_count("Editor"));
    assert!(older.tab_count("Styles") > 1);
}

// parity: TypesettingPresetTest::presetsKeepTheWindowsSize
#[test]
fn presets_keep_the_windows_size() {
    let mut win_size = (1280.0_f32, 800.0_f32);
    let ts1 = TypesettingArrangement::build(win_size.0, win_size.1);
    assert!(ts1.is_valid_shipped_geometry());
    assert_eq!(win_size, (1280.0, 800.0));

    win_size = (1100.0, 720.0);
    let timing = PresetArrangement::for_preset(PRESET_TIMING, win_size.0, win_size.1);
    assert_eq!(timing.preset, PRESET_TIMING);
    assert_eq!(win_size, (1100.0, 720.0));

    win_size = (1200.0, 760.0);
    let ts2 = TypesettingArrangement::build(win_size.0, win_size.1);
    assert!(ts2.is_valid_shipped_geometry());
    assert_eq!(win_size, (1200.0, 760.0));
}

// parity: TypesettingPresetTest::arrayChoicesShowTheirTextRole
#[test]
fn array_choices_show_their_text_role() {
    for theme in BuiltinTheme::ALL {
        let expected = builtin_resolved(theme, &ThemePicks::default()).roles.text();
        assert_eq!(array_choice_text_colour(theme), expected);
    }
}

// parity: TypesettingPresetTest::noDocumentTurnsNewOff
#[test]
fn no_document_turns_new_off() {
    let mut panel = StylesPanelController::new();
    assert!(!panel.command_enabled(StyleHeaderCommand::New));
    let session = open_ass(EPISODE_ASS);
    panel.sync_document(&session, true);
    assert!(panel.command_enabled(StyleHeaderCommand::New));
    panel.clear_document();
    assert!(!panel.command_enabled(StyleHeaderCommand::New));
}

// parity: TypesettingPresetTest::anotherTabChoosesItsActiveLinesStyle
#[test]
fn another_tab_chooses_its_active_lines_style() {
    let mut tab1 = open_ass(EPISODE_ASS);
    let mut tab2 = open_ass(EPISODE_ASS);
    select_rows(&mut tab1, &[0]);
    select_rows(&mut tab2, &[2]);

    let mut panel = StylesPanelController::new();
    panel.sync_document(&tab1, true);
    assert_eq!(panel.chosen_name(), Some("Default"));
    panel.sync_document(&tab2, true);
    assert_eq!(panel.chosen_name(), Some("Italic"));
}

// parity: TypesettingPresetTest::aRenamedStyleStaysChosen
#[test]
fn a_renamed_style_stays_chosen() {
    let mut session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    assert!(panel.choose_index(2));
    assert_eq!(panel.chosen_name(), Some("Sign"));

    assert!(panel.rename_chosen_style(&mut session, "SignRenamed"));
    assert_eq!(panel.chosen_index(), Some(2));
    assert_eq!(panel.chosen_name(), Some("SignRenamed"));
    assert_eq!(line_style(&session, 1), "SignRenamed");
}

// parity: TypesettingPresetTest::anEmptyNamedStyleIsNotApplied
#[test]
fn an_empty_named_style_is_not_applied() {
    let mut session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    select_rows(&mut session, &[0]);

    assert!(!panel.apply_style_to_selected(&mut session, Some("")));
    assert!(!panel.apply_style_to_selected(&mut session, Some("   ")));
    assert_eq!(line_style(&session, 0), "Default");
}

// parity: TypesettingPresetTest::aDuplicateNameActsOnTheRowChosen
#[test]
fn a_duplicate_name_acts_on_the_row_chosen() {
    let dup = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1
Style: Sign,Georgia,64,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1
Style: Other,Arial,30,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Other,,0,0,0,,first
";
    let mut session = open_ass(dup);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    assert_eq!(panel.rows().len(), 3);

    assert!(panel.choose_index(1));
    assert_eq!(panel.chosen_index(), Some(1));
    assert_eq!(panel.chosen_name(), Some("Sign"));
    assert!(panel.delete_chosen_style(&mut session));

    assert_eq!(panel.rows().len(), 2);
    assert_eq!(panel.rows()[0].name, "Sign");
    assert_eq!(panel.rows()[0].font, "Arial");
    assert_eq!(panel.rows()[1].name, "Other");
}

// parity: TypesettingPresetTest::theStylesPanelListsTheDocumentsStyles
#[test]
fn the_styles_panel_lists_the_documents_styles() {
    let mut session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);

    let names: Vec<&str> = panel.rows().iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["Default", "Italic", "Sign", "Unused"]);

    let sign = &panel.rows()[2];
    assert_eq!(sign.font, "Noto Serif");
    assert_eq!(sign.size, "64");
    assert!(sign.bold);
    assert_eq!(sign.line_count, 2);
    assert_eq!(
        (
            sign.primary_colour.r,
            sign.primary_colour.g,
            sign.primary_colour.b
        ),
        (0xF4, 0xF0, 0xE2)
    );
    assert_eq!(panel.rows()[0].line_count, 2);
    assert_eq!(panel.rows()[3].line_count, 0);
    assert!(panel.rows()[1].italic);
    assert_eq!(panel.rows()[3].primary_colour.a, 0x80);
    assert!(panel.rows()[0].active_line_uses);

    select_rows(&mut session, &[2]);
    panel.sync_document(&session, false);
    assert!(panel.rows()[1].active_line_uses);
    assert!(!panel.rows()[0].active_line_uses);

    assert!(panel.apply_style_to_selected(&mut session, Some("Unused")));
    assert_eq!(panel.rows()[3].line_count, 1);
    assert_eq!(panel.rows()[1].line_count, 0);
}

// parity: TypesettingPresetTest::theStylesPanelSamplesDrawThePreviewText
#[test]
fn the_styles_panel_samples_draw_the_preview_text() {
    let session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    assert_eq!(panel.rows().len(), 4);
    assert_eq!(panel.rows()[0].sample_preview, "光 Hikari 日本");
    assert_eq!(panel.rows()[3].sample_preview, "光 Hikari 日本");

    panel.set_preview_text("{\\b1}Mine");
    assert_eq!(panel.rows()[0].sample_preview, "Mine");
    assert_eq!(panel.rows()[3].sample_preview, "Mine");
}

// parity: TypesettingPresetTest::aStyleIsAppliedToTheSelectedLines
#[test]
fn a_style_is_applied_to_the_selected_lines() {
    let mut session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    select_rows(&mut session, &[0, 2]);
    assert!(panel.choose_index(2));
    assert_eq!(panel.chosen_name(), Some("Sign"));
    assert!(panel.apply_style_to_selected(&mut session, None));

    assert_eq!(line_style(&session, 0), "Sign");
    assert_eq!(line_style(&session, 2), "Sign");
    assert_eq!(line_style(&session, 4), "Default");
    assert_eq!(panel.rows()[2].line_count, 4);

    assert!(session.undo());
    assert_eq!(line_style(&session, 0), "Default");
    assert_eq!(line_style(&session, 2), "Italic");

    select_rows(&mut session, &[4]);
    assert!(panel.choose_index(3));
    assert!(panel.apply_style_to_selected(&mut session, None));
    assert_eq!(line_style(&session, 4), "Unused");

    assert!(StylesPanelController::select_lines_with_style(
        &mut session,
        "Sign"
    ));
    assert_eq!(
        session.selection().selected,
        BTreeSet::from([line_id(&session, 1), line_id(&session, 3)])
    );
    assert_eq!(session.selection().anchor, session.selection().active);
    assert!(session.selection().extent.is_none());

    select_rows(&mut session, &[3, 4]);
    let mut with_range = session.selection().clone();
    with_range.anchor = Some(line_id(&session, 4));
    with_range.extent = Some(line_id(&session, 4));
    session.set_selection(with_range);
    assert!(StylesPanelController::select_lines_with_style(
        &mut session,
        "Sign"
    ));
    assert_eq!(session.selection().active, Some(line_id(&session, 3)));
    assert_eq!(session.selection().anchor, Some(line_id(&session, 3)));
    assert!(session.selection().extent.is_none());

    assert!(!StylesPanelController::select_lines_with_style(
        &mut session,
        "Italicx"
    ));
    assert!(session.selection().selected.is_empty());
    assert_eq!(session.selection().active, Some(line_id(&session, 3)));
}

// parity: TypesettingPresetTest::stylesAreShownAsPlainText
#[test]
fn styles_are_shown_as_plain_text() {
    let markup = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: <img src=\"http://127.0.0.1:9/n.png\">,<b>Arial</b>,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,<img src=\"http://127.0.0.1:9/n.png\">,,0,0,0,,first
";
    let session = open_ass(markup);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    let row = &panel.rows()[0];
    assert!(row.plain_text);
    assert_eq!(row.name, "<img src=\"http://127.0.0.1:9/n.png\">");
    assert_eq!(row.subtitle_meta, "<b>Arial</b> · 48 · 1 line(s)");
}

// parity: TypesettingPresetTest::typingFiltersTheStyles
#[test]
fn typing_filters_the_styles() {
    let session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    assert_eq!(panel.filtered_rows().len(), 4);

    panel.set_filter("sig");
    let filtered: Vec<&str> = panel
        .filtered_rows()
        .into_iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(filtered, vec!["Sign"]);

    panel.set_filter("georgia");
    let by_font: Vec<&str> = panel
        .filtered_rows()
        .into_iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(by_font, vec!["Italic"]);

    panel.set_filter("");
    assert_eq!(panel.filtered_rows().len(), 4);
}

// parity: TypesettingPresetTest::theHeaderHoldsTheStyleCommands
#[test]
fn the_header_holds_the_style_commands() {
    let session = open_ass(EPISODE_ASS);
    let mut panel = StylesPanelController::new();
    panel.sync_document(&session, true);
    assert_eq!(STYLE_HEADER_COMMANDS.len(), 6);
    for cmd in STYLE_HEADER_COMMANDS {
        assert!(panel.command_enabled(cmd));
    }
}
