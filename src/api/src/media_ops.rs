use hikari_base64::encode as b64_encode;
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_media_helper::shrink::shrink_frame;
use hikari_subtitle::{Line, LineId};
use serde_json::{Value, json};

use crate::file_ops::check_unreviewed_write;
use crate::host::{
    ApiHost, AudioPeaksError, MediaHost, OverlayFrame, PixelRect, VideoFrameData, VideoFrameRequest,
};
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, errors, fail, fail_with};

const MAX_KEYFRAMES: usize = 500;
const MAX_PEAK_BUCKETS: usize = 4096;
const MAX_SILENCE_SEGMENTS: usize = 1000;
const MAX_SILENCE_SPAN_MS: i64 = 2 * 60 * 60 * 1000;
const MAX_SILENCE_ANALYSIS_BUCKETS: i64 = 60_000;
const SILENCE_FLOOR_DB: f64 = -96.0;

fn round_db(db: f64) -> f64 {
    if !db.is_finite() {
        return SILENCE_FLOOR_DB;
    }
    let clamped = db.clamp(SILENCE_FLOOR_DB, 0.0);
    (clamped * 100.0).round() / 100.0
}

fn peak_bucket_amp(lo: i16, hi: i16) -> i32 {
    i32::from(lo).abs().max(i32::from(hi).abs())
}

fn amplitude_to_dbfs(amp: i32) -> f64 {
    if amp <= 0 {
        return SILENCE_FLOOR_DB;
    }
    let norm = (f64::from(amp) / 32768.0).min(1.0);
    round_db(20.0 * norm.log10())
}

fn estimate_rms_db(lo: i16, hi: i16) -> f64 {
    let amp = peak_bucket_amp(lo, hi);
    if amp <= 0 {
        return SILENCE_FLOOR_DB;
    }
    let norm = (f64::from(amp) / (32768.0 * std::f64::consts::SQRT_2)).min(1.0);
    round_db(20.0 * norm.log10())
}

pub(crate) fn no_video() -> ApiResult {
    fail(errors::UNAVAILABLE, "No video is open.")
}

fn no_audio() -> ApiResult {
    fail(errors::UNAVAILABLE, "No audio is open.")
}

pub(crate) fn cannot_draw() -> ApiResult {
    fail(
        errors::UNAVAILABLE,
        "Subtitles cannot be drawn apart from the video here.",
    )
}

pub(crate) fn not_drawn(frame: u64) -> ApiResult {
    fail_with(
        errors::UNAVAILABLE,
        format!("The subtitles of frame {frame} could not be drawn."),
        json!({ "frame": frame }),
    )
}

pub(crate) fn no_line(id: LineId) -> Box<ApiError> {
    Box::new(ApiError::with_data(
        errors::NOT_FOUND,
        format!("No Line has id {}.", id.0),
        json!({ "line": id.0 }),
    ))
}

fn rect_json(r: PixelRect) -> Value {
    json!({
        "x": r.x,
        "y": r.y,
        "width": r.width,
        "height": r.height,
    })
}

pub(crate) fn with_only_line(document: &SubtitleDocument, line_id: LineId) -> SubtitleDocument {
    let mut only = document.clone();
    only.remove_lines_if(|line| line.id != line_id);
    only
}

/// Draws a premultiplied overlay over a picture of the same size.
pub fn composite_overlay(overlay: &OverlayFrame, bgra: &mut [u8], width: u32, height: u32) {
    let w = width as usize;
    let h = height as usize;
    let Some(row_bytes) = w.checked_mul(4) else {
        return;
    };
    let Some(overlay_bytes) = overlay.stride.checked_mul(h) else {
        return;
    };
    let Some(frame_bytes) = row_bytes.checked_mul(h) else {
        return;
    };
    if overlay.empty
        || overlay.width != width
        || overlay.height != height
        || overlay.stride < row_bytes
        || overlay.pixels.len() < overlay_bytes
        || bgra.len() < frame_bytes
    {
        return;
    }
    for y in 0..h {
        let dst_row = &mut bgra[y * row_bytes..(y + 1) * row_bytes];
        let src_row = &overlay.pixels[y * overlay.stride..y * overlay.stride + row_bytes];
        for x in (0..row_bytes).step_by(4) {
            if src_row[x] == 0 && src_row[x + 1] == 0 && src_row[x + 2] == 0 && src_row[x + 3] == 0
            {
                continue;
            }
            let inv = 255u32 - u32::from(src_row[x + 3]);
            for c in 0..3 {
                let blended =
                    u32::from(src_row[x + c]) + (u32::from(dst_row[x + c]) * inv + 127) / 255;
                dst_row[x + c] = blended.min(255) as u8;
            }
        }
    }
}

