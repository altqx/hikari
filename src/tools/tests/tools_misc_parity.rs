use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, LineId, Selection, SubtitleDocument};
use hikari_settings::{MemoryStorage, Settings};
use hikari_subtitle::{Document, DocumentTime, LineVisibility};
use hikari_tools::{
    AlignSearch, BgraFrame, DEFAULT_ALIGN_TOLERANCE, KeyColour, KeyPoint, KeyShape, LegacyTimebase,
    LineFrames, LinkedMatch, Occurrence, ReadingLimits, ScriptReadingLimits, align_active_line,
    apply_reading_limits, center_times_in_frames, centered_time, colours_match, cps_severity,
    key_point_holds, key_shape, legacy_milliseconds, next_boundary_in_line, pixel_colour,
    previous_boundary_in_line, profile_reading_limits, reading_limits, script_reading_limits,
    seek_occurrences, seek_occurrences_for_line,
};
use std::collections::BTreeSet;

fn load_doc(text: &str) -> SubtitleDocument {
    Document::new(load_ass(text.as_bytes()).document)
}

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap()
}

fn ms(t: DocumentTime) -> i32 {
    (t.microseconds() / 1000) as i32
}

fn ntsc() -> LegacyTimebase {
    let tc: Vec<i32> = (0..2000)
        .map(|f| (i64::from(f) * 1001 / 24) as i32)
        .collect();
    LegacyTimebase::new(tc, 24000.0 / 1001.0)
}

fn variable() -> LegacyTimebase {
    let mut tc = Vec::with_capacity(2000);
    let mut t = 0_i32;
    for f in 0..2000 {
        tc.push(t);
        t += if (f + 1) % 3 == 0 { 50 } else { 33 };
    }
    LegacyTimebase::new(tc, 0.0)
}

fn expect_every_centisecond_keeps_its_frame(timebase: &LegacyTimebase) {
    let mut t = 0;
    while t < 30_000 {
        let centered = centered_time(timebase, t);
        assert_eq!(timebase.frame_at(centered), timebase.frame_at(t), "{t}");
        assert_eq!(centered % 10, 0, "{t}");
        assert_eq!(centered_time(timebase, centered), centered, "{t}");
        t += 10;
    }
}

// parity: CenterTimes.EveryTimeStaysOnItsFrameWithConstantTimecodes
#[test]
fn every_time_stays_on_its_frame_with_constant_timecodes() {
    expect_every_centisecond_keeps_its_frame(&ntsc());
}

// parity: CenterTimes.EveryTimeStaysOnItsFrameWithVariableTimecodes
#[test]
fn every_time_stays_on_its_frame_with_variable_timecodes() {
    expect_every_centisecond_keeps_its_frame(&variable());
}

// parity: CenterTimes.ATimeMovesToTheMiddleOfItsFrameGap
#[test]
fn a_time_moves_to_the_middle_of_its_frame_gap() {
    let tb = ntsc();
    assert_eq!(tb.ms_at(23), 959);
    assert_eq!(tb.ms_at(24), 1001);
    assert_eq!(centered_time(&tb, 960), 980);
    assert_eq!(centered_time(&tb, 1000), 980);
    assert_eq!(centered_time(&tb, 0), 0);
    assert_eq!(centered_time(&tb, 30), 20);
}

// parity: CenterTimes.AShiftByTimeMovesCenteredLinesByWholeFrames
#[test]
fn a_shift_by_time_moves_centered_lines_by_whole_frames() {
    let tb = ntsc();
    let shift = 4171;
    let mut moved = BTreeSet::new();
    let mut t = 1000;
    while t < 20_000 {
        let centered = centered_time(&tb, t);
        moved.insert(tb.frame_at(centered + shift) - tb.frame_at(centered));
        t += 10;
    }
    assert_eq!(moved, BTreeSet::from([100]));
}

