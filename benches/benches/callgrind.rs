use std::hint::black_box;

use gungraun::prelude::*;
use hikari_ass::{Loaded, SaveOptions, encode_ass, load_ass};
use hikari_bench::{
    ae_motion_data, aegisub_keyframes, framed_stream, json_lines_burst, long_json_line, mixed_ass,
    mixed_ass_with_fonts, resample_ass, shift_times_ass, tagged_lines, tlmode_ass,
};
use hikari_document::{DocumentSession, LineId, Selection};
use hikari_helper_framing::{Decoder, LineFramer};
use hikari_i18n::{FluentArgs, I18n};
use hikari_icon_cache::{DEFAULT_MAX_BYTES, IconCache, KeyParams, Rgb, rasterize_svg};
use hikari_motion_data::Track;
use hikari_shape::{
    CombineOp, DrawingScratch, FlatContours, JoinType, Point, combine, offset,
    read_drawing_flat_into, write_flat_drawing_into,
};
use hikari_subtitle::{DocumentTime, FrameRate, FrameTimeline, Provenance};
use hikari_tools::resample::{Edges, resize_subtitles};
use hikari_tools::{LegacyTimebase, ShiftContext, ShiftPlan, ShiftTimesSettings, plan_shift};

fn loaded_mixed(lines: usize) -> Loaded {
    load_ass(&mixed_ass(lines))
}

fn loaded_tlmode(lines: usize) -> Loaded {
    load_ass(&tlmode_ass(lines))
}

fn session_with_ids(bytes: Vec<u8>) -> (DocumentSession, Vec<LineId>) {
    let session = DocumentSession::from_loaded(load_ass(&bytes));
    let ids = session.document().lines().map(|l| l.id).collect();
    (session, ids)
}

fn session_mixed(lines: usize) -> (DocumentSession, Vec<LineId>) {
    session_with_ids(mixed_ass(lines))
}

fn session_mixed_fonts(lines: usize, font_bytes: usize) -> (DocumentSession, Vec<LineId>) {
    session_with_ids(mixed_ass_with_fonts(lines, font_bytes))
}

fn session_with_history(lines: usize, commits: usize) -> DocumentSession {
    let (mut session, ids) = session_mixed(lines);
    for i in 0..commits {
        let id = ids[i * 7_919 % ids.len()];
        assert!(session.edit_draft_text(id, format!("Edit {i}").into_bytes()));
        assert!(session.commit_draft());
    }
    session
}

#[library_benchmark]
#[bench::mixed_50k_lines(args = (50_000), setup = mixed_ass)]
#[bench::mixed_50k_fonts(args = (50_000, 5 * 1024 * 1024), setup = mixed_ass_with_fonts)]
fn ass_load(bytes: Vec<u8>) -> Loaded {
    black_box(load_ass(black_box(&bytes)))
}

#[library_benchmark]
#[bench::mixed_50k_lines(args = (50_000), setup = loaded_mixed)]
fn ass_encode(loaded: Loaded) -> (Vec<u8>, Loaded) {
    let out = black_box(encode_ass(
        black_box(&loaded.document),
        SaveOptions::default(),
    ));
    (out, loaded)
}

#[library_benchmark]
#[bench::mixed_50k_lines_renderer(args = (50_000), setup = loaded_mixed)]
fn ass_encode_renderer(loaded: Loaded) -> (Vec<u8>, Loaded) {
    let out = black_box(encode_ass(
        black_box(&loaded.document),
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    ));
    (out, loaded)
}

#[library_benchmark]
#[bench::tlmode_50k_lines(args = (50_000), setup = loaded_tlmode)]
fn ass_encode_renderer_tlmode(loaded: Loaded) -> (Vec<u8>, Loaded) {
    let out = black_box(encode_ass(
        black_box(&loaded.document),
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    ));
    (out, loaded)
}

#[library_benchmark]
#[bench::mixed_50k_lines(args = (50_000), setup = session_mixed)]
#[bench::mixed_50k_fonts(args = (50_000, 5 * 1024 * 1024), setup = session_mixed_fonts)]
fn edit_session_commit(input: (DocumentSession, Vec<LineId>)) -> (u64, DocumentSession) {
    let (mut session, ids) = input;
    for i in 0..20usize {
        let id = ids[i * 7_919 % ids.len()];
        let _ = session.edit_draft_text(black_box(id), format!("Edit {i}").into_bytes());
        let _ = session.commit_draft();
    }
    let rev = black_box(session.revision());
    (rev, session)
}