pub(crate) fn ink_bounds(overlay: &OverlayFrame) -> Option<PixelRect> {
    let w = i32::try_from(overlay.width).ok()?;
    let h = i32::try_from(overlay.height).ok()?;
    if overlay.empty || w <= 0 || h <= 0 {
        return None;
    }
    let row_bytes = (w as usize).checked_mul(4)?;
    let total_bytes = overlay.stride.checked_mul(h as usize)?;
    if overlay.stride < row_bytes || overlay.pixels.len() < total_bytes {
        return None;
    }
    let area = if let Some(b) = overlay.bounds {
        let x0 = b.x.max(0);
        let y0 = b.y.max(0);
        let x1 = w.min(b.x.saturating_add(b.width));
        let y1 = h.min(b.y.saturating_add(b.height));
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        PixelRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        }
    } else {
        PixelRect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    };
    let mut left = area.x + area.width;
    let mut right = -1i32;
    let mut top = -1i32;
    let mut bottom = -1i32;
    for y in area.y..area.y + area.height {
        let row = &overlay.pixels[(y as usize) * overlay.stride..];
        for x in area.x..area.x + area.width {
            if row[(x as usize) * 4 + 3] != 0 {
                left = left.min(x);
                right = right.max(x);
                if top < 0 {
                    top = y;
                }
                bottom = y;
            }
        }
    }
    if right < 0 {
        return None;
    }
    Some(PixelRect {
        x: left,
        y: top,
        width: right - left + 1,
        height: bottom - top + 1,
    })
}

fn crop_of(params: &Value, width: u32, height: u32) -> Option<PixelRect> {
    let Some(crop) = params.get("crop") else {
        return Some(PixelRect {
            x: 0,
            y: 0,
            width: i32::try_from(width).ok()?,
            height: i32::try_from(height).ok()?,
        });
    };
    let x = crop.get("x")?.as_i64()?;
    let y = crop.get("y")?.as_i64()?;
    let cw = crop.get("width")?.as_i64()?;
    let ch = crop.get("height")?.as_i64()?;
    if x < 0 || y < 0 || cw <= 0 || ch <= 0 {
        return None;
    }
    let right = x.saturating_add(cw).min(i64::from(width));
    let bottom = y.saturating_add(ch).min(i64::from(height));
    if x >= right || y >= bottom {
        return None;
    }
    Some(PixelRect {
        x: i32::try_from(x).ok()?,
        y: i32::try_from(y).ok()?,
        width: i32::try_from(right - x).ok()?,
        height: i32::try_from(bottom - y).ok()?,
    })
}

fn scaled_base64(bgra: &[u8], src_w: u32, crop: PixelRect, out_w: u32, out_h: u32) -> String {
    const CHUNK: usize = 12 * 1024;
    let total_bytes = (out_w as usize) * (out_h as usize) * 4;
    let mut out = String::with_capacity(total_bytes.div_ceil(3) * 4);
    let mut buf = [0u8; CHUNK];
    let mut used = 0usize;
    let src_stride = (src_w as usize) * 4;
    for y in 0..out_h {
        let sy = crop.y as usize
            + (((u64::from(y) * 2 + 1) * (crop.height as u64)) / (u64::from(out_h) * 2)) as usize;
        let row = &bgra[sy * src_stride..];
        for x in 0..out_w {
            if used + 4 > CHUNK {
                let flush = (used / 3) * 3;
                out.push_str(&b64_encode(&buf[..flush]));
                let rem = used - flush;
                buf.copy_within(flush..used, 0);
                used = rem;
            }
            let sx = crop.x as usize
                + (((u64::from(x) * 2 + 1) * (crop.width as u64)) / (u64::from(out_w) * 2))
                    as usize;
            let off = sx * 4;
            buf[used..used + 4].copy_from_slice(&row[off..off + 4]);
            used += 4;
        }
    }
    if used > 0 {
        out.push_str(&b64_encode(&buf[..used]));
    }
    out
}

pub(crate) fn frame_of(media: &dyn MediaHost, params: &Value, line: Option<&Line>) -> u64 {
    if let Some(frame) = params.get("frame").and_then(Value::as_u64) {
        return frame;
    }
    let shown = media.frame_shown();
    let Some(record) = line else {
        return shown;
    };
    let start = record.start.value.microseconds() / 1000;
    let end = record.end.value.microseconds() / 1000;
    if let Some(at) = media.ms_from_frame(shown)
        && at >= start
        && at < end
    {
        return shown;
    }
    let mut first = media.frame_from_ms(start).unwrap_or(0);
    if let Some(at) = media.ms_from_frame(first)
        && at < start
    {
        first += 1;
    }
    first
}

