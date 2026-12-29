use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use hikari_ass::{ass_time_text, extradata_value};
use hikari_document::{
    Command, CommandRefusal, DocumentId, DocumentSession, Selection, SubtitleDocument,
};
use hikari_hss::HssBlock;
use hikari_hss_session::HssBinding;
use hikari_motion_data::{
    FrameTimes, MotionFollow, MotionOptions, Track as MotionTrack, apply_motion, check_motion,
    parse as parse_ae_motion,
};
use hikari_node_effects::{
    GraphEnd, GraphNode, GraphTarget, GraphWire, ImageTraceChannel, ImageTraceConfig,
    ImageTraceError, ImageTraceMode, NodeGraph, add_graph, decode_image_bytes, document_graphs,
    format_image_file_hss, graph_json, is_graph_name, laid_out_graph, runs_its_own_graphs,
    trace_decoded_image, validate_graph,
};
use hikari_subtitle::{DocumentTime, IntField, Line, LineId, SharedLine, TimeField, decode_styles};
use hikari_visual_tools::format::formatted_2dp;
use hikari_visual_tools::{
    LegacyTimebase, OrgMode, PerspectiveBox, PerspectiveReader, PerspectiveStyleCache,
    PerspectiveTransform, PointF, PowerPin, Quad, TrackingOptions, apply_tracking, check_tracking,
    parse_power_pin, perspective, script_resolution,
};
use serde_json::{Map, Value, json};

use crate::effects_ops::{check_writable, refusal_error};
use crate::file_ops::{KeptInFolder, granted_folder, may_read, project_folder};
use crate::folder::path_inside;
use crate::host::{
    ApiHost, AttachedMotionTrack, MediaHost, MotionTrackKind, OverlayFrame, PixelRect,
    VideoFrameData,
};
use crate::media_ops::{
    cannot_draw, frame_of, ink_bounds, no_line, no_video, not_drawn, with_only_line,
};
use crate::operations::resolve_document;
use crate::registry::{
    Api, ApiError, ApiResult, Caller, GrantedFolder, PROJECT_FOLDER_HANDLE, err, err_with, errors,
    fail, fail_with,
};
use crate::write_ops::column_text;

const MAX_SAMPLE_RECT_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_TRACE_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_INSPECT_MAX_FRAMES: usize = 120;
const MAX_INSPECT_FRAMES: usize = 1000;
const DEFAULT_DRY_RUN_SAMPLE_LINES: usize = 20;
const MAX_LEGACY_TIMEBASE_FRAMES: i64 = 1_000_000;
const MAX_VIDEO_FRAME_STARTS: u64 = 4_000_000;
const AMO_KEY: &[u8] = b"a-mo";

fn bad_param(pointer: impl Into<String>, why: &str) -> Box<ApiError> {
    let ptr = pointer.into();
    err_with(
        errors::INVALID_PARAMS,
        format!("Parameter {ptr}: {why}."),
        json!({ "pointer": ptr }),
    )
}

fn round_decimals(value: f64, places: i32) -> f64 {
    let factor = 10f64.powi(places);
    (value * factor).round() / factor
}

fn srgb_channel_linear(c: u8) -> f64 {
    let s = f64::from(c) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    0.2126 * srgb_channel_linear(r)
        + 0.7152 * srgb_channel_linear(g)
        + 0.0722 * srgb_channel_linear(b)
}

fn wcag_contrast(l1: f64, l2: f64) -> f64 {
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn color_sample_json(r: u8, g: u8, b: u8) -> Value {
    let lum = round_decimals(relative_luminance(r, g, b), 6);
    json!({
        "srgb": format!("#{r:02X}{g:02X}{b:02X}"),
        "ass": format!("&H{b:02X}{g:02X}{r:02X}&"),
        "r": r,
        "g": g,
        "b": b,
        "luminance": lum,
    })
}

fn parse_rgb_color(raw: &str) -> Option<(u8, u8, u8)> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#')
        && hex.len() == 6
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some((r, g, b));
    }
    let body = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))?
        .trim_end_matches('&');
    if (body.len() == 6 || body.len() == 8) && body.bytes().all(|b| b.is_ascii_hexdigit()) {
        let offset = body.len() - 6;
        let b = u8::from_str_radix(&body[offset..offset + 2], 16).ok()?;
        let g = u8::from_str_radix(&body[offset + 2..offset + 4], 16).ok()?;
        let r = u8::from_str_radix(&body[offset + 4..offset + 6], 16).ok()?;
        return Some((r, g, b));
    }
    None
}

fn decode_video_frame(
    media: &mut dyn MediaHost,
    frame: u64,
    subtitles: bool,
) -> Result<VideoFrameData, Box<ApiError>> {
    media
        .frame_bgra(frame, subtitles)
        .filter(|pic| {
            let whole = (pic.width as usize)
                .checked_mul(pic.height as usize)
                .and_then(|px| px.checked_mul(4));
            pic.width > 0
                && pic.height > 0
                && i32::try_from(pic.width).is_ok()
                && i32::try_from(pic.height).is_ok()
                && whole.is_some_and(|bytes| pic.bgra.len() >= bytes)
        })
        .ok_or_else(|| {
            err_with(
                errors::UNAVAILABLE,
                format!("Frame {frame} could not be decoded."),
                json!({ "frame": frame }),
            )
        })
}

fn median_from_hist(hist: &[u64; 256], count: u64) -> u8 {
    let target = count / 2;
    let mut acc = 0u64;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc > target {
            return v as u8;
        }
    }
    255
}

pub(crate) fn op_visual_sample_frame_color(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref_mut() else {
        return no_video();
    };
    if !media.video_open() {
        return no_video();
    }
    if params.get("frame").is_some() && params.get("timeMs").is_some() {
        return Err(bad_param(
            "/timeMs",
            "provide either frame or timeMs, not both",
        ));
    }
    let frame = if let Some(f) = params.get("frame").and_then(Value::as_u64) {
        f
    } else if let Some(ms) = params.get("timeMs").and_then(Value::as_i64) {
        media.frame_from_ms(ms).ok_or_else(|| {
            err_with(
                errors::UNAVAILABLE,
                format!("Could not map timeMs {ms} to a video frame."),
                json!({ "timeMs": ms }),
            )
        })?
    } else {
        media.frame_shown()
    };

    let has_xy = params.get("x").is_some() || params.get("y").is_some();
    let has_rect = params.get("rect").is_some();
    if has_xy && has_rect {
        return Err(bad_param("/rect", "provide either x/y or rect, not both"));
    }
    if !has_xy && !has_rect {
        return Err(bad_param("", "provide either x and y, or rect"));
    }

    let compare_rgb = match params.get("compareColor").and_then(Value::as_str) {
        Some(raw) => Some(parse_rgb_color(raw).ok_or_else(|| {
            bad_param("/compareColor", "expected #RRGGBB or ASS &HBBGGRR& color")
        })?),
        None => None,
    };

    let subtitles = params
        .get("subtitles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let picture = decode_video_frame(media, frame, subtitles)?;
    let (w, h) = (i64::from(picture.width), i64::from(picture.height));

    let (mode, rx, ry, rw, rh) = if has_rect {
        let rect = &params["rect"];
        let x = rect.get("x").and_then(Value::as_i64).unwrap_or(-1);
        let y = rect.get("y").and_then(Value::as_i64).unwrap_or(-1);
        let width = rect.get("width").and_then(Value::as_i64).unwrap_or(0);
        let height = rect.get("height").and_then(Value::as_i64).unwrap_or(0);
        if x < 0 || y < 0 || width <= 0 || height <= 0 {
            return Err(bad_param(
                "/rect",
                "rect must have non-negative x, y and positive width, height",
            ));
        }
        if x.saturating_add(width) > w || y.saturating_add(height) > h {
            return Err(bad_param("/rect", "rect lies outside the decoded frame"));
        }
        let area = (width as u64).saturating_mul(height as u64);
        if area > MAX_SAMPLE_RECT_PIXELS {
            return Err(bad_param(
                "/rect",
                "rect exceeds the 4,194,304-pixel sampling limit",
            ));
        }
        (
            "rect",
            x as usize,
            y as usize,
            width as usize,
            height as usize,
        )
    } else {
        let (Some(x), Some(y)) = (
            params.get("x").and_then(Value::as_i64),
            params.get("y").and_then(Value::as_i64),
        ) else {
            return Err(bad_param(
                "/x",
                "both x and y are required for pixel sampling",
            ));
        };
        if x < 0 || y < 0 || x >= w || y >= h {
            return Err(bad_param("/x", "point lies outside the decoded frame"));
        }
        ("pixel", x as usize, y as usize, 1usize, 1usize)
    };

    let stride_px = picture.width as usize;
    let pixel_at = |px: usize, py: usize| -> (u8, u8, u8) {
        let off = (py * stride_px + px) * 4;
        (
            picture.bgra[off + 2],
            picture.bgra[off + 1],
            picture.bgra[off],
        )
    };

    let cx = rx + rw / 2;
    let cy = ry + rh / 2;
    let exact = pixel_at(cx, cy);

    let mut sum = [0u64; 3];
    let mut hist_r = [0u64; 256];
    let mut hist_g = [0u64; 256];
    let mut hist_b = [0u64; 256];
    let mut counts: HashMap<u32, u64> = HashMap::new();
    let sample_count = (rw as u64) * (rh as u64);

    for py in ry..ry + rh {
        for px in rx..rx + rw {
            let (r, g, b) = pixel_at(px, py);
            sum[0] += u64::from(r);
            sum[1] += u64::from(g);
            sum[2] += u64::from(b);
            hist_r[r as usize] += 1;
            hist_g[g as usize] += 1;
            hist_b[b as usize] += 1;
            let key = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
            *counts.entry(key).or_insert(0) += 1;
        }
    }

    let mean_channel = |s: u64| ((s * 2 + sample_count) / (sample_count * 2)) as u8;
    let average = (
        mean_channel(sum[0]),
        mean_channel(sum[1]),
        mean_channel(sum[2]),
    );
    let median = (
        median_from_hist(&hist_r, sample_count),
        median_from_hist(&hist_g, sample_count),
        median_from_hist(&hist_b, sample_count),
    );
    let dominant_key = counts
        .into_iter()
        .max_by(|(k1, c1), (k2, c2)| c1.cmp(c2).then_with(|| k2.cmp(k1)))
        .map(|(k, _)| k)
        .unwrap_or(0);
    let dominant = (
        ((dominant_key >> 16) & 0xFF) as u8,
        ((dominant_key >> 8) & 0xFF) as u8,
        (dominant_key & 0xFF) as u8,
    );

    let primary = if mode == "pixel" { exact } else { median };
    let lum = relative_luminance(primary.0, primary.1, primary.2);
    let against_white = wcag_contrast(lum, 1.0);
    let against_black = wcag_contrast(lum, 0.0);
    let (rec_srgb, rec_ass) = if against_white >= against_black {
        ("#FFFFFF", "&HFFFFFF&")
    } else {
        ("#000000", "&H000000&")
    };

    let mut contrast = json!({
        "relativeLuminance": round_decimals(lum, 6),
        "againstWhite": round_decimals(against_white, 4),
        "againstBlack": round_decimals(against_black, 4),
        "recommendedText": rec_srgb,
        "recommendedAssText": rec_ass,
    });
    if let Some((cr, cg, cb)) = compare_rgb {
        let ratio = wcag_contrast(lum, relative_luminance(cr, cg, cb));
        contrast["againstCompare"] = json!(round_decimals(ratio, 4));
        contrast["passesAA"] = json!(ratio >= 4.5);
        contrast["passesAALarge"] = json!(ratio >= 3.0);
        contrast["passesAAA"] = json!(ratio >= 7.0);
    }

    let time_ms = media.ms_from_frame(frame);
    Ok(json!({
        "frame": frame,
        "timeMs": time_ms,
        "frameWidth": picture.width,
        "frameHeight": picture.height,
        "mode": mode,
        "sampleCount": sample_count,
        "region": {
            "x": rx,
            "y": ry,
            "width": rw,
            "height": rh,
        },
        "exact": color_sample_json(exact.0, exact.1, exact.2),
        "average": color_sample_json(average.0, average.1, average.2),
        "median": color_sample_json(median.0, median.1, median.2),
        "dominant": color_sample_json(dominant.0, dominant.1, dominant.2),
        "contrast": contrast,
    }))
}

fn rect_json(r: PixelRect) -> Value {
    json!({
        "x": r.x,
        "y": r.y,
        "width": r.width,
        "height": r.height,
    })
}

fn time_field(ms: i64) -> TimeField {
    TimeField::new(
        DocumentTime::from_microseconds(ms * 1000),
        ass_time_text(ms).into_bytes(),
    )
}

fn build_candidate_document(
    document: &SubtitleDocument,
    params: &Value,
) -> Result<(SubtitleDocument, Line), Box<ApiError>> {
    let mut line = if let Some(raw_id) = params.get("lineId").and_then(Value::as_u64) {
        let line_id = LineId(raw_id);
        let existing = document.line(line_id).ok_or_else(|| no_line(line_id))?;
        (**existing).clone()
    } else {
        let default_style = decode_styles(document)
            .first()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| b"Default".to_vec());
        Line {
            layer: IntField::canonical(0),
            start: time_field(0),
            end: time_field(3_600_000),
            style: default_style.into(),
            margin_left: IntField::canonical(0),
            margin_right: IntField::canonical(0),
            margin_vertical: IntField::canonical(0),
            ..Line::default()
        }
    };

    if let Some(text) = params.get("text").and_then(Value::as_str) {
        line.text = text.as_bytes().to_vec();
        line.comment = false;
        line.edited = true;
        line.unparsed = false;
    }
    if let Some(style) = params.get("style").and_then(Value::as_str) {
        line.style = style.as_bytes().to_vec().into();
    }
    if let Some(layer) = params.get("layer").and_then(Value::as_i64) {
        line.layer = IntField::canonical(layer);
    }
    if let Some(ml) = params.get("marginL").and_then(Value::as_i64) {
        line.margin_left = IntField::canonical(ml);
    }
    if let Some(mr) = params.get("marginR").and_then(Value::as_i64) {
        line.margin_right = IntField::canonical(mr);
    }
    if let Some(mv) = params.get("marginV").and_then(Value::as_i64) {
        line.margin_vertical = IntField::canonical(mv);
    }
    if let Some(start_ms) = params.get("startMs").and_then(Value::as_i64) {
        line.start = time_field(start_ms);
    }
    if let Some(end_ms) = params.get("endMs").and_then(Value::as_i64) {
        line.end = time_field(end_ms);
    }

    let mut offscreen = document.clone();
    offscreen.remove_lines_if(|_| true);
    let _ = offscreen.append_line(&SharedLine::new(line.clone()));
    Ok((offscreen, line))
}

