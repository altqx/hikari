use hikari_subtitle::{
    ArithmeticError, DocumentTime, FrameRate, FrameTimeline, MediaTimestamp, Provenance, Rational,
    Rounding, TimeDelta, TimeRange, VideoFrameIndex, compare_products, frame_offset, mul_div,
    to_document_time,
};
use serde_json::Value;
use std::cmp::Ordering;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn load_json(rel: &str) -> Value {
    let bytes = std::fs::read(repo_root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("parse {rel}: {e}"))
}

fn ms(v: i64) -> DocumentTime {
    DocumentTime::from_milliseconds(v).expect("valid ms")
}

fn vfr(starts_ms: &[i64]) -> FrameTimeline {
    FrameTimeline::indexed(starts_ms.iter().copied().map(ms).collect(), None)
}

// parity: Checked.AdditionAndSubtractionNeverWrap
#[test]
fn checked_addition_and_subtraction_never_wrap() {
    assert_eq!(
        DocumentTime::from_microseconds(i64::MAX).plus(TimeDelta::from_microseconds(1)),
        Err(ArithmeticError::Overflow)
    );
    assert_eq!(
        DocumentTime::from_microseconds(i64::MIN).plus(TimeDelta::from_microseconds(-1)),
        Err(ArithmeticError::Overflow)
    );
    assert_eq!(
        DocumentTime::from_microseconds(i64::MIN).minus(DocumentTime::from_microseconds(1)),
        Err(ArithmeticError::Overflow)
    );
    assert_eq!(
        TimeDelta::from_microseconds(i64::MIN).negated(),
        Err(ArithmeticError::Overflow)
    );
    assert_eq!(
        DocumentTime::from_milliseconds(i64::MAX / 1000 + 1),
        Err(ArithmeticError::Overflow)
    );
    assert_eq!(
        DocumentTime::from_microseconds(i64::MAX)
            .plus(TimeDelta::from_microseconds(0))
            .unwrap()
            .microseconds(),
        i64::MAX
    );
}

// parity: Checked.SignedSubtractionGivesSignedDelta
#[test]
fn checked_signed_subtraction_gives_signed_delta() {
    assert_eq!(ms(10).minus(ms(30)).unwrap().microseconds(), -20_000);
    assert_eq!(ms(30).minus(ms(10)).unwrap().microseconds(), 20_000);
}

// parity: Checked.MulDivRoundsAsRequested
#[test]
fn checked_mul_div_rounds_as_requested() {
    assert_eq!(mul_div(7, 1, 2, 1, Rounding::Floor), Ok(3));
    assert_eq!(mul_div(7, 1, 2, 1, Rounding::Ceil), Ok(4));
    assert_eq!(mul_div(7, 1, 2, 1, Rounding::NearestTiesAway), Ok(4));
    assert_eq!(mul_div(-7, 1, 2, 1, Rounding::NearestTiesAway), Ok(-4));
    assert_eq!(mul_div(-7, 1, 2, 1, Rounding::Floor), Ok(-4));
    assert_eq!(mul_div(-7, 1, 2, 1, Rounding::Ceil), Ok(-3));
    assert_eq!(
        mul_div(i64::MAX, i64::MAX, i64::MAX, 1, Rounding::Floor),
        Ok(i64::MAX)
    );
    assert_eq!(
        mul_div(i64::MAX, 2, 1, 1, Rounding::Floor),
        Err(ArithmeticError::Overflow)
    );
    assert_eq!(mul_div(i64::MIN, 1, 1, 1, Rounding::Floor), Ok(i64::MIN));
    assert_eq!(
        mul_div(1, 1, 0, 1, Rounding::Floor),
        Err(ArithmeticError::DivisionByZero)
    );
}