fn resolve_drawn(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<(DocumentId, Option<LineId>), Box<ApiError>> {
    let Some(docs) = host.documents.as_deref() else {
        return Err(Box::new(ApiError::new(
            errors::UNAVAILABLE,
            "No documents are available.",
        )));
    };
    let doc_id = resolve_document(docs, caller, params)?;
    let Some(raw_line) = params.get("line").and_then(Value::as_u64) else {
        return Ok((doc_id, None));
    };
    let line_id = LineId(raw_line);
    let Some(session) = docs.session(doc_id) else {
        return Err(Box::new(ApiError::with_data(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", doc_id.0),
            json!({ "document": doc_id.0 }),
        )));
    };
    if session.document().line(line_id).is_none() {
        return Err(no_line(line_id));
    }
    Ok((doc_id, Some(line_id)))
}

fn draw_lines(
    host: &mut ApiHost<'_>,
    doc_id: DocumentId,
    line_id: Option<LineId>,
    frame: u64,
    width: u32,
    height: u32,
) -> Option<OverlayFrame> {
    let doc_copy = {
        let docs = host.documents.as_deref()?;
        let session = docs.session(doc_id)?;
        match line_id {
            Some(lid) => with_only_line(session.document(), lid),
            None => session.document().clone(),
        }
    };
    let render = host.render.as_deref_mut()?;
    render.render(doc_id, &doc_copy, frame, width, height)
}

fn decoded(
    media: &mut dyn MediaHost,
    index: u64,
    subtitles: bool,
) -> Result<VideoFrameData, Box<ApiError>> {
    media
        .frame_bgra(index, subtitles)
        .filter(|picture| {
            let whole = (picture.width as usize)
                .checked_mul(picture.height as usize)
                .and_then(|pixels| pixels.checked_mul(4));
            i32::try_from(picture.width).is_ok_and(|w| w > 0)
                && i32::try_from(picture.height).is_ok_and(|h| h > 0)
                && whole.is_some_and(|bytes| picture.bgra.len() >= bytes)
        })
        .ok_or_else(|| not_decoded(index))
}

fn not_decoded(frame: u64) -> Box<ApiError> {
    Box::new(ApiError::with_data(
        errors::UNAVAILABLE,
        format!("Frame {frame} could not be decoded."),
        json!({ "frame": frame }),
    ))
}

fn ass_colour(r: u8, g: u8, b: u8) -> String {
    format!("&H{b:02X}{g:02X}{r:02X}&")
}

pub(crate) fn op_video_info(host: &ApiHost<'_>) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return Ok(json!({ "open": false }));
    };
    if !media.video_open() {
        return Ok(json!({ "open": false }));
    }
    let (width, height) = media.video_size();
    let (ar_x, ar_y) = media.video_aspect();
    let keyframes = media.keyframes().unwrap_or_default();
    Ok(json!({
        "open": true,
        "width": width,
        "height": height,
        "aspect": [ar_x, ar_y],
        "frameShown": media.frame_shown(),
        "keyframes": keyframes,
    }))
}

pub(crate) fn op_video_frame_at_time(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return no_video();
    };
    if !media.video_open() {
        return no_video();
    }
    let time = params["time"].as_i64().unwrap_or(0);
    let Some(frame) = media.frame_from_ms(time) else {
        return no_video();
    };
    Ok(json!({ "frame": frame }))
}

pub(crate) fn op_video_time_of_frame(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return no_video();
    };
    if !media.video_open() {
        return no_video();
    }
    let frame = params["frame"].as_u64().unwrap_or(0);
    let Some(time) = media.ms_from_frame(frame) else {
        return no_video();
    };
    Ok(json!({ "time": time }))
}

pub(crate) fn op_video_frame(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let video_open = host.media.as_deref().is_some_and(MediaHost::video_open);
    if !video_open {
        return no_video();
    }
    let subtitles = params
        .get("subtitles")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let only = if params.get("line").is_some() {
        if !subtitles {
            return fail_with(
                errors::INVALID_PARAMS,
                "Parameter /line: subtitles is false, so no Line is drawn.",
                json!({ "pointer": "/line" }),
            );
        }
        if host.render.is_none() {
            return cannot_draw();
        }
        let (doc_id, line_id) = resolve_drawn(host, caller, params)?;
        line_id.map(|lid| (doc_id, lid))
    } else {
        None
    };

    let target_line = only.and_then(|(doc_id, line_id)| {
        host.documents
            .as_deref()?
            .session(doc_id)?
            .document()
            .line(line_id)
            .map(|l| (**l).clone())
    });

    let Some(media) = host.media.as_deref_mut() else {
        return no_video();
    };
    let index = frame_of(media, params, target_line.as_ref());
    let VideoFrameData {
        width: src_w,
        height: src_h,
        mut bgra,
    } = decoded(media, index, subtitles && only.is_none())?;

    if let Some((doc_id, line_id)) = only {
        let Some(overlay) = draw_lines(host, doc_id, Some(line_id), index, src_w, src_h) else {
            return not_drawn(index);
        };
        composite_overlay(&overlay, &mut bgra, src_w, src_h);
    }

    let Some(crop) = crop_of(params, src_w, src_h) else {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /crop: it lies outside the frame.",
            json!({ "pointer": "/crop" }),
        );
    };

    let max_edge = params
        .get("maxEdge")
        .and_then(Value::as_u64)
        .unwrap_or(1024) as f64;
    let max_pixels = params.get("maxPixels").and_then(Value::as_u64).unwrap_or(0);
    let mut scale = (max_edge / f64::from(crop.width.max(crop.height))).min(1.0);
    if max_pixels > 0 {
        scale = scale
            .min((max_pixels as f64 / (f64::from(crop.width) * f64::from(crop.height))).sqrt());
    }
    let out_w = ((f64::from(crop.width) * scale) as u32).max(1);
    let out_h = ((f64::from(crop.height) * scale) as u32).max(1);
    let data = scaled_base64(&bgra, src_w, crop, out_w, out_h);

    Ok(json!({
        "frame": index,
        "width": out_w,
        "height": out_h,
        "crop": rect_json(crop),
        "format": "bgra",
        "data": data,
    }))
}