#[library_benchmark]
#[bench::step_50k(args = (50_000, 500), setup = session_with_history)]
fn edit_session_undo_redo(mut session: DocumentSession) -> (u64, DocumentSession) {
    for i in 0..200usize {
        if i & 1 == 0 {
            let _ = session.undo();
        } else {
            let _ = session.redo();
        }
    }
    let rev = black_box(session.revision());
    (rev, session)
}

#[library_benchmark]
#[bench::aegisub_120k_frames(args = (120_000), setup = aegisub_keyframes)]
fn keyframes_parse(text: Vec<u8>) -> Vec<i32> {
    black_box(hikari_keyframes::parse(black_box(&text)))
}

#[library_benchmark]
#[bench::frames_10k_256_bytes(args = (10_000, 256), setup = framed_stream)]
fn helper_framing_decode(stream: Vec<u8>) -> usize {
    let mut decoder = Decoder::new();
    decoder.feed(black_box(&stream));
    let mut bytes = 0;
    while let Some(frame) = decoder.take_frame() {
        bytes += decoder.payload(&frame).len();
    }
    black_box(bytes)
}

#[library_benchmark]
#[bench::line_4mib_64k_chunks(args = (4 << 20), setup = long_json_line)]
fn line_framer_chunked_long_line(stream: Vec<u8>) -> usize {
    let mut framer = LineFramer::new(96 << 20);
    let mut bytes = 0;
    for chunk in black_box(&stream).chunks(64 * 1024) {
        framer.feed(chunk);
        while let Some(line) = framer.take_line() {
            bytes += framer.line(&line).len();
        }
    }
    black_box(bytes)
}

#[library_benchmark]
#[bench::lines_20k_burst(args = (20_000), setup = json_lines_burst)]
fn line_framer_burst_short_lines(stream: Vec<u8>) -> usize {
    let mut framer = LineFramer::new(96 << 20);
    framer.feed(black_box(&stream));
    let mut bytes = 0;
    while let Some(line) = framer.take_line() {
        bytes += framer.line(&line).len();
    }
    black_box(bytes)
}

#[library_benchmark]
#[bench::styled_10k_lines(args = (10_000), setup = tagged_lines)]
fn override_tags_tokenize(lines: Vec<String>) -> usize {
    let mut tokens = Vec::new();
    let mut total = 0;
    for line in &lines {
        hikari_override_tags::tokenize_into(black_box(line), &mut tokens);
        total += tokens.len();
    }
    black_box(total)
}

fn parsed_motion_data(frames: usize) -> Track {
    hikari_motion_data::parse(&ae_motion_data(frames)).expect("the generated file is a track")
}

#[library_benchmark]
#[bench::mocha_10k_frames(args = (10_000), setup = ae_motion_data)]
fn motion_data_parse(text: Vec<u8>) -> Option<Track> {
    black_box(hikari_motion_data::parse(black_box(&text)))
}

#[library_benchmark]
#[bench::mocha_10k_frames(args = (10_000), setup = parsed_motion_data)]
fn motion_data_write(track: Track) -> Vec<u8> {
    black_box(hikari_motion_data::write(black_box(&track)))
}

fn sample_icon_svg() -> Vec<u8> {
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 3.5h8.5l2.5 2.5v7.5h-11z"/><g id="accent"><path d="M5 13.5v-4h6v4"/></g></svg>"#.to_vec()
}

fn warmed_icon_cache() -> (IconCache, KeyParams) {
    let cache = IconCache::new(DEFAULT_MAX_BYTES);
    let params = KeyParams {
        colour: Rgb::from_u32(0x1e2329),
        accent: Rgb::from_u32(0x145c4c),
        width: 32,
        height: 32,
        mirrored: false,
    };
    let mut out = vec![0u8; 32 * 32 * 4];
    let svg = sample_icon_svg();
    let _ = cache.render_and_insert_into("save-as", params, &svg, &mut out);
    (cache, params)
}

#[library_benchmark]
#[bench::save_as_16px(setup = sample_icon_svg)]
fn icon_rasterize_miss_16px(svg: Vec<u8>) -> usize {
    let bytes = rasterize_svg(
        black_box(&svg),
        Rgb::from_u32(0x1e2329),
        Rgb::from_u32(0x145c4c),
        16,
        16,
        false,
    )
    .expect("valid sample svg");
    black_box(bytes.len())
}