// parity: Checked.PortablePathMatchesNative
#[test]
fn checked_portable_path_matches_native() {
    let mut state: u64 = 20_260_929;
    let mut next_u64 = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    for i in 0..20_000usize {
        let any_a = next_u64() as i64;
        let small_a = (next_u64() % 2_000_000_001) as i64 - 1_000_000_000;
        let a = if i % 2 != 0 { any_a } else { small_a };
        let any_b = next_u64() as i64;
        let small_b = (next_u64() % 2_000_000_001) as i64 - 1_000_000_000;
        let b = if i % 3 != 0 { small_b } else { any_b };
        let pos_c = ((next_u64() >> 1) as i64).max(1);
        let c = if i % 5 != 0 {
            pos_c % 2_000_000_000 + 1
        } else {
            pos_c
        };
        let pos_d = ((next_u64() >> 1) as i64).max(1);
        let d = if i % 7 != 0 { 1 } else { pos_d % 1_000_000 + 1 };

        let num = i128::from(a) * i128::from(b);
        let den = i128::from(c) * i128::from(d);
        if let Ok(fl) = mul_div(a, b, c, d, Rounding::Floor) {
            assert!(i128::from(fl) * den <= num);
            assert!((i128::from(fl) + 1) * den > num);
        }
        if let Ok(ce) = mul_div(a, b, c, d, Rounding::Ceil) {
            assert!(i128::from(ce) * den >= num);
            assert!((i128::from(ce) - 1) * den < num);
        }
        if let (Ok(fl), Ok(nr), Ok(ce)) = (
            mul_div(a, b, c, d, Rounding::Floor),
            mul_div(a, b, c, d, Rounding::NearestTiesAway),
            mul_div(a, b, c, d, Rounding::Ceil),
        ) {
            assert!(fl <= nr && nr <= ce);
        }
        assert_eq!(
            compare_products(a, b, c, d),
            (i128::from(a) * i128::from(b)).cmp(&(i128::from(c) * i128::from(d)))
        );
    }
}

// parity: C01Equality.EqualTimesSatisfyBothComparisons
#[test]
fn c01_equality_equal_times_satisfy_both_comparisons() {
    let fx = load_json("docs/fixtures/approved-departures/inputs/equality.json");
    for group in ["legacy_representable_cases", "new_typed_range_cases"] {
        for c in fx[group].as_array().expect(group) {
            let l = DocumentTime::from_microseconds(c["lhs"].as_str().unwrap().parse().unwrap());
            let r = DocumentTime::from_microseconds(c["rhs"].as_str().unwrap().parse().unwrap());
            let e = &c["expected"];
            assert_eq!(l >= r, e["ge"].as_bool().unwrap(), "{group}");
            assert_eq!(l <= r, e["le"].as_bool().unwrap(), "{group}");
            assert_eq!(l == r, e["eq"].as_bool().unwrap(), "{group}");
            assert_eq!(l > r, e["gt"].as_bool().unwrap(), "{group}");
            assert_eq!(l < r, e["lt"].as_bool().unwrap(), "{group}");
        }
    }
}

// parity: C01Equality.LegacyObservationIsTheDepartedBehavior
#[test]
fn c01_equality_legacy_observation_is_the_departed_behavior() {
    let obs = load_json("tests/fixtures/legacy-observations/run-36591631319/observations.json");
    let mut checked = 0usize;
    for cv in obs["cases"].as_array().unwrap() {
        if cv["id"].as_str() != Some("C01-equality") {
            continue;
        }
        for ov in cv["observations"].as_array().unwrap() {
            let o = &ov["observed"];
            assert_eq!(o["ge"].as_i64(), Some(0));
            assert_eq!(o["le"].as_i64(), Some(0));
            assert_eq!(o["eq"].as_i64(), Some(1));
            checked += 1;
        }
    }
    assert_eq!(checked, 3);
    assert!(DocumentTime::from_microseconds(1000) >= DocumentTime::from_microseconds(1000));
}

