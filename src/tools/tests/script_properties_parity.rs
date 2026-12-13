use std::sync::Arc;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_settings::{LayeredStorage, MemoryStorage, Settings, SettingsStorage, find_setting};
use hikari_subtitle::SubtitleFormat;
use hikari_tools::reading_limits::{ReadingLimits, reading_limits, script_reading_limits};
use hikari_tools::script_properties::{
    ScriptInfoChange, ScriptPropertiesEdits, apply_script_info, apply_script_properties,
    matrix_names, script_info_on_save, script_properties,
};

const FULL: &str = "\
[Script Info]
Title: Show
ScriptType: v4.00+
PlayResX: 640
PlayResY: 360
WrapStyle: 2
Collisions: Normal
ScaledBorderAndShadow: yes
YCbCr Matrix: TV.709

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn session_from(text: &str) -> DocumentSession {
    DocumentSession::new(load(text), false)
}

fn saved(session: &DocumentSession) -> String {
    String::from_utf8(encode_ass(
        session.document().parts(),
        SaveOptions::default(),
    ))
    .expect("utf8")
}

// parity: ScriptProperties.WhatTheDialogShows
#[test]
fn what_the_dialog_shows() {
    let p = script_properties(&load(FULL));
    assert_eq!(p.title, b"Show");
    assert_eq!(p.play_res_x, 640);
    assert_eq!(p.play_res_y, 360);
    assert_eq!(p.layout_res_x, 0);
    assert_eq!(matrix_names()[p.matrix as usize], b"TV.709");
    assert_eq!(p.wrap_style, 2);
    assert!(!p.reverse_collisions);
    assert!(p.scaled_border_and_shadow);

    let bare = script_properties(&load("[Script Info]\nPlayResY: 480\n\n[Events]\n"));
    assert_eq!(bare.play_res_x, 853);
    assert_eq!(bare.play_res_y, 480);
}

// parity: ScriptProperties.OnlyChangedFieldsAreWrittenAsOneStep
#[test]
fn only_changed_fields_are_written_as_one_step() {
    let mut session = session_from(FULL);
    let mut p = script_properties(session.document());
    let steps = session.history_size();
    apply_script_properties(&mut session, &p, ScriptPropertiesEdits::default(), false)
        .expect("noop");
    assert_eq!(session.history_size(), steps);

    p.original_translation = b"Someone".to_vec();
    p.play_res_x = 1920;
    p.play_res_y = 1080;
    p.wrap_style = 0;
    p.matrix = 0;
    let edits = ScriptPropertiesEdits {
        original_translation: true,
        play_res_x: true,
        play_res_y: true,
        ..ScriptPropertiesEdits::default()
    };
    apply_script_properties(&mut session, &p, edits, false).expect("apply");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Changing the subtitle header"
    );
    let file = saved(&session);
    assert!(
        file.contains("PlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\n"),
        "{file}"
    );
    assert!(
        file.contains("YCbCr Matrix: None\nOriginal Translation: Someone\n"),
        "{file}"
    );
    assert!(session.undo());
    assert_eq!(saved(&session), FULL);
}

// parity: ScriptProperties.SynchPointAndUpdateDetailsRoundTrip
#[test]
fn synch_point_and_update_details_round_trip() {
    let mut session = session_from(
        "[Script Info]\nTitle: Show\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\
         Collisions: Normal\nScaledBorderAndShadow: yes\nSynch Point: 0:00:01.00\n\n[Events]\n",
    );
    let mut p = script_properties(session.document());
    assert_eq!(p.synch_point, b"0:00:01.00");
    assert_eq!(p.update_details, b"");
    p.synch_point = b"Opening song".to_vec();
    p.update_details = b"Fixed the signs".to_vec();
    let edits = ScriptPropertiesEdits {
        synch_point: true,
        update_details: true,
        ..ScriptPropertiesEdits::default()
    };
    let steps = session.history_size();
    apply_script_properties(&mut session, &p, edits, false).expect("apply");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.document().script_info(b"Synch Point"),
        Some(&b"Opening song"[..])
    );
    assert_eq!(
        session.document().script_info(b"Update Details"),
        Some(&b"Fixed the signs"[..])
    );
    let reopened = script_properties(session.document());
    assert_eq!(reopened.synch_point, b"Opening song");
    assert_eq!(reopened.update_details, b"Fixed the signs");
}

// parity: ScriptProperties.LegacyDefaultsOnOk
#[test]
fn legacy_defaults_on_ok() {
    let mut session = session_from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    let p = script_properties(session.document());
    apply_script_properties(&mut session, &p, ScriptPropertiesEdits::default(), false)
        .expect("apply");
    let d = session.document();
    assert_eq!(d.script_info(b"PlayResX"), Some(&b"1280"[..]));
    assert_eq!(d.script_info(b"PlayResY"), Some(&b"720"[..]));
    assert_eq!(d.script_info(b"Title"), Some(&b"HikariSub Ass File"[..]));
    assert_eq!(d.script_info(b"Collisions"), Some(&b"Normal"[..]));
    assert_eq!(d.script_info(b"ScaledBorderAndShadow"), Some(&b"yes"[..]));
    assert_eq!(d.script_info(b"YCbCr Matrix"), None);
}