pub(crate) fn op_video_ink_bounds(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let video_open = host.media.as_deref().is_some_and(MediaHost::video_open);
    if !video_open {
        return no_video();
    }
    if host.render.is_none() {
        return cannot_draw();
    }
    let (doc_id, line_id) = resolve_drawn(host, caller, params)?;
    let target_line = line_id.and_then(|lid| {
        host.documents
            .as_deref()?
            .session(doc_id)?
            .document()
            .line(lid)
            .map(|l| (**l).clone())
    });
    let (index, width, height) = {
        let Some(media) = host.media.as_deref() else {
            return no_video();
        };
        let index = frame_of(media, params, target_line.as_ref());
        let (w, h) = media.video_size();
        (index, w, h)
    };
    let Some(overlay) = draw_lines(host, doc_id, line_id, index, width, height) else {
        return not_drawn(index);
    };
    let bounds = ink_bounds(&overlay).map(rect_json).unwrap_or(Value::Null);
    Ok(json!({
        "frame": index,
        "bounds": bounds,
    }))
}

pub(crate) fn op_video_colours(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref_mut() else {
        return no_video();
    };
    if !media.video_open() {
        return no_video();
    }
    let (src_w, src_h) = media.video_size();
    let points = params["points"].as_array().cloned().unwrap_or_default();
    for (i, pt) in points.iter().enumerate() {
        let x = pt["x"].as_i64().unwrap_or(-1);
        let y = pt["y"].as_i64().unwrap_or(-1);
        if x < 0 || y < 0 || x >= i64::from(src_w) || y >= i64::from(src_h) {
            let pointer = format!("/points/{i}");
            return fail_with(
                errors::INVALID_PARAMS,
                format!("Parameter {pointer}: it lies outside the frame."),
                json!({ "pointer": pointer }),
            );
        }
    }
    let index = params
        .get("frame")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| media.frame_shown());
    let raw_radius = params.get("radius").and_then(Value::as_i64).unwrap_or(0);
    if raw_radius < 0 {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /radius: must not be negative.",
            json!({ "pointer": "/radius" }),
        );
    }
    let radius = i32::try_from(raw_radius).unwrap_or(i32::MAX);
    let subtitles = params
        .get("subtitles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let picture = decoded(media, index, subtitles)?;
    let bgra = &picture.bgra;
    let (w, h) = (picture.width as i32, picture.height as i32);
    let mut colours = Vec::with_capacity(points.len());
    for pt in &points {
        let Ok(x) = i32::try_from(pt["x"].as_i64().unwrap_or(0)) else {
            continue;
        };
        let Ok(y) = i32::try_from(pt["y"].as_i64().unwrap_or(0)) else {
            continue;
        };
        let mut sum = [0i64; 3];
        let mut count = 0i64;
        for sy in y.saturating_sub(radius).max(0)..=y.saturating_add(radius).min(h - 1) {
            for sx in x.saturating_sub(radius).max(0)..=x.saturating_add(radius).min(w - 1) {
                let off = ((sy as usize) * (w as usize) + (sx as usize)) * 4;
                for c in 0..3 {
                    sum[c] += i64::from(bgra[off + c]);
                }
                count += 1;
            }
        }
        if count == 0 {
            continue;
        }
        let mean = |c: usize| ((sum[c] * 2 + count) / (count * 2)) as u8;
        colours.push(json!({
            "x": x,
            "y": y,
            "colour": ass_colour(mean(2), mean(1), mean(0)),
        }));
    }
    Ok(json!({
        "frame": index,
        "colours": colours,
    }))
}

pub(crate) fn op_video_keyframes(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return no_video();
    };
    if !media.video_open() {
        return no_video();
    }
    let has_window_alias = params.get("startMs").is_some()
        || params.get("endMs").is_some()
        || params.get("limit").is_some();
    let include_details = params
        .get("includeDetails")
        .and_then(Value::as_bool)
        .unwrap_or(has_window_alias);
    let from = params
        .get("startMs")
        .or_else(|| params.get("from"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let to = params
        .get("endMs")
        .or_else(|| params.get("to"))
        .and_then(Value::as_i64)
        .unwrap_or(i64::MAX);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(MAX_KEYFRAMES, |n| (n as usize).clamp(1, MAX_KEYFRAMES));
    let mut keyframes = Vec::new();
    let mut total = 0u64;
    for frame in media.keyframes().unwrap_or_default() {
        let time = u64::try_from(frame)
            .ok()
            .and_then(|f| media.ms_from_frame(f))
            .unwrap_or(0);
        if time < from || time > to {
            continue;
        }
        if (total as usize) < limit {
            if include_details {
                keyframes.push(json!({
                    "frame": frame,
                    "time": time,
                    "ptsMs": time,
                    "type": media.keyframe_type(frame),
                }));
            } else {
                keyframes.push(json!({
                    "frame": frame,
                    "time": time,
                }));
            }
        }
        total += 1;
    }
    Ok(json!({
        "keyframes": keyframes,
        "total": total,
    }))
}

pub(crate) fn op_audio_info(host: &ApiHost<'_>) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return Ok(json!({ "open": false }));
    };
    if !media.audio_open() {
        return Ok(json!({ "open": false }));
    }
    match media.audio_info() {
        Some(info) if info.sample_rate > 0 => Ok(json!({
            "open": true,
            "ready": info.ready,
            "duration": info.duration_ms,
            "sampleRate": info.sample_rate,
            "channels": info.channels,
        })),
        _ => Ok(json!({
            "open": true,
            "ready": false,
        })),
    }
}

