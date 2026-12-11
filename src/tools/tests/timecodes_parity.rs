use hikari_tools::{
    AegisubFrameTimes, TimecodesError, TimecodesProblem, TimecodesRules, parse_timecodes,
    timecodes_text,
};
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/timecodes")
        .join(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn starts(text: &str, rules: TimecodesRules) -> Vec<i64> {
    let parsed = parse_timecodes(text, rules)
        .unwrap_or_else(|e| panic!("unexpected error {:?} at line {}", e.problem, e.line));
    parsed.starts_ms
}

fn first_frames(mut times: Vec<i64>, frames: usize) -> Vec<i64> {
    times.truncate(frames);
    times
}

fn error_of(text: &str, rules: TimecodesRules) -> TimecodesError {
    parse_timecodes(text, rules).expect_err("expected error")
}

fn ntsc_starts(offset: i64) -> Vec<i64> {
    (0..2398).map(|i| offset + i * 1001 / 24).collect()
}

#[test]
fn muxed_by_mkvmerge_frames_start_where_mkvmerge_put_them() {
    for (name, frames) in [
        ("v1-gaps", 40_usize),
        ("v1-aegisub", 40),
        ("v2-fractions", 8),
        ("v4-unsorted", 8),
    ] {
        let muxed = starts(
            &fixture(&format!("{name}.mkvmerge.txt")),
            TimecodesRules::default(),
        );
        assert!(muxed.len() > frames, "{name}");
        let parsed = parse_timecodes(&fixture(&format!("{name}.txt")), TimecodesRules::default())
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let times = AegisubFrameTimes::from_timecodes(&parsed);
        let ours: Vec<i64> = (0..frames).map(|f| times.start_of(f as i64)).collect();
        assert_eq!(ours, first_frames(muxed, frames), "{name}");
    }
}

// parity: Timecodes.AegisubTruncatesFractionsWhereMkvmergeRounds
#[test]
fn aegisub_truncates_fractions_where_mkvmerge_rounds() {
    let text = fixture("v2-fractions.txt");
    let truncate = TimecodesRules {
        round_fractions: false,
        ..TimecodesRules::default()
    };
    assert_eq!(
        starts(&text, truncate),
        vec![0, 41, 83, 125, 500, 541, 583, 625]
    );
    assert_eq!(
        starts(&text, TimecodesRules::default()),
        vec![0, 42, 83, 125, 500, 542, 583, 625]
    );
}

// parity: Timecodes.OnlyAegisubsTimecodeHeadersWithoutMkvmergesRules
#[test]
fn only_aegisubs_timecode_headers_without_mkvmerges_rules() {
    assert_eq!(
        error_of("# timestamp format v2\n0\n40\n", TimecodesRules::AEGISUB),
        TimecodesError {
            problem: TimecodesProblem::UnknownFormat,
            line: 1,
        }
    );
    assert_eq!(
        error_of("# timestamp format v4\n0\n40\n", TimecodesRules::AEGISUB),
        TimecodesError {
            problem: TimecodesProblem::UnknownFormat,
            line: 1,
        }
    );
    assert_eq!(
        starts("# timecode format v2\n0\n40\n", TimecodesRules::AEGISUB),
        vec![0, 40]
    );
    assert_eq!(
        starts("# timestamp format v2\n0\n40\n", TimecodesRules::default()),
        vec![0, 40]
    );
    assert_eq!(
        starts(
            "# timestamp format v1\nassume 25\n",
            TimecodesRules::default()
        ),
        vec![0]
    );
}

// parity: Timecodes.V4IsReadInFrameOrder
#[test]
fn v4_is_read_in_frame_order() {
    assert_eq!(
        starts(
            "# timestamp format v4\n80\n0\n40\n",
            TimecodesRules::default()
        ),
        vec![0, 40, 80]
    );
    let no_v4 = TimecodesRules {
        v4: false,
        ..TimecodesRules::default()
    };
    assert_eq!(
        error_of("# timestamp format v4\n0\n40\n", no_v4).problem,
        TimecodesProblem::UnknownFormat
    );
}

// parity: Timecodes.AegisubSkipsV2LinesThatDontStartWithANumber
#[test]
fn aegisub_skips_v2_lines_that_dont_start_with_a_number() {
    assert_eq!(
        starts(
            "# timecode format v2\n0\nnot a time\n40\n80abc\n",
            TimecodesRules::AEGISUB
        ),
        vec![0, 40, 80]
    );
    assert_eq!(
        error_of(
            "# timecode format v2\n0\nnot a time\n40\n",
            TimecodesRules::default()
        ),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 3,
        }
    );
    assert_eq!(
        starts(
            "# timecode format v2\n0\n   \n\t# note\n40\n",
            TimecodesRules::default()
        ),
        vec![0, 40]
    );
}

