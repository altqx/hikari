use hikari_editor_core::{
    LAYER_RANGE, LegacyTimebase, MARGIN_RANGE, NumberFieldDrag, TIME_FIELD_MAX_MS, TimeCtrlForm,
    TimeFieldForm, TimeFieldMouse, TimeFieldRole, TimeFieldState, backspace_time_field,
    begin_time_field_drag, drag_number_field, drag_time_field, edited_duration_text,
    editor_time_texts, field_precision_time, layer_value, legacy_alignment, micro_dvd_field_time,
    number_field_value, paste_into_time_field, time_field_form, time_field_mouse_step,
    time_field_step, to_utf8, to_utf16, type_into_time_field, typed_time, wheel_number_field,
    wheel_time_field,
};
use hikari_subtitle::{DocumentTime, FrameRate, Line, Provenance, SubtitleFormat};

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

fn opt_text(r: Option<Vec<u16>>) -> String {
    r.map_or_else(|| "none".into(), |v| to_utf8(&v))
}

fn opt_refused(r: Option<Vec<u16>>) -> String {
    r.map_or_else(|| "refused".into(), |v| to_utf8(&v))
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

// parity: EditorTimes.FieldsShowTimesUpTo99Hours
#[test]
fn fields_show_times_up_to_99_hours() {
    let t = editor_time_texts(&line_ms(36_000_000, 359_999_999), SubtitleFormat::Ass, None);
    assert_eq!(t.start, "10:00:00.00");
    assert_eq!(t.end, "99:59:59.99");
    let t = editor_time_texts(
        &line_ms(360_000_000, 400_000_000),
        SubtitleFormat::Ass,
        None,
    );
    assert_eq!(t.start, "99:59:59.99");
    assert_eq!(t.end, "99:59:59.99");
    let t = editor_time_texts(
        &line_ms(360_000_000, 400_000_000),
        SubtitleFormat::Srt,
        None,
    );
    assert_eq!(t.start, "99:59:59,999");
    let t = editor_time_texts(
        &line_ms(360_000_000, 400_000_000),
        SubtitleFormat::TmPlayer,
        None,
    );
    assert_eq!(t.start, "99:59:59");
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

// parity: EditorTimes.TypedTimesStopAt99Hours
#[test]
fn typed_times_stop_at_99_hours() {
    let at = |text: &str, format: SubtitleFormat| {
        typed_time(text, TimeFieldRole::Start, format, None, None)
            .unwrap()
            .ms
    };
    assert_eq!(at("12:01:02.34", SubtitleFormat::Ass), 43_262_340);
    assert_eq!(at("99:59:59.99", SubtitleFormat::Ass), 359_999_990);
    assert_eq!(at("123:00:00.00", SubtitleFormat::Ass), 359_999_990);
    assert_eq!(at("99:59:59,999", SubtitleFormat::Srt), TIME_FIELD_MAX_MS);
    assert_eq!(at("123:00:00,000", SubtitleFormat::Srt), TIME_FIELD_MAX_MS);
    assert_eq!(at("123:00:00", SubtitleFormat::TmPlayer), TIME_FIELD_MAX_MS);
}

// parity: EditorTimes.ClockTimesTakeTwoToNineHourDigitsAndExactFractions
#[test]
fn clock_times_take_two_to_nine_hour_digits_and_exact_fractions() {
    let at = |text: &str, format: SubtitleFormat| {
        typed_time(text, TimeFieldRole::Start, format, None, None)
    };
    assert_eq!(
        at("123456789:59:59,999", SubtitleFormat::Srt).unwrap().ms,
        TIME_FIELD_MAX_MS
    );
    assert_eq!(
        at("10:00:00", SubtitleFormat::TmPlayer).unwrap().ms,
        36_000_000
    );
    for bad in [
        "1:00:00,000",
        "1234567890:00:00,000",
        "00:00:00,00",
        "00:00:00,0000",
        "00:00:00.000",
        "00:60:00,000",
        "00:00:60,000",
        "00:0a:00,000",
        "0a:00:00,000",
        "00:00:00,00a",
        "00-00:00,000",
        "00:00:00",
        "",
    ] {
        assert!(at(bad, SubtitleFormat::Srt).is_none(), "{bad}");
    }
    for bad in ["0:00:00", "00:00:00,000", "00:00:0", "00:00:000", ":00:00"] {
        assert!(at(bad, SubtitleFormat::TmPlayer).is_none(), "{bad}");
    }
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

// parity: TimeField.ADigitAfterAColonIsAtMostFive
#[test]
fn a_digit_after_a_colon_is_at_most_five() {
    assert_eq!(
        to_utf8(
            &typed_keys(TimeFieldForm::Ass, at_caret("0:00:01.50", 2), "9")
                .0
                .text
        ),
        "0:50:01.50"
    );
    assert_eq!(
        to_utf8(
            &typed_keys(TimeFieldForm::Ass, at_caret("0:00:01.50", 4), "9")
                .0
                .text
        ),
        "0:00:51.50"
    );
    assert_eq!(
        to_utf8(
            &typed_keys(TimeFieldForm::Ass, at_caret("0:00:01.50", 0), "9")
                .0
                .text
        ),
        "9:00:01.50"
    );
    assert_eq!(
        to_utf8(
            &typed_keys(TimeFieldForm::Ass, at_caret("0:00:01.50", 7), "9")
                .0
                .text
        ),
        "0:00:01.90"
    );
    assert_eq!(
        to_utf8(
            &typed_keys(TimeFieldForm::Srt, at_caret("00:00:01,500", 6), "7")
                .0
                .text
        ),
        "00:00:51,500"
    );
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

// parity: TimeField.BackspaceZeroesDigits
#[test]
fn backspace_zeroes_digits() {
    let e = backspace_time_field(&at_caret("1:23:45.67", 4));
    assert_eq!(to_utf8(&e.state.text), "1:20:45.67");
    assert_eq!(e.state.selection_start, 3);
    let e = backspace_time_field(&at_caret("1:23:45.67", 3));
    assert_eq!(to_utf8(&e.state.text), "1:03:45.67");
    assert_eq!(e.state.selection_start, 1);
    let e = backspace_time_field(&at_caret("1:23:45.67", 5));
    assert_eq!(to_utf8(&e.state.text), "1:23:45.67");
    assert!(!e.changed);
    assert_eq!(e.state.selection_start, 4);
    let e = backspace_time_field(&at_sel("1:23:45.67", 2, 9));
    assert_eq!(to_utf8(&e.state.text), "1:00:00.07");
    assert_eq!(e.state.selection_start, 1);
    let e = backspace_time_field(&at_caret("1:23:45.67", 0));
    assert!(!e.changed);
    assert!(!e.bell);
    let e = backspace_time_field(&at_sel("00:12:34,567", 0, 12));
    assert_eq!(to_utf8(&e.state.text), "00:00:00,000");
    assert_eq!(e.state.selection_start, 0);
}

// parity: TimeField.PasteTakesOnlyAWholeTimeOfTheForm
#[test]
fn paste_takes_only_a_whole_time_of_the_form() {
    let e = paste_into_time_field(
        TimeFieldForm::Ass,
        &at_caret("0:00:01.50", 3),
        &to_utf16("1:02:03.04"),
    );
    assert!(e.changed);
    assert_eq!(to_utf8(&e.state.text), "1:02:03.04");
    assert_eq!(e.state.selection_start, 0);
    assert_eq!(e.state.selection_end, 10);
    assert_eq!(
        to_utf8(
            &paste_into_time_field(
                TimeFieldForm::Srt,
                &at_caret("00:00:01,500", 0),
                &to_utf16("01:02:03,456")
            )
            .state
            .text
        ),
        "01:02:03,456"
    );
    assert_eq!(
        to_utf8(
            &paste_into_time_field(
                TimeFieldForm::TmPlayer,
                &at_caret("00:00:01", 0),
                &to_utf16("01:02:03")
            )
            .state
            .text
        ),
        "01:02:03"
    );
    assert_eq!(
        to_utf8(
            &paste_into_time_field(
                TimeFieldForm::Ass,
                &at_caret("0:00:01.50", 0),
                &to_utf16("42:02:03.04")
            )
            .state
            .text
        ),
        "42:02:03.04"
    );
    assert_eq!(
        to_utf8(
            &paste_into_time_field(
                TimeFieldForm::Ass,
                &at_caret("12:00:01.50", 0),
                &to_utf16("3:02:03.04")
            )
            .state
            .text
        ),
        "3:02:03.04"
    );
    for bad in [
        "1:02:03,04",
        "1:62:03.04",
        "1:02:63.04",
        "123:02:03.04",
        "1:02:03.0",
        "12",
        " 1:02:03.04",
        "12:62:03.04",
        "",
    ] {
        let e = paste_into_time_field(
            TimeFieldForm::Ass,
            &at_caret("0:00:01.50", 3),
            &to_utf16(bad),
        );
        assert!(e.bell);
        assert!(!e.changed);
        assert_eq!(to_utf8(&e.state.text), "0:00:01.50");
    }
    assert!(
        paste_into_time_field(
            TimeFieldForm::Srt,
            &at_caret("00:00:01,500", 0),
            &to_utf16("1:02:03.04")
        )
        .bell
    );
    assert!(
        paste_into_time_field(
            TimeFieldForm::TmPlayer,
            &at_caret("00:00:01", 0),
            &to_utf16("01:02:03,456")
        )
        .bell
    );
}

// parity: TimeField.NumbersTakeDigitsOnly
#[test]
fn numbers_take_digits_only() {
    let (field, bells) = typed_keys(TimeFieldForm::Number, at_caret("12", 2), "3a4");
    assert_eq!(to_utf8(&field.text), "1234");
    assert_eq!(bells, 1);
    let (field, bells) = typed_keys(TimeFieldForm::Number, at_sel("1234", 1, 3), "9");
    assert_eq!(to_utf8(&field.text), "194");
    assert_eq!(field.selection_start, 2);
    assert_eq!(bells, 0);
    let (field, bells) = typed_keys(TimeFieldForm::Number, at_caret("123456789", 9), "0");
    assert_eq!(to_utf8(&field.text), "123456789");
    assert_eq!(bells, 1);
    let e = paste_into_time_field(TimeFieldForm::Number, &at_sel("12", 1, 2), &to_utf16("345"));
    assert_eq!(to_utf8(&e.state.text), "1345");
    assert_eq!(e.state.selection_start, 4);
    assert_eq!(
        to_utf8(
            &paste_into_time_field(
                TimeFieldForm::Number,
                &at_caret("1234567", 7),
                &to_utf16("8901")
            )
            .state
            .text
        ),
        "123456789"
    );
    for bad in ["-5", "1.5", "0:00:01.00", ""] {
        assert!(
            paste_into_time_field(TimeFieldForm::Number, &at_caret("12", 2), &to_utf16(bad)).bell
        );
    }
}

// parity: TimeField.TheMouseStepsTheColumnsUnit
#[test]
fn the_mouse_steps_the_columns_unit() {
    for (col, step) in [
        (0, 3_600_000),
        (1, 3_600_000),
        (2, 60_000),
        (4, 60_000),
        (5, 1000),
        (7, 1000),
        (8, 10),
        (10, 10),
    ] {
        assert_eq!(time_field_step(TimeFieldForm::Ass, col, &[]), step, "{col}");
    }
    for (col, step) in [
        (2, 3_600_000),
        (3, 60_000),
        (5, 60_000),
        (6, 1000),
        (8, 1000),
        (9, 10),
        (12, 10),
    ] {
        assert_eq!(time_field_step(TimeFieldForm::Srt, col, &[]), step, "{col}");
    }
    assert_eq!(time_field_step(TimeFieldForm::TmPlayer, 8, &[]), 1000);
    let wide = to_utf16("12:34:56.78");
    for (col, step) in [
        (0, 3_600_000),
        (2, 3_600_000),
        (3, 60_000),
        (6, 1000),
        (9, 10),
        (11, 10),
    ] {
        assert_eq!(
            time_field_step(TimeFieldForm::Ass, col, &wide),
            step,
            "{col}"
        );
    }
}

// parity: TimeField.TheWheelStepsWholeNotches
#[test]
fn the_wheel_steps_whole_notches() {
    let wheel = |form: TimeCtrlForm, text: &str, col: usize, notches: i32| {
        opt_refused(wheel_time_field(
            TimeFieldMouse {
                form,
                frames: false,
            },
            &to_utf16(text),
            col,
            notches,
        ))
    };
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:01:02.03", 9, 1), "0:01:02.04");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:01:02.03", 6, -2), "0:01:00.03");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:01:02.03", 3, 3), "0:04:02.03");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:01:02.03", 0, 1), "1:01:02.03");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:00:59.99", 9, 1), "0:01:00.00");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:00:00.05", 9, -1), "0:00:00.04");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:00:00.05", 6, -1), "refused");
    assert_eq!(wheel(TimeCtrlForm::Ass, "9:30:00.00", 0, 1), "10:30:00.00");
    assert_eq!(wheel(TimeCtrlForm::Ass, "9:59:59.99", 9, 1), "10:00:00.00");
    assert_eq!(
        wheel(TimeCtrlForm::Ass, "10:30:00.00", 4, -1),
        "10:29:00.00"
    );
    assert_eq!(wheel(TimeCtrlForm::Ass, "10:30:00.00", 1, -1), "9:30:00.00");
    assert_eq!(wheel(TimeCtrlForm::Ass, "99:30:00.00", 0, 1), "refused");
    assert_eq!(wheel(TimeCtrlForm::Ass, "99:59:59.99", 10, 1), "refused");
    assert_eq!(wheel(TimeCtrlForm::Ass, "0:00:01.00", 9, 0), "refused");
    assert_eq!(
        wheel(TimeCtrlForm::Srt, "00:00:01,005", 10, 1),
        "00:00:01,015"
    );
    assert_eq!(
        wheel(TimeCtrlForm::Srt, "01:00:01,005", 1, -1),
        "00:00:01,005"
    );
    assert_eq!(wheel(TimeCtrlForm::TmPlayer, "00:00:01", 8, 2), "00:00:03");
    assert_eq!(wheel(TimeCtrlForm::Ass, "", 9, 1), "0:00:00.01");
}