pub(crate) fn op_media_active(host: &ApiHost<'_>) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return Ok(json!({
            "video": { "open": false, "streams": [] },
            "audio": { "open": false },
        }));
    };

    let video = if media.video_open() {
        let (width, height) = media.video_size();
        let (ar_x, ar_y) = media.video_aspect();
        let keyframes = media.keyframes().unwrap_or_default();
        let frame_count = media.video_frame_count();
        let duration = media.video_duration_ms().or_else(|| {
            frame_count
                .and_then(|c| c.checked_sub(1))
                .and_then(|last| media.ms_from_frame(last))
        });
        let raw_streams = media.media_streams();
        let streams: Vec<Value> = if !raw_streams.is_empty() {
            raw_streams
                .into_iter()
                .map(|s| {
                    let mut entry = json!({ "index": s.index, "kind": s.kind });
                    if let Some(codec) = s.codec {
                        entry["codec"] = json!(codec);
                    }
                    if let Some(lang) = s.language {
                        entry["language"] = json!(lang);
                    }
                    if let Some(title) = s.title {
                        entry["title"] = json!(title);
                    }
                    entry
                })
                .collect()
        } else {
            let mut synthesized = vec![json!({ "index": 0, "kind": "video" })];
            let audio_path = media.audio_path();
            let audio_is_the_videos = audio_path.is_none() || audio_path == media.video_path();
            if media.audio_open() && audio_is_the_videos {
                synthesized.push(json!({ "index": 1, "kind": "audio" }));
            }
            synthesized
        };
        let mut obj = json!({
            "open": true,
            "width": width,
            "height": height,
            "aspect": [ar_x, ar_y],
            "frameShown": media.frame_shown(),
            "keyframes": keyframes,
            "streams": streams,
        });
        if let Some(path) = media.video_path() {
            obj["path"] = json!(path);
        }
        if let Some(fps) = media.video_fps().filter(|f| f.is_finite() && *f > 0.0) {
            obj["fps"] = json!(fps);
        }
        if let Some(count) = frame_count {
            obj["frameCount"] = json!(count);
        }
        if let Some(ms) = duration.filter(|&ms| ms >= 0) {
            obj["duration"] = json!(ms);
        }
        if let Some(renderer) = media.subtitle_renderer() {
            obj["renderer"] = json!(renderer);
        }
        obj
    } else {
        json!({ "open": false, "streams": [] })
    };

    let audio = if media.audio_open() {
        let mut obj = match media.audio_info() {
            Some(info) if info.sample_rate > 0 => json!({
                "open": true,
                "ready": info.ready,
                "duration": info.duration_ms,
                "sampleRate": info.sample_rate,
                "channels": info.channels,
            }),
            _ => json!({
                "open": true,
                "ready": false,
            }),
        };
        if let Some(path) = media.audio_path() {
            obj["path"] = json!(path);
        }
        obj
    } else {
        json!({ "open": false })
    };

    Ok(json!({
        "video": video,
        "audio": audio,
    }))
}

pub(crate) fn op_audio_peaks(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return no_audio();
    };
    if !media.audio_open() {
        return no_audio();
    }
    match media.audio_info() {
        Some(info) if info.sample_rate > 0 => {}
        _ => {
            return fail_with(
                errors::REFUSED,
                "The audio is still loading.",
                json!({ "reason": "loading" }),
            );
        }
    }
    let uses_ms_alias = params.get("startMs").is_some() || params.get("endMs").is_some();
    let Some(start) = params
        .get("startMs")
        .or_else(|| params.get("start"))
        .and_then(Value::as_i64)
    else {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /start: provide start (or startMs).",
            json!({ "pointer": "/start" }),
        );
    };
    let end_ptr = if params.get("endMs").is_some() {
        "/endMs"
    } else {
        "/end"
    };
    let Some(end) = params
        .get("endMs")
        .or_else(|| params.get("end"))
        .and_then(Value::as_i64)
    else {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /end: provide end (or endMs).",
            json!({ "pointer": "/end" }),
        );
    };
    if end <= start {
        return fail_with(
            errors::INVALID_PARAMS,
            format!("Parameter {end_ptr}: it must be after start."),
            json!({ "pointer": end_ptr }),
        );
    }
    let buckets = params
        .get("buckets")
        .and_then(Value::as_u64)
        .unwrap_or(256)
        .clamp(1, MAX_PEAK_BUCKETS as u64) as usize;
    let include_db = params
        .get("includeDb")
        .and_then(Value::as_bool)
        .unwrap_or(uses_ms_alias);
    match media.audio_peaks(start, end, buckets) {
        Ok(peaks) => {
            if !include_db {
                return Ok(json!({
                    "start": start,
                    "end": end,
                    "min": peaks.min,
                    "max": peaks.max,
                }));
            }
            let len = peaks.min.len().min(peaks.max.len());
            let peak_db: Vec<f64> = (0..len)
                .map(|i| amplitude_to_dbfs(peak_bucket_amp(peaks.min[i], peaks.max[i])))
                .collect();
            let rms_db = media
                .audio_rms_db(start, end, len)
                .filter(|v| v.len() == len)
                .map(|v| v.into_iter().map(round_db).collect::<Vec<f64>>())
                .unwrap_or_else(|| {
                    (0..len)
                        .map(|i| estimate_rms_db(peaks.min[i], peaks.max[i]))
                        .collect()
                });
            Ok(json!({
                "start": start,
                "end": end,
                "min": peaks.min,
                "max": peaks.max,
                "peakDb": peak_db,
                "rmsDb": rms_db,
            }))
        }
        Err(AudioPeaksError::Loading) => fail_with(
            errors::REFUSED,
            "The audio is still loading; ask for a shorter range or wait.",
            json!({ "reason": "loading" }),
        ),
        Err(AudioPeaksError::Unavailable) => no_audio(),
    }
}