fn show_with(line: &mut Line, other: &Line) {
    let us = |field: &TimeField| field.value.microseconds();
    let start = us(&line.start).max(us(&other.start));
    let end = us(&line.end).min(us(&other.end));
    if start < end {
        line.start.value = DocumentTime::from_microseconds(start);
        line.end.value = DocumentTime::from_microseconds(end);
    }
}

fn render_offscreen(
    host: &mut ApiHost<'_>,
    doc_id: DocumentId,
    doc: &SubtitleDocument,
    frame: Option<u64>,
    time_ms: Option<i64>,
    width: u32,
    height: u32,
) -> Option<OverlayFrame> {
    let render = host.render.as_deref_mut()?;
    if let Some(ms) = time_ms
        && let Some(overlay) = render.render_at_time(doc_id, doc, ms, width, height)
    {
        return Some(overlay);
    }
    if let Some(f) = frame {
        return render.render(doc_id, doc, f, width, height);
    }
    render.render(doc_id, doc, 0, width, height)
}

fn rect_collision_metrics(a: Option<PixelRect>, b: Option<PixelRect>) -> Value {
    let (Some(a), Some(b)) = (a, b) else {
        return json!({
            "collides": false,
            "intersection": Value::Null,
            "overlapArea": 0,
            "overlapRatio": 0.0,
            "minDistancePx": Value::Null,
            "otherBounds": b.map(rect_json),
        });
    };
    let a_right = i64::from(a.x) + i64::from(a.width);
    let a_bottom = i64::from(a.y) + i64::from(a.height);
    let b_right = i64::from(b.x) + i64::from(b.width);
    let b_bottom = i64::from(b.y) + i64::from(b.height);

    let ix0 = i64::from(a.x).max(i64::from(b.x));
    let iy0 = i64::from(a.y).max(i64::from(b.y));
    let ix1 = a_right.min(b_right);
    let iy1 = a_bottom.min(b_bottom);

    let iw = (ix1 - ix0).max(0);
    let ih = (iy1 - iy0).max(0);
    let overlap_area = iw * ih;
    let collides = overlap_area > 0;
    let self_area = (i64::from(a.width) * i64::from(a.height)).max(1);
    let overlap_ratio = round_decimals(overlap_area as f64 / self_area as f64, 6);

    let dx = (i64::from(b.x) - a_right)
        .max(i64::from(a.x) - b_right)
        .max(0) as f64;
    let dy = (i64::from(b.y) - a_bottom)
        .max(i64::from(a.y) - b_bottom)
        .max(0) as f64;
    let min_distance = round_decimals((dx * dx + dy * dy).sqrt(), 3);

    let intersection = collides.then(|| {
        json!({
            "x": ix0,
            "y": iy0,
            "width": iw,
            "height": ih,
        })
    });
    json!({
        "collides": collides,
        "intersection": intersection,
        "overlapArea": overlap_area,
        "overlapRatio": overlap_ratio,
        "minDistancePx": min_distance,
        "otherBounds": rect_json(b),
    })
}

pub(crate) fn op_visual_measure_text_bbox(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.render.is_none() {
        return cannot_draw();
    }
    if params.get("lineId").is_none() && params.get("text").is_none() {
        return Err(bad_param("", "provide lineId, text, or both"));
    }
    if params.get("frame").is_some() && params.get("timeMs").is_some() {
        return Err(bad_param(
            "/timeMs",
            "provide either frame or timeMs, not both",
        ));
    }
    if params.get("againstLineId").is_some() && params.get("againstRect").is_some() {
        return Err(bad_param(
            "/againstRect",
            "provide either againstLineId or againstRect, not both",
        ));
    }

    let (doc_id, offscreen_doc, candidate_line, timing_line, play_res_x, play_res_y, against_doc) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let doc_id = resolve_document(docs, caller, params)?;
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        let document = session.document();
        let res = script_resolution(document);
        let play_res_x = res.width.max(1) as u32;
        let play_res_y = res.height.max(1) as u32;
        let (offscreen, candidate) = build_candidate_document(document, params)?;
        let mut timing = candidate.clone();
        let against_doc =
            if let Some(raw_other) = params.get("againstLineId").and_then(Value::as_u64) {
                let other_id = LineId(raw_other);
                let Some(other) = document.line(other_id) else {
                    return Err(no_line(other_id));
                };
                show_with(&mut timing, other);
                Some(with_only_line(document, other_id))
            } else {
                None
            };
        (
            doc_id,
            offscreen,
            candidate,
            timing,
            play_res_x,
            play_res_y,
            against_doc,
        )
    };

    let (frame, time_ms, renderer) = {
        let media = host.media.as_deref();
        let video_open = media.is_some_and(MediaHost::video_open);
        let renderer = media.and_then(MediaHost::subtitle_renderer);
        let (frame, time_ms) = if let Some(ms) = params.get("timeMs").and_then(Value::as_i64) {
            let f = media
                .filter(|_| video_open)
                .and_then(|m| m.frame_from_ms(ms));
            (f, Some(ms))
        } else if let Some(f) = params.get("frame").and_then(Value::as_u64) {
            let ms = media
                .filter(|_| video_open)
                .and_then(|m| m.ms_from_frame(f));
            (Some(f), ms)
        } else if let Some(m) = media.filter(|_| video_open) {
            let f = frame_of(m, params, Some(&timing_line));
            (Some(f), m.ms_from_frame(f))
        } else {
            let start = timing_line.start.value.microseconds() / 1000;
            let end = timing_line.end.value.microseconds() / 1000;
            let mid = if end > start {
                start + (end - start) / 2
            } else {
                start
            };
            (Some(0), Some(mid))
        };
        (frame, time_ms, renderer)
    };

    let Some(overlay) = render_offscreen(
        host,
        doc_id,
        &offscreen_doc,
        frame,
        time_ms,
        play_res_x,
        play_res_y,
    ) else {
        return not_drawn(frame.unwrap_or(0));
    };

    let bounds = ink_bounds(&overlay);
    let w_i32 = play_res_x as i32;
    let h_i32 = play_res_y as i32;

    let (mut left_over, mut top_over, mut right_over, mut bottom_over) =
        (false, false, false, false);
    if let Some(b) = bounds {
        left_over = b.x <= 0;
        top_over = b.y <= 0;
        right_over = b.x.saturating_add(b.width) >= w_i32;
        bottom_over = b.y.saturating_add(b.height) >= h_i32;
    }

    let baseline = if let Some(b) = bounds {
        let measured = host.documents.as_deref().and_then(|docs| {
            let doc = docs.session(doc_id)?.document();
            let reader = PerspectiveReader {
                document: Some(doc),
                width: w_i32,
                height: h_i32,
                measure: host.typeset.map(|t| t.measure()).unwrap_or_default(),
                ..PerspectiveReader::default()
            };
            let mut styles = PerspectiveStyleCache::default();
            perspective::read_line(&reader, &candidate_line, &mut styles)
        });
        if let Some(state) = measured {
            let lh = state.box_rect.layout_height();
            let h = state.box_rect.height();
            if h > 0.0 && lh > 0.0 {
                let ratio = (lh / h).clamp(0.5, 1.0);
                Some(round_decimals(
                    f64::from(b.y) + f64::from(b.height) * ratio,
                    2,
                ))
            } else {
                Some(round_decimals(
                    f64::from(b.y) + f64::from(b.height) * 0.8,
                    2,
                ))
            }
        } else {
            Some(round_decimals(
                f64::from(b.y) + f64::from(b.height) * 0.8,
                2,
            ))
        }
    } else {
        None
    };

    let overflows_frame = left_over || top_over || right_over || bottom_over;

    let collision = if let Some(other_doc) = against_doc {
        let Some(other_overlay) = render_offscreen(
            host, doc_id, &other_doc, frame, time_ms, play_res_x, play_res_y,
        ) else {
            return not_drawn(frame.unwrap_or(0));
        };
        Some(rect_collision_metrics(bounds, ink_bounds(&other_overlay)))
    } else if let Some(rect) = params.get("againstRect") {
        let ox = rect.get("x").and_then(Value::as_i64).unwrap_or(0);
        let oy = rect.get("y").and_then(Value::as_i64).unwrap_or(0);
        let ow = rect.get("width").and_then(Value::as_i64).unwrap_or(0);
        let oh = rect.get("height").and_then(Value::as_i64).unwrap_or(0);
        if ow <= 0 || oh <= 0 {
            return Err(bad_param(
                "/againstRect",
                "width and height must be positive",
            ));
        }
        let other = PixelRect {
            x: i32::try_from(ox).map_err(|_| bad_param("/againstRect/x", "out of range"))?,
            y: i32::try_from(oy).map_err(|_| bad_param("/againstRect/y", "out of range"))?,
            width: i32::try_from(ow)
                .map_err(|_| bad_param("/againstRect/width", "out of range"))?,
            height: i32::try_from(oh)
                .map_err(|_| bad_param("/againstRect/height", "out of range"))?,
        };
        Some(rect_collision_metrics(bounds, Some(other)))
    } else {
        None
    };

    let mut out = json!({
        "document": doc_id.0,
        "playResX": play_res_x,
        "playResY": play_res_y,
        "renderer": renderer,
        "frame": frame,
        "timeMs": time_ms,
        "empty": bounds.is_none(),
        "bounds": bounds.map(rect_json),
        "baseline": baseline,
        "overflowsFrame": overflows_frame,
        "overflowEdges": {
            "left": left_over,
            "top": top_over,
            "right": right_over,
            "bottom": bottom_over,
        },
    });
    if let Some(col) = collision {
        out["collision"] = col;
    }
    Ok(out)
}