// parity: TimeField.TheWheelStepsTheNumberShown
#[test]
fn the_wheel_steps_the_number_shown() {
    let wheel = |form: TimeCtrlForm, frames: bool, text: &str, col: usize, notches: i32| {
        opt_refused(wheel_time_field(
            TimeFieldMouse { form, frames },
            &to_utf16(text),
            col,
            notches,
        ))
    };
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, false, "120", 1, 1), "121");
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, false, "120", 0, -3), "117");
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, false, "1", 0, -1), "0");
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, false, "3", 0, -3), "0");
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, false, "0", 0, -1), "refused");
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, false, "", 0, 1), "1");
    assert_eq!(
        wheel(TimeCtrlForm::MicroDvd, false, "999999999", 0, 1),
        "refused"
    );
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "12", 1, 1), "13");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "12", 0, 5), "17");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "12", 1, -1), "11");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "12", 1, -12), "0");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "0", 0, -1), "refused");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "3599998", 0, 1), "3599999");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, false, "3599999", 0, 1), "refused");
    assert_eq!(wheel(TimeCtrlForm::MicroDvd, true, "25", 1, 2), "27");
    assert_eq!(wheel(TimeCtrlForm::Ass, true, "24", 0, 1), "25");
    assert_eq!(wheel(TimeCtrlForm::Ass, true, "0024", 3, -1), "23");
    assert_eq!(wheel(TimeCtrlForm::Srt, true, "24", 1, -1), "23");
    assert_eq!(wheel(TimeCtrlForm::Mpl2, true, "24", 0, -1), "23");
    assert_eq!(wheel(TimeCtrlForm::TmPlayer, true, "0", 0, -1), "refused");
    assert_eq!(wheel(TimeCtrlForm::Ass, true, "", 0, 1), "1");
    assert_eq!(wheel(TimeCtrlForm::Ass, true, "999999999", 0, 1), "refused");
    assert_eq!(
        time_field_mouse_step(
            TimeFieldMouse {
                form: TimeCtrlForm::Mpl2,
                frames: false
            },
            0,
            &[]
        ),
        1
    );
    assert_eq!(
        time_field_mouse_step(
            TimeFieldMouse {
                form: TimeCtrlForm::TmPlayer,
                frames: true
            },
            2,
            &[]
        ),
        1
    );
    assert_eq!(
        time_field_mouse_step(
            TimeFieldMouse {
                form: TimeCtrlForm::TmPlayer,
                frames: false
            },
            2,
            &[]
        ),
        3_600_000
    );
}