// parity: CenterTimes.TheSelectedLinesAreCenteredInOneStep
#[test]
fn the_selected_lines_are_centered_in_one_step() {
    let mut session = load_session(
        "[Events]\n\
         Dialogue: 0,0:00:00.96,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n",
    );
    let a = LineId(1);
    let c = LineId(3);
    session.set_selection(Selection {
        active: Some(a),
        selected: BTreeSet::from([a, c]),
        anchor: Some(a),
        ..Selection::default()
    });
    let tb = ntsc();
    let steps = session.history_size();
    center_times_in_frames(&mut session, &tb).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Centring times"
    );
    assert_eq!(
        ms(session.document().lines().next().unwrap().start.value),
        980
    );
    assert_eq!(
        ms(session.document().lines().next().unwrap().end.value),
        centered_time(&tb, 2000)
    );
    assert_eq!(
        ms(session.document().lines().nth(1).unwrap().start.value),
        3000
    );
    assert_eq!(
        ms(session.document().lines().nth(2).unwrap().start.value),
        centered_time(&tb, 5000)
    );
    assert_eq!(session.selection().selected, BTreeSet::from([a, c]));
    let rev = session.revision();
    center_times_in_frames(&mut session, &tb).unwrap();
    assert_eq!(session.revision(), rev);
    assert!(session.undo());
    assert_eq!(
        ms(session.document().lines().next().unwrap().start.value),
        960
    );
}

// parity: CenterTimes.NothingSelectedOrNoTimebaseIsRefused
#[test]
fn nothing_selected_or_no_timebase_is_refused() {
    let mut session =
        load_session("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n");
    assert!(center_times_in_frames(&mut session, &ntsc()).is_err());
    session.set_selection(Selection::single(LineId(1)));
    assert!(center_times_in_frames(&mut session, &LegacyTimebase::default()).is_err());
}

const K_BLACK: KeyColour = KeyColour { r: 0, g: 0, b: 0 };
const K_WHITE: KeyColour = KeyColour {
    r: 255,
    g: 255,
    b: 255,
};
const K_RED: KeyColour = KeyColour {
    r: 200,
    g: 30,
    b: 30,
};

struct ColorBox {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    colour: KeyColour,
}

struct Picture {
    width: i32,
    height: i32,
    stride: usize,
    bgra: Vec<u8>,
}

impl Picture {
    fn new(width: i32, height: i32, background: KeyColour, boxes: &[ColorBox]) -> Self {
        let stride = width as usize * 4 + 12;
        let mut bgra = vec![0_u8; stride * height as usize];
        for y in 0..height {
            for x in 0..width {
                let mut c = background;
                for b in boxes {
                    if x >= b.x && x < b.x + b.width && y >= b.y && y < b.y + b.height {
                        c = b.colour;
                    }
                }
                let off = y as usize * stride + x as usize * 4;
                bgra[off] = c.b;
                bgra[off + 1] = c.g;
                bgra[off + 2] = c.r;
                bgra[off + 3] = 255;
            }
        }
        Self {
            width,
            height,
            stride,
            bgra,
        }
    }

    fn frame(&self) -> BgraFrame<'_> {
        BgraFrame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            bgra: &self.bgra,
            ycbcr: false,
        }
    }
}

fn search_over(
    holding: &[i32],
    picked: i32,
    frame_count: i32,
    asked: Option<&mut Vec<i32>>,
) -> AlignSearch {
    let set: BTreeSet<i32> = holding.iter().copied().collect();
    let mut search = AlignSearch::new(picked, frame_count);
    let mut asked = asked;
    while let Some(frame) = search.next() {
        if let Some(ref mut log) = asked {
            log.push(frame);
        }
        search.report(set.contains(&frame));
    }
    search
}

