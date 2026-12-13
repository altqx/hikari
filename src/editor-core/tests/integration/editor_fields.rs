use hikari_editor_core::{
    LegacyTimebase, TimeFieldForm, TimeFieldRole, TimeFieldState, edited_duration_text,
    editor_time_texts, time_field_form, to_utf8, to_utf16, type_into_time_field, typed_time,
};
use hikari_subtitle::{DocumentTime, Line, SubtitleFormat};

fn line_ms(start_ms: i64, end_ms: i64) -> Line {
    let mut l = Line::default();
    l.start.value = DocumentTime::from_microseconds(start_ms * 1000);
    l.end.value = DocumentTime::from_microseconds(end_ms * 1000);
    l
}

fn cfr() -> LegacyTimebase {
    LegacyTimebase::new((0..500).map(|i| i * 40).collect(), 25.0)
}

fn vfr() -> LegacyTimebase {
    LegacyTimebase::new(vec![0, 40, 81, 120, 200, 210, 300], 23.976)
}

fn at_sel(text: &str, start: usize, end: usize) -> TimeFieldState {
    TimeFieldState::from_str(text, start, end)
}

fn at_caret(text: &str, caret: usize) -> TimeFieldState {
    at_sel(text, caret, caret)
}

fn typed_keys(form: TimeFieldForm, mut field: TimeFieldState, keys: &str) -> (TimeFieldState, i32) {
    let mut bells = 0;
    for ch in to_utf16(keys) {
        let e = type_into_time_field(form, &field, ch);
        bells += i32::from(e.bell);
        field = e.state;
    }
    (field, bells)
}

// parity: EditorTimes.EachFormatShowsItsOwnFieldText
#[test]
fn each_format_shows_its_own_field_text() {
    let l = line_ms(1234, 5678);
    let t = editor_time_texts(&l, SubtitleFormat::Ass, None);
    assert_eq!(t.start, "0:00:01.23");
    assert_eq!(t.end, "0:00:05.67");
    assert_eq!(t.duration, "0:00:04.44");
    let t = editor_time_texts(&l, SubtitleFormat::Srt, None);
    assert_eq!(t.start, "00:00:01,234");
    assert_eq!(t.duration, "00:00:04,444");
    let t = editor_time_texts(&l, SubtitleFormat::TmPlayer, None);
    assert_eq!(t.start, "00:00:01");
    assert_eq!(t.end, "00:00:05");
    let t = editor_time_texts(&l, SubtitleFormat::Mpl2, None);
    assert_eq!(t.start, "13");
    assert_eq!(t.end, "57");
    assert_eq!(t.duration, "45");
    let mut m = l;
    m.start_frame = Some(30);
    m.end_frame = Some(136);
    let t = editor_time_texts(&m, SubtitleFormat::MicroDvd, None);
    assert_eq!(t.start, "30");
    assert_eq!(t.end, "136");
    assert_eq!(t.duration, "106");
    let t = editor_time_texts(&line_ms(5000, 1000), SubtitleFormat::Ass, None);
    assert_eq!(t.duration, "0:00:00.00");
}

// parity: EditorTimes.FramesOnACfrTimebase
#[test]
fn frames_on_a_cfr_timebase() {
    let tb = cfr();
    let t = editor_time_texts(&line_ms(1000, 2000), SubtitleFormat::Ass, Some(&tb));
    assert_eq!(t.start, "25");
    assert_eq!(t.end, "49");
    assert_eq!(t.duration, "25");
    assert_eq!(
        editor_time_texts(&line_ms(1001, 2000), SubtitleFormat::Ass, Some(&tb)).start,
        "26"
    );
    assert_eq!(
        editor_time_texts(&line_ms(2000, 1000), SubtitleFormat::Ass, Some(&tb)).duration,
        "1"
    );
    assert_eq!(
        edited_duration_text(&line_ms(1000, 2000), SubtitleFormat::Ass, Some(&tb)),
        "25"
    );
    assert_eq!(
        edited_duration_text(&line_ms(1000, 1050), SubtitleFormat::Ass, Some(&tb)),
        "2"
    );
    assert_eq!(
        edited_duration_text(&line_ms(1000, 2000), SubtitleFormat::Ass, None),
        "0:00:01.00"
    );
}

// parity: EditorTimes.FramesOnAVfrTimebase
#[test]
fn frames_on_a_vfr_timebase() {
    let tb = vfr();
    let t = editor_time_texts(&line_ms(41, 200), SubtitleFormat::Ass, Some(&tb));
    assert_eq!(t.start, "2");
    assert_eq!(t.end, "3");
    assert_eq!(t.duration, "2");
    let start = typed_time(
        "2",
        TimeFieldRole::Start,
        SubtitleFormat::Ass,
        None,
        Some(&tb),
    )
    .unwrap();
    assert_eq!(start.ms, 60);
    let end = typed_time(
        "3",
        TimeFieldRole::End,
        SubtitleFormat::Ass,
        None,
        Some(&tb),
    )
    .unwrap();
    assert_eq!(end.ms, 160);
    let duration = typed_time(
        "3",
        TimeFieldRole::Duration,
        SubtitleFormat::Ass,
        None,
        Some(&tb),
    )
    .unwrap();
    assert_eq!(duration.ms, 120);
}