// parity: TimeField.TheRightButtonDragsTheTime
#[test]
fn the_right_button_drags_the_time() {
    let ass = TimeFieldMouse {
        form: TimeCtrlForm::Ass,
        frames: false,
    };
    let mut drag = begin_time_field_drag(ass, &to_utf16("0:01:02.03"), 6, 100, 50);
    assert_eq!(drag.value, 62030);
    assert_eq!(drag.step, 1000);
    assert_eq!(opt_text(drag_time_field(ass, &mut drag, 100, 43)), "none");
    assert_eq!(
        opt_text(drag_time_field(ass, &mut drag, 100, 42)),
        "0:01:03.03"
    );
    assert_eq!(
        opt_text(drag_time_field(ass, &mut drag, 103, 30)),
        "0:01:04.03"
    );
    assert_eq!(
        opt_text(drag_time_field(ass, &mut drag, 103, 38)),
        "0:01:03.03"
    );
    assert_eq!(opt_text(drag_time_field(ass, &mut drag, 112, 38)), "none");
    assert_eq!(
        opt_text(drag_time_field(ass, &mut drag, 113, 38)),
        "0:01:13.03"
    );
    assert_eq!(
        opt_text(drag_time_field(ass, &mut drag, 100, 40)),
        "0:01:03.03"
    );
    assert_eq!(
        opt_text(drag_time_field(ass, &mut drag, 110, 30)),
        "0:01:04.03"
    );
    let mut hours = begin_time_field_drag(ass, &to_utf16("0:30:00.00"), 0, 0, 0);
    assert_eq!(
        opt_text(drag_time_field(ass, &mut hours, 0, 8)),
        "0:00:00.00"
    );
    for i in 1..=101 {
        drag_time_field(ass, &mut hours, 0, 8 - 8 * i);
    }
    assert_eq!(hours.value, TIME_FIELD_MAX_MS);
    assert_eq!(
        opt_text(drag_time_field(ass, &mut hours, 0, -1000)),
        "99:59:59.99"
    );
    let srt = TimeFieldMouse {
        form: TimeCtrlForm::Srt,
        frames: false,
    };
    let mut s = begin_time_field_drag(srt, &to_utf16("00:00:01,005"), 11, 0, 0);
    assert_eq!(
        opt_text(drag_time_field(srt, &mut s, 0, -8)),
        "00:00:01,015"
    );
}