// parity: TimeRange.HalfOpenEmptyAndReversed
#[test]
fn time_range_half_open_empty_and_reversed() {
    let r = TimeRange {
        start: ms(40),
        end: ms(81),
    };
    assert!(r.contains(ms(40)));
    assert!(!r.contains(ms(81)));
    let empty = TimeRange {
        start: ms(5),
        end: ms(5),
    };
    assert!(empty.is_empty());
    assert!(!empty.contains(ms(5)));
    let reversed = TimeRange {
        start: ms(30),
        end: ms(10),
    };
    assert!(reversed.is_reversed());
    assert!(!reversed.contains(ms(20)));
    assert_eq!(reversed.start, ms(30));
}

// parity: Rational.NormalizedAndExactlyCompared
#[test]
fn rational_normalized_and_exactly_compared() {
    assert_eq!(Rational::make(2, -4), Rational::make(-1, 2));
    assert_eq!(Rational::make(1, 0), Err(ArithmeticError::DivisionByZero));
    assert!(Rational::make(1, 3).unwrap() < Rational::make(333_333_333, 999_999_998).unwrap());
    assert!(
        Rational::make(i64::MAX, i64::MAX - 1).unwrap()
            < Rational::make(i64::MAX - 1, i64::MAX - 2).unwrap()
    );
    assert_eq!(
        Rational::make(i64::MAX, i64::MAX - 1)
            .unwrap()
            .cmp(&Rational::make(i64::MAX, i64::MAX - 1).unwrap()),
        Ordering::Equal
    );
    assert!(Rational::make(-i64::MAX, 1).unwrap() < Rational::make(-i64::MAX + 1, 1).unwrap());
}

// parity: FrameRate.KeepsTheExactFraction
#[test]
fn frame_rate_keeps_the_exact_fraction() {
    let ntsc = FrameRate::make(24_000, 1001, Provenance::Exact).unwrap();
    assert_eq!(ntsc.frames_per_second().numerator(), 24_000);
    assert_eq!(ntsc.frames_per_second().denominator(), 1001);
    assert_eq!(
        FrameRate::make(0, 1, Provenance::Exact),
        Err(ArithmeticError::InvalidRate)
    );
    assert_eq!(
        FrameRate::make(-24, 1, Provenance::Exact),
        Err(ArithmeticError::InvalidRate)
    );
    assert_eq!(
        ntsc.seconds_at(VideoFrameIndex::new(1)),
        Rational::make(1001, 24_000)
    );
}

// parity: MediaTimestamp.NearestMicrosecondTiesAwayAndReportsLoss
#[test]
fn media_timestamp_nearest_microsecond_ties_away_and_reports_loss() {
    let third = to_document_time(MediaTimestamp {
        ticks: 1,
        seconds_per_tick: Rational::make(1, 3).unwrap(),
    })
    .unwrap();
    assert_eq!(third.time.microseconds(), 333_333);
    assert!(!third.exact);
    assert_eq!(
        to_document_time(MediaTimestamp {
            ticks: 1,
            seconds_per_tick: Rational::make(1, 2_000_000).unwrap(),
        })
        .unwrap()
        .time
        .microseconds(),
        1
    );
    assert_eq!(
        to_document_time(MediaTimestamp {
            ticks: -1,
            seconds_per_tick: Rational::make(1, 2_000_000).unwrap(),
        })
        .unwrap()
        .time
        .microseconds(),
        -1
    );
    let exact = to_document_time(MediaTimestamp {
        ticks: 90_000,
        seconds_per_tick: Rational::make(1, 90_000).unwrap(),
    })
    .unwrap();
    assert_eq!(exact.time.microseconds(), 1_000_000);
    assert!(exact.exact);
    assert_eq!(
        to_document_time(MediaTimestamp {
            ticks: i64::MAX,
            seconds_per_tick: Rational::integer(1),
        }),
        Err(ArithmeticError::Overflow)
    );
}