fn layout_res_y(document: &SubtitleDocument) -> i32 {
    let text = document.script_info(b"LayoutResY").unwrap_or_default();
    let sign = usize::from(text.first() == Some(&b'-'));
    let digits = text[sign..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    std::str::from_utf8(&text[..sign + digits])
        .ok()
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

fn format_tag_num(value: f64, places: usize) -> String {
    let clean = if value.abs() < 1e-9 { 0.0 } else { value };
    let mut s = format!("{clean:.places$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_owned() } else { s }
}

fn parse_quad_points(arr: &[Value], pointer: &str) -> Result<Quad, Box<ApiError>> {
    if arr.len() != 4 {
        return Err(bad_param(pointer, "expected exactly 4 corners"));
    }
    let mut quad = [PointF::default(); 4];
    for (idx, pt) in arr.iter().enumerate() {
        let Some(x) = pt.get("x").and_then(Value::as_f64) else {
            return Err(bad_param(
                format!("{pointer}/{idx}/x"),
                "expected finite number",
            ));
        };
        let Some(y) = pt.get("y").and_then(Value::as_f64) else {
            return Err(bad_param(
                format!("{pointer}/{idx}/y"),
                "expected finite number",
            ));
        };
        if !x.is_finite() || !y.is_finite() || x.abs() > 1e7 || y.abs() > 1e7 {
            return Err(bad_param(
                format!("{pointer}/{idx}"),
                "coordinates must be finite",
            ));
        }
        quad[idx] = PointF::new(x as f32, y as f32);
    }
    let mut area2 = 0.0f64;
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        area2 += f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y);
    }
    if !area2.is_finite() || area2.abs() < 1e-4 {
        return Err(bad_param(pointer, "quad is degenerate (zero area)"));
    }
    if !perspective::convex(&quad) {
        return Err(bad_param(
            pointer,
            "corners must form a strictly convex quad ordered top-left, top-right, bottom-right, bottom-left",
        ));
    }
    Ok(quad)
}

pub(crate) fn op_visual_solve_perspective(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let corners_val = params["corners"]
        .as_array()
        .ok_or_else(|| bad_param("/corners", "expected 4 corner objects"))?;
    let quad = parse_quad_points(corners_val, "/corners")?;

    let mode = match params.get("originMode").and_then(Value::as_str) {
        Some("keep") => OrgMode::Keep,
        Some("nofax") => OrgMode::NoFax,
        Some("center") | None => OrgMode::Center,
        Some(_) => {
            return Err(bad_param("/originMode", "expected center, nofax, or keep"));
        }
    };

    let active_doc = if params.get("document").is_some() || params.get("lineId").is_some() {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        docs.session(id).map(|s| s.document())
    } else {
        host.documents
            .as_deref()
            .and_then(|docs| docs.editing_target().and_then(|id| docs.session(id)))
            .map(DocumentSession::document)
    };

    let (mut box_rect, mut from) =
        if let Some(raw_line) = params.get("lineId").and_then(Value::as_u64) {
            let doc = active_doc.ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?;
            let line_id = LineId(raw_line);
            let line = doc.line(line_id).ok_or_else(|| no_line(line_id))?;
            let res = script_resolution(doc);
            let reader = PerspectiveReader {
                document: Some(doc),
                width: res.width,
                height: res.height,
                measure: host.typeset.map(|t| t.measure()).unwrap_or_default(),
                ..PerspectiveReader::default()
            };
            let mut styles = PerspectiveStyleCache::default();
            let state = perspective::read_line(&reader, line, &mut styles).ok_or_else(|| {
                err_with(
                    errors::REFUSED,
                    format!("Line {} cannot be measured here.", line_id.0),
                    json!({ "reason": "unmeasured", "line": line_id.0 }),
                )
            })?;
            (state.box_rect, state.transform)
        } else {
            let (sx, sy, sw, sh) = if let Some(sr) = params.get("sourceRect") {
                let x = sr.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = sr.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let w = sr.get("width").and_then(Value::as_f64).unwrap_or(0.0);
                let h = sr.get("height").and_then(Value::as_f64).unwrap_or(0.0);
                if !x.is_finite()
                    || !y.is_finite()
                    || !w.is_finite()
                    || !h.is_finite()
                    || w <= 0.0
                    || h <= 0.0
                {
                    return Err(bad_param(
                        "/sourceRect",
                        "sourceRect requires finite coordinates and positive width/height",
                    ));
                }
                (x, y, w, h)
            } else {
                let w = params.get("width").and_then(Value::as_f64).unwrap_or(100.0);
                let h = params
                    .get("height")
                    .and_then(Value::as_f64)
                    .unwrap_or(100.0);
                if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
                    return Err(bad_param(
                        "/width",
                        "width and height must be finite positive numbers",
                    ));
                }
                (0.0, 0.0, w, h)
            };
            let rect = PerspectiveBox {
                top_left: PointF::new(sx as f32, sy as f32),
                bottom_right: PointF::new((sx + sw) as f32, (sy + sh) as f32),
                line_height: sh,
            };
            let tr = PerspectiveTransform {
                an: 7,
                ..PerspectiveTransform::default()
            };
            (rect, tr)
        };

    if let Some(an) = params.get("alignment").and_then(Value::as_i64) {
        if !(1..=9).contains(&an) {
            return Err(bad_param("/alignment", "alignment must be between 1 and 9"));
        }
        from.an = an as i32;
    }
    if let Some(org) = params.get("origin") {
        let ox = org.get("x").and_then(Value::as_f64).unwrap_or(f64::NAN);
        let oy = org.get("y").and_then(Value::as_f64).unwrap_or(f64::NAN);
        if !ox.is_finite() || !oy.is_finite() {
            return Err(bad_param("/origin", "origin coordinates must be finite"));
        }
        from.org = PointF::new(ox as f32, oy as f32);
    } else if mode == OrgMode::Keep && params.get("lineId").is_none() {
        from.org = perspective::centre(&quad);
    }

    if let Some(sr) = params.get("sourceRect")
        && params.get("lineId").is_some()
    {
        let x = sr.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = sr.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        let w = sr.get("width").and_then(Value::as_f64).unwrap_or(0.0);
        let h = sr.get("height").and_then(Value::as_f64).unwrap_or(0.0);
        if !x.is_finite()
            || !y.is_finite()
            || !w.is_finite()
            || !h.is_finite()
            || w <= 0.0
            || h <= 0.0
        {
            return Err(bad_param(
                "/sourceRect",
                "sourceRect requires finite coordinates and positive width/height",
            ));
        }
        box_rect = PerspectiveBox {
            top_left: PointF::new(x as f32, y as f32),
            bottom_right: PointF::new((x + w) as f32, (y + h) as f32),
            line_height: h,
        };
    }

    let z = if let Some(given_z) = params.get("screenZ").and_then(Value::as_f64) {
        if !given_z.is_finite() || given_z <= 0.0 {
            return Err(bad_param(
                "/screenZ",
                "screenZ must be a positive finite number",
            ));
        }
        given_z
    } else if let Some(doc) = active_doc {
        let res = script_resolution(doc);
        let layout = layout_res_y(doc);
        let video_h = host
            .media
            .as_deref()
            .filter(|m| m.video_open())
            .map(|m| m.video_size().1 as i32)
            .unwrap_or(0);
        let basis = if layout > 0 {
            layout
        } else if video_h > 0 {
            video_h
        } else {
            res.height
        };
        perspective::screen_z(res.height, basis)
    } else {
        perspective::screen_z(1080, 1080)
    };

    let Some(out) = perspective::quad_to_transform(&quad, &box_rect, mode, &from, z) else {
        return Err(bad_param(
            "/corners",
            "no valid ASS perspective transform solves this quad",
        ));
    };

    let values = [
        f64::from(out.pos.x),
        f64::from(out.pos.y),
        f64::from(out.org.x),
        f64::from(out.org.y),
        out.frx,
        out.fry,
        out.frz,
        out.fax,
        out.fay,
        out.fscx,
        out.fscy,
    ];
    if !values.iter().all(|v| v.is_finite()) {
        return Err(bad_param(
            "/corners",
            "perspective solution produced non-finite values",
        ));
    }

    let override_block = format!(
        "{{\\an{}\\pos({},{})\\org({},{})\\fscx{}\\fscy{}\\frz{}\\frx{}\\fry{}\\fax{}\\fay{}}}",
        out.an,
        formatted_2dp(f64::from(out.pos.x)),
        formatted_2dp(f64::from(out.pos.y)),
        formatted_2dp(f64::from(out.org.x)),
        formatted_2dp(f64::from(out.org.y)),
        formatted_2dp(out.fscx),
        formatted_2dp(out.fscy),
        formatted_2dp(out.frz),
        formatted_2dp(out.frx),
        formatted_2dp(out.fry),
        format_tag_num(out.fax, 4),
        format_tag_num(out.fay, 4),
    );

    let reprojected = perspective::text_to_quad(&out, &box_rect, z);
    let mut max_err = 0.0f64;
    let reprojected_json: Vec<Value> = quad
        .iter()
        .zip(reprojected.iter())
        .map(|(want, got)| {
            let dx = f64::from(got.x) - f64::from(want.x);
            let dy = f64::from(got.y) - f64::from(want.y);
            let dist = (dx * dx + dy * dy).sqrt();
            if dist.is_finite() {
                max_err = max_err.max(dist);
            }
            json!({
                "x": round_decimals(f64::from(got.x), 3),
                "y": round_decimals(f64::from(got.y), 3),
            })
        })
        .collect();

    Ok(json!({
        "pos": {
            "x": round_decimals(f64::from(out.pos.x), 3),
            "y": round_decimals(f64::from(out.pos.y), 3),
        },
        "org": {
            "x": round_decimals(f64::from(out.org.x), 3),
            "y": round_decimals(f64::from(out.org.y), 3),
        },
        "frx": round_decimals(out.frx, 4),
        "fry": round_decimals(out.fry, 4),
        "frz": round_decimals(out.frz, 4),
        "fax": round_decimals(out.fax, 6),
        "fay": round_decimals(out.fay, 6),
        "fscx": round_decimals(out.fscx, 4),
        "fscy": round_decimals(out.fscy, 4),
        "alignment": out.an,
        "screenZ": round_decimals(z, 4),
        "overrideBlock": override_block,
        "reprojectedCorners": reprojected_json,
        "maxReprojectionErrorPx": round_decimals(max_err, 4),
    }))
}