// parity: Timecodes.AegisubRejectsASpaceOnlyV1Line
#[test]
fn aegisub_rejects_a_space_only_v1_line() {
    assert_eq!(
        error_of(
            "# timecode format v1\nAssume 25\n  \n",
            TimecodesRules::AEGISUB
        ),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 3,
        }
    );
    assert!(
        parse_timecodes(
            "# timecode format v1\nAssume 25\n  \n",
            TimecodesRules::default()
        )
        .is_ok()
    );
}

// parity: Timecodes.GoodV1Files
#[test]
fn good_v1_files() {
    assert_eq!(
        starts(
            "# timecode format v1\nAssume 25\n2,2,50\n",
            TimecodesRules::default()
        ),
        vec![0, 40, 80, 100]
    );
    assert_eq!(
        starts(
            "# timecode format v1\nAssume 25\n 1 , 1 , 50\n",
            TimecodesRules::AEGISUB
        ),
        vec![0, 40, 60]
    );
    assert_eq!(
        starts("Assume 25\n1,1,50\n", TimecodesRules::default()),
        vec![0, 40, 60]
    );
    assert_eq!(
        starts(
            "# timecode format v1\nAssume 25\n3,3,50\n1,1,50\n",
            TimecodesRules::default()
        ),
        vec![0, 40, 60, 100, 120]
    );
}

// parity: Timecodes.BadV1Files
#[test]
fn bad_v1_files() {
    let problem = |ranges: &str| {
        error_of(
            &format!("# timecode format v1\nAssume 25\n{ranges}"),
            TimecodesRules::default(),
        )
    };
    assert_eq!(
        problem("1;2;30\n"),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 3,
        }
    );
    assert_eq!(
        problem("1,2\n"),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 3,
        }
    );
    assert_eq!(
        problem("1,2,30,4\n"),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 3,
        }
    );
    assert_eq!(
        problem("1.5,2,30\n"),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 3,
        }
    );
    assert_eq!(
        problem("0,10,30\n5,15,30\n"),
        TimecodesError {
            problem: TimecodesProblem::Overlap,
            line: 4,
        }
    );
    assert_eq!(
        problem("0,10,30\n2,4,30\n"),
        TimecodesError {
            problem: TimecodesProblem::Overlap,
            line: 4,
        }
    );
    assert_eq!(
        problem("1,2,1000.5\n"),
        TimecodesError {
            problem: TimecodesProblem::FpsAbove1000,
            line: 3,
        }
    );
    assert_eq!(
        problem("1,2,0\n"),
        TimecodesError {
            problem: TimecodesProblem::FpsNotPositive,
            line: 3,
        }
    );
    assert_eq!(
        problem("1,2,nan\n"),
        TimecodesError {
            problem: TimecodesProblem::FpsNotPositive,
            line: 3,
        }
    );
    assert_eq!(
        problem("-1,2,30\n"),
        TimecodesError {
            problem: TimecodesProblem::NegativeFrame,
            line: 3,
        }
    );
    assert_eq!(
        problem("5,2,30\n"),
        TimecodesError {
            problem: TimecodesProblem::EndBeforeStart,
            line: 3,
        }
    );
    assert_eq!(
        problem("0,99999999,30\n"),
        TimecodesError {
            problem: TimecodesProblem::RangeTooLarge,
            line: 3,
        }
    );
    assert_eq!(
        problem("0,9999990,0.000001\n").problem,
        TimecodesProblem::TimeOutOfRange
    );
    assert_eq!(
        error_of(
            "# timecode format v1\nAssume 1000.1\n",
            TimecodesRules::default()
        ),
        TimecodesError {
            problem: TimecodesProblem::FpsAbove1000,
            line: 2,
        }
    );
    assert_eq!(
        error_of(
            "# timecode format v1\nAssume 0\n",
            TimecodesRules::default()
        ),
        TimecodesError {
            problem: TimecodesProblem::FpsNotPositive,
            line: 2,
        }
    );
    assert_eq!(
        error_of("# timecode format v1\n1,2,30\n", TimecodesRules::default()),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 2,
        }
    );
}