#[derive(Clone, Debug)]
struct AudioSegmentRun {
    is_silence: bool,
    start_ms: i64,
    end_ms: i64,
    max_amp: i32,
    energy_sum: f64,
    bucket_count: usize,
}

impl AudioSegmentRun {
    fn duration_ms(&self) -> i64 {
        self.end_ms.saturating_sub(self.start_ms)
    }

    fn merge(&mut self, other: &Self) {
        self.end_ms = other.end_ms;
        self.max_amp = self.max_amp.max(other.max_amp);
        self.energy_sum += other.energy_sum;
        self.bucket_count += other.bucket_count;
    }

    fn peak_db(&self) -> f64 {
        amplitude_to_dbfs(self.max_amp)
    }

    fn rms_db(&self) -> f64 {
        if self.bucket_count == 0 || self.energy_sum <= 0.0 {
            return SILENCE_FLOOR_DB;
        }
        let rms = (self.energy_sum / self.bucket_count as f64).sqrt().min(1.0);
        round_db(20.0 * rms.log10())
    }
}

fn coalesce_runs(runs: Vec<AudioSegmentRun>) -> Vec<AudioSegmentRun> {
    let mut merged: Vec<AudioSegmentRun> = Vec::with_capacity(runs.len());
    for run in runs {
        if let Some(last) = merged.last_mut()
            && last.is_silence == run.is_silence
        {
            last.merge(&run);
        } else {
            merged.push(run);
        }
    }
    merged
}

pub(crate) fn op_audio_silence_segments(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref() else {
        return no_audio();
    };
    if !media.audio_open() {
        return no_audio();
    }
    let Some(info) = media.audio_info().filter(|i| i.sample_rate > 0) else {
        return fail_with(
            errors::REFUSED,
            "The audio is still loading.",
            json!({ "reason": "loading" }),
        );
    };

    let start_ms = params.get("startMs").and_then(Value::as_i64).unwrap_or(0);
    let end_ms = params
        .get("endMs")
        .and_then(Value::as_i64)
        .unwrap_or(info.duration_ms);
    if end_ms <= start_ms {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /endMs: it must be after startMs.",
            json!({ "pointer": "/endMs" }),
        );
    }
    let effective_end = if info.duration_ms > 0 {
        end_ms.min(info.duration_ms)
    } else {
        end_ms
    };
    let threshold_db = params
        .get("thresholdDb")
        .and_then(Value::as_f64)
        .unwrap_or(-40.0);
    let min_silence_ms = params
        .get("minSilenceMs")
        .and_then(Value::as_i64)
        .unwrap_or(300);
    let min_speech_ms = params
        .get("minSpeechMs")
        .and_then(Value::as_i64)
        .unwrap_or(100);
    let requested_window_ms = params.get("windowMs").and_then(Value::as_i64).unwrap_or(20);
    let kind_filter = params.get("kind").and_then(Value::as_str).unwrap_or("all");
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(500, |n| (n as usize).clamp(1, MAX_SILENCE_SEGMENTS));

    if effective_end <= start_ms {
        return Ok(json!({
            "startMs": start_ms,
            "endMs": end_ms,
            "thresholdDb": round_db(threshold_db),
            "minSilenceMs": min_silence_ms,
            "minSpeechMs": min_speech_ms,
            "windowMs": requested_window_ms,
            "segments": [],
            "total": 0,
            "truncated": false,
        }));
    }

    let span = effective_end - start_ms;
    if span > MAX_SILENCE_SPAN_MS {
        return fail_with(
            errors::INVALID_PARAMS,
            "Parameter /endMs: range exceeds the 2-hour maximum per call.",
            json!({ "pointer": "/endMs" }),
        );
    }

    let window_ms = ((span as u64).div_ceil(MAX_SILENCE_ANALYSIS_BUCKETS as u64) as i64)
        .max(requested_window_ms)
        .max(1);
    let total_buckets = (span as u64).div_ceil(window_ms as u64) as usize;

    let mut runs: Vec<AudioSegmentRun> = Vec::new();
    let mut offset = 0usize;
    while offset < total_buckets {
        let count = (total_buckets - offset).min(MAX_PEAK_BUCKETS);
        let chunk_start = start_ms + (offset as i64) * window_ms;
        let chunk_end = (start_ms + ((offset + count) as i64) * window_ms).min(effective_end);
        let peaks = match media.audio_peaks(chunk_start, chunk_end, count) {
            Ok(peaks) => peaks,
            Err(AudioPeaksError::Loading) => {
                return fail_with(
                    errors::REFUSED,
                    "The audio is still loading; ask for a shorter range or wait.",
                    json!({ "reason": "loading" }),
                );
            }
            Err(AudioPeaksError::Unavailable) => return no_audio(),
        };
        let got = peaks.min.len().min(peaks.max.len());
        for i in 0..got {
            let b_start = start_ms + ((offset + i) as i64) * window_ms;
            let b_end = (b_start + window_ms).min(effective_end);
            let amp = peak_bucket_amp(peaks.min[i], peaks.max[i]);
            let peak_db = amplitude_to_dbfs(amp);
            let is_silence = peak_db < threshold_db;
            let rms_norm = (f64::from(amp) / (32768.0 * std::f64::consts::SQRT_2)).min(1.0);
            let energy = rms_norm * rms_norm;
            if let Some(last) = runs.last_mut()
                && last.is_silence == is_silence
            {
                last.end_ms = b_end;
                last.max_amp = last.max_amp.max(amp);
                last.energy_sum += energy;
                last.bucket_count += 1;
            } else {
                runs.push(AudioSegmentRun {
                    is_silence,
                    start_ms: b_start,
                    end_ms: b_end,
                    max_amp: amp,
                    energy_sum: energy,
                    bucket_count: 1,
                });
            }
        }
        offset += count;
    }

    let run_count = runs.len();
    if run_count >= 3 && min_silence_ms > 0 {
        for (idx, run) in runs.iter_mut().enumerate() {
            if idx > 0
                && idx + 1 < run_count
                && run.is_silence
                && run.duration_ms() < min_silence_ms
            {
                run.is_silence = false;
            }
        }
        runs = coalesce_runs(runs);
    }

    if min_speech_ms > 0 {
        for run in &mut runs {
            if !run.is_silence && run.duration_ms() < min_speech_ms {
                run.is_silence = true;
            }
        }
        runs = coalesce_runs(runs);
    }

    let filtered: Vec<&AudioSegmentRun> = runs
        .iter()
        .filter(|r| match kind_filter {
            "silence" => r.is_silence,
            "speech" => !r.is_silence,
            _ => true,
        })
        .collect();
    let total = filtered.len();
    let truncated = total > limit;
    let segments: Vec<Value> = filtered
        .into_iter()
        .take(limit)
        .map(|r| {
            json!({
                "kind": if r.is_silence { "silence" } else { "speech" },
                "startMs": r.start_ms,
                "endMs": r.end_ms,
                "durationMs": r.duration_ms(),
                "peakDb": r.peak_db(),
                "rmsDb": r.rms_db(),
            })
        })
        .collect();

    Ok(json!({
        "startMs": start_ms,
        "endMs": effective_end,
        "thresholdDb": round_db(threshold_db),
        "minSilenceMs": min_silence_ms,
        "minSpeechMs": min_speech_ms,
        "windowMs": window_ms,
        "segments": segments,
        "total": total,
        "truncated": truncated,
    }))
}

