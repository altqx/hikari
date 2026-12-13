use hikari_line_measures::{MeasureOptions, legacy_cps, measure_line};
use hikari_subtitle::SubtitleFormat;

// parity: LineMeasuresTests::lettersAndNumbersAreCountedPerWrap
#[test]
fn letters_and_numbers_are_counted_per_wrap() {
    let m = measure_line(
        "Hello world",
        SubtitleFormat::Ass,
        MeasureOptions::default(),
    );
    assert_eq!(m.chars, 10);
    assert_eq!(m.wraps, "10");
    assert!(!m.bad_wraps);

    let m = measure_line(
        "{\\i1}Hello{\\i0}\\Nworld, 2nd!",
        SubtitleFormat::Ass,
        MeasureOptions::default(),
    );
    assert_eq!(m.wraps, "5/8");
    assert_eq!(m.chars, 13);

    assert_eq!(
        measure_line("don't", SubtitleFormat::Ass, MeasureOptions::default()).chars,
        5
    );
    assert_eq!(
        measure_line("a\\hb", SubtitleFormat::Ass, MeasureOptions::default()).wraps,
        "2"
    );
    assert_eq!(
        measure_line("", SubtitleFormat::Ass, MeasureOptions::default()).wraps,
        "0"
    );
}

// parity: LineMeasuresTests::badWrapsFollowTheLimitsGiven
#[test]
fn bad_wraps_follow_the_limits_given() {
    let limits = MeasureOptions {
        line_length: 5,
        max_lines: 3,
        ..MeasureOptions::default()
    };
    assert!(!measure_line("abcde\\Nb\\Nc", SubtitleFormat::Ass, limits).bad_wraps);
    assert!(measure_line("abcdef", SubtitleFormat::Ass, limits).bad_wraps);
    assert!(measure_line("a\\Nb\\Nc\\Nd", SubtitleFormat::Ass, limits).bad_wraps);
    assert!(
        measure_line(
            "a\\Nb",
            SubtitleFormat::Ass,
            MeasureOptions {
                max_lines: 1,
                ..MeasureOptions::default()
            }
        )
        .bad_wraps
    );
}

// parity: LineMeasuresTests::cpsIsTruncatedAndCapped
#[test]
fn cps_is_truncated_and_capped() {
    assert_eq!(legacy_cps(10, 0, 2000), 5);
    assert_eq!(legacy_cps(10, 0, 3000), 3);
    assert_eq!(legacy_cps(0, 0, 2000), 0);
    assert_eq!(legacy_cps(10, 1000, 1000), 999);
    assert_eq!(legacy_cps(0, 1000, 1000), 999);
    assert_eq!(legacy_cps(10, 2000, 1000), 999);
    assert_eq!(legacy_cps(5000, 0, 1000), 999);
}