// parity: AlignToVideo.PixelColourReadsBgraRowsByStride
#[test]
fn pixel_colour_reads_bgra_rows_by_stride() {
    let pic = Picture::new(
        8,
        4,
        K_BLACK,
        &[ColorBox {
            x: 5,
            y: 2,
            width: 1,
            height: 1,
            colour: K_RED,
        }],
    );
    let f = pic.frame();
    assert_eq!(pixel_colour(&f, 5, 2), Some(K_RED));
    assert_eq!(pixel_colour(&f, 4, 2), Some(K_BLACK));
    assert_eq!(pixel_colour(&f, 8, 0), None);
    assert_eq!(pixel_colour(&f, 0, -1), None);
    let mut planes = f;
    planes.ycbcr = true;
    assert_eq!(pixel_colour(&planes, 5, 2), None);
}

// parity: AlignToVideo.ColoursMatchWithinTheirLabDistance
#[test]
fn colours_match_within_their_lab_distance() {
    assert!(colours_match(K_RED, K_RED, 0));
    assert!(!colours_match(
        K_RED,
        KeyColour {
            r: 201,
            g: 30,
            b: 30
        },
        0
    ));
    assert!(colours_match(
        K_RED,
        KeyColour {
            r: 205,
            g: 35,
            b: 30
        },
        DEFAULT_ALIGN_TOLERANCE
    ));
    assert!(!colours_match(
        K_RED,
        KeyColour {
            r: 100,
            g: 30,
            b: 30
        },
        DEFAULT_ALIGN_TOLERANCE
    ));
    assert!(!colours_match(K_BLACK, K_WHITE, 99));
    assert!(colours_match(K_BLACK, K_WHITE, 101));
}

// parity: AlignToVideo.TheShapeEndsAtTheFirstMismatchOrTheEdge
#[test]
fn the_shape_ends_at_the_first_mismatch_or_the_edge() {
    let pic = Picture::new(
        64,
        32,
        K_BLACK,
        &[
            ColorBox {
                x: 10,
                y: 5,
                width: 20,
                height: 10,
                colour: K_WHITE,
            },
            ColorBox {
                x: 50,
                y: 0,
                width: 14,
                height: 32,
                colour: K_RED,
            },
        ],
    );
    let f = pic.frame();
    assert_eq!(
        key_shape(&f, KeyPoint::new(15, 8, K_WHITE)),
        Some(KeyShape {
            left: 9,
            right: 30,
            up: 4,
            down: 15,
        })
    );
    assert_eq!(
        key_shape(&f, KeyPoint::new(55, 8, K_RED)),
        Some(KeyShape {
            left: 49,
            right: 64,
            up: -1,
            down: 32,
        })
    );
    assert_eq!(key_shape(&f, KeyPoint::new(5, 8, K_WHITE)), None);
}

// parity: AlignToVideo.TheKeyPointHoldsWhileItsShapeMovesAtMostFivePixels
#[test]
fn the_key_point_holds_while_its_shape_moves_at_most_five_pixels() {
    let point = KeyPoint::new(20, 10, K_WHITE);
    let reference = key_shape(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 10,
                y: 5,
                width: 20,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
    )
    .unwrap();
    assert!(key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 15,
                y: 5,
                width: 20,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
        reference
    ));
    assert!(key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 10,
                y: 0,
                width: 20,
                height: 15,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
        reference
    ));
    assert!(!key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 16,
                y: 5,
                width: 20,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
        reference
    ));
    assert!(!key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 10,
                y: 5,
                width: 20,
                height: 10,
                colour: K_RED,
            }],
        )
        .frame(),
        point,
        reference
    ));
    assert!(!key_point_holds(
        &Picture::new(64, 32, K_BLACK, &[]).frame(),
        point,
        reference
    ));
}