// parity: Timecodes.BadV2Files
#[test]
fn bad_v2_files() {
    let rules = TimecodesRules::default();
    assert_eq!(
        error_of("# timecode format v2\n", rules),
        TimecodesError {
            problem: TimecodesProblem::TooFewTimes,
            line: 0,
        }
    );
    assert_eq!(
        error_of("# timecode format v2\n40\n", rules),
        TimecodesError {
            problem: TimecodesProblem::TooFewTimes,
            line: 0,
        }
    );
    assert_eq!(
        error_of("# timecode format v2\n0\n80\n40\n", rules),
        TimecodesError {
            problem: TimecodesProblem::OutOfOrder,
            line: 0,
        }
    );
    assert_eq!(
        error_of("# timecode format v2\n40\n40\n", rules),
        TimecodesError {
            problem: TimecodesProblem::AllIdentical,
            line: 0,
        }
    );
    assert_eq!(
        error_of("# timecode format v2\n0\n1e300\n", rules),
        TimecodesError {
            problem: TimecodesProblem::TimeOutOfRange,
            line: 3,
        }
    );
    assert_eq!(
        error_of("", rules),
        TimecodesError {
            problem: TimecodesProblem::UnknownFormat,
            line: 1,
        }
    );
    assert_eq!(
        error_of("0\n40\n", rules),
        TimecodesError {
            problem: TimecodesProblem::UnknownFormat,
            line: 1,
        }
    );
}

// parity: Timecodes.V2StartsAtZeroAndRunsOnAtItsAverageRate
#[test]
fn v2_starts_at_zero_and_runs_on_at_its_average_rate() {
    let parsed = parse_timecodes(
        "\u{FEFF}# timecode format v2\r\n1000\r\n1040\r\n1080\r\n",
        TimecodesRules::default(),
    )
    .unwrap();
    assert_eq!(parsed.starts_ms, vec![0, 40, 80]);
    let times = AegisubFrameTimes::from_timecodes(&parsed);
    assert_eq!(times.fps(), 25.0);
    assert_eq!(times.start_of(5), 200);
}

// parity: Timecodes.V1RunsOnAtItsAssumedRate
#[test]
fn v1_runs_on_at_its_assumed_rate() {
    let parsed = parse_timecodes(
        "# timecode format v1\nAssume 25\n0,1,50\n",
        TimecodesRules::default(),
    )
    .unwrap();
    assert_eq!(parsed.starts_ms, vec![0, 20, 40]);
    let times = AegisubFrameTimes::from_timecodes(&parsed);
    assert_eq!(times.fps(), 25.0);
    assert_eq!(times.start_of(3), 80);
    assert_eq!(times.frame_from_ms(81), 4);
}

// parity: Timecodes.SavingWritesAegisubsV2AndRunsOnToTheVideosLength
#[test]
fn saving_writes_aegisubs_v2_and_runs_on_to_the_videos_length() {
    let parsed = parse_timecodes(&fixture("v2-fractions.txt"), TimecodesRules::default()).unwrap();
    let times = AegisubFrameTimes::from_timecodes(&parsed);
    let text = timecodes_text(&times, 10);
    assert!(text.starts_with("# timecode format v2\n0\n42\n83\n125\n500\n"));
    let again = parse_timecodes(&text, TimecodesRules::AEGISUB).unwrap();
    assert_eq!(first_frames(again.starts_ms.clone(), 8), parsed.starts_ms);
    assert_eq!(again.starts_ms.len(), 10);
    assert_eq!(timecodes_text(&times, -1), timecodes_text(&times, 8));
}