// parity: EditorTimes.FramesNeedAnExactTimebase
#[test]
fn frames_need_an_exact_timebase() {
    let estimated = LegacyTimebase::new(vec![], 25.0);
    assert_eq!(
        editor_time_texts(&line_ms(1000, 2000), SubtitleFormat::Ass, Some(&estimated)).start,
        "0:00:01.00"
    );
    assert_eq!(
        typed_time(
            "0:00:03.00",
            TimeFieldRole::Start,
            SubtitleFormat::Ass,
            None,
            Some(&estimated)
        )
        .unwrap()
        .ms,
        3000
    );
}

// parity: EditorTimes.TypedTimesInEachFormat
#[test]
fn typed_times_in_each_format() {
    let at = |text: &str, format: SubtitleFormat| {
        typed_time(text, TimeFieldRole::Start, format, None, None)
    };
    assert_eq!(at("0:01:02.34", SubtitleFormat::Ass).unwrap().ms, 62340);
    assert_eq!(
        at("01:01:02,345", SubtitleFormat::Srt).unwrap().ms,
        3_662_345
    );
    assert_eq!(at("00:01:02", SubtitleFormat::TmPlayer).unwrap().ms, 62000);
    assert_eq!(at("15", SubtitleFormat::Mpl2).unwrap().ms, 1500);
    assert!(at("0:01:02,34", SubtitleFormat::Ass).is_none());
    assert!(at("0:01:02.34", SubtitleFormat::Srt).is_none());
    assert!(at("00:61:02", SubtitleFormat::TmPlayer).is_none());
    assert!(at("1.5", SubtitleFormat::Mpl2).is_none());
    assert!(at("-3", SubtitleFormat::MicroDvd).is_none());
    assert_eq!(at("", SubtitleFormat::Mpl2).unwrap().ms, 0);
    assert_eq!(at("", SubtitleFormat::MicroDvd).unwrap().frame, Some(0));
}

// parity: TimeField.TheFormFollowsTheFormatAndTheFramesSwitch
#[test]
fn the_form_follows_the_format_and_the_frames_switch() {
    assert_eq!(
        time_field_form(SubtitleFormat::Ass, None),
        TimeFieldForm::Ass
    );
    assert_eq!(
        time_field_form(SubtitleFormat::PlainText, None),
        TimeFieldForm::Ass
    );
    assert_eq!(
        time_field_form(SubtitleFormat::Srt, None),
        TimeFieldForm::Srt
    );
    assert_eq!(
        time_field_form(SubtitleFormat::TmPlayer, None),
        TimeFieldForm::TmPlayer
    );
    assert_eq!(
        time_field_form(SubtitleFormat::Mpl2, None),
        TimeFieldForm::Number
    );
    assert_eq!(
        time_field_form(SubtitleFormat::MicroDvd, None),
        TimeFieldForm::Number
    );
    let tb = cfr();
    assert_eq!(
        time_field_form(SubtitleFormat::Srt, Some(&tb)),
        TimeFieldForm::Number
    );
    let estimated = LegacyTimebase::new(vec![], 25.0);
    assert_eq!(
        time_field_form(SubtitleFormat::Srt, Some(&estimated)),
        TimeFieldForm::Srt
    );
}

// parity: TimeField.TypingOverwritesAndSkipsTheSeparators
#[test]
fn typing_overwrites_and_skips_the_separators() {
    let (field, bells) = typed_keys(TimeFieldForm::Ass, at_caret("0:00:01.50", 0), "12345678");
    assert_eq!(to_utf8(&field.text), "1:23:45.67");
    assert_eq!(field.selection_start, 10);
    assert_eq!(bells, 1);
    let (field, bells) = typed_keys(TimeFieldForm::Srt, at_caret("00:00:01,500", 3), "1234567");
    assert_eq!(to_utf8(&field.text), "00:12:34,567");
    assert_eq!(bells, 0);
    let (field, bells) = typed_keys(TimeFieldForm::TmPlayer, at_caret("00:00:01", 2), "0203");
    assert_eq!(to_utf8(&field.text), "00:02:03");
    assert_eq!(field.selection_start, 8);
    assert_eq!(bells, 0);
    let (field, bells) = typed_keys(TimeFieldForm::Ass, at_caret("0:00:01.50", 0), "0:00:02.50x");
    assert_eq!(to_utf8(&field.text), "0:00:02.50");
    assert_eq!(bells, 4);
}

// parity: TimeField.ADigitOverASelectionZeroesItFirst
#[test]
fn a_digit_over_a_selection_zeroes_it_first() {
    let e = type_into_time_field(
        TimeFieldForm::Ass,
        &at_sel("1:23:45.67", 2, 9),
        u16::from(b'4'),
    );
    assert_eq!(to_utf8(&e.state.text), "1:40:00.07");
    assert_eq!(e.state.selection_start, 3);
    assert_eq!(e.state.selection_end, 3);
    assert_eq!(
        to_utf8(
            &typed_keys(
                TimeFieldForm::Ass,
                at_sel("1:23:45.67", 0, 10),
                "0:00:03.25"
            )
            .0
            .text
        ),
        "0:00:03.25"
    );
    assert_eq!(
        to_utf8(
            &typed_keys(TimeFieldForm::Ass, at_sel("1:23:45.67", 0, 10), "3")
                .0
                .text
        ),
        "3:00:00.00"
    );
    let e = type_into_time_field(
        TimeFieldForm::Ass,
        &at_sel("1:23:45.67", 2, 9),
        u16::from(b'a'),
    );
    assert!(e.bell);
    assert!(!e.changed);
    assert_eq!(to_utf8(&e.state.text), "1:23:45.67");
}