// parity: TimeField.TheRightButtonDragsTheNumberShown
#[test]
fn the_right_button_drags_the_number_shown() {
    let mpl2 = TimeFieldMouse {
        form: TimeCtrlForm::Mpl2,
        frames: false,
    };
    let mut m = begin_time_field_drag(mpl2, &to_utf16("12"), 1, 0, 0);
    assert_eq!(m.value, 12);
    assert_eq!(m.step, 1);
    assert_eq!(opt_text(drag_time_field(mpl2, &mut m, 0, -7)), "none");
    assert_eq!(opt_text(drag_time_field(mpl2, &mut m, 0, -8)), "13");
    assert_eq!(opt_text(drag_time_field(mpl2, &mut m, 0, -16)), "14");
    assert_eq!(opt_text(drag_time_field(mpl2, &mut m, 10, -16)), "24");
    assert_eq!(opt_text(drag_time_field(mpl2, &mut m, 10, -8)), "23");
    let mut down = begin_time_field_drag(mpl2, &to_utf16("1"), 0, 0, 0);
    assert_eq!(opt_text(drag_time_field(mpl2, &mut down, -10, 0)), "0");
    assert_eq!(opt_text(drag_time_field(mpl2, &mut down, -10, 8)), "none");
    assert_eq!(down.value, 0);
    let mut top = begin_time_field_drag(mpl2, &to_utf16("3599995"), 0, 0, 0);
    assert_eq!(opt_text(drag_time_field(mpl2, &mut top, 10, 0)), "3599999");

    let mdvd = TimeFieldMouse {
        form: TimeCtrlForm::MicroDvd,
        frames: false,
    };
    let mut d = begin_time_field_drag(mdvd, &to_utf16("25"), 0, 0, 0);
    assert_eq!(opt_text(drag_time_field(mdvd, &mut d, 0, -8)), "26");
    assert_eq!(opt_text(drag_time_field(mdvd, &mut d, 0, 0)), "25");
    assert_eq!(opt_text(drag_time_field(mdvd, &mut d, 0, 8)), "24");
    assert_eq!(opt_text(drag_time_field(mdvd, &mut d, -10, 8)), "14");
    let mut zero = begin_time_field_drag(mdvd, &to_utf16("0"), 0, 0, 0);
    assert_eq!(opt_text(drag_time_field(mdvd, &mut zero, 0, 8)), "none");
    assert_eq!(opt_text(drag_time_field(mdvd, &mut zero, 0, -8)), "1");

    let frames = TimeFieldMouse {
        form: TimeCtrlForm::Ass,
        frames: true,
    };
    let mut f = begin_time_field_drag(frames, &to_utf16("24"), 1, 0, 0);
    assert_eq!(f.step, 1);
    assert_eq!(opt_text(drag_time_field(frames, &mut f, 0, -8)), "25");
    assert_eq!(opt_text(drag_time_field(frames, &mut f, 0, 0)), "24");
    assert_eq!(opt_text(drag_time_field(frames, &mut f, 10, 0)), "34");
    let mdvd_frames = TimeFieldMouse {
        form: TimeCtrlForm::MicroDvd,
        frames: true,
    };
    let mut g = begin_time_field_drag(mdvd_frames, &to_utf16("25"), 1, 0, 0);
    assert_eq!(opt_text(drag_time_field(mdvd_frames, &mut g, 0, -8)), "26");
}