// parity: AlignToVideo.ARunThatReachesTheEdgeEndsAtTheEdge
#[test]
fn a_run_that_reaches_the_edge_ends_at_the_edge() {
    let point = KeyPoint::new(30, 10, K_WHITE);
    let reference = key_shape(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 0,
                y: 5,
                width: 40,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
    )
    .unwrap();
    assert_eq!(
        reference,
        KeyShape {
            left: -1,
            right: 40,
            up: 4,
            down: 15,
        }
    );
    assert!(key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 0,
                y: 5,
                width: 38,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
        reference
    ));
    assert!(key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 4,
                y: 5,
                width: 36,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
        reference
    ));
    assert!(!key_point_holds(
        &Picture::new(
            64,
            32,
            K_BLACK,
            &[ColorBox {
                x: 27,
                y: 5,
                width: 13,
                height: 10,
                colour: K_WHITE,
            }],
        )
        .frame(),
        point,
        reference
    ));
}

// parity: AlignToVideo.TheSearchStepsOneFrameBackThenForward
#[test]
fn the_search_steps_one_frame_back_then_forward() {
    let mut asked = Vec::new();
    let search = search_over(&[3, 4, 5, 6, 7, 8], 5, 12, Some(&mut asked));
    assert_eq!(asked, vec![4, 3, 2, 6, 7, 8, 9]);
    assert_eq!(search.first(), 3);
    assert_eq!(search.last(), 8);
    assert_eq!(search.checked(), 7);
}

// parity: AlignToVideo.AOneFrameGapEndsTheRun
#[test]
fn a_one_frame_gap_ends_the_run() {
    let search = search_over(&[2, 3, 5, 6, 8], 5, 12, None);
    assert_eq!(search.first(), 5);
    assert_eq!(search.last(), 6);
}

// parity: AlignToVideo.TheSearchStopsAtTheVideosEnds
#[test]
fn the_search_stops_at_the_videos_ends() {
    let mut asked = Vec::new();
    let search = search_over(&[0, 1, 2, 3], 0, 4, Some(&mut asked));
    assert_eq!(asked, vec![1, 2, 3]);
    assert_eq!(search.first(), 0);
    assert_eq!(search.last(), 3);
    assert_eq!(search_over(&[], 0, 1, None).checked(), 0);
}

// parity: AlignToVideo.TheActiveLineSpansTheFramesInOneStep
#[test]
fn the_active_line_spans_the_frames_in_one_step() {
    let mut session = load_session(
        "[Events]\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n",
    );
    let b = LineId(2);
    session.set_selection(Selection::single(b));
    let tb = ntsc();
    let steps = session.history_size();
    align_active_line(&mut session, &tb, 10, 21).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Aligning to video"
    );
    let line = session.document().lines().nth(1).unwrap();
    assert_eq!(ms(line.start.value), tb.start_time_for(10));
    assert_eq!(ms(line.end.value), tb.end_time_for(21));
    assert_eq!(tb.frame_at(ms(line.start.value)), 10);
    assert_eq!(tb.frame_at(ms(line.end.value)), 22);
    assert_eq!(
        ms(session.document().lines().next().unwrap().start.value),
        1000
    );
    assert_eq!(session.selection().active, Some(b));
    let rev = session.revision();
    align_active_line(&mut session, &tb, 10, 21).unwrap();
    assert_eq!(session.revision(), rev);
    assert!(session.undo());
    assert_eq!(
        ms(session.document().lines().nth(1).unwrap().start.value),
        3000
    );
}

// parity: AlignToVideo.NoActiveLineNoTimebaseOrNoFramesIsRefused
#[test]
fn no_active_line_no_timebase_or_no_frames_is_refused() {
    let mut session =
        load_session("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n");
    assert!(align_active_line(&mut session, &ntsc(), 1, 2).is_err());
    session.set_selection(Selection::single(LineId(1)));
    assert!(align_active_line(&mut session, &LegacyTimebase::default(), 1, 2).is_err());
    assert!(align_active_line(&mut session, &ntsc(), 3, 2).is_err());
    assert!(align_active_line(&mut session, &ntsc(), 2, 2).is_ok());
}