// parity: FrameLookup.SpecExampleVariableRate
#[test]
fn frame_lookup_spec_example_variable_rate() {
    let tl = vfr(&[0, 40, 81, 120]);
    assert_eq!(tl.provenance(), Provenance::Exact);
    assert_eq!(tl.frame_at_or_after(ms(41)).unwrap().value(), 2);
    assert_eq!(tl.frame_containing(ms(41)).unwrap().value(), 1);
    assert_eq!(tl.frame_containing(ms(81)).unwrap().value(), 2);
    assert_eq!(tl.frame_at_or_after(ms(40)).unwrap().value(), 1);
    assert_eq!(tl.last_frame_starting_before(ms(81)).unwrap().value(), 1);
}

// parity: FrameLookup.OutOfRangeIsAnErrorNotAClamp
#[test]
fn frame_lookup_out_of_range_is_an_error_not_a_clamp() {
    let tl = vfr(&[0, 40, 81, 120]);
    assert_eq!(
        tl.frame_at_or_after(ms(121)),
        Err(ArithmeticError::OutOfRange)
    );
    assert_eq!(
        tl.frame_containing(ms(-1)),
        Err(ArithmeticError::OutOfRange)
    );
    assert_eq!(tl.frame_containing(ms(120)).unwrap().value(), 3);
    assert_eq!(
        tl.frame_containing(ms(130)),
        Err(ArithmeticError::OutOfRange)
    );
    let ended = FrameTimeline::indexed(vec![ms(0), ms(40)], Some(ms(80)));
    assert_eq!(ended.frame_containing(ms(79)).unwrap().value(), 1);
    assert_eq!(
        ended.frame_containing(ms(80)),
        Err(ArithmeticError::OutOfRange)
    );
}

// parity: FrameLookup.DisorderedStartsKeepIdentityAndAreEstimated
#[test]
fn frame_lookup_disordered_starts_keep_identity_and_are_estimated() {
    let tl = vfr(&[0, 40, 40, 30, 120]);
    assert_eq!(tl.provenance(), Provenance::Estimated);
    assert_eq!(tl.diagnostics().len(), 2);
    assert_eq!(tl.diagnostics()[0].frame.value(), 2);
    assert_eq!(tl.diagnostics()[1].frame.value(), 3);
    assert_eq!(tl.frame_at_or_after(ms(35)).unwrap().value(), 1);
    assert_eq!(
        tl.frame_start_microseconds(VideoFrameIndex::new(3))
            .unwrap()
            .numerator(),
        30_000
    );
}

// parity: FrameLookup.ConstantRateIsExactAtNtscBoundaries
#[test]
fn frame_lookup_constant_rate_is_exact_at_ntsc_boundaries() {
    let tl = FrameTimeline::constant_rate(
        FrameRate::make(24_000, 1001, Provenance::Exact).unwrap(),
        DocumentTime::from_microseconds(0),
        None,
    );
    assert_eq!(
        tl.frame_start_microseconds(VideoFrameIndex::new(1)),
        Rational::make(1_001_000_000, 24_000)
    );
    assert_eq!(
        tl.frame_at_or_after(DocumentTime::from_microseconds(41_708))
            .unwrap()
            .value(),
        1
    );
    assert_eq!(
        tl.frame_at_or_after(DocumentTime::from_microseconds(41_709))
            .unwrap()
            .value(),
        2
    );
    assert_eq!(
        tl.frame_containing(DocumentTime::from_microseconds(41_708))
            .unwrap()
            .value(),
        0
    );
    assert_eq!(
        tl.frame_containing(DocumentTime::from_microseconds(41_709))
            .unwrap()
            .value(),
        1
    );
    assert_eq!(
        tl.last_frame_starting_before(DocumentTime::from_microseconds(41_709))
            .unwrap()
            .value(),
        1
    );
    assert_eq!(
        tl.last_frame_starting_before(DocumentTime::from_microseconds(41_708))
            .unwrap()
            .value(),
        0
    );
}