#[library_benchmark]
#[bench::save_as_32px(setup = sample_icon_svg)]
fn icon_rasterize_miss(svg: Vec<u8>) -> usize {
    let bytes = rasterize_svg(
        black_box(&svg),
        Rgb::from_u32(0x1e2329),
        Rgb::from_u32(0x145c4c),
        32,
        32,
        false,
    )
    .expect("valid sample svg");
    black_box(bytes.len())
}

#[library_benchmark]
#[bench::save_as_32px_x100(setup = warmed_icon_cache)]
fn icon_cache_hit(input: (IconCache, KeyParams)) -> usize {
    let (cache, params) = input;
    let mut out = vec![0u8; 32 * 32 * 4];
    let mut hits = 0usize;
    for _ in 0..100 {
        if cache.lookup_into("save-as", params, black_box(&mut out)) {
            hits += 1;
        }
    }
    black_box(hits)
}

fn i18n_pl() -> I18n {
    let mut i18n = I18n::bundled();
    assert!(i18n.set_language("pl"));
    let _ = i18n.gettext("Search bar");
    i18n
}

fn i18n_pl_args() -> (I18n, FluentArgs<'static>, String) {
    let i18n = i18n_pl();
    let mut args = FluentArgs::with_capacity(2);
    args.set("arg1", "Default");
    let scratch = String::with_capacity(64);
    (i18n, args, scratch)
}

fn i18n_pl_plural() -> (I18n, FluentArgs<'static>, String) {
    let i18n = i18n_pl();
    let mut args = FluentArgs::with_capacity(2);
    args.set("count", 1);
    let mut scratch = String::with_capacity(64);
    i18n.format_into("spelling-remove-word-s", &args, &mut scratch);
    (i18n, args, scratch)
}

fn i18n_pl_gettext() -> (I18n, Vec<String>) {
    let i18n = i18n_pl();
    let keys = vec![
        "Search bar".to_string(),
        "&File".to_string(),
        "Language (program restart required)".to_string(),
        "untranslated automation string".to_string(),
    ];
    (i18n, keys)
}

fn i18n_en() -> I18n {
    I18n::bundled()
}

#[library_benchmark]
#[bench::pl_and_fallback_10k(setup = i18n_pl)]
fn i18n_lookup_simple(i18n: I18n) -> (usize, I18n) {
    const IDS: [&str; 4] = [
        "main-window-file",
        "audio-horizontal-stretching",
        "options-language",
        "styles-copy",
    ];
    let mut total = 0usize;
    for i in 0..10_000 {
        total += i18n.get(black_box(IDS[i & 3])).len();
    }
    (black_box(total), i18n)
}

#[library_benchmark]
#[bench::pl_string_arg_10k(setup = i18n_pl_args)]
fn i18n_format_args(
    state: (I18n, FluentArgs<'static>, String),
) -> (usize, I18n, FluentArgs<'static>, String) {
    let (i18n, mut args, mut scratch) = state;
    let mut total = 0usize;
    for i in 0..10_000 {
        args.set("arg1", if i & 1 == 0 { "Default" } else { "Signs" });
        i18n.format_into(black_box("styles-copy-of"), &args, &mut scratch);
        total += scratch.len();
    }
    (black_box(total), i18n, args, scratch)
}

#[library_benchmark]
#[bench::pl_plural_10k(setup = i18n_pl_plural)]
fn i18n_format_plural(
    state: (I18n, FluentArgs<'static>, String),
) -> (usize, I18n, FluentArgs<'static>, String) {
    const COUNTS: [i64; 6] = [0, 1, 2, 5, 12, 22];
    let (i18n, mut args, mut scratch) = state;
    let mut total = 0usize;
    for i in 0..10_000 {
        args.set("count", COUNTS[i % COUNTS.len()]);
        i18n.format_into(black_box("spelling-remove-word-s"), &args, &mut scratch);
        total += scratch.len();
    }
    (black_box(total), i18n, args, scratch)
}

#[library_benchmark]
#[bench::pl_gettext_10k(setup = i18n_pl_gettext)]
fn i18n_gettext_lookup(state: (I18n, Vec<String>)) -> (usize, I18n, Vec<String>) {
    let (i18n, keys) = state;
    let mut total = 0usize;
    for i in 0..10_000 {
        total += i18n.gettext(black_box(keys[i & 3].as_str())).len();
    }
    (black_box(total), i18n, keys)
}

#[library_benchmark]
#[bench::load_pl(setup = i18n_en)]
fn i18n_load_locale(mut i18n: I18n) -> (bool, I18n) {
    let ok = black_box(i18n.set_language(black_box("pl")));
    (ok, i18n)
}

fn sample_curved_drawing() -> Vec<u8> {
    let mut s = String::new();
    for i in 0..50 {
        let ox = (i % 10) as f64 * 120.0;
        let oy = (i / 10) as f64 * 120.0;
        s.push_str(&format!(
            "m {ox} {oy} b {} {} {} {} {} {} b {} {} {} {} {ox} {oy} ",
            ox + 40.0,
            oy - 60.0,
            ox + 80.0,
            oy - 60.0,
            ox + 100.0,
            oy,
            ox + 80.0,
            oy + 60.0,
            ox + 40.0,
            oy + 60.0,
        ));
    }
    s.into_bytes()
}

#[allow(
    clippy::disallowed_methods,
    reason = "the shape of a benchmark needn't be bit-exact"
)]
fn sample_shape_pair() -> (Vec<Vec<Point>>, Vec<Vec<Point>>) {
    let circle = |cx: f64, cy: f64| -> Vec<Vec<Point>> {
        vec![
            (0..64)
                .map(|i| {
                    let a = 2.0 * std::f64::consts::PI * (i as f64) / 64.0;
                    Point {
                        x: cx + 40.0 * a.cos(),
                        y: cy + 40.0 * a.sin(),
                    }
                })
                .collect(),
        ]
    };
    (circle(50.0, 50.0), circle(75.0, 50.0))
}