// parity: SubtitleBoundary.NextGoesToTheStartThenTheEndThenLeavesTheLine
#[test]
fn next_goes_to_the_start_then_the_end_then_leaves_the_line() {
    let line = LineFrames {
        first: 100,
        last: 150,
    };
    assert_eq!(next_boundary_in_line(line, 40), Some(100));
    assert_eq!(next_boundary_in_line(line, 100), Some(150));
    assert_eq!(next_boundary_in_line(line, 120), Some(150));
    assert_eq!(next_boundary_in_line(line, 150), None);
    assert_eq!(next_boundary_in_line(line, 400), None);
}

// parity: SubtitleBoundary.PreviousGoesToTheEndThenTheStartThenLeavesTheLine
#[test]
fn previous_goes_to_the_end_then_the_start_then_leaves_the_line() {
    let line = LineFrames {
        first: 100,
        last: 150,
    };
    assert_eq!(previous_boundary_in_line(line, 400), Some(150));
    assert_eq!(previous_boundary_in_line(line, 150), Some(100));
    assert_eq!(previous_boundary_in_line(line, 120), Some(100));
    assert_eq!(previous_boundary_in_line(line, 100), None);
    assert_eq!(previous_boundary_in_line(line, 40), None);
}

// parity: SubtitleBoundary.AOneFrameLineStepsStraightOut
#[test]
fn a_one_frame_line_steps_straight_out() {
    let line = LineFrames {
        first: 100,
        last: 100,
    };
    assert_eq!(next_boundary_in_line(line, 100), None);
    assert_eq!(previous_boundary_in_line(line, 100), None);
}

fn with_info(info: &str) -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n{info}\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    )
}

// parity: ReadingLimits.SeverityFollowsAegisubsGridGradient
#[test]
fn severity_follows_aegisubs_grid_gradient() {
    let limits = ReadingLimits {
        cps_warning: 15,
        cps_error: 30,
        ..Default::default()
    };
    assert_eq!(cps_severity(limits, 10), 0.0);
    assert_eq!(cps_severity(limits, 15), 0.0);
    assert_eq!(cps_severity(limits, 16), 2.0 / 16.0);
    assert_eq!(cps_severity(limits, 22), 8.0 / 16.0);
    assert_eq!(cps_severity(limits, 30), 1.0);
    assert_eq!(cps_severity(limits, 999), 1.0);
}

// parity: ReadingLimits.AnErrorLevelUnderTheWarningTintsFullyPastTheWarning
#[test]
fn an_error_level_under_the_warning_tints_fully_past_the_warning() {
    let limits = ReadingLimits {
        cps_warning: 20,
        cps_error: 10,
        ..Default::default()
    };
    assert_eq!(cps_severity(limits, 20), 0.0);
    assert_eq!(cps_severity(limits, 21), 1.0);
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
    settings.set("grid.cpsWarning", 17_i64).unwrap();
    settings.set("grid.maxLines", 3_i64).unwrap();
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
    let mut session = load_session(&with_info("Title: Show\n"));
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
    let info = "Title: Show\nScript Updated By: Aegisub 3.5\nAegisub Scroll Position: 4\n\
                Aegisub Active Line: 7\nAegisub Video Zoom Percent: 0.5\n";
    let mut session = load_session(&with_info(info));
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

fn events(body: &str) -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{body}"
    )
}

const K_REFERENCE_BODY: &str = "\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n\
Dialogue: 0,0:00:02.50,0:00:04.00,Default,,0,0,0,,c\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,d\n\
Dialogue: 0,0:00:05.50,0:00:07.00,Default,,0,0,0,,e\n\
Dialogue: 0,0:00:10.00,0:00:11.00,Default,,0,0,0,,f\n";