// parity: FrameLookup.ConstantRateOriginAndBounds
#[test]
fn frame_lookup_constant_rate_origin_and_bounds() {
    let tl = FrameTimeline::constant_rate(
        FrameRate::make(25, 1, Provenance::Exact).unwrap(),
        ms(1000),
        Some(10),
    );
    assert_eq!(tl.frame_at_or_after(ms(0)).unwrap().value(), 0);
    assert_eq!(
        tl.frame_containing(ms(999)),
        Err(ArithmeticError::OutOfRange)
    );
    assert_eq!(tl.frame_containing(ms(1040)).unwrap().value(), 1);
    assert_eq!(
        tl.frame_containing(ms(1400)),
        Err(ArithmeticError::OutOfRange)
    );
    assert_eq!(tl.last_frame_starting_before(ms(5000)).unwrap().value(), 9);
}

// parity: C01FpsIsolation.EachDocumentRateIsIndependentAndExact
#[test]
fn c01_fps_isolation_each_document_rate_is_independent_and_exact() {
    let fx = load_json("docs/fixtures/approved-departures/inputs/fps-isolation.json");
    let start = VideoFrameIndex::new(fx["raw_start_frame"].as_i64().unwrap());
    let end = VideoFrameIndex::new(fx["raw_end_frame"].as_i64().unwrap());
    let mut rate_a: Option<FrameRate> = None;
    let mut rate_b: Option<FrameRate> = None;
    let mut a_start: Option<Rational> = None;
    for s in fx["steps"].as_array().unwrap() {
        let slot = if s["document"].as_str() == Some("A") {
            &mut rate_a
        } else {
            &mut rate_b
        };
        if s["rate"].is_null() {
            *slot = None;
            assert!(rate_b.is_none());
            assert_eq!(start.value(), 24);
            assert_eq!(end.value(), 48);
        } else {
            let r = &s["rate"];
            let rate = FrameRate::make(
                r["numerator"].as_i64().unwrap(),
                r["denominator"].as_i64().unwrap(),
                Provenance::Exact,
            )
            .unwrap();
            *slot = Some(rate);
            let ex = &s["expected_exact_seconds"];
            let pair = |v: &Value| {
                let a = v.as_array().unwrap();
                Rational::make(a[0].as_i64().unwrap(), a[1].as_i64().unwrap()).unwrap()
            };
            assert_eq!(rate.seconds_at(start).unwrap(), pair(&ex["start"]));
            assert_eq!(rate.seconds_at(end).unwrap(), pair(&ex["end"]));
        }
        if let Some(ra) = rate_a {
            let s0 = ra.seconds_at(start).unwrap();
            let first = *a_start.get_or_insert(s0);
            assert_eq!(s0, first);
        }
    }
}

// parity: T42A.OffsetIsTheDifferenceOfFrameIndices
#[test]
fn t42a_offset_is_the_difference_of_frame_indices() {
    let fx = load_json("docs/fixtures/approved-departures/inputs/audio-frame-offset.json");
    let obs = load_json("tests/fixtures/legacy-observations/run-36591631319/observations.json");
    let mut legacy = Vec::new();
    for cv in obs["cases"].as_array().unwrap() {
        if cv["id"].as_str() == Some("T42-A") {
            for ov in cv["observations"].as_array().unwrap() {
                legacy.push(ov["observed"]["legacy"].as_i64().unwrap());
            }
        }
    }
    let cases = fx["cases"].as_array().unwrap();
    assert_eq!(legacy.len(), cases.len());
    let mut departures = 0usize;
    for (i, c) in cases.iter().enumerate() {
        let starts: Vec<DocumentTime> = c["starts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| DocumentTime::from_microseconds(s.as_i64().unwrap()))
            .collect();
        let tl = FrameTimeline::indexed(starts, None);
        let offset = frame_offset(
            &tl,
            DocumentTime::from_microseconds(c["anchor"].as_i64().unwrap()),
            DocumentTime::from_microseconds(c["target"].as_i64().unwrap()),
        )
        .unwrap();
        assert_eq!(offset, c["expected_offset"].as_i64().unwrap(), "case {i}");
        if offset != legacy[i] {
            departures += 1;
        }
    }
    assert_eq!(departures, 4);
}