const MOST_FRAMES: u64 = 256;
const MOST_FRAME_BYTES: u64 = 16 * 1024 * 1024;

fn bad_to(message: &str) -> ApiResult {
    fail_with(
        errors::INVALID_PARAMS,
        format!("Parameter /to: {message}"),
        json!({ "pointer": "/to" }),
    )
}

pub(crate) fn op_video_frames(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(media) = host.media.as_deref_mut() else {
        return no_video();
    };
    if !media.video_open() {
        return no_video();
    }
    let from = params["from"].as_u64().unwrap_or(0);
    let to = params["to"].as_u64().unwrap_or(0);
    let stride = params
        .get("stride")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1);
    let max_edge = params.get("maxEdge").and_then(Value::as_u64).unwrap_or(64) as u32;
    let luma = params.get("format").and_then(Value::as_str) != Some("bgra");
    let subtitles = params
        .get("subtitles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if to < from {
        return bad_to("it must not be before from.");
    }
    let count = ((to - from) / stride).saturating_add(1);
    let (width, height) = media.video_size();
    let edge = u64::from(max_edge.min(width.max(height)));
    let per_frame = edge * edge * if luma { 1 } else { 4 };
    if count > MOST_FRAMES || count * per_frame > MOST_FRAME_BYTES {
        return bad_to(
            "at most 256 frames and 16 MiB of pixels come in one call; ask for fewer or a larger stride.",
        );
    }

    let format = if luma { "luma" } else { "bgra" };
    let frame_json =
        |frame: u64, bytes: &[u8]| json!({ "frame": frame, "data": b64_encode(bytes) });
    let request = VideoFrameRequest {
        from,
        to,
        stride,
        max_edge,
        luma,
    };
    if let Some(small) = media.small_frames(request, subtitles) {
        let small = small.map_err(not_decoded)?;
        let frames: Vec<Value> = small
            .pixels
            .iter()
            .enumerate()
            .map(|(i, bytes)| frame_json(from + i as u64 * stride, bytes))
            .collect();
        return Ok(json!({
            "width": small.width,
            "height": small.height,
            "format": format,
            "frames": frames,
        }));
    }

    let mut frames = Vec::with_capacity(count as usize);
    let (mut width, mut height) = (0, 0);
    for i in 0..count {
        let index = from + i * stride;
        let picture = decoded(media, index, subtitles)?;
        let shrunk = shrink_frame(
            &picture.bgra,
            picture.width as i32,
            picture.height as i32,
            picture.width as usize * 4,
            max_edge as i32,
            luma,
        );
        (width, height) = (shrunk.width, shrunk.height);
        frames.push(frame_json(index, &shrunk.bytes));
    }
    Ok(json!({
        "width": width,
        "height": height,
        "format": format,
        "frames": frames,
    }))
}