// parity: ReferenceNavigation.OverlappingLinesInRuns
#[test]
fn overlapping_lines_in_runs() {
    let doc = load_doc(&events(K_REFERENCE_BODY));
    assert_eq!(
        seek_occurrences(&doc, 2000, 3000),
        vec![Occurrence { row: 1, length: 2 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 1500, 5500),
        vec![Occurrence { row: 0, length: 4 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 5000, 6000),
        vec![Occurrence { row: 3, length: 2 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 0, 20_000),
        vec![Occurrence { row: 0, length: 6 }]
    );
}

// parity: ReferenceNavigation.HiddenLinesSplitRunsAndAreNeverChosen
#[test]
fn hidden_lines_split_runs_and_are_never_chosen() {
    let doc = load_doc(&events(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,[hidden],0,0,0,,hidden\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,c\n\
         Dialogue: 0,0:00:01.50,0:00:03.00,Default,,0,0,0,,d\n\
         Dialogue: 0,0:00:09.00,0:00:09.50,Default,[hidden],0,0,0,,far hidden\n",
    ));
    assert_eq!(
        doc.lines().nth(1).unwrap().visibility,
        LineVisibility::Hidden
    );
    assert_eq!(
        seek_occurrences(&doc, 1000, 2000),
        vec![
            Occurrence { row: 0, length: 1 },
            Occurrence { row: 2, length: 2 },
        ]
    );
    assert_eq!(
        seek_occurrences(&doc, 8000, 9200),
        vec![Occurrence { row: 3, length: 0 }]
    );
}

// parity: ReferenceNavigation.NoOverlapGivesLegacysNearestLine
#[test]
fn no_overlap_gives_legacys_nearest_line() {
    let doc = load_doc(&events(K_REFERENCE_BODY));
    assert_eq!(
        seek_occurrences(&doc, 8000, 9000),
        vec![Occurrence { row: 5, length: 0 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 7200, 9900),
        vec![Occurrence { row: 5, length: 0 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 7000, 9500),
        vec![Occurrence { row: 4, length: 0 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 0, 500),
        vec![Occurrence { row: 0, length: 0 }]
    );
    assert_eq!(
        seek_occurrences(&doc, 12_000, 13_000),
        vec![Occurrence { row: 5, length: 0 }]
    );
}

// parity: ReferenceNavigation.EveryLineHiddenOrNone
#[test]
fn every_line_hidden_or_none() {
    let hidden = load_doc(&events(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,[hidden],0,0,0,,a\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,[hidden],0,0,0,,b\n",
    ));
    assert_eq!(
        seek_occurrences(&hidden, 1000, 2000),
        vec![Occurrence { row: 0, length: 0 }]
    );
    let empty = load_doc("");
    assert!(seek_occurrences(&empty, 1000, 2000).is_empty());
}

// parity: ReferenceNavigation.EditingLineTimes
#[test]
fn editing_line_times() {
    let doc = load_doc(&events(K_REFERENCE_BODY));
    let editing = load_doc(&events(
        "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,x\n",
    ));
    let first = editing.lines().next().unwrap();
    assert_eq!(legacy_milliseconds(&first.start), 2000);
    assert_eq!(
        seek_occurrences_for_line(&doc, first),
        vec![Occurrence { row: 1, length: 2 }]
    );
}

// parity: ReferenceNavigation.LinkedMatchCandidatesAndNoMatch
#[test]
fn linked_match_candidates_and_no_match() {
    let mut m = LinkedMatch::default();
    assert!(!m.active());
    assert!(!m.no_match());
    m.set(&[
        Occurrence { row: 1, length: 2 },
        Occurrence { row: 5, length: 1 },
    ]);
    assert!(m.active());
    assert!(!m.no_match());
    assert_eq!(m.count(), 2);
    assert_eq!(m.current(), Some(Occurrence { row: 1, length: 2 }));
    assert!(!m.step(-1));
    assert!(m.step(1));
    assert_eq!(m.index(), 1);
    assert_eq!(m.current(), Some(Occurrence { row: 5, length: 1 }));
    assert!(!m.step(1));
    assert!(m.step(-1));
    assert_eq!(m.current(), Some(Occurrence { row: 1, length: 2 }));
    assert_eq!(m.nearest(), None);

    m.set(&[Occurrence { row: 4, length: 0 }]);
    assert!(m.no_match());
    assert_eq!(m.count(), 0);
    assert_eq!(m.current(), None);
    assert_eq!(m.nearest(), Some(4));
    assert!(!m.step(1));

    m.set(&[]);
    assert!(m.no_match());
    assert_eq!(m.nearest(), None);

    m.clear();
    assert!(!m.active());
    assert!(!m.no_match());
}

fn doc_with_ms_lines(
    format: hikari_subtitle::SubtitleFormat,
    spans: &[(i64, i64)],
) -> SubtitleDocument {
    use hikari_subtitle::{DocumentTime, Line, SharedLine, TimeField};
    let mut ordered = load_doc(&events(""));
    ordered.set_format(format);
    for (idx, &(start_ms, end_ms)) in spans.iter().enumerate() {
        let line = Line {
            start: TimeField {
                value: DocumentTime::from_milliseconds(start_ms).unwrap(),
                lexeme: Vec::new(),
            },
            end: TimeField {
                value: DocumentTime::from_milliseconds(end_ms).unwrap(),
                lexeme: Vec::new(),
            },
            text: format!("line-{idx}").into_bytes(),
            ..Line::default()
        };
        ordered.append_line(&SharedLine::new(line)).unwrap();
    }
    ordered
}

#[test]
fn linked_matching_compares_ass_and_srt_at_centisecond_precision() {
    use hikari_subtitle::SubtitleFormat;
    use hikari_tools::{
        TimePrecision, seek_occurrences_for_documents, seek_occurrences_for_precisions,
    };

    let srt_reference =
        doc_with_ms_lines(SubtitleFormat::Srt, &[(72_000, 74_417), (74_417, 76_000)]);
    let ass_editing_truncated =
        doc_with_ms_lines(SubtitleFormat::Ass, &[(72_000, 74_410), (74_410, 76_000)]);
    let ass_line_18 = ass_editing_truncated.lines().nth(1).unwrap();
    assert_eq!(
        seek_occurrences_for_documents(&srt_reference, SubtitleFormat::Ass, ass_line_18),
        vec![Occurrence { row: 1, length: 1 }]
    );

    let ass_editing_rounded =
        doc_with_ms_lines(SubtitleFormat::Ass, &[(72_000, 74_420), (74_420, 76_000)]);
    let ass_line_17 = ass_editing_rounded.lines().next().unwrap();
    assert_eq!(
        seek_occurrences_for_documents(&srt_reference, SubtitleFormat::Ass, ass_line_17),
        vec![Occurrence { row: 0, length: 1 }]
    );

    let srt_line_18 = srt_reference.lines().nth(1).unwrap();
    assert_eq!(
        seek_occurrences_for_documents(&ass_editing_rounded, SubtitleFormat::Srt, srt_line_18),
        vec![Occurrence { row: 1, length: 1 }]
    );

    assert_eq!(
        seek_occurrences_for_precisions(
            &srt_reference,
            TimePrecision::Millisecond,
            TimePrecision::Centisecond,
            ass_line_18,
        ),
        vec![Occurrence { row: 1, length: 1 }]
    );
    assert_eq!(
        seek_occurrences_for_precisions(
            &ass_editing_rounded,
            TimePrecision::Centisecond,
            TimePrecision::Millisecond,
            srt_line_18,
        ),
        vec![Occurrence { row: 1, length: 1 }]
    );
    assert_eq!(
        seek_occurrences_for_precisions(
            &srt_reference,
            TimePrecision::Millisecond,
            TimePrecision::Millisecond,
            ass_line_18,
        ),
        vec![Occurrence { row: 0, length: 2 }]
    );
}