fn series_stats(values: &[f64]) -> Value {
    if values.is_empty() {
        return json!({
            "min": 0.0,
            "max": 0.0,
            "start": 0.0,
            "end": 0.0,
            "delta": 0.0,
        });
    }
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for &v in values {
        if v.is_finite() {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
    }
    let start = values[0];
    let end = *values.last().unwrap_or(&start);
    json!({
        "min": round_decimals(min_v, 4),
        "max": round_decimals(max_v, 4),
        "start": round_decimals(start, 4),
        "end": round_decimals(end, 4),
        "delta": round_decimals(end - start, 4),
    })
}

fn track_stats_json(track: &MotionTrack) -> Value {
    json!({
        "x": series_stats(&track.x),
        "y": series_stats(&track.y),
        "scaleX": series_stats(&track.scale_x),
        "scaleY": series_stats(&track.scale_y),
        "rotation": series_stats(&track.rotation),
    })
}

fn power_pin_stats_json(pin: &PowerPin) -> Value {
    let mut xs = Vec::with_capacity(pin.frames.len());
    let mut ys = Vec::with_capacity(pin.frames.len());
    let mut widths = Vec::with_capacity(pin.frames.len());
    let mut heights = Vec::with_capacity(pin.frames.len());
    for quad in &pin.frames {
        let cx = quad.iter().map(|p| f64::from(p.x)).sum::<f64>() / 4.0;
        let cy = quad.iter().map(|p| f64::from(p.y)).sum::<f64>() / 4.0;
        let top_w = ((f64::from(quad[1].x) - f64::from(quad[0].x)).powi(2)
            + (f64::from(quad[1].y) - f64::from(quad[0].y)).powi(2))
        .sqrt();
        let left_h = ((f64::from(quad[3].x) - f64::from(quad[0].x)).powi(2)
            + (f64::from(quad[3].y) - f64::from(quad[0].y)).powi(2))
        .sqrt();
        xs.push(cx);
        ys.push(cy);
        widths.push(top_w);
        heights.push(left_h);
    }
    json!({
        "centerX": series_stats(&xs),
        "centerY": series_stats(&ys),
        "edgeWidth": series_stats(&widths),
        "edgeHeight": series_stats(&heights),
    })
}

fn ae_frames_json(track: &MotionTrack, max_frames: usize) -> Value {
    let n = track.x.len().min(max_frames);
    Value::Array(
        (0..n)
            .map(|i| {
                json!({
                    "frameOffset": i as u64,
                    "x": round_decimals(track.x[i], 4),
                    "y": round_decimals(track.y[i], 4),
                    "scaleX": round_decimals(track.scale_x[i], 4),
                    "scaleY": round_decimals(track.scale_y[i], 4),
                    "rotation": round_decimals(track.rotation[i], 4),
                })
            })
            .collect(),
    )
}

fn power_pin_frames_json(pin: &PowerPin, max_frames: usize) -> Value {
    let n = pin.frames.len().min(max_frames);
    Value::Array(
        (0..n)
            .map(|i| {
                let corners: Vec<Value> = pin.frames[i]
                    .iter()
                    .map(|p| {
                        json!({
                            "x": round_decimals(f64::from(p.x), 3),
                            "y": round_decimals(f64::from(p.y), 3),
                        })
                    })
                    .collect();
                json!({
                    "frameOffset": i as u64,
                    "corners": corners,
                })
            })
            .collect(),
    )
}

fn ae_channels_from_track(track: &MotionTrack) -> Value {
    let varies = |s: &[f64]| {
        s.first()
            .is_some_and(|first| s.iter().any(|v| (v - first).abs() > 1e-6))
    };
    json!({
        "x": varies(&track.x),
        "y": varies(&track.y),
        "scale": varies(&track.scale_x) || varies(&track.scale_y),
        "rotation": varies(&track.rotation),
        "perspective": false,
    })
}

fn hss_motion_track(block: &hikari_hss::MotionBlock) -> MotionTrack {
    let (w, h) = block.size.unwrap_or((1920, 1080));
    MotionTrack {
        x: block.track.iter().map(|f| f.x).collect(),
        y: block.track.iter().map(|f| f.y).collect(),
        scale_x: block.track.iter().map(|f| f.scale_x).collect(),
        scale_y: block.track.iter().map(|f| f.scale_y).collect(),
        rotation: block.track.iter().map(|f| f.rotation).collect(),
        fps: block.fps.unwrap_or(0.0),
        width: i32::try_from(w).unwrap_or(1920).max(1),
        height: i32::try_from(h).unwrap_or(1080).max(1),
    }
}

fn inspect_hss_motion_blocks(
    document: &SubtitleDocument,
    include_frames: bool,
    max_frames: usize,
) -> Vec<Value> {
    let Some(binding) = HssBinding::of(document) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for block in &binding.hss().blocks {
        let HssBlock::Motion(motion) = block else {
            continue;
        };
        let track = hss_motion_track(motion);
        let source_line_ids: Vec<u64> = document
            .lines()
            .filter_map(|line| {
                let hss_id = binding.hss_id(line.id)?;
                motion.sources.contains(&hss_id).then_some(line.id.0)
            })
            .collect();
        let (first_frame, last_frame) = match motion.frames {
            Some((a, b)) => (Some(a), Some(b)),
            None if !motion.track.is_empty() => (Some(0), Some(motion.track.len() as i64 - 1)),
            None => (None, None),
        };
        let follow = motion.follow.as_deref();
        let enabled = |name: &str, default: bool| {
            follow.map_or(default, |list| list.iter().any(|item| item == name))
        };
        let mut entry = json!({
            "id": motion.id.as_str(),
            "name": format!("motion {}", motion.id.as_str()),
            "source": "hss_block",
            "kind": "transform",
            "frameCount": motion.track.len() as u64,
            "firstFrame": first_frame,
            "lastFrame": last_frame,
            "referenceFrame": motion.reference,
            "fps": motion.fps.filter(|f| f.is_finite() && *f > 0.0),
            "width": track.width,
            "height": track.height,
            "hasClipTrack": !motion.clip_track.is_empty(),
            "sourceLineIds": source_line_ids,
            "channels": {
                "x": enabled("x", true),
                "y": enabled("y", true),
                "scale": enabled("scale", true),
                "rotation": enabled("rotation", false),
                "rectClips": enabled("rect-clips", true),
                "vectorClips": enabled("vector-clips", true),
                "perspective": false,
            },
            "stats": track_stats_json(&track),
        });
        if include_frames {
            entry["frames"] = ae_frames_json(&track, max_frames);
        }
        out.push(entry);
    }
    out
}

fn inspect_ass_amo_sets(document: &SubtitleDocument) -> Vec<Value> {
    struct AmoSet {
        line_ids: Vec<u64>,
        start_ms: i64,
        end_ms: i64,
    }
    let mut sets: BTreeMap<String, AmoSet> = BTreeMap::new();
    for line in document.lines() {
        let Some(raw) = extradata_value(line.extra(), AMO_KEY) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_slice::<Value>(raw) else {
            continue;
        };
        let Some(uuid) = parsed.get("uuid").and_then(Value::as_str) else {
            continue;
        };
        if uuid.is_empty() {
            continue;
        }
        let start = line.start.value.microseconds() / 1000;
        let end = line.end.value.microseconds() / 1000;
        sets.entry(uuid.to_owned())
            .and_modify(|s| {
                s.line_ids.push(line.id.0);
                s.start_ms = s.start_ms.min(start);
                s.end_ms = s.end_ms.max(end);
            })
            .or_insert_with(|| AmoSet {
                line_ids: vec![line.id.0],
                start_ms: start,
                end_ms: end,
            });
    }
    sets.into_iter()
        .map(|(uuid, s)| {
            json!({
                "id": format!("amo:{uuid}"),
                "name": format!("Tracked set {uuid}"),
                "source": "ass_extradata",
                "kind": "transform",
                "frameCount": s.line_ids.len() as u64,
                "firstFrame": Value::Null,
                "lastFrame": Value::Null,
                "startMs": s.start_ms,
                "endMs": s.end_ms,
                "sourceLineIds": s.line_ids,
                "channels": {
                    "x": true,
                    "y": true,
                    "scale": true,
                    "rotation": true,
                    "perspective": false,
                },
                "stats": Value::Object(Map::new()),
            })
        })
        .collect()
}

fn inspect_attached_track(
    attached: &AttachedMotionTrack,
    include_frames: bool,
    max_frames: usize,
) -> Value {
    match &attached.kind {
        MotionTrackKind::AfterEffects(track) => {
            let count = track.x.len() as i64;
            let first = attached.first_frame;
            let last = first.map(|f| f + count - 1);
            let mut entry = json!({
                "id": attached.id,
                "name": attached.name,
                "source": attached.source,
                "kind": "transform",
                "frameCount": track.x.len() as u64,
                "firstFrame": first,
                "lastFrame": last,
                "fps": (track.fps.is_finite() && track.fps > 0.0).then_some(track.fps),
                "width": track.width,
                "height": track.height,
                "sourceLineIds": [],
                "channels": ae_channels_from_track(track),
                "stats": track_stats_json(track),
            });
            if include_frames {
                entry["frames"] = ae_frames_json(track, max_frames);
            }
            entry
        }
        MotionTrackKind::PowerPin(pin) => {
            let count = pin.frames.len() as i64;
            let first = attached.first_frame;
            let last = first.map(|f| f + count - 1);
            let mut entry = json!({
                "id": attached.id,
                "name": attached.name,
                "source": attached.source,
                "kind": "perspective",
                "frameCount": pin.frames.len() as u64,
                "firstFrame": first,
                "lastFrame": last,
                "fps": (pin.fps.is_finite() && pin.fps > 0.0).then_some(pin.fps),
                "width": pin.width,
                "height": pin.height,
                "sourceLineIds": [],
                "channels": {
                    "x": true,
                    "y": true,
                    "scale": true,
                    "rotation": true,
                    "perspective": true,
                },
                "stats": power_pin_stats_json(pin),
            });
            if include_frames {
                entry["frames"] = power_pin_frames_json(pin, max_frames);
            }
            entry
        }
    }
}

fn authorized_motion_project(
    host: &ApiHost<'_>,
    caller: &Caller,
    doc_id: DocumentId,
) -> Option<PathBuf> {
    if !caller.project.is_empty() {
        return Some(PathBuf::from(&caller.project));
    }
    if caller.reviewed {
        return None;
    }
    let project = host.project?;
    let state = project.project_of(doc_id).or_else(|| project.project())?;
    (!state.root.is_empty()).then(|| PathBuf::from(state.root))
}

fn host_motion_tracks(
    host: &ApiHost<'_>,
    caller: &Caller,
    doc_id: DocumentId,
) -> Vec<AttachedMotionTrack> {
    let Some(motion_host) = host.motion else {
        return Vec::new();
    };
    let authorized = authorized_motion_project(host, caller, doc_id);
    let mut tracks = motion_host.tracks(doc_id, authorized.as_deref());
    if authorized.is_none() {
        tracks.retain(|t| t.source != "project_file");
    }
    tracks
}

pub(crate) fn op_motion_inspect(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let doc_id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(doc_id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", doc_id.0),
            json!({ "document": doc_id.0 }),
        );
    };
    let include_frames = params
        .get("includeFrames")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max_frames = params
        .get("maxFrames")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(DEFAULT_INSPECT_MAX_FRAMES)
        .clamp(1, MAX_INSPECT_FRAMES);
    let filter_id = params.get("trackId").and_then(Value::as_str);

    let mut tracks = inspect_hss_motion_blocks(session.document(), include_frames, max_frames);
    tracks.extend(inspect_ass_amo_sets(session.document()));
    for attached in host_motion_tracks(host, caller, doc_id) {
        tracks.push(inspect_attached_track(
            &attached,
            include_frames,
            max_frames,
        ));
    }
    if let Some(wanted) = filter_id {
        tracks.retain(|t| t.get("id").and_then(Value::as_str) == Some(wanted));
    }

    Ok(json!({
        "document": doc_id.0,
        "revision": session.revision(),
        "total": tracks.len() as u64,
        "tracks": tracks,
    }))
}

