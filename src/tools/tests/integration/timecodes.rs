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
    for (assume, rules) in [
        ("Assume 1e-10", TimecodesRules::default()),
        ("Assume éé", TimecodesRules::default()),
        ("Assum日", TimecodesRules::AEGISUB),
    ] {
        assert_eq!(
            error_of(&format!("# timecode format v1\n{assume}\n"), rules),
            TimecodesError {
                problem: TimecodesProblem::FpsNotPositive,
                line: 2,
            },
            "{assume}"
        );
    }
    assert_eq!(
        error_of("# timecode format v1\n1,2,30\n", TimecodesRules::default()),
        TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: 2,
        }
    );
}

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
    for line in ["日本語", "éé", "-éé"] {
        assert_eq!(
            error_of(&format!("# timecode format v2\n0\n40\n{line}\n"), rules),
            TimecodesError {
                problem: TimecodesProblem::MalformedLine,
                line: 4,
            },
            "{line}"
        );
    }
}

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