// parity: NumberField.TheMouseStepsTheValueWithinTheRange
#[test]
fn the_mouse_steps_the_value_within_the_range() {
    let mut v = 5;
    assert_eq!(opt_text(wheel_number_field(&mut v, 1, MARGIN_RANGE)), "6");
    assert_eq!(opt_text(wheel_number_field(&mut v, -3, MARGIN_RANGE)), "3");
    assert_eq!(
        opt_text(wheel_number_field(&mut v, 0, MARGIN_RANGE)),
        "none"
    );
    let mut top = 9998;
    assert_eq!(
        opt_text(wheel_number_field(&mut top, 3, MARGIN_RANGE)),
        "9999"
    );
    assert_eq!(top, 9999);
    assert_eq!(
        opt_text(wheel_number_field(&mut top, 1, MARGIN_RANGE)),
        "none"
    );
    assert_eq!(
        opt_text(wheel_number_field(&mut top, -1, MARGIN_RANGE)),
        "9998"
    );
    let mut low = 2;
    assert_eq!(
        opt_text(wheel_number_field(&mut low, -3, MARGIN_RANGE)),
        "0"
    );
    assert_eq!(low, 0);
    assert_eq!(opt_text(wheel_number_field(&mut low, 1, MARGIN_RANGE)), "1");
    let mut layer = -10_000_000;
    assert_eq!(
        opt_text(wheel_number_field(&mut layer, -1, LAYER_RANGE)),
        "none"
    );
    assert_eq!(
        opt_text(wheel_number_field(&mut layer, 2, LAYER_RANGE)),
        "-9999998"
    );
    let mut typed = 20000;
    assert_eq!(
        opt_text(wheel_number_field(&mut typed, 1, MARGIN_RANGE)),
        "9999"
    );
    typed = 20000;
    assert_eq!(
        opt_text(wheel_number_field(&mut typed, -1, MARGIN_RANGE)),
        "9999"
    );
    let mut d = NumberFieldDrag {
        value: 9997,
        x: 0,
        y: 0,
    };
    assert_eq!(
        opt_text(drag_number_field(&mut d, 0, -7, MARGIN_RANGE)),
        "none"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut d, 0, -8, MARGIN_RANGE)),
        "9998"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut d, 0, -16, MARGIN_RANGE)),
        "9999"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut d, 0, -24, MARGIN_RANGE)),
        "none"
    );
    assert_eq!(d.y, -16);
    assert_eq!(
        opt_text(drag_number_field(&mut d, 0, -8, MARGIN_RANGE)),
        "9998"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut d, 10, -8, MARGIN_RANGE)),
        "9999"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut d, 20, -8, MARGIN_RANGE)),
        "none"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut d, 0, -8, MARGIN_RANGE)),
        "9989"
    );
    let mut z = NumberFieldDrag {
        value: 3,
        x: 0,
        y: 0,
    };
    assert_eq!(
        opt_text(drag_number_field(&mut z, -10, 0, MARGIN_RANGE)),
        "0"
    );
    let mut out = NumberFieldDrag {
        value: 10001,
        x: 0,
        y: 0,
    };
    assert_eq!(
        opt_text(drag_number_field(&mut out, 0, 8, MARGIN_RANGE)),
        "9999"
    );
    assert_eq!(
        opt_text(drag_number_field(&mut out, -10, 8, MARGIN_RANGE)),
        "9989"
    );
    assert_eq!(number_field_value(&to_utf16("12")), Some(12));
    assert_eq!(number_field_value(&to_utf16("-3")), Some(-3));
    assert_eq!(number_field_value(&to_utf16("20000")), Some(20000));
    assert_eq!(number_field_value(&to_utf16("")), None);
    assert_eq!(number_field_value(&to_utf16("-")), None);
    assert_eq!(number_field_value(&to_utf16("x")), None);
}