fn video_frame_times(media: &dyn MediaHost) -> Option<FrameTimes> {
    let count = media.video_frame_count()?.min(MAX_VIDEO_FRAME_STARTS);
    let starts = (0..count).map(|frame| media.ms_from_frame(frame));
    FrameTimes::from_frame_starts(starts.collect::<Option<_>>()?)
}

fn build_frame_times(
    host: &ApiHost<'_>,
    params: &Value,
    track_fps: f64,
) -> Result<FrameTimes, Box<ApiError>> {
    if let Some(fps) = params.get("fps").and_then(Value::as_f64) {
        if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
            return Err(bad_param("/fps", "fps must be between 0 and 1000"));
        }
        return FrameTimes::from_fps(fps).ok_or_else(|| bad_param("/fps", "invalid frame rate"));
    }
    if let Some(media) = host.media.as_deref().filter(|m| m.video_open()) {
        if let Some(times) = video_frame_times(media) {
            return Ok(times);
        }
        if let Some(fps) = media.video_fps().filter(|f| f.is_finite() && *f > 0.0)
            && let Some(times) = FrameTimes::from_fps(fps)
        {
            return Ok(times);
        }
        if let (Some(t0), Some(t1)) = (media.ms_from_frame(0), media.ms_from_frame(1))
            && t1 > t0
            && let Some(times) = FrameTimes::from_fps(1000.0 / (t1 - t0) as f64)
        {
            return Ok(times);
        }
    }
    let fallback_fps = if track_fps.is_finite() && track_fps > 0.0 {
        track_fps
    } else {
        23.976
    };
    FrameTimes::from_fps(fallback_fps)
        .ok_or_else(|| err(errors::UNAVAILABLE, "No frame timing is available."))
}

fn legacy_timebase_from_times(
    times: &FrameTimes,
    doc_end_ms: i64,
) -> Result<LegacyTimebase, Box<ApiError>> {
    if doc_end_ms < 0 || doc_end_ms > i64::from(i32::MAX) {
        return Err(err_with(
            errors::REFUSED,
            "Target Line timestamps exceed the supported tracking range.",
            json!({ "reason": "frame_range_exceeded" }),
        ));
    }
    let last_frame = times.frame_from_ms(doc_end_ms.max(10_000)).max(2);
    if last_frame > MAX_LEGACY_TIMEBASE_FRAMES {
        return Err(err_with(
            errors::REFUSED,
            format!(
                "Frame count ({last_frame}) exceeds the {MAX_LEGACY_TIMEBASE_FRAMES}-frame tracking cap."
            ),
            json!({ "reason": "frame_range_exceeded", "frames": last_frame }),
        ));
    }
    let starts = (0..=last_frame + 4)
        .map(|frame| i32::try_from(times.start_of(frame)).unwrap_or(i32::MAX))
        .collect();
    Ok(LegacyTimebase::new(starts, times.fps()))
}

fn resolve_motion_payload(
    host: &ApiHost<'_>,
    caller: &Caller,
    doc_id: DocumentId,
    document: &SubtitleDocument,
    params: &Value,
) -> Result<MotionTrackKind, Box<ApiError>> {
    let has_id = params.get("trackId").is_some();
    let has_data = params.get("trackData").is_some();
    let has_kf = params.get("keyframes").is_some();
    let count = usize::from(has_id) + usize::from(has_data) + usize::from(has_kf);
    if count != 1 {
        return Err(bad_param(
            "",
            "provide exactly one of trackId, trackData, or keyframes",
        ));
    }

    if let Some(track_id) = params.get("trackId").and_then(Value::as_str) {
        if let Some(found) = host_motion_tracks(host, caller, doc_id)
            .into_iter()
            .find(|t| t.id == track_id)
        {
            return Ok(found.kind);
        }
        if let Some(binding) = HssBinding::of(document) {
            for block in &binding.hss().blocks {
                if let HssBlock::Motion(motion) = block
                    && motion.id.as_str() == track_id
                {
                    return Ok(MotionTrackKind::AfterEffects(hss_motion_track(motion)));
                }
            }
        }
        return Err(err_with(
            errors::NOT_FOUND,
            format!("No motion track has id \"{track_id}\"."),
            json!({ "trackId": track_id }),
        ));
    }

    if let Some(raw_text) = params.get("trackData").and_then(Value::as_str) {
        if let Some(pin) = parse_power_pin(raw_text.as_bytes()) {
            return Ok(MotionTrackKind::PowerPin(pin));
        }
        if let Some(track) = parse_ae_motion(raw_text.as_bytes()) {
            return Ok(MotionTrackKind::AfterEffects(track));
        }
        return Err(bad_param(
            "/trackData",
            "expected After Effects 6.0 keyframe data or CC Power Pin 4-point corner data",
        ));
    }

    let kfs = params["keyframes"]
        .as_array()
        .ok_or_else(|| bad_param("/keyframes", "expected non-empty array of keyframes"))?;
    if kfs.is_empty() {
        return Err(bad_param("/keyframes", "must contain at least one frame"));
    }
    let res = script_resolution(document);
    let (vid_w, vid_h) = host
        .media
        .as_deref()
        .filter(|m| m.video_open())
        .map(MediaHost::video_size)
        .unwrap_or((res.width.max(1) as u32, res.height.max(1) as u32));
    let width = params
        .get("sourceWidth")
        .and_then(Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(vid_w as i32);
    let height = params
        .get("sourceHeight")
        .and_then(Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .filter(|&v| v > 0)
        .unwrap_or(vid_h as i32);
    let fps = params
        .get("fps")
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite() && *f > 0.0)
        .unwrap_or(23.976);

    if kfs[0].get("corners").is_some() {
        let mut frames = Vec::with_capacity(kfs.len());
        for (i, item) in kfs.iter().enumerate() {
            let corners = item
                .get("corners")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    bad_param(format!("/keyframes/{i}/corners"), "expected 4 corners")
                })?;
            frames.push(parse_quad_points(
                corners,
                &format!("/keyframes/{i}/corners"),
            )?);
        }
        return Ok(MotionTrackKind::PowerPin(PowerPin {
            frames,
            fps,
            width,
            height,
        }));
    }

    let mut track = MotionTrack {
        x: Vec::with_capacity(kfs.len()),
        y: Vec::with_capacity(kfs.len()),
        scale_x: Vec::with_capacity(kfs.len()),
        scale_y: Vec::with_capacity(kfs.len()),
        rotation: Vec::with_capacity(kfs.len()),
        fps,
        width,
        height,
    };
    for (i, item) in kfs.iter().enumerate() {
        let x = item
            .get("x")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_param(format!("/keyframes/{i}/x"), "expected finite number"))?;
        let y = item
            .get("y")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| bad_param(format!("/keyframes/{i}/y"), "expected finite number"))?;
        let sx = item.get("scaleX").and_then(Value::as_f64).unwrap_or(100.0);
        let sy = item.get("scaleY").and_then(Value::as_f64).unwrap_or(sx);
        let rot = item.get("rotation").and_then(Value::as_f64).unwrap_or(0.0);
        if !sx.is_finite() || !sy.is_finite() || !rot.is_finite() {
            return Err(bad_param(
                format!("/keyframes/{i}"),
                "scale and rotation values must be finite",
            ));
        }
        track.x.push(x);
        track.y.push(y);
        track.scale_x.push(sx);
        track.scale_y.push(sy);
        track.rotation.push(rot);
    }
    Ok(MotionTrackKind::AfterEffects(track))
}

