use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_editor_core::{
    ReadingLimits, ScriptReadingLimits, apply_reading_limits, cps_severity, profile_reading_limits,
    reading_limits, script_reading_limits,
};
use hikari_settings::{MemoryStorage, SettingValue, Settings};

const EVENTS: &str = "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n";

fn with_info(info: &str) -> String {
    format!("[Script Info]\nScriptType: v4.00+\n{info}{EVENTS}")
}

fn load_doc(ass: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(ass.as_bytes()).document)
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap()
}

// parity: ReadingLimits.SeverityFollowsAegisubsGridGradient
#[test]
fn severity_follows_aegisubs_grid_gradient() {
    let limits = ReadingLimits {
        cps_warning: 15,
        cps_error: 30,
        ..Default::default()
    };
    assert_eq!(cps_severity(&limits, 10), 0.0);
    assert_eq!(cps_severity(&limits, 15), 0.0);
    assert_eq!(cps_severity(&limits, 16), 2.0 / 16.0);
    assert_eq!(cps_severity(&limits, 22), 8.0 / 16.0);
    assert_eq!(cps_severity(&limits, 30), 1.0);
    assert_eq!(cps_severity(&limits, 999), 1.0);
}

// parity: ReadingLimits.AnErrorLevelUnderTheWarningTintsFullyPastTheWarning
#[test]
fn an_error_level_under_the_warning_tints_fully_past_the_warning() {
    let limits = ReadingLimits {
        cps_warning: 20,
        cps_error: 10,
        ..Default::default()
    };
    assert_eq!(cps_severity(&limits, 20), 0.0);
    assert_eq!(cps_severity(&limits, 21), 1.0);
}

// parity: ReadingLimits.TheProfileHoldsTheDefaults
#[test]
fn the_profile_holds_the_defaults() {
    let mut settings = Settings::new(MemoryStorage::default());
    assert_eq!(profile_reading_limits(&settings), ReadingLimits::default());
    assert_eq!(
        profile_reading_limits(&settings),
        ReadingLimits {
            cps_warning: 15,
            cps_error: 30,
            line_length: 43,
            max_lines: 2,
        }
    );
    settings
        .set("grid.cpsWarning", SettingValue::Int(17))
        .unwrap();
    settings.set("grid.maxLines", SettingValue::Int(3)).unwrap();
    assert_eq!(
        profile_reading_limits(&settings),
        ReadingLimits {
            cps_warning: 17,
            cps_error: 30,
            line_length: 43,
            max_lines: 3,
        }
    );
}

// parity: ReadingLimits.ScriptInfoKeysOverrideTheProfileOneByOne
#[test]
fn script_info_keys_override_the_profile_one_by_one() {
    let profile = ReadingLimits {
        cps_warning: 17,
        cps_error: 25,
        line_length: 40,
        max_lines: 3,
    };
    let plain = load_doc(&with_info(""));
    assert_eq!(reading_limits(&plain, profile), profile);
    assert!(script_reading_limits(&plain).is_empty());

    let some = load_doc(&with_info(
        "Hikari CPS Warning: 12\nHikari Line Length: 37\n",
    ));
    assert_eq!(
        reading_limits(&some, profile),
        ReadingLimits {
            cps_warning: 12,
            cps_error: 25,
            line_length: 37,
            max_lines: 3,
        }
    );
    assert_eq!(
        script_reading_limits(&some),
        ScriptReadingLimits {
            cps_warning: Some(12),
            cps_error: None,
            line_length: Some(37),
            max_lines: None,
        }
    );
}

// parity: ReadingLimits.AValueThatIsNotAPositiveIntegerIsIgnored
#[test]
fn a_value_that_is_not_a_positive_integer_is_ignored() {
    let profile = ReadingLimits {
        cps_warning: 17,
        cps_error: 25,
        line_length: 40,
        max_lines: 3,
    };
    let bad = load_doc(&with_info(
        "Hikari CPS Warning: 0\nHikari CPS Error: -4\nHikari Line Length: 4x\nHikari Max Lines: \n",
    ));
    assert_eq!(reading_limits(&bad, profile), profile);
    assert!(script_reading_limits(&bad).is_empty());
}

// parity: ReadingLimits.OverridingWritesAllFourKeysAsOneStepAndUseMySettingsRemovesThem
#[test]
fn overriding_writes_all_four_keys_as_one_step_and_use_my_settings_removes_them() {
    let mut session = DocumentSession::new(load_doc(&with_info("Title: Show\n")), false);
    let steps = session.history_size();
    let custom = ReadingLimits {
        cps_warning: 12,
        cps_error: 20,
        line_length: 37,
        max_lines: 3,
    };
    apply_reading_limits(&mut session, Some(custom)).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    let text = saved(session.document());
    assert!(text.contains("Hikari CPS Warning: 12\n"), "{text}");
    assert!(text.contains("Hikari CPS Error: 20\n"), "{text}");
    assert!(text.contains("Hikari Line Length: 37\n"), "{text}");
    assert!(text.contains("Hikari Max Lines: 3\n"), "{text}");

    apply_reading_limits(&mut session, Some(custom)).unwrap();
    assert_eq!(session.history_size(), steps + 1);

    apply_reading_limits(&mut session, None).unwrap();
    assert_eq!(session.history_size(), steps + 2);
    assert!(!saved(session.document()).contains("Hikari "));
    assert!(script_reading_limits(session.document()).is_empty());

    apply_reading_limits(&mut session, None).unwrap();
    assert_eq!(session.history_size(), steps + 2);

    assert!(session.undo());
    assert_eq!(
        reading_limits(session.document(), ReadingLimits::default()),
        custom
    );
}

// parity: ReadingLimits.AegisubStyleKeysTheFileHoldsSurviveARoundTrip
#[test]
fn aegisub_style_keys_the_file_holds_survive_a_round_trip() {
    let info = "Title: Show\nScript Updated By: Aegisub 3.5\nAegisub Scroll Position: 4\nAegisub Active Line: 7\nAegisub Video Zoom Percent: 0.5\n";
    let mut session = DocumentSession::new(load_doc(&with_info(info)), false);
    let custom = ReadingLimits {
        cps_warning: 12,
        cps_error: 20,
        line_length: 37,
        max_lines: 3,
    };
    apply_reading_limits(&mut session, Some(custom)).unwrap();
    apply_reading_limits(&mut session, None).unwrap();
    assert_eq!(
        saved(session.document()),
        saved(&load_doc(&with_info(info)))
    );

    apply_reading_limits(&mut session, Some(custom)).unwrap();
    let text = saved(session.document());
    for key in [
        "Aegisub Scroll Position: 4\n",
        "Aegisub Active Line: 7\n",
        "Aegisub Video Zoom Percent: 0.5\n",
        "Script Updated By: Aegisub 3.5\n",
    ] {
        assert!(text.contains(key), "{key}");
    }
    assert_eq!(
        reading_limits(&load_doc(&text), ReadingLimits::default()),
        custom
    );
}
