use super::{Track, parse, write};

const HEAD: &str = "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t23.976\n\tSource Width\t1920\n\tSource Height\t1080\n";

fn file(position: &str, scale: &str, rotation: &str) -> String {
    format!(
        "{HEAD}\nPosition\n\tFrame\tX pixels\tY pixels\tZ pixels\n{position}\nScale\n\tFrame\tX percent\tY percent\tZ percent\n{scale}\nRotation\n\tFrame\tDegrees\n{rotation}\nEnd of Keyframe Data\n"
    )
}

fn one_frame() -> String {
    file("\t0\t10\t20\t0\n", "\t0\t100\t50\t0\n", "\t0\t-5\n")
}

#[test]
fn a_file_reads_into_its_track() {
    let track = parse(one_frame().as_bytes()).expect("one frame");
    assert_eq!(
        track,
        Track {
            x: vec![10.0],
            y: vec![20.0],
            scale_x: vec![100.0],
            scale_y: vec![50.0],
            rotation: vec![-5.0],
            fps: 23.976,
            width: 1920,
            height: 1080,
        }
    );
}

#[test]
fn the_header_is_a_substring_of_the_first_line() {
    let prefixed = format!("\u{feff}xx {}", one_frame());
    assert!(parse(prefixed.as_bytes()).is_some());
    let late = format!("\n\n{}", one_frame());
    assert!(parse(late.as_bytes()).is_some());
    let second = format!("Something\n{}", one_frame());
    assert!(parse(second.as_bytes()).is_none());
}

#[test]
fn cr_lf_and_crlf_all_end_lines() {
    let text = one_frame();
    assert!(parse(text.replace('\n', "\r").as_bytes()).is_some());
    assert!(parse(text.replace('\n', "\r\n").as_bytes()).is_some());
}

#[test]
fn settings_match_their_words_in_any_case_and_the_first_match_wins() {
    let shouty = one_frame().replace("Source Width", "SOURCE   width");
    assert_eq!(parse(shouty.as_bytes()).map(|t| t.width), Some(1920));
    let bad_first = one_frame().replace(
        "\tSource Width\t1920\n",
        "\tSource Width\tabc\n\tSource Width\t640\n",
    );
    assert!(parse(bad_first.as_bytes()).is_none());
}

// parity: MotionDataDivergence.SizeThatIsNoInt
#[test]
fn the_source_size_must_be_positive_and_below_two_to_the_31() {
    for bad in ["0", "-1", "nan", "inf", "2147483648", "1e10"] {
        let text = one_frame().replace("\tSource Width\t1920", &format!("\tSource Width\t{bad}"));
        assert!(parse(text.as_bytes()).is_none(), "{bad}");
    }
    let fraction = one_frame().replace("\tSource Height\t1080", "\tSource Height\t0.5");
    assert_eq!(parse(fraction.as_bytes()).map(|t| t.height), Some(0));
    let max = one_frame().replace("\tSource Height\t1080", "\tSource Height\t2147483647.9");
    assert_eq!(parse(max.as_bytes()).map(|t| t.height), Some(i32::MAX));
}

#[test]
fn a_missing_or_bad_frame_rate_is_zero() {
    let missing = one_frame().replace("\tUnits Per Second\t23.976\n", "");
    assert_eq!(parse(missing.as_bytes()).map(|t| t.fps), Some(0.0));
    let bad = one_frame().replace("23.976", "fast");
    assert_eq!(parse(bad.as_bytes()).map(|t| t.fps), Some(0.0));
}

#[test]
fn section_headers_are_exact_unindented_lines() {
    let indented = one_frame().replace("\nRotation\n", "\n Rotation\n");
    assert!(parse(indented.as_bytes()).is_none());
    let lower = one_frame().replace("\nScale\n", "\nscale\n");
    assert!(parse(lower.as_bytes()).is_none());
}

#[test]
fn a_row_whose_value_is_no_number_fails_the_whole_parse_even_outside_a_section() {
    let bad_value = one_frame().replace("\t0\t-5\n", "\t0\tx\n");
    assert!(parse(bad_value.as_bytes()).is_none());
    let stray = one_frame().replace("End of Keyframe Data", "End\n\t3\tbad");
    assert!(parse(stray.as_bytes()).is_none());
    let unnumbered = one_frame().replace("\t0\t-5\n", "\t0\t-5\n\tx\ty\n");
    assert!(parse(unnumbered.as_bytes()).is_some());
}

#[test]
fn position_needs_y_and_scale_falls_back_to_x() {
    let no_y = one_frame().replace("\t0\t10\t20\t0\n", "\t0\t10\n");
    assert!(parse(no_y.as_bytes()).is_none());
    let no_scale_y = one_frame().replace("\t0\t100\t50\t0\n", "\t0\t100\n");
    assert_eq!(
        parse(no_scale_y.as_bytes()).map(|t| t.scale_y),
        Some(vec![100.0])
    );
    let bad_scale_y = one_frame().replace("\t0\t100\t50\t0\n", "\t0\t100\tq\n");
    assert_eq!(
        parse(bad_scale_y.as_bytes()).map(|t| t.scale_y),
        Some(vec![100.0])
    );
}