fn motion_options_from_params(params: &Value) -> MotionOptions {
    let ch = params.get("channels").and_then(Value::as_object);
    let flag = |key: &str, default: bool| {
        ch.and_then(|c| c.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(default)
    };
    let ref_frame = params
        .get("referenceFrame")
        .and_then(Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(1);
    let follow = MotionFollow {
        relative_frame: ref_frame,
        x: flag("x", true),
        y: flag("y", true),
        scale: flag("scale", true),
        rotation: flag("rotation", true),
        rect_clips: flag("rectClips", true),
        vector_clips: flag("vectorClips", true),
        rect_to_vector: flag("rectToVector", false),
    };
    MotionOptions {
        main: follow.clone(),
        absolute: flag("absolute", false),
        origin: flag("origin", false),
        border: flag("border", true),
        shadow: flag("shadow", true),
        blur: flag("blur", true),
        clips_only: flag("clipsOnly", false),
        linear: flag("linear", false),
        clip: follow,
        ..MotionOptions::default()
    }
}

pub(crate) fn op_motion_apply_tracking(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let doc_id = if dry_run {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        resolve_document(docs, caller, params)?
    } else {
        check_writable(host, caller, params)?
    };

    let (expected_rev, original_doc, line_ids) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        let current_rev = session.revision();
        if let Some(given_rev) = params.get("revision").and_then(Value::as_u64)
            && given_rev != current_rev
        {
            return fail_with(
                errors::STALE_REVISION,
                "The Document changed since that revision; read it again.",
                json!({ "current": current_rev }),
            );
        }
        let doc = session.document();
        let mut line_ids = Vec::new();
        for raw in params["lineIds"].as_array().into_iter().flatten() {
            let id = LineId(raw.as_u64().unwrap_or(0));
            if doc.line(id).is_none() {
                return Err(no_line(id));
            }
            if !line_ids.contains(&id) {
                line_ids.push(id);
            }
        }
        if line_ids.is_empty() {
            return Err(bad_param("/lineIds", "give at least one Line id"));
        }
        (current_rev, doc.clone(), line_ids)
    };

    let payload = resolve_motion_payload(host, caller, doc_id, &original_doc, params)?;
    let requested_mode = params.get("mode").and_then(Value::as_str).unwrap_or("auto");

    let mut sandbox = DocumentSession::new(original_doc.clone(), false);
    let selected_set: BTreeSet<LineId> = line_ids.iter().copied().collect();
    sandbox.set_selection(Selection {
        active: line_ids.first().copied(),
        selected: selected_set.clone(),
        anchor: line_ids.first().copied(),
        extent: None,
    });

    let (applied_mode, track_frame_count) = match (&payload, requested_mode) {
        (MotionTrackKind::AfterEffects(track), "auto" | "transform") => {
            let times = build_frame_times(host, params, track.fps)?;
            let options = motion_options_from_params(params);
            let check = check_motion(&sandbox, &times, track.frames(), None);
            if let Some(problem) = check.problem {
                let msg = match problem {
                    hikari_motion_data::MotionProblem::NoLines => {
                        "None of the target Lines are visible dialogue lines."
                    }
                    hikari_motion_data::MotionProblem::Length => {
                        "The motion track frame count does not match the target Lines' frame span."
                    }
                    hikari_motion_data::MotionProblem::NotTracked => {
                        "Target Lines cannot be tracked."
                    }
                };
                return fail_with(
                    errors::REFUSED,
                    msg,
                    json!({
                        "reason": "motion_check_failed",
                        "requiredFrames": check.frames,
                        "trackFrames": track.frames(),
                    }),
                );
            }
            apply_motion(&mut sandbox, &times, track, &options, None).map_err(|_| {
                err_with(
                    errors::REFUSED,
                    "Motion tracking could not be applied.",
                    json!({ "reason": "apply_failed" }),
                )
            })?;
            ("transform", track.frames() as u64)
        }
        (MotionTrackKind::PowerPin(pin), "auto" | "perspective") => {
            let times = build_frame_times(host, params, pin.fps)?;
            let max_end_ms = line_ids
                .iter()
                .filter_map(|&id| original_doc.line(id))
                .map(|l| l.end.value.microseconds() / 1000)
                .max()
                .unwrap_or(10_000);
            let timebase = legacy_timebase_from_times(&times, max_end_ms)?;
            let ch = params.get("channels").and_then(Value::as_object);
            let org_mode = match ch.and_then(|c| c.get("originMode")).and_then(Value::as_str) {
                Some("center") => OrgMode::Center,
                Some("nofax") => OrgMode::NoFax,
                _ => OrgMode::Keep,
            };
            let (vid_w, vid_h) = host
                .media
                .as_deref()
                .filter(|m| m.video_open())
                .map(|m| {
                    let (w, h) = m.video_size();
                    (w as i32, h as i32)
                })
                .unwrap_or((0, 0));
            let ref_frame = params
                .get("referenceFrame")
                .and_then(Value::as_i64)
                .and_then(|v| i32::try_from(v).ok())
                .unwrap_or(1);
            let options = TrackingOptions {
                relative_frame: ref_frame,
                org_mode,
                fit_flat: ch
                    .and_then(|c| c.get("fitFlat"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                move_clips: ch
                    .and_then(|c| c.get("vectorClips"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                scale_borders: ch
                    .and_then(|c| c.get("scaleBorders"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                video_width: vid_w,
                video_height: vid_h,
                measure: host.typeset.map(|t| t.measure()).unwrap_or_default(),
            };
            let check = check_tracking(&sandbox, &timebase, pin, ref_frame, None);
            if let Some(problem) = check.problem {
                return fail_with(
                    errors::REFUSED,
                    format!("Perspective tracking check failed: {problem:?}."),
                    json!({
                        "reason": "tracking_check_failed",
                        "requiredFrames": check.frames.count,
                        "trackFrames": pin.frames.len() as i32,
                    }),
                );
            }
            apply_tracking(&mut sandbox, &timebase, pin, &options, None).map_err(|_| {
                err_with(
                    errors::REFUSED,
                    "4-point perspective tracking could not be applied (check that target Lines are measurable).",
                    json!({ "reason": "perspective_tracking_failed" }),
                )
            })?;
            ("perspective", pin.frames.len() as u64)
        }
        (MotionTrackKind::AfterEffects(_), "perspective") => {
            return Err(bad_param(
                "/mode",
                "perspective mode requires a 4-point PowerPin/corners track",
            ));
        }
        (MotionTrackKind::PowerPin(_), "transform") => {
            return Err(bad_param(
                "/mode",
                "transform mode requires a 2D After Effects/position track",
            ));
        }
        (_, other) => {
            return Err(bad_param(
                "/mode",
                &format!("unknown mode \"{other}\"; expected auto, transform, or perspective"),
            ));
        }
    };

    let tracked_doc = sandbox.document().clone();
    let old_ids: BTreeSet<LineId> = original_doc.lines().map(|l| l.id).collect();
    let (generated_count, sample_lines) = {
        let generated_lines: Vec<&SharedLine> = tracked_doc
            .lines()
            .filter(|l| {
                !old_ids.contains(&l.id)
                    || (selected_set.contains(&l.id)
                        && original_doc.line(l.id).is_some_and(|before| {
                            before.text != l.text || before.start != l.start || before.end != l.end
                        }))
            })
            .collect();
        let sample_lines: Vec<Value> = generated_lines
            .iter()
            .take(DEFAULT_DRY_RUN_SAMPLE_LINES)
            .map(|l| {
                json!({
                    "id": l.id.0,
                    "startMs": l.start.value.microseconds() / 1000,
                    "endMs": l.end.value.microseconds() / 1000,
                    "text": String::from_utf8_lossy(&l.text),
                })
            })
            .collect();
        (generated_lines.len() as u64, sample_lines)
    };

    if dry_run {
        return Ok(json!({
            "document": doc_id.0,
            "revision": expected_rev,
            "applied": false,
            "dryRun": true,
            "mode": applied_mode,
            "trackFrames": track_frame_count,
            "sourceLines": line_ids.len() as u64,
            "generatedLines": generated_count,
            "sampleLines": sample_lines,
        }));
    }

    let step_name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Apply motion tracking")
        .to_owned();
    let (new_revision, before, previous) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(doc_id) else {
            return fail(errors::NOT_FOUND, "The Document was closed.");
        };
        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        let command = Command::new(
            step_name.clone(),
            expected_rev,
            selected_set,
            true,
            move |doc| {
                *doc = tracked_doc;
                true
            },
        );
        if let Err(refusal) = session.run(command) {
            return refusal_error(refusal, session);
        }
        (session.revision(), before, previous)
    };

    if let (Some(before_doc), Some(review), Some(docs)) = (
        before,
        host.review.as_deref_mut(),
        host.documents.as_deref(),
    ) && let Some(session) = docs.session(doc_id)
    {
        review.record_document_edit(
            doc_id,
            &caller.id,
            &caller.label,
            &step_name,
            &before_doc,
            previous,
            session,
        );
    }
    if let Some(docs) = host.documents.as_deref_mut() {
        docs.committed(doc_id);
    }
    api.document_changed(host, doc_id);

    Ok(json!({
        "document": doc_id.0,
        "revision": new_revision,
        "applied": true,
        "dryRun": false,
        "mode": applied_mode,
        "trackFrames": track_frame_count,
        "sourceLines": line_ids.len() as u64,
        "generatedLines": generated_count,
        "sampleLines": sample_lines,
    }))
}

struct ConfinedImage {
    relative_path: String,
    bytes: Vec<u8>,
}

fn refuse_symlinks_under_root(root: &Path, relative: &str) -> Result<PathBuf, Box<ApiError>> {
    let mut current = fs::canonicalize(root).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            "The granted folder is not accessible.",
            json!({ "path": relative }),
        )
    })?;
    for segment in relative.split('/') {
        current.push(segment);
        let meta = fs::symlink_metadata(&current).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                err_with(
                    errors::NOT_FOUND,
                    format!("\"{relative}\" was not found."),
                    json!({ "path": relative }),
                )
            } else {
                err_with(
                    errors::REFUSED,
                    format!("\"{relative}\" cannot be inspected."),
                    json!({ "path": relative, "reason": "unreadable" }),
                )
            }
        })?;
        if meta.file_type().is_symlink() {
            return Err(err_with(
                errors::REFUSED,
                format!("\"{relative}\" traverses or names a symbolic link, which is refused."),
                json!({ "path": relative, "reason": "symlink" }),
            ));
        }
    }
    Ok(current)
}

fn read_confined_regular_image(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    folder: &GrantedFolder,
    relative: &str,
) -> Result<ConfinedImage, Box<ApiError>> {
    if relative.is_empty() || relative.contains('\0') {
        return Err(bad_param(
            "/path",
            "name a relative image file inside the folder",
        ));
    }
    let checked = path_inside(Path::new(&folder.path), relative).map_err(|why| {
        err_with(
            errors::NOT_GRANTED,
            format!("\"{relative}\": {why}."),
            json!({ "path": relative }),
        )
    })?;
    let walked = refuse_symlinks_under_root(Path::new(&folder.path), relative)?;
    let link_meta = fs::symlink_metadata(&walked).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{relative}\" was not found."),
            json!({ "path": relative }),
        )
    })?;
    if link_meta.file_type().is_symlink() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{relative}\" is a symbolic link."),
            json!({ "path": relative, "reason": "symlink" }),
        ));
    }
    if !link_meta.file_type().is_file() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{relative}\" is not a regular file."),
            json!({ "path": relative, "reason": "not_regular_file" }),
        ));
    }
    if let Some(kept) = KeptInFolder::new(host, caller, folder) {
        kept.check(relative, &checked, false)?;
    }
    if !may_read(api, host, caller, &walked) {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("Caller is not permitted to read \"{relative}\"."),
            json!({ "path": relative }),
        ));
    }
    if link_meta.len() > MAX_TRACE_IMAGE_BYTES as u64 {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{relative}\" exceeds the 16 MiB image size limit."),
            json!({ "path": relative, "reason": "too_large", "limit": MAX_TRACE_IMAGE_BYTES }),
        ));
    }
    let file = File::open(&walked).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{relative}\" cannot be opened."),
            json!({ "path": relative }),
        )
    })?;
    let opened_meta = file.metadata().map_err(|_| {
        err_with(
            errors::REFUSED,
            format!("\"{relative}\" cannot be inspected."),
            json!({ "path": relative, "reason": "unreadable" }),
        )
    })?;
    if !opened_meta.file_type().is_file() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{relative}\" is not a regular file."),
            json!({ "path": relative, "reason": "not_regular_file" }),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_TRACE_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| {
            err_with(
                errors::REFUSED,
                format!("\"{relative}\" could not be read."),
                json!({ "path": relative, "reason": "unreadable" }),
            )
        })?;
    if bytes.len() > MAX_TRACE_IMAGE_BYTES {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{relative}\" exceeds the 16 MiB image size limit."),
            json!({ "path": relative, "reason": "too_large", "limit": MAX_TRACE_IMAGE_BYTES }),
        ));
    }
    Ok(ConfinedImage {
        relative_path: relative.to_owned(),
        bytes,
    })
}