// parity: EditorTimes.MicroDvdFramesUseTheDocumentRate
#[test]
fn micro_dvd_frames_use_the_document_rate() {
    let t = typed_time(
        "50",
        TimeFieldRole::Start,
        SubtitleFormat::MicroDvd,
        None,
        None,
    )
    .unwrap();
    assert_eq!(t.frame, Some(50));
    assert!(!t.time_resolved);
    let rate = FrameRate {
        numerator: 25,
        denominator: 1,
        provenance: Provenance::Exact,
    };
    let t = typed_time(
        "50",
        TimeFieldRole::Start,
        SubtitleFormat::MicroDvd,
        Some(rate),
        None,
    )
    .unwrap();
    assert!(t.time_resolved);
    assert_eq!(t.ms, 2000);
    let f = micro_dvd_field_time(2001, Some(rate)).unwrap();
    assert_eq!(f.frame, 51);
    assert_eq!(f.ms, 2040);
    assert!(micro_dvd_field_time(2001, None).is_none());
}

// parity: EditorTimes.FieldPrecision
#[test]
fn field_precision() {
    assert_eq!(field_precision_time(SubtitleFormat::Ass, 1239), 1230);
    assert_eq!(field_precision_time(SubtitleFormat::Srt, 1239), 1239);
    assert_eq!(field_precision_time(SubtitleFormat::TmPlayer, 1999), 1000);
    assert_eq!(field_precision_time(SubtitleFormat::Mpl2, 1201), 1300);
    assert_eq!(field_precision_time(SubtitleFormat::Mpl2, 1200), 1200);
    assert_eq!(field_precision_time(SubtitleFormat::Mpl2, -5), 0);
}