#[test]
fn the_sections_must_agree_on_a_non_zero_frame_count() {
    let uneven = file(
        "\t0\t1\t2\t0\n\t1\t3\t4\t0\n",
        "\t0\t100\t100\t0\n",
        "\t0\t0\n",
    );
    assert!(parse(uneven.as_bytes()).is_none());
    assert!(parse(file("", "", "").as_bytes()).is_none());
    assert!(parse(b"").is_none());
}

#[test]
fn bytes_that_are_not_utf8_never_panic() {
    assert!(parse(b"\xff\xfe").is_none());
    let with_row = |row: &[u8]| {
        let mut bytes = one_frame().into_bytes();
        bytes.extend_from_slice(row);
        parse(&bytes)
    };
    assert!(with_row(b"\t\xc3\x28\n").is_some());
    assert!(with_row(b"\t\xff\t1\n").is_some());
    assert!(with_row(b"\t1\t\xff\n").is_none());
    let mut header = b"\xff ".to_vec();
    header.extend_from_slice(one_frame().as_bytes());
    assert!(parse(&header).is_some());
}

fn track(frames: usize) -> Track {
    let values = |base: f64| {
        (0..frames)
            .map(|i| base + i as f64 * 0.5)
            .collect::<Vec<_>>()
    };
    Track {
        x: values(10.0),
        y: values(20.0),
        scale_x: values(100.0),
        scale_y: values(90.0),
        rotation: values(-1.0),
        fps: 23.976,
        width: 1280,
        height: 720,
    }
}

#[test]
fn the_writer_lays_out_after_effects_rows() {
    let text = String::from_utf8(write(&track(2))).expect("ASCII");
    assert_eq!(
        text,
        "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t23.976\n\tSource Width\t1280\n\tSource Height\t720\n\tSource Pixel Aspect Ratio\t1\n\tComp Pixel Aspect Ratio\t1\n\nPosition\n\tFrame\tX pixels\tY pixels\tZ pixels\n\t0\t10.000000\t20.000000\t0\n\t1\t10.500000\t20.500000\t0\n\nScale\n\tFrame\tX percent\tY percent\tZ percent\n\t0\t100.000000\t90.000000\t0\n\t1\t100.500000\t90.500000\t0\n\nRotation\n\tFrame\tDegrees\n\t0\t-1.000000\n\t1\t-0.500000\n\nEnd of Keyframe Data\n"
    );
}

#[test]
fn what_the_writer_writes_reads_back() {
    let written = track(5);
    assert_eq!(parse(&write(&written)), Some(written));
}

// parity: MotionDataDivergence.ShortPair
#[test]
fn a_short_pair_writes_only_the_rows_both_have() {
    let mut short = track(3);
    short.y.truncate(1);
    short.scale_y.clear();
    let text = String::from_utf8(write(&short)).expect("ASCII");
    assert!(text.contains("\t0\t10.000000\t20.000000\t0\n\nScale"));
    assert!(text.contains("Z percent\n\nRotation"));
}

// parity: MotionDataDivergence.NonFiniteValuesSurviveAWriteAndARead
#[test]
fn infinities_and_nans_survive_a_write_and_a_read() {
    let mut odd = track(4);
    odd.x[0] = f64::NAN;
    odd.y[1] = -f64::NAN;
    odd.scale_x[2] = f64::INFINITY;
    odd.rotation[3] = f64::NEG_INFINITY;
    let back = parse(&write(&odd)).expect("non-finite rows read back");
    assert!(back.x[0].is_nan() && back.x[0].is_sign_positive());
    assert!(back.y[1].is_nan() && back.y[1].is_sign_negative());
    assert_eq!(back.scale_x[2], f64::INFINITY);
    assert_eq!(back.rotation[3], f64::NEG_INFINITY);
    assert_eq!(back.x[1..], odd.x[1..]);
}

#[test]
fn msvc_spelling_of_a_nan_reads_too() {
    let text = one_frame().replace("\t0\t-5\n", "\t0\t-nan(ind)\n");
    assert!(parse(text.as_bytes()).is_some_and(|t| t.rotation[0].is_nan()));
}

fn from_hex(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("golden hex"))
        .collect()
}

// parity: MotionDataOracle.BothReadersAndWritersGiveTheGoldensAsRecorded
#[test]
fn the_goldens_recorded_from_the_cpp_read_and_write_alike() {
    let mut count = 0;
    for line in include_str!("../goldens.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let (input, verdict) = line.split_once(' ').expect("input and verdict");
        let parsed = parse(&from_hex(input));
        if verdict == "-" {
            assert!(parsed.is_none(), "{input}");
        } else {
            let track = parsed.expect("golden parses");
            assert_eq!(write(&track), from_hex(verdict), "{input}");
        }
        count += 1;
    }
    assert!(count >= 40);
}

// parity: MotionDataDivergence.FixedFieldOver159Chars
#[test]
fn fixed_field_over_159_chars_round_trips() {
    let big = Track {
        x: vec![1e200],
        y: vec![-1e150],
        scale_x: vec![100.0],
        scale_y: vec![100.0],
        rotation: vec![100.0],
        fps: 0.0,
        width: 640,
        height: 480,
    };
    let text = String::from_utf8(write(&big)).expect("ASCII");
    let rows = text.split_once("Z pixels\n").expect("position header").1;
    assert!(rows.find('\n').expect("row newline") > 159);
    let back = parse(text.as_bytes()).expect("round trip");
    assert_eq!(back.x, big.x);
    assert_eq!(back.y, big.y);
}