fn load_confined_trace_image(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<ConfinedImage, Box<ApiError>> {
    let file_handle = params.get("file").and_then(Value::as_str);
    let folder_handle = params.get("folder").and_then(Value::as_str);
    let rel_path = params.get("path").and_then(Value::as_str);

    match (file_handle, folder_handle, rel_path) {
        (Some(handle), None, None) => {
            let granted = api
                .caller_grants(&caller.id)
                .and_then(|g| g.find_file(handle).cloned())
                .ok_or_else(|| {
                    err_with(
                        errors::NOT_GRANTED,
                        format!("No file \"{handle}\" was granted to this caller; see files.list."),
                        json!({ "file": handle }),
                    )
                })?;
            let path = Path::new(&granted.path);
            if granted.path.contains('\0')
                || path.components().any(|c| matches!(c, Component::ParentDir))
            {
                return Err(err_with(
                    errors::REFUSED,
                    format!(
                        "\"{}\" contains disallowed path traversal components.",
                        granted.name
                    ),
                    json!({ "file": handle, "reason": "invalid_path" }),
                ));
            }
            let folders: Vec<GrantedFolder> = api
                .caller_grants(&caller.id)
                .into_iter()
                .flat_map(|g| g.folders.iter().cloned())
                .chain(project_folder(host, caller))
                .collect();
            for folder in &folders {
                let raw_root = Path::new(&folder.path);
                let raw_rel = path.strip_prefix(raw_root).ok().or_else(|| {
                    fs::canonicalize(raw_root)
                        .ok()
                        .and_then(|canon_root| path.strip_prefix(&canon_root).ok())
                });
                if let Some(rel) = raw_rel {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if !rel_str.is_empty() {
                        refuse_symlinks_under_root(raw_root, &rel_str)?;
                    }
                }
            }
            let mut prefix = PathBuf::new();
            for component in path.components() {
                prefix.push(component);
                if matches!(component, Component::Prefix(_) | Component::RootDir) {
                    continue;
                }
                if cfg!(target_os = "macos")
                    && matches!(prefix.to_str(), Some("/var" | "/tmp" | "/etc"))
                {
                    continue;
                }
                let comp_meta = fs::symlink_metadata(&prefix).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        err_with(
                            errors::NOT_FOUND,
                            format!("\"{}\" was not found.", granted.name),
                            json!({ "file": handle }),
                        )
                    } else {
                        err_with(
                            errors::REFUSED,
                            format!("\"{}\" cannot be inspected.", granted.name),
                            json!({ "file": handle, "reason": "unreadable" }),
                        )
                    }
                })?;
                if comp_meta.file_type().is_symlink() {
                    return Err(err_with(
                        errors::REFUSED,
                        format!(
                            "\"{}\" traverses or names a symbolic link, which is refused.",
                            granted.name
                        ),
                        json!({ "file": handle, "reason": "symlink" }),
                    ));
                }
            }
            let meta = fs::symlink_metadata(path).map_err(|_| {
                err_with(
                    errors::NOT_FOUND,
                    format!("\"{}\" was not found.", granted.name),
                    json!({ "file": handle }),
                )
            })?;
            if meta.file_type().is_symlink() {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{}\" is a symbolic link.", granted.name),
                    json!({ "file": handle, "reason": "symlink" }),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{}\" is not a regular file.", granted.name),
                    json!({ "file": handle, "reason": "not_regular_file" }),
                ));
            }
            if !may_read(api, host, caller, path) {
                return Err(err_with(
                    errors::NOT_GRANTED,
                    format!("Caller is not permitted to read \"{}\".", granted.name),
                    json!({ "file": handle }),
                ));
            }
            if let Ok(canon_file) = fs::canonicalize(path) {
                for folder in &folders {
                    if let Ok(canon_root) = fs::canonicalize(&folder.path)
                        && let Ok(rel) = canon_file.strip_prefix(&canon_root)
                    {
                        let rel_str = rel.to_string_lossy().replace('\\', "/");
                        if let Some(kept) = KeptInFolder::new(host, caller, folder) {
                            kept.check(&rel_str, &canon_file, false)?;
                        }
                    }
                }
            }
            if meta.len() > MAX_TRACE_IMAGE_BYTES as u64 {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{}\" exceeds the 16 MiB image size limit.", granted.name),
                    json!({ "file": handle, "reason": "too_large", "limit": MAX_TRACE_IMAGE_BYTES }),
                ));
            }
            let file = File::open(path).map_err(|_| {
                err_with(
                    errors::NOT_FOUND,
                    format!("\"{}\" cannot be opened.", granted.name),
                    json!({ "file": handle }),
                )
            })?;
            let opened_meta = file.metadata().map_err(|_| {
                err_with(
                    errors::REFUSED,
                    format!("\"{}\" cannot be inspected.", granted.name),
                    json!({ "file": handle, "reason": "unreadable" }),
                )
            })?;
            if !opened_meta.file_type().is_file() {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{}\" is not a regular file.", granted.name),
                    json!({ "file": handle, "reason": "not_regular_file" }),
                ));
            }
            let mut bytes = Vec::new();
            file.take(MAX_TRACE_IMAGE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| {
                    err_with(
                        errors::REFUSED,
                        format!("\"{}\" could not be read.", granted.name),
                        json!({ "file": handle, "reason": "unreadable" }),
                    )
                })?;
            if bytes.len() > MAX_TRACE_IMAGE_BYTES {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{}\" exceeds the 16 MiB image size limit.", granted.name),
                    json!({ "file": handle, "reason": "too_large", "limit": MAX_TRACE_IMAGE_BYTES }),
                ));
            }
            Ok(ConfinedImage {
                relative_path: granted.name,
                bytes,
            })
        }
        (None, Some(folder_id), Some(path)) => {
            let folder = granted_folder(api, host, caller, folder_id)?;
            read_confined_regular_image(api, host, caller, &folder, path)
        }
        (None, None, Some(path)) => {
            let folder = granted_folder(api, host, caller, PROJECT_FOLDER_HANDLE)?;
            read_confined_regular_image(api, host, caller, &folder, path)
        }
        _ => Err(bad_param(
            "",
            "provide a granted file handle, folder + path, or relative project path",
        )),
    }
}

fn sanitize_graph_name(raw: &str, existing: &[String]) -> String {
    let stem = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .rsplit_once('.')
        .map_or(raw, |(s, _)| s);
    let cleaned: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_'))
        .collect();
    let base = cleaned.trim();
    let base = if base.is_empty() || !is_graph_name(base) {
        "Image trace"
    } else {
        base
    };
    if !existing.iter().any(|name| name == base) {
        return base.to_owned();
    }
    for n in 2..=1000 {
        let candidate = format!("{base} {n}");
        if !existing.iter().any(|name| name == &candidate) {
            return candidate;
        }
    }
    format!("{base} copy")
}

fn build_trace_node_graph(
    file_field: &str,
    config: &ImageTraceConfig,
    channel_str: &str,
) -> NodeGraph {
    let mut nodes = vec![
        GraphNode {
            id: "for_each".to_owned(),
            node_type: "units.for_each".to_owned(),
            fields: json!({ "unit": "line" }),
            at: None,
            collapsed: false,
            bypass: false,
            shown: Vec::new(),
        },
        GraphNode {
            id: "image".to_owned(),
            node_type: "textures.image".to_owned(),
            fields: json!({
                "file": file_field,
                "scale": config.scale_percent,
                "channel": channel_str,
                "repeat": "none",
                "space": "screen",
            }),
            at: None,
            collapsed: false,
            bypass: false,
            shown: Vec::new(),
        },
    ];
    let mut wires = Vec::new();
    let tex_out = if config.invert {
        nodes.push(GraphNode {
            id: "adjust".to_owned(),
            node_type: "textures.adjust".to_owned(),
            fields: json!({ "low": 0.0, "high": 1.0, "invert": true }),
            at: None,
            collapsed: false,
            bypass: false,
            shown: Vec::new(),
        });
        wires.push(GraphWire::new(
            GraphEnd {
                node: "image".to_owned(),
                port: "texture".to_owned(),
            },
            GraphEnd {
                node: "adjust".to_owned(),
                port: "texture".to_owned(),
            },
        ));
        "adjust"
    } else {
        "image"
    };
    let trace_mode_str = if config.blocky { "blocky" } else { "smooth" };

    match config.mode {
        ImageTraceMode::Threshold(thr) => {
            nodes.push(GraphNode {
                id: "trace".to_owned(),
                node_type: "drawings.trace".to_owned(),
                fields: json!({
                    "threshold": thr,
                    "region": "frame",
                    "cell": config.cell,
                    "tolerance": config.tolerance,
                    "mode": trace_mode_str,
                    "scale": config.drawing_scale,
                }),
                at: None,
                collapsed: false,
                bypass: false,
                shown: Vec::new(),
            });
            nodes.push(GraphNode {
                id: "emit".to_owned(),
                node_type: "output.emit".to_owned(),
                fields: json!({ "unit_text": "none" }),
                at: None,
                collapsed: false,
                bypass: false,
                shown: Vec::new(),
            });
            wires.push(GraphWire::new(
                GraphEnd {
                    node: "for_each".to_owned(),
                    port: "units".to_owned(),
                },
                GraphEnd {
                    node: "trace".to_owned(),
                    port: "units".to_owned(),
                },
            ));
            wires.push(GraphWire::new(
                GraphEnd {
                    node: tex_out.to_owned(),
                    port: "texture".to_owned(),
                },
                GraphEnd {
                    node: "trace".to_owned(),
                    port: "texture".to_owned(),
                },
            ));
            wires.push(GraphWire::new(
                GraphEnd {
                    node: "for_each".to_owned(),
                    port: "units".to_owned(),
                },
                GraphEnd {
                    node: "emit".to_owned(),
                    port: "units".to_owned(),
                },
            ));
            wires.push(GraphWire::new(
                GraphEnd {
                    node: "trace".to_owned(),
                    port: "drawing".to_owned(),
                },
                GraphEnd {
                    node: "emit".to_owned(),
                    port: "drawing".to_owned(),
                },
            ));
        }
        ImageTraceMode::Levels { levels, banded } => {
            nodes.push(GraphNode {
                id: "levels".to_owned(),
                node_type: "units.texture_levels".to_owned(),
                fields: json!({
                    "levels": levels.clamp(2, 16),
                    "colours": ["#000000", "#FFFFFF"],
                    "region": "frame",
                    "cell": config.cell,
                    "tolerance": config.tolerance,
                    "mode": trace_mode_str,
                    "layers": if banded { "banded" } else { "stacked" },
                    "scale": config.drawing_scale,
                }),
                at: None,
                collapsed: false,
                bypass: false,
                shown: Vec::new(),
            });
            nodes.push(GraphNode {
                id: "emit".to_owned(),
                node_type: "output.emit".to_owned(),
                fields: json!({ "unit_text": "none" }),
                at: None,
                collapsed: false,
                bypass: false,
                shown: Vec::new(),
            });
            wires.push(GraphWire::new(
                GraphEnd {
                    node: "for_each".to_owned(),
                    port: "units".to_owned(),
                },
                GraphEnd {
                    node: "levels".to_owned(),
                    port: "units".to_owned(),
                },
            ));
            wires.push(GraphWire::new(
                GraphEnd {
                    node: tex_out.to_owned(),
                    port: "texture".to_owned(),
                },
                GraphEnd {
                    node: "levels".to_owned(),
                    port: "texture".to_owned(),
                },
            ));
            wires.push(GraphWire::new(
                GraphEnd {
                    node: "levels".to_owned(),
                    port: "units".to_owned(),
                },
                GraphEnd {
                    node: "emit".to_owned(),
                    port: "units".to_owned(),
                },
            ));
            wires.push(GraphWire::new(
                GraphEnd {
                    node: "levels".to_owned(),
                    port: "drawing".to_owned(),
                },
                GraphEnd {
                    node: "emit".to_owned(),
                    port: "drawing".to_owned(),
                },
            ));
        }
    }

    laid_out_graph(NodeGraph {
        target: GraphTarget::Lines,
        nodes,
        wires,
        ..NodeGraph::default()
    })
}