#[library_benchmark]
#[bench::curved_50_contours(setup = sample_curved_drawing)]
fn shape_drawing_parse_flatten_write(drawing: Vec<u8>) -> usize {
    let mut scratch = DrawingScratch::new();
    let mut flat = FlatContours::default();
    let mut out = String::new();
    for _ in 0..10 {
        read_drawing_flat_into(black_box(&drawing), 0.25, &mut scratch, &mut flat);
        write_flat_drawing_into(&flat.points, &flat.lengths, 2, &mut out);
    }
    black_box(out.len())
}

#[library_benchmark]
#[bench::circles_64v(setup = sample_shape_pair)]
fn shape_combine_offset((a, b): (Vec<Vec<Point>>, Vec<Vec<Point>>)) -> usize {
    let united = combine(black_box(&a), black_box(&b), CombineOp::Unite);
    let inflated = offset(black_box(&united), 4.0, JoinType::Round, 2.0);
    black_box(inflated.iter().map(Vec::len).sum())
}

fn ntsc_timeline() -> FrameTimeline {
    let rate = FrameRate::make(24_000, 1_001, Provenance::Exact).expect("valid NTSC rate");
    FrameTimeline::constant_rate(rate, DocumentTime::from_microseconds(0), None)
}

#[library_benchmark]
#[bench::ntsc_x1000(setup = ntsc_timeline)]
fn frame_lookup_ntsc(timeline: FrameTimeline) -> (i64, FrameTimeline) {
    let mut t = 0_i64;
    let mut sum = 0_i64;
    for _ in 0..1_000 {
        t = (t + 41_711) % 3_600_000_000;
        sum += timeline
            .frame_at_or_after(DocumentTime::from_microseconds(black_box(t)))
            .expect("in range")
            .value();
    }
    (black_box(sum), timeline)
}

fn shift_session_and_context(
    lines: usize,
    keyframes: usize,
) -> (DocumentSession, LegacyTimebase, Vec<i32>) {
    let mut session = DocumentSession::from_loaded(load_ass(&shift_times_ass(lines)));
    let first_id = session.document().lines().next().expect("non-empty").id;
    session.set_selection(Selection::single(first_id));
    let tb = LegacyTimebase::new((0..2_600_000).map(|i| i * 40).collect(), 25.0);
    let kfs: Vec<i32> = (0..keyframes).map(|i| i as i32 * 800 + 50).collect();
    (session, tb, kfs)
}

fn shift_session_only(lines: usize) -> DocumentSession {
    let mut session = DocumentSession::from_loaded(load_ass(&shift_times_ass(lines)));
    let first_id = session.document().lines().next().expect("non-empty").id;
    session.set_selection(Selection::single(first_id));
    session
}