// parity: EditorFields.LayerFollowsNumCtrl
#[test]
fn layer_follows_num_ctrl() {
    assert_eq!(layer_value("12"), Some(12));
    assert_eq!(layer_value("-3"), Some(-3));
    assert_eq!(layer_value("99999999"), Some(10_000_000));
    assert_eq!(layer_value("-99999999"), Some(-10_000_000));
    assert_eq!(layer_value("999999999999999999999999"), Some(10_000_000));
    assert_eq!(layer_value("-"), None);
    assert_eq!(layer_value(""), None);
    assert_eq!(layer_value("1-2"), None);
    assert_eq!(layer_value("abc"), None);
}

// parity: EditorFields.AlignmentFromTheTextOrTheStyle
#[test]
fn alignment_from_the_text_or_the_style() {
    let mut l = Line {
        text: b"{\\an8}top".to_vec(),
        ..Default::default()
    };
    assert_eq!(legacy_alignment(&l, 2), 8);
    l.text = b"plain".to_vec();
    assert_eq!(legacy_alignment(&l, 2), 2);
    l.text = b"{\\an7}original".to_vec();
    l.translation = b"translated".to_vec();
    assert_eq!(legacy_alignment(&l, 3), 3);
    l.translation = b"{\\pos(1,2)\\an9}x{\\an1}".to_vec();
    assert_eq!(legacy_alignment(&l, 3), 9);
    l.translation = b"{\\an\\an}{\\an4}".to_vec();
    assert_eq!(legacy_alignment(&l, 3), 4);
    l.translation = b"{\\an123456789}".to_vec();
    assert_eq!(legacy_alignment(&l, 3), 123_456_789);
    l.translation = b"{\\an1234567890}".to_vec();
    assert_eq!(legacy_alignment(&l, 3), i32::MAX);
    l.translation = b"{\\an}".to_vec();
    assert_eq!(legacy_alignment(&l, 3), 3);
}