pub(crate) fn op_video_set_keyframes(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !host.media.as_deref().is_some_and(MediaHost::video_open) {
        return no_video();
    }
    let mut frames: Vec<i64> = params["frames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    frames.sort_unstable();
    frames.dedup();

    let handle = params.get("file").and_then(Value::as_str);
    let mut path = None;
    if let Some(handle) = handle {
        let Some(granted) = api
            .caller_grants(&caller.id)
            .and_then(|g| g.find_file(handle))
        else {
            return fail_with(
                errors::NOT_GRANTED,
                "The file isn't granted to the caller.",
                json!({ "file": handle }),
            );
        };
        if !granted.writable {
            return fail_with(
                errors::READ_ONLY,
                "The file is granted read-only.",
                json!({ "file": handle }),
            );
        }
        check_unreviewed_write(host, caller, &granted.path, &granted.name)?;
        path = Some(granted.path.as_str());
    }
    let Some(keyframes) = host.keyframes.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Keyframes can't be set here.");
    };
    if let Err(problem) = keyframes.set_keyframes(&frames, path) {
        return fail_with(errors::REFUSED, problem, json!({ "reason": "not_set" }));
    }
    let mut result = json!({ "count": frames.len() });
    if let Some(handle) = handle {
        result["file"] = Value::from(handle);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{AudioInfo, MediaStreamInfo};

    struct RichMedia;

    impl MediaHost for RichMedia {
        fn video_open(&self) -> bool {
            true
        }
        fn video_size(&self) -> (u32, u32) {
            (1920, 1080)
        }
        fn video_path(&self) -> Option<String> {
            Some("ep04.mkv".to_owned())
        }
        fn video_fps(&self) -> Option<f64> {
            Some(23.976)
        }
        fn video_frame_count(&self) -> Option<u64> {
            Some(34560)
        }
        fn video_duration_ms(&self) -> Option<i64> {
            Some(1_441_440)
        }
        fn subtitle_renderer(&self) -> Option<String> {
            Some("vsfiltermod".to_owned())
        }
        fn media_streams(&self) -> Vec<MediaStreamInfo> {
            vec![
                MediaStreamInfo {
                    index: 0,
                    kind: "video".to_owned(),
                    codec: Some("hevc".to_owned()),
                    language: None,
                    title: None,
                },
                MediaStreamInfo {
                    index: 1,
                    kind: "audio".to_owned(),
                    codec: Some("flac".to_owned()),
                    language: Some("ja".to_owned()),
                    title: Some("Japanese".to_owned()),
                },
            ]
        }
        fn keyframes(&self) -> Option<Vec<i64>> {
            Some(vec![0, 240])
        }
        fn frame_bgra(&mut self, _frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
            None
        }
        fn audio_open(&self) -> bool {
            true
        }
        fn audio_path(&self) -> Option<String> {
            Some("ep04.mkv".to_owned())
        }
        fn audio_info(&self) -> Option<AudioInfo> {
            Some(AudioInfo {
                ready: true,
                duration_ms: 1_441_440,
                sample_rate: 48_000,
                channels: 2,
            })
        }
    }

    #[test]
    fn media_active_reports_closed_and_rich_open_media_state() {
        let empty = op_media_active(&ApiHost::default()).expect("closed");
        assert_eq!(empty["video"]["open"], false);
        assert_eq!(empty["audio"]["open"], false);

        let mut media = RichMedia;
        let host = ApiHost {
            media: Some(&mut media),
            ..ApiHost::default()
        };
        let active = op_media_active(&host).expect("open");
        assert_eq!(active["video"]["path"], "ep04.mkv");
        assert_eq!(active["video"]["width"], 1920);
        assert_eq!(active["video"]["height"], 1080);
        assert_eq!(active["video"]["fps"], 23.976);
        assert_eq!(active["video"]["duration"], 1_441_440);
        assert_eq!(active["video"]["renderer"], "vsfiltermod");
        assert_eq!(active["video"]["streams"].as_array().unwrap().len(), 2);
        assert_eq!(active["audio"]["sampleRate"], 48_000);
        assert_eq!(active["audio"]["path"], "ep04.mkv");

        struct NegativeDurationMedia;
        impl MediaHost for NegativeDurationMedia {
            fn video_open(&self) -> bool {
                true
            }
            fn video_size(&self) -> (u32, u32) {
                (640, 360)
            }
            fn video_duration_ms(&self) -> Option<i64> {
                Some(-5)
            }
            fn video_path(&self) -> Option<String> {
                Some("ep04.mkv".to_owned())
            }
            fn audio_open(&self) -> bool {
                true
            }
            fn audio_path(&self) -> Option<String> {
                Some("commentary.flac".to_owned())
            }
            fn frame_bgra(&mut self, _frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
                None
            }
        }
        let mut neg = NegativeDurationMedia;
        let neg_host = ApiHost {
            media: Some(&mut neg),
            ..ApiHost::default()
        };
        let neg_out = op_media_active(&neg_host).expect("negative duration omitted");
        assert!(neg_out["video"].get("duration").is_none());
        assert_eq!(
            neg_out["video"]["streams"],
            json!([{ "index": 0, "kind": "video" }])
        );
        assert_eq!(neg_out["audio"]["path"], "commentary.flac");
    }
}