#[library_benchmark]
#[bench::snap_50k_3k(args = (50_000, 3_000), setup = shift_session_and_context)]
fn shift_times_plan_keyframe_snap(
    input: (DocumentSession, LegacyTimebase, Vec<i32>),
) -> (ShiftPlan, DocumentSession, LegacyTimebase, Vec<i32>) {
    let (session, tb, kfs) = input;
    let ctx = ShiftContext {
        timebase: Some(&tb),
        keyframes: &kfs,
        ..Default::default()
    };
    let settings = ShiftTimesSettings {
        postprocessor: 16 | 1 | 2 | 4 | 8,
        lead_in: 120,
        lead_out: 160,
        threshold_start: 200,
        threshold_end: 300,
        keyframe_before_start: 200,
        keyframe_after_start: 200,
        keyframe_before_end: 200,
        keyframe_after_end: 200,
        ..Default::default()
    };
    let plan = black_box(plan_shift(black_box(&session), &settings, &ctx, None).expect("plan"));
    (plan, session, tb, kfs)
}

#[library_benchmark]
#[bench::styles_50k(args = (50_000), setup = shift_session_only)]
fn shift_times_plan_styles(session: DocumentSession) -> (ShiftPlan, DocumentSession) {
    let settings = ShiftTimesSettings {
        time_ms: 500,
        which_lines: 5,
        styles: b"Sign,Title,Caption".to_vec(),
        ..Default::default()
    };
    let plan = black_box(
        plan_shift(
            black_box(&session),
            &settings,
            &ShiftContext::default(),
            None,
        )
        .expect("plan"),
    );
    (plan, session)
}

fn resample_doc(lines: usize, tagged: bool) -> hikari_document::SubtitleDocument {
    let bytes = resample_ass(lines, tagged);
    hikari_document::SubtitleDocument::new(load_ass(&bytes).document)
}

#[library_benchmark]
#[bench::tagged_50k(args = (50_000, true), setup = resample_doc)]
fn resample_resize_tagged(
    mut doc: hikari_document::SubtitleDocument,
) -> hikari_document::SubtitleDocument {
    resize_subtitles(black_box(&mut doc), 1.5, 1.5, false, None, Edges::default());
    doc
}

#[library_benchmark]
#[bench::plain_50k(args = (50_000, false), setup = resample_doc)]
fn resample_resize_plain(
    mut doc: hikari_document::SubtitleDocument,
) -> hikari_document::SubtitleDocument {
    resize_subtitles(black_box(&mut doc), 1.5, 1.5, false, None, Edges::default());
    doc
}

library_benchmark_group!(
    name = ass,
    benchmarks = [
        ass_load,
        ass_encode,
        ass_encode_renderer,
        ass_encode_renderer_tlmode
    ]
);
library_benchmark_group!(
    name = document_session,
    benchmarks = [edit_session_commit, edit_session_undo_redo]
);
library_benchmark_group!(name = keyframes, benchmarks = keyframes_parse);
library_benchmark_group!(
    name = helper_framing,
    benchmarks = [
        helper_framing_decode,
        line_framer_chunked_long_line,
        line_framer_burst_short_lines
    ]
);
library_benchmark_group!(name = override_tags, benchmarks = override_tags_tokenize);
library_benchmark_group!(
    name = icon_cache,
    benchmarks = [
        icon_rasterize_miss_16px,
        icon_rasterize_miss,
        icon_cache_hit
    ]
);
library_benchmark_group!(
    name = motion_data,
    benchmarks = [motion_data_parse, motion_data_write]
);
library_benchmark_group!(
    name = i18n,
    benchmarks = [
        i18n_lookup_simple,
        i18n_format_args,
        i18n_format_plural,
        i18n_gettext_lookup,
        i18n_load_locale
    ]
);
library_benchmark_group!(name = frame_lookup, benchmarks = frame_lookup_ntsc);
library_benchmark_group!(
    name = shift_times,
    benchmarks = [shift_times_plan_keyframe_snap, shift_times_plan_styles]
);
library_benchmark_group!(
    name = resample,
    benchmarks = [resample_resize_tagged, resample_resize_plain]
);

library_benchmark_group!(
    name = shape,
    benchmarks = [shape_drawing_parse_flatten_write, shape_combine_offset]
);

main!(
    library_benchmark_groups = [
        ass,
        document_session,
        keyframes,
        helper_framing,
        override_tags,
        icon_cache,
        motion_data,
        i18n,
        shape,
        frame_lookup,
        shift_times,
        resample
    ]
);