pub(crate) fn op_node_trace_image(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let confined = load_confined_trace_image(api, host, caller, params)?;
    let decoded = decode_image_bytes(&confined.bytes).map_err(|e| {
        err_with(
            errors::REFUSED,
            e.to_string(),
            json!({ "reason": "image_decode_failed" }),
        )
    })?;

    let channel_str = params
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("luma");
    let channel = match channel_str {
        "luma" => ImageTraceChannel::Luma,
        "alpha" => ImageTraceChannel::Alpha,
        "red" => ImageTraceChannel::Red,
        "green" => ImageTraceChannel::Green,
        "blue" => ImageTraceChannel::Blue,
        _ => {
            return Err(bad_param(
                "/channel",
                "expected one of luma, alpha, red, green, blue",
            ));
        }
    };
    let mode_str = params
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("threshold");
    let mode = match mode_str {
        "threshold" => {
            let thr = params
                .get("threshold")
                .and_then(Value::as_f64)
                .unwrap_or(0.5);
            if !thr.is_finite() || !(0.0..=1.0).contains(&thr) {
                return Err(bad_param("/threshold", "threshold must be in [0, 1]"));
            }
            ImageTraceMode::Threshold(thr)
        }
        "levels" => {
            let levels = params.get("levels").and_then(Value::as_u64).unwrap_or(4) as usize;
            if !(2..=16).contains(&levels) {
                return Err(bad_param("/levels", "levels must be between 2 and 16"));
            }
            let banded = params
                .get("banded")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            ImageTraceMode::Levels { levels, banded }
        }
        _ => return Err(bad_param("/mode", "expected threshold or levels")),
    };

    let scale_percent = params.get("scale").and_then(Value::as_f64).unwrap_or(100.0);
    let cell = params.get("cell").and_then(Value::as_f64).unwrap_or(4.0);
    let tolerance = params
        .get("tolerance")
        .and_then(Value::as_f64)
        .unwrap_or(1.5);
    let blocky = params
        .get("blocky")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let invert = params
        .get("invert")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let drawing_scale = params
        .get("drawingScale")
        .and_then(Value::as_i64)
        .unwrap_or(1) as i32;
    if !scale_percent.is_finite() || !(1.0..=1000.0).contains(&scale_percent) {
        return Err(bad_param("/scale", "scale must be between 1 and 1000"));
    }
    if !cell.is_finite() || !(0.5..=64.0).contains(&cell) {
        return Err(bad_param("/cell", "cell must be between 0.5 and 64"));
    }
    if !tolerance.is_finite() || !(0.0..=32.0).contains(&tolerance) {
        return Err(bad_param(
            "/tolerance",
            "tolerance must be between 0 and 32",
        ));
    }
    if !(1..=4).contains(&drawing_scale) {
        return Err(bad_param(
            "/drawingScale",
            "drawingScale must be between 1 and 4",
        ));
    }

    let config = ImageTraceConfig {
        channel,
        mode,
        scale_percent,
        cell,
        tolerance,
        blocky,
        invert,
        drawing_scale,
    };
    let traced = trace_decoded_image(Arc::new(decoded), &config).map_err(|e| match e {
        ImageTraceError::TooManySamples => err_with(
            errors::REFUSED,
            "Image trace grid exceeds sample budget; increase cell size or lower scale.",
            json!({ "reason": "too_many_samples" }),
        ),
        ImageTraceError::TooManyPieces => err_with(
            errors::REFUSED,
            "Image trace produced too many contour pieces; increase cell or tolerance.",
            json!({ "reason": "too_many_pieces" }),
        ),
        ImageTraceError::LineTooLarge { bytes, limit } => err_with(
            errors::REFUSED,
            format!("Traced ASS drawing ({bytes} bytes) exceeds the {limit}-byte Line limit."),
            json!({ "reason": "line_too_large", "bytes": bytes, "limit": limit }),
        ),
    })?;

    let output_mode = params
        .get("outputMode")
        .and_then(Value::as_str)
        .unwrap_or("drawing");
    if !matches!(output_mode, "drawing" | "graph") {
        return Err(bad_param("/outputMode", "expected drawing or graph"));
    }
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (pos_x, pos_y) = if let Some(pos) = params.get("position") {
        let x = pos.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = pos.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        if !x.is_finite() || !y.is_finite() {
            return Err(bad_param(
                "/position",
                "position coordinates must be finite",
            ));
        }
        (x, y)
    } else {
        (0.0, 0.0)
    };

    let layer_count = traced.layers.len();
    let ass_texts: Vec<String> = traced
        .layers
        .iter()
        .enumerate()
        .map(|(idx, layer)| {
            let color_tag = if layer_count > 1 {
                let shade = ((idx as f64 / (layer_count - 1) as f64) * 255.0).round() as u8;
                format!("\\1c&H{shade:02X}{shade:02X}{shade:02X}&")
            } else {
                String::new()
            };
            format!(
                "{{\\an7\\pos({},{})\\bord0\\shad0{}\\p{}}}{}{{\\p0}}",
                formatted_2dp(pos_x),
                formatted_2dp(pos_y),
                color_tag,
                traced.drawing_scale,
                layer.drawing,
            )
        })
        .collect();

    let layers_json: Vec<Value> = traced
        .layers
        .iter()
        .zip(ass_texts.iter())
        .map(|(layer, ass_text)| {
            json!({
                "level": layer.level as u64,
                "threshold": round_decimals(layer.threshold, 4),
                "contours": layer.contours as u64,
                "drawingBytes": layer.drawing_bytes as u64,
                "drawing": layer.drawing,
                "assText": ass_text,
            })
        })
        .collect();

    let image_meta = json!({
        "path": confined.relative_path,
        "width": traced.width,
        "height": traced.height,
        "scaledWidth": round_decimals(traced.scaled_width, 3),
        "scaledHeight": round_decimals(traced.scaled_height, 3),
        "sha256": traced.sha256,
    });

    let doc_id = if dry_run {
        host.documents
            .as_deref()
            .map(|docs| resolve_document(docs, caller, params))
            .transpose()?
    } else {
        Some(check_writable(host, caller, params)?)
    };

    let (expected_rev, is_hss, default_style, existing_graph_names) = if let Some(id) = doc_id {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session(id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", id.0),
                json!({ "document": id.0 }),
            );
        };
        let rev = session.revision();
        if let Some(given_rev) = params.get("revision").and_then(Value::as_u64)
            && given_rev != rev
        {
            return fail_with(
                errors::STALE_REVISION,
                "The Document changed since that revision; read it again.",
                json!({ "current": rev }),
            );
        }
        let doc = session.document();
        let style = decode_styles(doc)
            .first()
            .map(|s| String::from_utf8_lossy(&s.name).into_owned())
            .unwrap_or_else(|| "Default".to_owned());
        let names: Vec<String> = document_graphs(doc).into_iter().map(|g| g.name).collect();
        (rev, runs_its_own_graphs(doc), style, names)
    } else {
        (0, false, "Default".to_owned(), Vec::new())
    };

    let style_name = params
        .get("style")
        .and_then(Value::as_str)
        .map_or(default_style, column_text);

    if output_mode == "graph" {
        let file_field = if is_hss {
            format_image_file_hss(&confined.relative_path, &traced.sha256)
        } else {
            confined.relative_path.clone()
        };
        let graph = build_trace_node_graph(&file_field, &config, channel_str);
        let graph_valid = validate_graph(&graph).is_empty();
        let graph_name = match params.get("graphName").and_then(Value::as_str) {
            Some(given) => {
                if !is_graph_name(given) {
                    return Err(bad_param("/graphName", "invalid graph name"));
                }
                if existing_graph_names.iter().any(|n| n == given) {
                    return fail_with(
                        errors::REFUSED,
                        format!("The Document already has a graph \"{given}\"."),
                        json!({ "reason": "name_taken", "graphName": given }),
                    );
                }
                given.to_owned()
            }
            None => sanitize_graph_name(&confined.relative_path, &existing_graph_names),
        };

        if dry_run {
            return Ok(json!({
                "document": doc_id.map(|id| id.0),
                "revision": expected_rev,
                "applied": false,
                "dryRun": true,
                "outputMode": "graph",
                "image": image_meta,
                "drawingScale": traced.drawing_scale,
                "layers": layers_json,
                "graphName": graph_name,
                "graphValid": graph_valid,
                "graph": graph_json(&graph),
                "lineIds": [],
            }));
        }

        let Some(id) = doc_id else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let step_name = params
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Trace image graph")
            .to_owned();
        let (graph_line_id, new_revision, before, previous) = {
            let Some(docs) = host.documents.as_deref_mut() else {
                return fail(errors::UNAVAILABLE, "No documents are available.");
            };
            let Some(session) = docs.session_mut(id) else {
                return fail(errors::NOT_FOUND, "The Document was closed.");
            };
            let before = caller.reviewed.then(|| session.document().clone());
            let previous = session.content_id();
            let added = match add_graph(session, &graph_name, &style_name, &graph, Some(&step_name))
            {
                Ok(lid) => lid,
                Err(refusal) => return refusal_error(refusal, session),
            };
            (added, session.revision(), before, previous)
        };

        if let (Some(before_doc), Some(review), Some(docs)) = (
            before,
            host.review.as_deref_mut(),
            host.documents.as_deref(),
        ) && let Some(session) = docs.session(id)
        {
            review.record_document_edit(
                id,
                &caller.id,
                &caller.label,
                &step_name,
                &before_doc,
                previous,
                session,
            );
        }
        if let Some(docs) = host.documents.as_deref_mut() {
            docs.committed(id);
        }
        api.document_changed(host, id);

        return Ok(json!({
            "document": id.0,
            "revision": new_revision,
            "applied": true,
            "dryRun": false,
            "outputMode": "graph",
            "image": image_meta,
            "drawingScale": traced.drawing_scale,
            "layers": layers_json,
            "graphName": graph_name,
            "graphValid": graph_valid,
            "graph": graph_json(&graph),
            "graphLineId": graph_line_id.0,
            "lineIds": [graph_line_id.0],
        }));
    }

    if dry_run {
        return Ok(json!({
            "document": doc_id.map(|id| id.0),
            "revision": expected_rev,
            "applied": false,
            "dryRun": true,
            "outputMode": "drawing",
            "image": image_meta,
            "drawingScale": traced.drawing_scale,
            "layers": layers_json,
            "lineIds": [],
        }));
    }

    let Some(id) = doc_id else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    if ass_texts.is_empty() {
        return Ok(json!({
            "document": id.0,
            "revision": expected_rev,
            "applied": false,
            "dryRun": false,
            "outputMode": "drawing",
            "image": image_meta,
            "drawingScale": traced.drawing_scale,
            "layers": layers_json,
            "lineIds": [],
        }));
    }

    let start_ms = params.get("startMs").and_then(Value::as_i64).unwrap_or(0);
    let end_ms = params
        .get("endMs")
        .and_then(Value::as_i64)
        .unwrap_or(start_ms + 5000);
    if end_ms < start_ms {
        return Err(bad_param("/endMs", "endMs must not be before startMs"));
    }
    let target_line_id = params
        .get("targetLineId")
        .and_then(Value::as_u64)
        .map(LineId);
    let step_name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Trace image drawing")
        .to_owned();

    let (committed_ids, new_revision, before, previous) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(id) else {
            return fail(errors::NOT_FOUND, "The Document was closed.");
        };
        if let Some(tid) = target_line_id
            && session.document().line(tid).is_none()
        {
            return Err(no_line(tid));
        }
        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        let mut touched = BTreeSet::new();
        if let Some(tid) = target_line_id {
            touched.insert(tid);
        }
        let mut out_ids = Vec::with_capacity(ass_texts.len());
        let texts_for_cmd = ass_texts.clone();
        let style_bytes = style_name.as_bytes().to_vec();
        let command = Command::new(
            step_name.clone(),
            expected_rev,
            touched,
            true,
            |doc: &mut SubtitleDocument| {
                if let (Some(tid), [single_text]) = (target_line_id, texts_for_cmd.as_slice()) {
                    let Some(existing) = doc.line(tid) else {
                        return false;
                    };
                    let mut updated = (**existing).clone();
                    updated.text = single_text.as_bytes().to_vec();
                    updated.edited = true;
                    updated.unparsed = false;
                    if !doc.replace_line(SharedLine::new(updated)) {
                        return false;
                    }
                    out_ids.push(tid.0);
                    return true;
                }
                for (idx, text) in texts_for_cmd.iter().enumerate() {
                    let line = Line {
                        layer: IntField::canonical(idx as i64),
                        start: time_field(start_ms),
                        end: time_field(end_ms),
                        style: style_bytes.clone().into(),
                        margin_left: IntField::canonical(0),
                        margin_right: IntField::canonical(0),
                        margin_vertical: IntField::canonical(0),
                        text: text.as_bytes().to_vec(),
                        edited: true,
                        ..Line::default()
                    };
                    let Some(added) = doc.append_line(&SharedLine::new(line)) else {
                        return false;
                    };
                    out_ids.push(added.0);
                }
                true
            },
        );
        match session.run(command) {
            Ok(()) => (out_ids, session.revision(), before, previous),
            Err(CommandRefusal::UnknownLine) => {
                return fail(errors::NOT_FOUND, "Target Line not found.");
            }
            Err(refusal) => return refusal_error(refusal, session),
        }
    };

    if let (Some(before_doc), Some(review), Some(docs)) = (
        before,
        host.review.as_deref_mut(),
        host.documents.as_deref(),
    ) && let Some(session) = docs.session(id)
    {
        review.record_document_edit(
            id,
            &caller.id,
            &caller.label,
            &step_name,
            &before_doc,
            previous,
            session,
        );
    }
    if let Some(docs) = host.documents.as_deref_mut() {
        docs.committed(id);
    }
    api.document_changed(host, id);

    Ok(json!({
        "document": id.0,
        "revision": new_revision,
        "applied": true,
        "dryRun": false,
        "outputMode": "drawing",
        "image": image_meta,
        "drawingScale": traced.drawing_scale,
        "layers": layers_json,
        "lineIds": committed_ids,
    }))
}