// parity: Timecodes.SavingAVideosFramesStartsThemAtZero
#[test]
fn saving_a_videos_frames_starts_them_at_zero() {
    let times = AegisubFrameTimes::from_frame_starts(vec![1000, 1042, 1083]).unwrap();
    assert_eq!(
        timecodes_text(&times, 3),
        "# timecode format v2\n0\n42\n83\n"
    );
}

// parity: AegisubFrameTimes.FrameFromMsIsTheFirstFrameStartingAtOrAfterTheTime
#[test]
fn frame_from_ms_is_the_first_frame_starting_at_or_after_the_time() {
    let times = AegisubFrameTimes::from_frame_starts(ntsc_starts(0)).unwrap();
    assert_eq!(times.frame_from_ms(0), 0);
    assert_eq!(times.frame_from_ms(1), 1);
    assert_eq!(times.frame_from_ms(41), 1);
    assert_eq!(times.frame_from_ms(42), 2);
    assert_eq!(times.frame_from_ms(-1), 0);
    assert_eq!(times.frame_from_ms(-50), -1);
    assert_eq!(times.frame_from_ms(14000), 336);
}

// parity: AegisubFrameTimes.MsFromFrameIsHalfwayFromThePreviousFrame
#[test]
fn ms_from_frame_is_halfway_from_the_previous_frame() {
    let times = AegisubFrameTimes::from_frame_starts(ntsc_starts(0)).unwrap();
    assert_eq!(times.ms_from_frame(0), -20);
    assert_eq!(times.ms_from_frame(1), 21);
    assert_eq!(times.ms_from_frame(96), 3983);
    assert_eq!(times.ms_from_frame(-1), -62);
}

// parity: AegisubFrameTimes.TimesPastTheLastFrameFollowTheAverageRate
#[test]
fn times_past_the_last_frame_follow_the_average_rate() {
    let times = AegisubFrameTimes::from_frame_starts(ntsc_starts(0)).unwrap();
    assert_eq!(times.ms_from_frame(2397), 99954);
    assert_eq!(times.ms_from_frame(2398), 99995);
    assert_eq!(times.ms_from_frame(2500), 104249);
    assert_eq!(times.frame_from_ms(100_000_000), 2_397_624);
}

// parity: AegisubFrameTimes.EveryFrameTimeMapsBackToItsFrame
#[test]
fn every_frame_time_maps_back_to_its_frame() {
    let times = AegisubFrameTimes::from_frame_starts(ntsc_starts(0)).unwrap();
    for frame in -100..5000 {
        assert_eq!(
            times.frame_from_ms(times.ms_from_frame(frame)),
            frame,
            "{frame}"
        );
    }
}

// parity: AegisubFrameTimes.TheFirstFrameStartsAtZero
#[test]
fn the_first_frame_starts_at_zero() {
    let shifted = AegisubFrameTimes::from_frame_starts(ntsc_starts(500)).unwrap();
    assert_eq!(shifted.ms_from_frame(96), 3983);
    assert_eq!(shifted.frame_from_ms(14000), 336);
}

// parity: AegisubFrameTimes.NeedsTwoFramesInOrder
#[test]
fn needs_two_frames_in_order() {
    assert!(AegisubFrameTimes::from_frame_starts(vec![]).is_none());
    assert!(AegisubFrameTimes::from_frame_starts(vec![0]).is_none());
    assert!(AegisubFrameTimes::from_frame_starts(vec![0, 0]).is_none());
    assert!(AegisubFrameTimes::from_frame_starts(vec![0, 42, 41]).is_none());
}

// parity: AegisubFrameTimes.HugeInputsStayFinite
#[test]
fn huge_inputs_stay_finite() {
    let times = AegisubFrameTimes::from_frame_starts(ntsc_starts(0)).unwrap();
    assert!(times.frame_from_ms(i64::MAX) > 0);
    assert!(times.frame_from_ms(i64::MIN) < 0);
    assert!(times.ms_from_frame(i64::MAX) > 0);
    assert!(times.ms_from_frame(i64::MIN) < 0);
}
