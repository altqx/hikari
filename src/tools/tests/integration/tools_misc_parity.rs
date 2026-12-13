use hikari_ass::load_ass;
use hikari_document::{DocumentSession, LineId, Selection, SubtitleDocument};
use hikari_subtitle::{Document, DocumentTime};
use hikari_tools::{
    AlignSearch, BgraFrame, DEFAULT_ALIGN_TOLERANCE, KeyColour, KeyPoint, KeyShape, LegacyTimebase,
    Occurrence, align_active_line, center_times_in_frames, centered_time, colours_match, key_shape,
    pixel_colour,
};
use std::collections::BTreeSet;

fn load_doc(text: &str) -> SubtitleDocument {
    Document::new(load_ass(text.as_bytes()).document)
}

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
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

fn events(body: &str) -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{body}"
    )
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