// parity: ScriptProperties.LayoutResolutionRules
#[test]
fn layout_resolution_rules() {
    let mut a = session_from(FULL);
    let mut p = script_properties(a.document());
    p.layout_res_x = 1280;
    let edits = ScriptPropertiesEdits {
        layout_res_x: true,
        ..ScriptPropertiesEdits::default()
    };
    apply_script_properties(&mut a, &p, edits, false).expect("apply");
    assert_eq!(a.document().script_info(b"LayoutResX"), Some(&b"1280"[..]));
    assert_eq!(a.document().script_info(b"LayoutResY"), None);

    let mut p = script_properties(a.document());
    p.play_res_x = 1920;
    p.play_res_y = 1080;
    let edits = ScriptPropertiesEdits {
        play_res_x: true,
        play_res_y: true,
        ..ScriptPropertiesEdits::default()
    };
    apply_script_properties(&mut a, &p, edits, true).expect("apply");
    assert_eq!(a.document().script_info(b"LayoutResX"), Some(&b"1920"[..]));
    assert_eq!(a.document().script_info(b"LayoutResY"), Some(&b"1080"[..]));

    let mut b = session_from(FULL);
    let mut p = script_properties(b.document());
    p.layout_res_y = 720;
    let edits = ScriptPropertiesEdits {
        layout_res_y: true,
        ..ScriptPropertiesEdits::default()
    };
    apply_script_properties(&mut b, &p, edits, false).expect("apply");
    assert_eq!(b.document().script_info(b"LayoutResY"), Some(&b"720"[..]));
}

// parity: ScriptProperties.OnSaveListsEnabledFieldsThatDiffer
#[test]
fn on_save_lists_enabled_fields_that_differ() {
    let user = MemoryStorage::default();
    let mut layered = LayeredStorage::new(user);
    let mut project = MemoryStorage::default();
    project.write(
        find_setting("scriptProperties.translation").expect("setting"),
        "Team".into(),
    );
    layered.set_project(Arc::new(project), false);
    let mut settings = Settings::new(layered);
    settings.set("scriptProperties.titleOn", true).expect("set");
    settings.set("scriptProperties.title", "Show").expect("set");
    settings
        .set("scriptProperties.translationOn", true)
        .expect("set");
    settings
        .set("scriptProperties.translation", "Mine")
        .expect("set");
    settings
        .set("scriptProperties.timing", "Off, so not written")
        .expect("set");

    let changes = script_info_on_save(&load(FULL), &settings);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].key, b"Original Translation");
    assert_eq!(changes[0].from, b"");
    assert_eq!(changes[0].to, b"Team");

    let mut srt_parts = load_ass(b"").document;
    srt_parts.format = SubtitleFormat::Srt;
    let srt = SubtitleDocument::new(srt_parts);
    assert!(script_info_on_save(&srt, &settings).is_empty());
}

// parity: ScriptProperties.OnSaveChangesAreOneUndoStep
#[test]
fn on_save_changes_are_one_undo_step() {
    let mut session = session_from(FULL);
    let steps = session.history_size();
    apply_script_info(&mut session, &[]).expect("noop");
    assert_eq!(session.history_size(), steps);

    apply_script_info(
        &mut session,
        &[
            ScriptInfoChange {
                key: b"Title".to_vec(),
                from: b"Show".to_vec(),
                to: b"Film".to_vec(),
            },
            ScriptInfoChange {
                key: b"Original Timing".to_vec(),
                from: Vec::new(),
                to: b"Tim".to_vec(),
            },
        ],
    )
    .expect("apply");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(session.document().script_info(b"Title"), Some(&b"Film"[..]));
    assert_eq!(
        session.document().script_info(b"Original Timing"),
        Some(&b"Tim"[..])
    );
    assert!(session.undo());
    assert_eq!(saved(&session), FULL);
}

// parity: ScriptProperties.ReadingLimitsSaveInTheSameStepAndUseMySettingsRemovesThem
#[test]
fn reading_limits_save_in_the_same_step_and_use_my_settings_removes_them() {
    let mut session = session_from(FULL);
    let mut p = script_properties(session.document());
    let steps = session.history_size();
    p.title = b"Renamed".to_vec();
    p.reading_limits = Some(ReadingLimits {
        cps_warning: 12,
        cps_error: 20,
        line_length: 37,
        max_lines: 3,
    });
    let edits = ScriptPropertiesEdits {
        title: true,
        reading_limits: true,
        ..ScriptPropertiesEdits::default()
    };
    apply_script_properties(&mut session, &p, edits, false).expect("apply");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        reading_limits(session.document(), ReadingLimits::default()),
        ReadingLimits {
            cps_warning: 12,
            cps_error: 20,
            line_length: 37,
            max_lines: 3,
        }
    );
    assert_eq!(
        session.document().script_info(b"Title"),
        Some(&b"Renamed"[..])
    );

    p.reading_limits = None;
    let edits = ScriptPropertiesEdits {
        reading_limits: true,
        ..ScriptPropertiesEdits::default()
    };
    apply_script_properties(&mut session, &p, edits, false).expect("clear");
    assert_eq!(session.history_size(), steps + 2);
    assert!(script_reading_limits(session.document()).is_empty());
    assert!(!saved(&session).contains("Hikari "));

    apply_script_properties(&mut session, &p, edits, false).expect("noop");
    assert_eq!(session.history_size(), steps + 2);
}
