use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hikari_ass::{SaveOptions, encode_ass};
use hikari_base64::encode as b64_encode;
use hikari_document::SubtitleDocument;
use hikari_matroska::ffmpeg::{
    AudioClipFormat, AudioExtractParams, DEFAULT_BURN_CLIP_MAX_MS, FastBurnParams, FfmpegError,
    FfmpegTools, HARD_BURN_CLIP_MAX_MS, MAX_AUDIO_EXTRACT_MS, PipedBurnParams, StagedFont,
    VideoClipFormat, burn_clip_fast_ffmpeg, burn_clip_piped_bgra, extract_audio_clip,
    format_ms_timestamp, probe_media, reject_leading_dash, validate_range,
};
use hikari_matroska::mux::recipes::build_mkvmerge_options;
use hikari_matroska::mux::runner::{GuiMessage, run_mkvmerge};
use hikari_matroska::mux::split::split_parts;
use hikari_matroska::mux::{
    ChapterSourceChoice, MayReplace, MkvToolNixTools, MuxAttachmentPlan, MuxError, MuxPlan,
    MuxSource, MuxTrackPlan, SourceAttachmentPlan, TrackFlags, TrackType, font_mime_type,
    is_same_file, read_chapters, read_source, refuse_subtitles_as_output,
};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use crate::clip_store::{ClipCommit, ClipMetadata, ClipStore, ClipStoreError, is_valid_clip_id};
use crate::file_ops::{resolve_confined_output, resolve_granted_media_input};
use crate::host::{
    ApiHost, BurnClipRequest, BurnModeChoice, BurnRendererChoice, CollectedMuxFont,
    ExtractAudioRequest, MediaInspectRequest, MuxJobSpec,
};
use crate::media_ops::{no_line, with_only_line};
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, err, err_with, errors, fail, fail_with};

const MAX_INLINE_AUDIO_BYTES: usize = 8 * 1024 * 1024;
const MAX_CLIP_READ_BYTES: usize = 12 * 1024 * 1024;

fn map_ffmpeg_error(error: FfmpegError) -> Box<ApiError> {
    match error {
        FfmpegError::InvalidInput(msg) => err(errors::INVALID_PARAMS, msg),
        FfmpegError::ToolMissing | FfmpegError::ToolNotStarted { .. } => err_with(
            errors::UNAVAILABLE,
            error.to_string(),
            json!({ "reason": "ffmpeg_missing" }),
        ),
        FfmpegError::Cancelled => err_with(
            errors::UNAVAILABLE,
            "Cancelled.",
            json!({ "reason": "cancelled" }),
        ),
        FfmpegError::ToolTimedOut { .. } => err_with(
            errors::UNAVAILABLE,
            error.to_string(),
            json!({ "reason": "timed_out" }),
        ),
        FfmpegError::ToolFailed { .. } | FfmpegError::Io { .. } => err_with(
            errors::UNAVAILABLE,
            error.to_string(),
            json!({ "reason": "ffmpeg_failed" }),
        ),
    }
}

fn map_mux_error(error: MuxError) -> Box<ApiError> {
    match error {
        MuxError::ToolMissing => err_with(
            errors::UNAVAILABLE,
            "MKVToolNix (mkvmerge) was not found.",
            json!({ "reason": "mkvmerge_missing" }),
        ),
        MuxError::ToolTooOld { found, needed } => err_with(
            errors::UNAVAILABLE,
            format!("MKVToolNix {found} is older than required {needed}."),
            json!({ "reason": "mkvmerge_missing" }),
        ),
        MuxError::Cancelled => err_with(
            errors::UNAVAILABLE,
            "Cancelled.",
            json!({ "reason": "cancelled" }),
        ),
        MuxError::OutputReplacesInput => err_with(
            errors::REFUSED,
            "Output path cannot overwrite an input file.",
            json!({ "reason": "unsafe_output" }),
        ),
        MuxError::OutputIsSubtitles { file } => err_with(
            errors::REFUSED,
            format!("Output cannot overwrite subtitle file {}.", file.display()),
            json!({ "reason": "unsafe_output" }),
        ),
        MuxError::PartIsLink { file } | MuxError::LeadsOutside { file } => err_with(
            errors::REFUSED,
            format!("Output path {} is an unsafe symbolic link.", file.display()),
            json!({ "reason": "unsafe_output" }),
        ),
        MuxError::OutputExists { .. } => err_with(
            errors::REFUSED,
            "Output file already exists; pass overwrite: true to replace it.",
            json!({ "reason": "exists" }),
        ),
        MuxError::BadRecipe { reason } => err(errors::INVALID_PARAMS, reason),
        MuxError::BadSplit { split } => err(
            errors::INVALID_PARAMS,
            format!("Invalid split expression \"{split}\"."),
        ),
        MuxError::UnknownNamePart { part } => err(
            errors::INVALID_PARAMS,
            format!("Unknown output pattern token \"{{{part}}}\"."),
        ),
        MuxError::HssForbidden { file } => err(
            errors::INVALID_PARAMS,
            format!("Cannot mux raw .hss file {} directly.", file.display()),
        ),
        MuxError::ToolFailed { tool, said } => err_with(
            errors::UNAVAILABLE,
            format!("{tool} failed: {said}"),
            json!({ "reason": "mux_failed" }),
        ),
        other => err_with(
            errors::UNAVAILABLE,
            format!("Mux failed: {other:?}"),
            json!({ "reason": "mux_failed" }),
        ),
    }
}

fn map_clip_error(error: ClipStoreError) -> Box<ApiError> {
    match error {
        ClipStoreError::InvalidClipId(id) => err_with(
            errors::INVALID_PARAMS,
            format!("Invalid clip id \"{id}\"."),
            json!({ "clipId": id }),
        ),
        ClipStoreError::InvalidExtension(ext) => err(
            errors::INVALID_PARAMS,
            format!("Unsupported clip extension \"{ext}\"."),
        ),
        ClipStoreError::EscapedRoot(_) => err_with(
            errors::REFUSED,
            "Clip path escapes scratch store.",
            json!({ "reason": "escaped_root" }),
        ),
        ClipStoreError::NotFound(id) => err_with(
            errors::NOT_FOUND,
            format!("Clip \"{id}\" not found."),
            json!({ "clipId": id }),
        ),
        ClipStoreError::TooLarge { bytes, limit } => err_with(
            errors::REFUSED,
            format!("Clip size {bytes} bytes exceeds limit {limit} bytes."),
            json!({ "reason": "too_large", "bytes": bytes, "limit": limit }),
        ),
        ClipStoreError::Io(msg) => err(errors::UNAVAILABLE, msg),
    }
}

fn validate_optional_text(
    label: &str,
    value: Option<&str>,
) -> Result<Option<String>, Box<ApiError>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    reject_leading_dash(label, trimmed).map_err(map_ffmpeg_error)?;
    Ok(Some(trimmed.to_owned()))
}

fn validate_language(value: Option<&str>) -> Result<Option<String>, Box<ApiError>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 32
        || trimmed.starts_with('-')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(err_with(
            errors::INVALID_PARAMS,
            format!("Invalid language tag \"{trimmed}\"."),
            json!({ "pointer": "/subtitleLanguage" }),
        ));
    }
    Ok(Some(trimmed.to_owned()))
}

fn validate_output_extension(path: &Path, allowed: &[&str]) -> Result<(), Box<ApiError>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if !allowed.contains(&ext.as_str()) {
        return Err(err_with(
            errors::INVALID_PARAMS,
            format!(
                "Output filename must end with one of: {}.",
                allowed
                    .iter()
                    .map(|e| format!(".{e}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            json!({ "pointer": "/path" }),
        ));
    }
    Ok(())
}

fn resolve_media_source(
    api: &mut Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
    file_key: &str,
    folder_key: &str,
    path_key: &str,
) -> Result<(PathBuf, String, bool), Box<ApiError>> {
    if let Some((path, display)) =
        resolve_granted_media_input(api, host, caller, file_key, folder_key, path_key, params)?
    {
        if !path.is_file() {
            return Err(err_with(
                errors::NOT_FOUND,
                format!("\"{display}\" was not found."),
                json!({ "path": display }),
            ));
        }
        return Ok((path, display, false));
    }
    let active = host
        .media_mux
        .as_deref()
        .and_then(|mm| mm.active_video_path())
        .ok_or_else(|| {
            err(
                errors::UNAVAILABLE,
                "No video is open; open a video or pass a granted file/folder+path.",
            )
        })?;
    let name = active
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("active-video")
        .to_owned();
    Ok((active, name, true))
}

fn format_split_range(start_ms: i64, end_ms: i64) -> Result<(String, i64), Box<ApiError>> {
    let duration_ms = validate_range(start_ms, end_ms, i64::MAX / 2).map_err(map_ffmpeg_error)?;
    let start_ts = format_ms_timestamp(start_ms).map_err(map_ffmpeg_error)?;
    let end_ts = format_ms_timestamp(end_ms).map_err(map_ffmpeg_error)?;
    let split = format!("parts:{start_ts}-{end_ts}");
    if split_parts(&split).is_none() {
        return Err(err(
            errors::INVALID_PARAMS,
            format!("Malformed split range: {split}"),
        ));
    }
    Ok((split, duration_ms))
}

fn parse_burn_renderer(raw: Option<&str>) -> Result<BurnRendererChoice, Box<ApiError>> {
    match raw.unwrap_or("active") {
        "active" => Ok(BurnRendererChoice::Active),
        "libass" => Ok(BurnRendererChoice::Libass),
        "vsfiltermod" => Ok(BurnRendererChoice::VsFilterMod),
        "ffmpeg-libass" => Ok(BurnRendererChoice::FfmpegLibass),
        other => Err(err_with(
            errors::INVALID_PARAMS,
            format!(
                "Unknown renderer \"{other}\"; expected active, libass, vsfiltermod, or ffmpeg-libass."
            ),
            json!({ "pointer": "/renderer" }),
        )),
    }
}

fn parse_burn_mode(raw: Option<&str>) -> Result<BurnModeChoice, Box<ApiError>> {
    match raw.unwrap_or("exact") {
        "exact" => Ok(BurnModeChoice::Exact),
        "fast" => Ok(BurnModeChoice::Fast),
        other => Err(err_with(
            errors::INVALID_PARAMS,
            format!("Unknown mode \"{other}\"; expected exact or fast."),
            json!({ "pointer": "/mode" }),
        )),
    }
}

/// Resolves the active/requested renderer and mode, rejecting incompatible `vsfiltermod` + `fast`.
pub fn resolve_burn_backend(
    requested_renderer: BurnRendererChoice,
    requested_mode: BurnModeChoice,
    active_renderer_name: Option<&str>,
) -> Result<(String, BurnModeChoice), Box<ApiError>> {
    let active = active_renderer_name.unwrap_or("libass");
    let active_is_vsf = active.to_ascii_lowercase().contains("vsfilter");
    match (requested_renderer, requested_mode) {
        (BurnRendererChoice::FfmpegLibass, _) => {
            Ok(("ffmpeg-libass".to_owned(), BurnModeChoice::Fast))
        }
        (BurnRendererChoice::VsFilterMod, BurnModeChoice::Fast) => Err(err_with(
            errors::INVALID_PARAMS,
            "VSFilterMod rendering requires mode=\"exact\" (ffmpeg's ass filter only supports libass).",
            json!({ "pointer": "/mode" }),
        )),
        (BurnRendererChoice::VsFilterMod, BurnModeChoice::Exact) => {
            Ok(("vsfiltermod".to_owned(), BurnModeChoice::Exact))
        }
        (BurnRendererChoice::Libass, BurnModeChoice::Fast) => {
            Ok(("ffmpeg-libass".to_owned(), BurnModeChoice::Fast))
        }
        (BurnRendererChoice::Libass, BurnModeChoice::Exact) => {
            Ok(("libass".to_owned(), BurnModeChoice::Exact))
        }
        (BurnRendererChoice::Active, BurnModeChoice::Fast) => {
            if active_is_vsf {
                Err(err_with(
                    errors::INVALID_PARAMS,
                    "Active renderer is VSFilterMod, which requires mode=\"exact\" (or set renderer=\"ffmpeg-libass\" explicitly).",
                    json!({ "pointer": "/mode" }),
                ))
            } else {
                Ok(("ffmpeg-libass".to_owned(), BurnModeChoice::Fast))
            }
        }
        (BurnRendererChoice::Active, BurnModeChoice::Exact) => Ok((
            if active_is_vsf {
                "vsfiltermod".to_owned()
            } else {
                "libass".to_owned()
            },
            BurnModeChoice::Exact,
        )),
    }
}

fn clip_metadata_json(meta: &ClipMetadata) -> Value {
    let mut obj = json!({
        "clipId": meta.clip_id,
        "uri": meta.uri,
        "mimeType": meta.mime_type,
        "durationMs": meta.duration_ms,
        "bytes": meta.bytes,
    });
    if let Some(renderer) = &meta.renderer {
        obj["renderer"] = json!(renderer);
    }
    if let Some(w) = meta.width {
        obj["width"] = json!(w);
    }
    if let Some(h) = meta.height {
        obj["height"] = json!(h);
    }
    obj
}

pub(crate) fn op_media_inspect(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.media_mux.is_none() {
        return fail(
            errors::UNAVAILABLE,
            "Media inspection is not available on this host.",
        );
    }
    let (source, display_name, is_active_video) =
        resolve_media_source(api, host, caller, params, "file", "folder", "path")?;
    let include_keyframes = params
        .get("includeKeyframes")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_chapters = params
        .get("includeChapters")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let request = MediaInspectRequest {
        source,
        display_name,
        include_keyframes,
        include_chapters,
        is_active_video,
    };
    let keyframes = if include_keyframes && is_active_video {
        host.media.as_deref().and_then(|m| m.keyframes())
    } else {
        None
    };
    let Some(mm) = host.media_mux.as_deref_mut() else {
        return fail(
            errors::UNAVAILABLE,
            "Media inspection is not available on this host.",
        );
    };
    match mm.inspect_media(request) {
        Some(Ok(mut val)) => {
            if let Some(kfs) = keyframes
                && val.get("keyframes").is_none()
            {
                val["keyframes"] = json!(kfs);
            }
            Ok(val)
        }
        Some(Err(e)) => Err(e),
        None => fail(errors::BUSY, "Waiting for media inspection."),
    }
}

pub(crate) fn op_media_extract_audio(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.media_mux.is_none() {
        return fail(
            errors::UNAVAILABLE,
            "Audio extraction is not available on this host.",
        );
    }
    let start_ms = params["startMs"].as_i64().ok_or_else(|| {
        err_with(
            errors::INVALID_PARAMS,
            "startMs is required.",
            json!({ "pointer": "/startMs" }),
        )
    })?;
    let end_ms = params["endMs"].as_i64().ok_or_else(|| {
        err_with(
            errors::INVALID_PARAMS,
            "endMs is required.",
            json!({ "pointer": "/endMs" }),
        )
    })?;
    validate_range(start_ms, end_ms, MAX_AUDIO_EXTRACT_MS).map_err(map_ffmpeg_error)?;

    let format = AudioClipFormat::parse(
        params
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("wav"),
    )
    .map_err(map_ffmpeg_error)?;
    let audio_track = params
        .get("track")
        .and_then(Value::as_u64)
        .map(|v| u32::try_from(v).map_err(|_| err(errors::INVALID_PARAMS, "track out of range.")))
        .transpose()?;
    let sample_rate = params
        .get("sampleRate")
        .and_then(Value::as_u64)
        .map(|v| {
            u32::try_from(v).map_err(|_| err(errors::INVALID_PARAMS, "sampleRate out of range."))
        })
        .transpose()?;
    if let Some(sr) = sample_rate
        && !(8_000..=192_000).contains(&sr)
    {
        return fail_with(
            errors::INVALID_PARAMS,
            "sampleRate must be between 8000 and 192000.",
            json!({ "pointer": "/sampleRate" }),
        );
    }
    let channels = params
        .get("channels")
        .and_then(Value::as_u64)
        .map(|v| u8::try_from(v).map_err(|_| err(errors::INVALID_PARAMS, "channels out of range.")))
        .transpose()?;
    if let Some(ch) = channels
        && !(1..=2).contains(&ch)
    {
        return fail_with(
            errors::INVALID_PARAMS,
            "channels must be 1 or 2.",
            json!({ "pointer": "/channels" }),
        );
    }
    let inline_audio = params
        .get("inlineAudio")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (source, _, _) = resolve_media_source(api, host, caller, params, "file", "folder", "path")?;
    let request = ExtractAudioRequest {
        source,
        start_ms,
        end_ms,
        format,
        audio_track,
        sample_rate,
        channels,
        inline_audio,
    };
    let Some(mm) = host.media_mux.as_deref_mut() else {
        return fail(
            errors::UNAVAILABLE,
            "Audio extraction is not available on this host.",
        );
    };
    match mm.extract_audio(request) {
        Some(res) => res,
        None => fail(errors::BUSY, "Waiting for audio extraction."),
    }
}

fn prepare_mux_spec(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
    require_output: bool,
    require_cut_range: bool,
    overwrite: bool,
) -> Result<MuxJobSpec, Box<ApiError>> {
    let (video_path, video_name, _) = resolve_media_source(
        api,
        host,
        caller,
        params,
        "videoFile",
        "videoFolder",
        "videoPath",
    )?;

    let (output_path, display_output) = match (
        params.get("folder").and_then(Value::as_str),
        params.get("path").and_then(Value::as_str),
    ) {
        (Some(folder), Some(rel)) => {
            let (real, disp) =
                resolve_confined_output(api, host, caller, folder, rel, require_output)?;
            validate_output_extension(&real, &["mkv", "webm"])?;
            refuse_subtitles_as_output(&real).map_err(map_mux_error)?;
            if is_same_file(&video_path, &real) {
                return Err(err_with(
                    errors::REFUSED,
                    "Output path cannot overwrite the input video.",
                    json!({ "reason": "unsafe_output" }),
                ));
            }
            (real, disp)
        }
        (None, None) if !require_output => {
            let stem = Path::new(&video_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("output");
            let name = format!("{stem}.muxed.mkv");
            (PathBuf::from(&name), name)
        }
        _ => {
            return Err(err_with(
                errors::INVALID_PARAMS,
                "Provide both folder and path for the mux output.",
                json!({ "pointer": "/path" }),
            ));
        }
    };

    let (split, duration_ms) = match (
        params.get("startMs").and_then(Value::as_i64),
        params.get("endMs").and_then(Value::as_i64),
        params.get("split").and_then(Value::as_str),
    ) {
        (Some(start), Some(end), None) => {
            let (s, d) = format_split_range(start, end)?;
            (Some(s), Some(d))
        }
        (Some(_), None, _) | (None, Some(_), _) => {
            return Err(err(
                errors::INVALID_PARAMS,
                "Provide both startMs and endMs together.",
            ));
        }
        (None, None, Some(raw_split)) if !require_cut_range => {
            reject_leading_dash("split", raw_split).map_err(map_ffmpeg_error)?;
            if split_parts(raw_split).is_none() {
                return Err(err_with(
                    errors::INVALID_PARAMS,
                    format!("Unsupported split expression \"{raw_split}\"."),
                    json!({ "pointer": "/split" }),
                ));
            }
            (Some(raw_split.to_owned()), None)
        }
        (None, None, None) if !require_cut_range => (None, None),
        _ => {
            return Err(err(
                errors::INVALID_PARAMS,
                "mux.cut requires startMs and endMs.",
            ));
        }
    };

    let subtitle_language =
        validate_language(params.get("subtitleLanguage").and_then(Value::as_str))?;
    let subtitle_name = validate_optional_text(
        "subtitleName",
        params.get("subtitleName").and_then(Value::as_str),
    )?;
    let title = validate_optional_text("title", params.get("title").and_then(Value::as_str))?;
    let include_fonts = params
        .get("includeFonts")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let subset_fonts = params
        .get("subsetFonts")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if subset_fonts {
        return Err(err_with(
            errors::INVALID_PARAMS,
            "subsetFonts=true is not supported yet; pass subsetFonts=false to attach full collected fonts.",
            json!({ "pointer": "/subsetFonts" }),
        ));
    }
    let keep_source_subtitles = params
        .get("keepSourceSubtitles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let chapters = match params.get("chapters").and_then(Value::as_str) {
        None | Some("video") => ChapterSourceChoice::Video,
        Some("none") => ChapterSourceChoice::None,
        Some("hss") => {
            return Err(err_with(
                errors::INVALID_PARAMS,
                "chapters=\"hss\" is not supported yet; use \"video\" or \"none\".",
                json!({ "pointer": "/chapters" }),
            ));
        }
        Some(other) => {
            return Err(err_with(
                errors::INVALID_PARAMS,
                format!("Unknown chapters mode \"{other}\"; expected video or none."),
                json!({ "pointer": "/chapters" }),
            ));
        }
    };
    let track_ids: Option<Vec<u64>> = params
        .get("trackIds")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_u64).collect());

    let doc_choice = if params.get("document").is_some()
        || host
            .documents
            .as_deref()
            .and_then(|d| d.editing_target())
            .is_some()
    {
        match host.documents.as_deref() {
            Some(docs) => {
                let id = resolve_document(docs, caller, params)?;
                let session = docs
                    .session(id)
                    .ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?;
                let doc = effective_subtitle_document(docs, id, session.document());
                Some((id, doc))
            }
            None => None,
        }
    } else {
        None
    };

    let mut subtitle_ass = None;
    let mut fonts = Vec::new();
    let mut missing_fonts = Vec::new();
    let mut warnings = Vec::new();

    if let Some((doc_id, subtitle_doc)) = doc_choice {
        subtitle_ass = Some(encode_ass(subtitle_doc.parts(), SaveOptions::default()));
        if include_fonts && let Some(mm) = host.media_mux.as_deref_mut() {
            let collected = mm.collect_fonts(doc_id, &subtitle_doc, Some(&video_path));
            missing_fonts = collected.missing;
            warnings.extend(collected.warnings);
            fonts = collected.fonts;
        }
    }

    Ok(MuxJobSpec {
        video_path,
        output_path,
        display_output,
        subtitle_ass,
        subtitle_language,
        subtitle_name,
        title,
        fonts,
        missing_fonts,
        warnings,
        chapters,
        split,
        duration_ms,
        keep_source_subtitles,
        track_ids,
        overwrite,
    })
}

fn build_mux_plan_from_spec(
    spec: &MuxJobSpec,
    tools: &MkvToolNixTools,
    cancel: Option<&AtomicBool>,
) -> Result<(MuxPlan, MuxSource, Option<PathBuf>), Box<ApiError>> {
    let source = read_source(tools, &spec.video_path, cancel).map_err(map_mux_error)?;
    if !source.has_video() {
        return Err(err_with(
            errors::REFUSED,
            "Source file has no video track.",
            json!({ "reason": "no_video" }),
        ));
    }

    let explicit_track_ids: Option<BTreeSet<u64>> = spec
        .track_ids
        .as_ref()
        .map(|ids| ids.iter().copied().collect());
    let mut tracks = Vec::new();
    for track in &source.tracks {
        let keep = if let Some(ref allowed) = explicit_track_ids {
            allowed.contains(&track.id)
        } else if track.track_type == TrackType::Subtitles {
            spec.keep_source_subtitles && !track.from_earlier_hikarisub_mux
        } else {
            true
        };
        let mut planned = MuxTrackPlan {
            keep,
            from_source: true,
            name: track.name.clone(),
            language: Some(track.effective_language().to_owned()),
            flags: track.flags,
            source_bytes: track.bytes,
            ..MuxTrackPlan::new(
                &spec.video_path,
                track.id,
                track.track_type,
                track.codec.clone(),
            )
        };
        if track.track_type == TrackType::Subtitles {
            planned.flags.default = Some(false);
        }
        tracks.push(planned);
    }

    let mut subtitle_placeholder = None;
    if spec.subtitle_ass.is_some() {
        let placeholder = PathBuf::from("hikari-staged-subtitles.ass");
        tracks.push(MuxTrackPlan {
            name: spec.subtitle_name.clone(),
            language: Some(
                spec.subtitle_language
                    .clone()
                    .unwrap_or_else(|| "und".to_owned()),
            ),
            flags: TrackFlags {
                default: Some(true),
                enabled: Some(true),
                ..TrackFlags::default()
            },
            ..MuxTrackPlan::new(&placeholder, 0, TrackType::Subtitles, "SubStationAlpha")
        });
        subtitle_placeholder = Some(placeholder);
    }

    let attachments: Vec<MuxAttachmentPlan> = spec
        .fonts
        .iter()
        .map(|font| MuxAttachmentPlan {
            path: font
                .path
                .clone()
                .unwrap_or_else(|| PathBuf::from(&font.name)),
            name: font.name.clone(),
            mime_type: font_mime_type(&font.name, false).to_owned(),
            description: None,
            keep: true,
            is_font: true,
        })
        .collect();

    let source_attachments = source
        .attachments
        .iter()
        .map(|a| SourceAttachmentPlan {
            source_file: spec.video_path.clone(),
            id: a.id,
            name: a.file_name.clone(),
            size: a.size,
            keep: true,
        })
        .collect();

    let webm_mode = spec
        .output_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"));

    let plan = MuxPlan {
        output_path: spec.output_path.clone(),
        title: spec.title.clone().or_else(|| source.title.clone()),
        tracks,
        source_attachments,
        attachments,
        chapters_choice: spec.chapters,
        subset_fonts: false,
        webm_mode,
        split: spec.split.clone(),
        ..MuxPlan::default()
    };
    Ok((plan, source, subtitle_placeholder))
}

fn effective_subtitle_document(
    docs: &dyn crate::host::DocumentHost,
    id: hikari_document::DocumentId,
    document: &SubtitleDocument,
) -> SubtitleDocument {
    if let Some(generated) = docs.generated(id) {
        hikari_hss_session::with_generated_lines(document, &generated, &BTreeSet::new())
    } else {
        document.clone()
    }
}

pub(crate) fn op_mux_plan(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.media_mux.is_none() {
        return fail(errors::UNAVAILABLE, "Muxing is not available on this host.");
    }
    let spec = prepare_mux_spec(api, host, caller, params, false, false, true)?;
    let Some(mm) = host.media_mux.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Muxing is not available on this host.");
    };
    match mm.plan_mux(spec) {
        Some(res) => res,
        None => fail(errors::BUSY, "Waiting for mux plan."),
    }
}

pub(crate) fn op_mux_cut(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    run_mux_operation(api, host, caller, params, true)
}

pub(crate) fn op_mux_run(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    run_mux_operation(api, host, caller, params, false)
}

fn run_mux_operation(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
    require_cut_range: bool,
) -> ApiResult {
    if host.media_mux.is_none() {
        return fail(errors::UNAVAILABLE, "Muxing is not available on this host.");
    }
    let overwrite = params
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let spec = prepare_mux_spec(
        api,
        host,
        caller,
        params,
        true,
        require_cut_range,
        overwrite,
    )?;
    let Some(mm) = host.media_mux.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Muxing is not available on this host.");
    };
    match mm.run_mux(spec) {
        Some(res) => res,
        None => fail(errors::BUSY, "Waiting for muxing."),
    }
}

pub(crate) fn op_media_burn_clip(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.media_mux.is_none() {
        return fail(
            errors::UNAVAILABLE,
            "Subtitle clip burning is not available on this host.",
        );
    }
    let start_ms = params["startMs"].as_i64().ok_or_else(|| {
        err_with(
            errors::INVALID_PARAMS,
            "startMs is required.",
            json!({ "pointer": "/startMs" }),
        )
    })?;
    let end_ms = params["endMs"].as_i64().ok_or_else(|| {
        err_with(
            errors::INVALID_PARAMS,
            "endMs is required.",
            json!({ "pointer": "/endMs" }),
        )
    })?;
    let max_duration_ms = params
        .get("maxDurationMs")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_BURN_CLIP_MAX_MS);
    if !(1000..=HARD_BURN_CLIP_MAX_MS).contains(&max_duration_ms) {
        return fail_with(
            errors::INVALID_PARAMS,
            format!("maxDurationMs must be between 1000 and {HARD_BURN_CLIP_MAX_MS}."),
            json!({ "pointer": "/maxDurationMs" }),
        );
    }
    validate_range(start_ms, end_ms, max_duration_ms).map_err(map_ffmpeg_error)?;

    let renderer = parse_burn_renderer(params.get("renderer").and_then(Value::as_str))?;
    let mode = parse_burn_mode(params.get("mode").and_then(Value::as_str))?;
    let active_renderer = host
        .media_mux
        .as_deref()
        .and_then(|mm| mm.active_renderer_name());
    resolve_burn_backend(renderer, mode, active_renderer.as_deref())?;

    let format = VideoClipFormat::parse(
        params
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("mp4"),
    )
    .map_err(map_ffmpeg_error)?;
    let max_height = params
        .get("maxHeight")
        .and_then(Value::as_u64)
        .map(|v| {
            u32::try_from(v).map_err(|_| err(errors::INVALID_PARAMS, "maxHeight out of range."))
        })
        .transpose()?
        .or(Some(720));
    if let Some(h) = max_height
        && !(64..=4320).contains(&h)
    {
        return fail_with(
            errors::INVALID_PARAMS,
            "maxHeight must be between 64 and 4320.",
            json!({ "pointer": "/maxHeight" }),
        );
    }
    let include_audio = params
        .get("includeAudio")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let (video_path, _, _) =
        resolve_media_source(api, host, caller, params, "file", "folder", "path")?;

    let (doc_id, subtitle_doc) = {
        let docs = host
            .documents
            .as_deref()
            .ok_or_else(|| err(errors::UNAVAILABLE, "No documents are available."))?;
        let id = resolve_document(docs, caller, params)?;
        let session = docs
            .session(id)
            .ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?;
        let mut doc = effective_subtitle_document(docs, id, session.document());
        if let Some(raw_line) = params.get("line").and_then(Value::as_u64) {
            let line_id = LineId(raw_line);
            if doc.lines().all(|l| l.id != line_id) {
                return Err(no_line(line_id));
            }
            doc = with_only_line(&doc, line_id);
        }
        (id, doc)
    };
    let ass_bytes = encode_ass(subtitle_doc.parts(), SaveOptions::default());

    let Some(mm) = host.media_mux.as_deref_mut() else {
        return fail(
            errors::UNAVAILABLE,
            "Subtitle clip burning is not available on this host.",
        );
    };
    let fonts = mm
        .collect_fonts(doc_id, &subtitle_doc, Some(&video_path))
        .fonts;

    let request = BurnClipRequest {
        video_path,
        document: Some(doc_id),
        ass_bytes,
        fonts,
        start_ms,
        end_ms,
        max_duration_ms,
        renderer,
        mode,
        format,
        max_height,
        include_audio,
    };
    match mm.burn_clip(request) {
        Some(res) => res,
        None => fail(errors::BUSY, "Waiting for subtitle clip burn."),
    }
}

pub(crate) fn op_clips_list(host: &ApiHost<'_>) -> ApiResult {
    let dir = host
        .media_mux
        .as_deref()
        .and_then(|mm| mm.clips_dir())
        .ok_or_else(|| err(errors::UNAVAILABLE, "Clip store is not available."))?;
    let store = ClipStore::new(dir);
    let clips: Vec<Value> = store
        .list()
        .map_err(map_clip_error)?
        .iter()
        .map(clip_metadata_json)
        .collect();
    Ok(json!({ "clips": clips }))
}

pub(crate) fn op_clips_read(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let clip_id = params
        .get("clipId")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            err_with(
                errors::INVALID_PARAMS,
                "clipId is required.",
                json!({ "pointer": "/clipId" }),
            )
        })?;
    if !is_valid_clip_id(clip_id) {
        return fail_with(
            errors::INVALID_PARAMS,
            format!("Invalid clip id \"{clip_id}\"."),
            json!({ "clipId": clip_id }),
        );
    }
    let dir = host
        .media_mux
        .as_deref()
        .and_then(|mm| mm.clips_dir())
        .ok_or_else(|| err(errors::UNAVAILABLE, "Clip store is not available."))?;
    let store = ClipStore::new(dir);
    let (meta, bytes) = store
        .read_bytes(clip_id, MAX_CLIP_READ_BYTES)
        .map_err(map_clip_error)?;
    let mut out = clip_metadata_json(&meta);
    out["data"] = json!(b64_encode(&bytes));
    Ok(out)
}

/// Executes `media.inspect` using `mkvmerge -J` and/or `ffprobe` off the UI thread.
pub fn execute_media_inspect(
    request: &MediaInspectRequest,
    mkv: Option<&MkvToolNixTools>,
    ffmpeg: Option<&FfmpegTools>,
    keyframes: Option<Vec<i64>>,
    cancel: Option<&AtomicBool>,
) -> ApiResult {
    let mkv_source = mkv.and_then(|tools| read_source(tools, &request.source, cancel).ok());
    let probe = ffmpeg.and_then(|tools| probe_media(tools, &request.source, cancel).ok());
    if mkv_source.is_none() && probe.is_none() {
        return fail_with(
            errors::UNAVAILABLE,
            format!(
                "Could not inspect \"{}\": neither mkvmerge nor ffprobe succeeded.",
                request.display_name
            ),
            json!({ "reason": "inspect_failed" }),
        );
    }

    let container = mkv_source
        .as_ref()
        .map(|s| s.container_type.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| probe.as_ref().map(|p| p.format_name.clone()))
        .unwrap_or_default();
    let title = mkv_source
        .as_ref()
        .and_then(|s| s.title.clone())
        .or_else(|| probe.as_ref().and_then(|p| p.title.clone()));
    let duration_ms = probe.as_ref().and_then(|p| p.duration_ms).or_else(|| {
        mkv_source
            .as_ref()
            .and_then(|s| s.duration_ns)
            .map(|ns| (ns / 1_000_000) as i64)
    });

    let probe_video = probe
        .as_ref()
        .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"));
    let width = probe_video.and_then(|v| v.width).or_else(|| {
        mkv_source
            .as_ref()
            .and_then(|s| s.video_size())
            .map(|(w, _)| w)
    });
    let height = probe_video.and_then(|v| v.height).or_else(|| {
        mkv_source
            .as_ref()
            .and_then(|s| s.video_size())
            .map(|(_, h)| h)
    });
    let fps = probe_video.and_then(|v| v.fps);

    let mut tracks = Vec::new();
    let mut embedded_subtitles = Vec::new();

    if let Some(ref src) = mkv_source {
        for t in &src.tracks {
            let matching_probe = probe
                .as_ref()
                .and_then(|p| p.streams.iter().find(|ps| ps.index == t.id));
            let mut obj = json!({
                "id": t.id,
                "type": t.track_type,
                "codec": t.codec,
                "language": t.effective_language(),
            });
            if let Some(name) = &t.name {
                obj["name"] = json!(name);
            }
            if let Some(d) = t.flags.default {
                obj["default"] = json!(d);
            }
            if let Some(f) = t.flags.forced {
                obj["forced"] = json!(f);
            }
            if let Some(w) = t
                .pixel_width
                .or_else(|| matching_probe.and_then(|p| p.width))
            {
                obj["width"] = json!(w);
            }
            if let Some(h) = t
                .pixel_height
                .or_else(|| matching_probe.and_then(|p| p.height))
            {
                obj["height"] = json!(h);
            }
            if let Some(f) = matching_probe.and_then(|p| p.fps) {
                obj["fps"] = json!(f);
            }
            if let Some(sr) = matching_probe.and_then(|p| p.sample_rate) {
                obj["sampleRate"] = json!(sr);
            }
            if let Some(ch) = matching_probe.and_then(|p| p.channels) {
                obj["channels"] = json!(ch);
            }
            if let Some(bytes) = t.bytes {
                obj["bytes"] = json!(bytes);
            }
            if t.track_type == TrackType::Subtitles {
                embedded_subtitles.push(obj.clone());
            }
            tracks.push(obj);
        }
    } else if let Some(ref p) = probe {
        for s in &p.streams {
            let mut obj = json!({
                "id": s.index,
                "type": s.codec_type,
                "codec": s.codec_name,
                "default": s.default,
                "forced": s.forced,
            });
            if let Some(lang) = &s.language {
                obj["language"] = json!(lang);
            }
            if let Some(name) = &s.title {
                obj["name"] = json!(name);
            }
            if let Some(w) = s.width {
                obj["width"] = json!(w);
            }
            if let Some(h) = s.height {
                obj["height"] = json!(h);
            }
            if let Some(f) = s.fps {
                obj["fps"] = json!(f);
            }
            if let Some(sr) = s.sample_rate {
                obj["sampleRate"] = json!(sr);
            }
            if let Some(ch) = s.channels {
                obj["channels"] = json!(ch);
            }
            if s.codec_type == "subtitle" {
                embedded_subtitles.push(obj.clone());
            }
            tracks.push(obj);
        }
    }

    let attachments: Vec<Value> = mkv_source
        .as_ref()
        .map(|s| {
            s.attachments
                .iter()
                .map(|a| {
                    let mut obj = json!({
                        "id": a.id,
                        "fileName": a.file_name,
                        "contentType": a.content_type,
                        "size": a.size,
                    });
                    if let Some(desc) = &a.description {
                        obj["description"] = json!(desc);
                    }
                    obj
                })
                .collect()
        })
        .unwrap_or_default();

    let mut chapters = Vec::new();
    if request.include_chapters {
        if let Some(tools) = mkv
            && mkv_source
                .as_ref()
                .is_some_and(|s| s.container_type == "Matroska" && s.chapter_count > 0)
            && let Ok(set) = read_chapters(tools, &request.source, cancel)
        {
            for edition in set.editions {
                for ch in edition.atoms {
                    let mut obj = json!({
                        "startMs": ch.start_ns / 1_000_000,
                        "endMs": ch.end_ns.map(|ns| ns / 1_000_000),
                    });
                    if let Some(name) = ch.displays.first().map(|d| &d.title) {
                        obj["title"] = json!(name);
                    }
                    chapters.push(obj);
                }
            }
        }
        if chapters.is_empty()
            && let Some(ref p) = probe
        {
            for ch in &p.chapters {
                let mut obj = json!({
                    "startMs": ch.start_ms,
                    "endMs": ch.end_ms,
                });
                if let Some(t) = &ch.title {
                    obj["title"] = json!(t);
                }
                chapters.push(obj);
            }
        }
    }

    let mut out = json!({
        "source": request.display_name,
        "container": container,
        "title": title,
        "durationMs": duration_ms,
        "width": width,
        "height": height,
        "fps": fps,
        "tracks": tracks,
        "chapters": chapters,
        "attachments": attachments,
        "embeddedSubtitles": embedded_subtitles,
    });
    if request.include_keyframes
        && let Some(kfs) = keyframes
    {
        out["keyframes"] = json!(kfs);
    }
    Ok(out)
}

/// Executes `media.extract_audio` into `store` via `ffmpeg` off the UI thread.
pub fn execute_extract_audio(
    request: &ExtractAudioRequest,
    store: &ClipStore,
    ffmpeg: &FfmpegTools,
    cancel: Option<&AtomicBool>,
    on_progress: impl FnMut(u8),
) -> ApiResult {
    let (clip_id, target) = store
        .allocate_target(request.format.extension())
        .map_err(map_clip_error)?;
    let outcome = extract_audio_clip(
        ffmpeg,
        &AudioExtractParams {
            input: request.source.clone(),
            output: target.clone(),
            start_ms: request.start_ms,
            end_ms: request.end_ms,
            format: request.format,
            audio_track: request.audio_track,
            sample_rate: request.sample_rate,
            channels: request.channels,
        },
        cancel,
        on_progress,
    )
    .map_err(|e| {
        let _ = fs::remove_file(&target);
        map_ffmpeg_error(e)
    })?;

    let meta = store
        .commit_file(
            &clip_id,
            &target,
            ClipCommit {
                extension: request.format.extension().to_owned(),
                mime_type: request.format.mime_type().to_owned(),
                duration_ms: outcome.duration_ms,
                renderer: None,
                width: None,
                height: None,
            },
        )
        .map_err(map_clip_error)?;

    let mut out = clip_metadata_json(&meta);
    out["format"] = json!(request.format);
    if request.inline_audio && meta.bytes <= MAX_INLINE_AUDIO_BYTES as u64 {
        let (_, bytes) = store
            .read_bytes(&meta.clip_id, MAX_INLINE_AUDIO_BYTES)
            .map_err(map_clip_error)?;
        out["data"] = json!(b64_encode(&bytes));
    }
    Ok(out)
}

struct MuxStagingDir {
    path: PathBuf,
}

impl MuxStagingDir {
    fn create() -> Result<Self, Box<ApiError>> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..1000 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("hikarisub-mux-stage-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(err(
                        errors::UNAVAILABLE,
                        format!("Could not stage mux: {e}"),
                    ));
                }
            }
        }
        Err(err(
            errors::UNAVAILABLE,
            "Could not allocate mux staging directory.",
        ))
    }
}

impl Drop for MuxStagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Dry-runs `mux.plan` off the UI thread (`mkvmerge -J` + argv generation).
pub fn execute_mux_plan(
    spec: &MuxJobSpec,
    tools: &MkvToolNixTools,
    cancel: Option<&AtomicBool>,
) -> ApiResult {
    let (plan, source, _) = build_mux_plan_from_spec(spec, tools, cancel)?;
    let argv = build_mkvmerge_options(&plan, tools.version).map_err(map_mux_error)?;

    let tracks: Vec<Value> = plan
        .tracks
        .iter()
        .map(|t| {
            let mut obj = json!({
                "sourceTrackId": t.source_track_id,
                "type": t.track_type,
                "codec": t.codec,
                "keep": t.keep,
                "fromSource": t.from_source,
            });
            if let Some(lang) = &t.language {
                obj["language"] = json!(lang);
            }
            if let Some(name) = &t.name {
                obj["name"] = json!(name);
            }
            obj
        })
        .collect();
    let attachments: Vec<Value> = plan
        .attachments
        .iter()
        .map(|a| {
            json!({
                "name": a.name,
                "mimeType": a.mime_type,
                "isFont": a.is_font,
                "keep": a.keep,
            })
        })
        .collect();

    Ok(json!({
        "outputPath": spec.display_output,
        "container": if plan.webm_mode { "WebM" } else { "Matroska" },
        "sourceContainer": source.container_type,
        "isCut": spec.split.is_some(),
        "split": spec.split,
        "tracks": tracks,
        "attachments": attachments,
        "missingFonts": spec.missing_fonts,
        "warnings": spec.warnings,
        "argv": argv,
    }))
}

/// Checks whether `spec` would overwrite an existing output without `overwrite: true`.
pub fn check_mux_output_conflict(spec: &MuxJobSpec) -> Result<(), Box<ApiError>> {
    if !spec.overwrite && spec.output_path.exists() {
        return Err(err_with(
            errors::REFUSED,
            format!(
                "\"{}\" already exists; pass overwrite: true to replace it.",
                spec.display_output
            ),
            json!({ "reason": "exists", "path": spec.display_output }),
        ));
    }
    Ok(())
}

/// Executes `mux.cut` or `mux.run` off the UI thread using `run_mkvmerge` with atomic verification.
pub fn execute_mux_run(
    spec: &MuxJobSpec,
    tools: &MkvToolNixTools,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(u8),
) -> ApiResult {
    check_mux_output_conflict(spec)?;
    let (mut plan, _, subtitle_placeholder) = build_mux_plan_from_spec(spec, tools, cancel)?;
    let stage = MuxStagingDir::create()?;

    if let (Some(placeholder), Some(ass_bytes)) = (&subtitle_placeholder, &spec.subtitle_ass) {
        let staged_ass = stage.path.join("subtitles.ass");
        fs::write(&staged_ass, ass_bytes).map_err(|e| {
            err(
                errors::UNAVAILABLE,
                format!("Could not write staged ASS: {e}"),
            )
        })?;
        for track in &mut plan.tracks {
            if !track.from_source && &track.source_file == placeholder {
                track.source_file = staged_ass.clone();
            }
        }
    }

    for (idx, font) in spec.fonts.iter().enumerate() {
        if let Some(bytes) = &font.bytes {
            let safe_ext = Path::new(&font.name)
                .extension()
                .and_then(|e| e.to_str())
                .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
                .unwrap_or("ttf");
            let staged_font = stage.path.join(format!("font_{idx}.{safe_ext}"));
            fs::write(&staged_font, bytes).map_err(|e| {
                err(
                    errors::UNAVAILABLE,
                    format!("Could not stage font \"{}\": {e}", font.name),
                )
            })?;
            if let Some(att) = plan.attachments.iter_mut().find(|a| a.name == font.name) {
                att.path = staged_font;
            }
        }
    }

    let may_replace = if spec.overwrite {
        MayReplace::anything()
    } else {
        MayReplace::default()
    };

    let outcome = run_mkvmerge(
        tools,
        &plan,
        &may_replace,
        cancel,
        |msg| {
            if let GuiMessage::Progress(pct) = msg {
                on_progress(*pct);
            }
        },
        |_| Ok(Vec::new()),
    )
    .map_err(map_mux_error)?;

    if !outcome.mismatches.is_empty() || !outcome.errors.is_empty() || outcome.exit_code > 1 {
        let detail = if !outcome.errors.is_empty() {
            outcome.errors.join("; ")
        } else if !outcome.mismatches.is_empty() {
            format!("{} verification mismatch(es)", outcome.mismatches.len())
        } else {
            format!("mkvmerge exited with code {}", outcome.exit_code)
        };
        return fail_with(
            errors::UNAVAILABLE,
            format!("Mux failed: {detail}"),
            json!({ "reason": "mux_failed", "errors": outcome.errors }),
        );
    }

    let bytes = outcome
        .outputs
        .iter()
        .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
        .sum::<u64>();
    let outputs: Vec<String> = outcome
        .outputs
        .iter()
        .map(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&spec.display_output)
                .to_owned()
        })
        .collect();
    let track_count = plan.tracks.iter().filter(|t| t.keep).count();
    let attachment_count = plan.attachments.iter().filter(|a| a.keep).count()
        + plan.source_attachments.iter().filter(|a| a.keep).count();

    let mut out = json!({
        "outputPath": spec.display_output,
        "outputs": outputs,
        "bytes": bytes,
        "warnings": outcome.warnings,
        "crc32": outcome.crc32,
        "trackCount": track_count,
        "attachmentCount": attachment_count,
    });
    if let Some(dur) = spec.duration_ms {
        out["durationMs"] = json!(dur);
    }
    if let Some(split) = &spec.split {
        out["split"] = json!(split);
    }
    Ok(out)
}

fn load_staged_fonts(fonts: &[CollectedMuxFont]) -> Vec<StagedFont> {
    fonts
        .iter()
        .filter_map(|f| {
            let bytes = f
                .bytes
                .clone()
                .or_else(|| f.path.as_ref().and_then(|p| fs::read(p).ok()))?;
            Some(StagedFont {
                name: f.name.clone(),
                bytes,
            })
        })
        .collect()
}

/// Executes fast-path `media.burn_clip` using ASCII-staged `ffmpeg` `ass=filename=sub.ass:fontsdir=fonts`.
pub fn execute_burn_clip_fast(
    request: &BurnClipRequest,
    store: &ClipStore,
    ffmpeg: &FfmpegTools,
    cancel: Option<&AtomicBool>,
    on_progress: impl FnMut(u8),
) -> ApiResult {
    let (clip_id, target) = store
        .allocate_target(request.format.extension())
        .map_err(map_clip_error)?;
    let staged_fonts = load_staged_fonts(&request.fonts);
    let outcome = burn_clip_fast_ffmpeg(
        ffmpeg,
        &FastBurnParams {
            input: request.video_path.clone(),
            output: target.clone(),
            start_ms: request.start_ms,
            end_ms: request.end_ms,
            max_duration_ms: request.max_duration_ms,
            ass_bytes: request.ass_bytes.clone(),
            fonts: staged_fonts,
            format: request.format,
            max_height: request.max_height,
            include_audio: request.include_audio,
        },
        cancel,
        on_progress,
    )
    .map_err(|e| {
        let _ = fs::remove_file(&target);
        map_ffmpeg_error(e)
    })?;

    let probe = probe_media(ffmpeg, &target, cancel).ok();
    let vstream = probe
        .as_ref()
        .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"));
    let width = vstream.and_then(|v| v.width);
    let height = vstream.and_then(|v| v.height);
    let fps = vstream.and_then(|v| v.fps);

    let meta = store
        .commit_file(
            &clip_id,
            &target,
            ClipCommit {
                extension: request.format.extension().to_owned(),
                mime_type: request.format.mime_type().to_owned(),
                duration_ms: outcome.duration_ms,
                renderer: Some("ffmpeg-libass".to_owned()),
                width,
                height,
            },
        )
        .map_err(map_clip_error)?;

    let mut out = clip_metadata_json(&meta);
    out["renderer"] = json!("ffmpeg-libass");
    out["mode"] = json!("fast");
    out["format"] = json!(request.format);
    if let Some(f) = fps {
        out["fps"] = json!(f);
    }
    Ok(out)
}

/// Executes exact viewport-parity `media.burn_clip` by piping composited BGRA frames into `ffmpeg`.
#[allow(clippy::too_many_arguments)]
pub fn execute_burn_clip_exact(
    request: &BurnClipRequest,
    store: &ClipStore,
    ffmpeg: &FfmpegTools,
    renderer_name: &str,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    produce_frame: impl FnMut(usize, &mut Vec<u8>) -> Result<bool, FfmpegError> + Send,
    cancel: Option<&AtomicBool>,
    on_progress: impl FnMut(u8),
) -> ApiResult {
    let duration_ms = validate_range(request.start_ms, request.end_ms, request.max_duration_ms)
        .map_err(map_ffmpeg_error)?;
    let (clip_id, target) = store
        .allocate_target(request.format.extension())
        .map_err(map_clip_error)?;
    let outcome = burn_clip_piped_bgra(
        ffmpeg,
        &PipedBurnParams {
            output: target.clone(),
            width,
            height,
            fps_num,
            fps_den,
            duration_ms,
            audio_input: request.include_audio.then(|| request.video_path.clone()),
            audio_start_ms: request.start_ms,
            format: request.format,
            max_height: request.max_height,
            include_audio: request.include_audio,
        },
        produce_frame,
        cancel,
        on_progress,
    )
    .map_err(|e| {
        let _ = fs::remove_file(&target);
        map_ffmpeg_error(e)
    })?;

    let probe = probe_media(ffmpeg, &target, cancel).ok();
    let vstream = probe
        .as_ref()
        .and_then(|p| p.streams.iter().find(|s| s.codec_type == "video"));
    let out_w = vstream.and_then(|v| v.width).or(Some(width));
    let out_h = vstream.and_then(|v| v.height).or(Some(height));
    let fps = vstream
        .and_then(|v| v.fps)
        .or_else(|| (fps_den > 0).then(|| f64::from(fps_num) / f64::from(fps_den)));

    let meta = store
        .commit_file(
            &clip_id,
            &target,
            ClipCommit {
                extension: request.format.extension().to_owned(),
                mime_type: request.format.mime_type().to_owned(),
                duration_ms: outcome.duration_ms,
                renderer: Some(renderer_name.to_owned()),
                width: out_w,
                height: out_h,
            },
        )
        .map_err(map_clip_error)?;

    let mut out = clip_metadata_json(&meta);
    out["renderer"] = json!(renderer_name);
    out["mode"] = json!("exact");
    out["format"] = json!(request.format);
    if let Some(f) = fps {
        out["fps"] = json!(f);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guarded_places::AppPlaces;
    use crate::host::OverlayFrame;
    use crate::host::{DocumentHost, FileHost, MediaMuxHost, WorkspaceDocument};
    use crate::media_ops::composite_overlay;
    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, DocumentSession, Selection};
    use hikari_matroska::ffmpeg::find_ffmpeg;
    use hikari_matroska::mux::find_mkvtoolnix;

    struct TestDocs {
        id: DocumentId,
        session: DocumentSession,
    }

    impl TestDocs {
        fn new() -> Self {
            let ass = concat!(
                "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n",
                "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
                "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, ",
                "MarginL, MarginR, MarginV, Encoding\n",
                "Style: Default,DejaVu Sans,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n",
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
                "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello burn test\n"
            );
            let loaded = load_ass(ass.as_bytes());
            let doc = SubtitleDocument::new(loaded.document);
            Self {
                id: DocumentId(1),
                session: DocumentSession::new(doc, false),
            }
        }
    }

    impl DocumentHost for TestDocs {
        fn documents(&self) -> Vec<WorkspaceDocument> {
            vec![WorkspaceDocument {
                id: self.id,
                title: "test.ass".to_owned(),
                path: None,
                plugin_format: None,
            }]
        }
        fn editing_target(&self) -> Option<DocumentId> {
            Some(self.id)
        }
        fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
            (document == self.id).then_some(&self.session)
        }
        fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
            (document == self.id).then_some(&mut self.session)
        }
        fn select(&mut self, _document: DocumentId, _selection: Selection) -> bool {
            true
        }
        fn committed(&mut self, _document: DocumentId) {}
    }

    struct TestFiles {
        places: AppPlaces,
    }

    impl FileHost for TestFiles {
        fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
            let data = fs::read(path).ok()?;
            Some(data.into_iter().take(at_most).collect())
        }
        fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
            fs::write(path, bytes).is_ok()
        }
        fn app_places(&self) -> AppPlaces {
            self.places.clone()
        }
    }

    struct LocalTestMediaMux {
        active_video: Option<PathBuf>,
        renderer_name: String,
        clips_dir: PathBuf,
        fonts: Vec<CollectedMuxFont>,
    }

    impl MediaMuxHost for LocalTestMediaMux {
        fn active_video_path(&self) -> Option<PathBuf> {
            self.active_video.clone()
        }
        fn active_renderer_name(&self) -> Option<String> {
            Some(self.renderer_name.clone())
        }
        fn clips_dir(&self) -> Option<PathBuf> {
            Some(self.clips_dir.clone())
        }
        fn collect_fonts(
            &mut self,
            _document: DocumentId,
            _subtitle_doc: &SubtitleDocument,
            _source_video: Option<&Path>,
        ) -> crate::host::CollectedMuxFonts {
            crate::host::CollectedMuxFonts {
                fonts: self.fonts.clone(),
                missing: Vec::new(),
                warnings: Vec::new(),
            }
        }
        fn inspect_media(&mut self, request: MediaInspectRequest) -> Option<ApiResult> {
            let mkv = self.mkvtoolnix().ok();
            let ff = self.ffmpeg().ok();
            Some(execute_media_inspect(
                &request,
                mkv.as_ref(),
                ff.as_ref(),
                None,
                None,
            ))
        }
        fn extract_audio(&mut self, request: ExtractAudioRequest) -> Option<ApiResult> {
            let ff = match self.ffmpeg() {
                Ok(f) => f,
                Err(msg) => return Some(fail(errors::UNAVAILABLE, msg)),
            };
            let store = ClipStore::new(self.clips_dir.clone());
            Some(execute_extract_audio(&request, &store, &ff, None, |_| {}))
        }
        fn plan_mux(&mut self, spec: MuxJobSpec) -> Option<ApiResult> {
            let tools = match self.mkvtoolnix() {
                Ok(t) => t,
                Err(msg) => return Some(fail(errors::UNAVAILABLE, msg)),
            };
            Some(execute_mux_plan(&spec, &tools, None))
        }
        fn run_mux(&mut self, spec: MuxJobSpec) -> Option<ApiResult> {
            if let Err(err) = check_mux_output_conflict(&spec) {
                return Some(Err(err));
            }
            let tools = match self.mkvtoolnix() {
                Ok(t) => t,
                Err(msg) => return Some(fail(errors::UNAVAILABLE, msg)),
            };
            Some(execute_mux_run(&spec, &tools, None, |_| {}))
        }
        fn burn_clip(&mut self, request: BurnClipRequest) -> Option<ApiResult> {
            let ff = match self.ffmpeg() {
                Ok(f) => f,
                Err(msg) => return Some(fail(errors::UNAVAILABLE, msg)),
            };
            let store = ClipStore::new(self.clips_dir.clone());
            let (renderer, mode) = match resolve_burn_backend(
                request.renderer,
                request.mode,
                Some(&self.renderer_name),
            ) {
                Ok(pair) => pair,
                Err(e) => return Some(Err(e)),
            };
            if mode == BurnModeChoice::Fast {
                return Some(execute_burn_clip_fast(&request, &store, &ff, None, |_| {}));
            }
            let frame_count = ((request.end_ms - request.start_ms) * 24 / 1000).max(1) as usize;
            let overlay = OverlayFrame {
                width: 160,
                height: 90,
                stride: 160 * 4,
                pixels: vec![255; 160 * 90 * 4],
                empty: false,
                bounds: None,
            };
            Some(execute_burn_clip_exact(
                &request,
                &store,
                &ff,
                &renderer,
                160,
                90,
                24,
                1,
                move |idx, buf| {
                    if idx >= frame_count {
                        return Ok(false);
                    }
                    buf.resize(160 * 90 * 4, 0);
                    for px in buf.as_chunks_mut::<4>().0 {
                        px[0] = 40;
                        px[1] = 60;
                        px[2] = 90;
                        px[3] = 255;
                    }
                    composite_overlay(&overlay, buf, 160, 90);
                    Ok(true)
                },
                None,
                |_| {},
            ))
        }
    }

    fn temp_workspace(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-media-mux-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fixture_webm() -> Option<PathBuf> {
        let p =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/webm/vp9-opus.webm");
        p.is_file().then_some(p)
    }

    #[test]
    fn rejects_traversal_leading_dash_overwrite_and_duration_caps() {
        let ws = temp_workspace("sec");
        let clips = ws.join("ai/clips");
        let dummy_video = ws.join("ep01.mkv");
        fs::write(&dummy_video, b"not-a-real-mkv").unwrap();
        let existing = ws.join("existing.mkv");
        fs::write(&existing, b"keep-me").unwrap();

        let mut api = Api::new();
        let caller = Caller {
            id: "ai:test".to_owned(),
            reviewed: true,
            ..Caller::default()
        };
        let folder_handle = api.grant_folder(&caller.id, &ws.to_string_lossy(), true);

        let mut docs = TestDocs::new();
        let mut files = TestFiles {
            places: AppPlaces {
                projects: vec![ws.clone()],
                ..AppPlaces::default()
            },
        };
        let mut mm = LocalTestMediaMux {
            active_video: Some(dummy_video),
            renderer_name: "vsfiltermod_textsub".to_owned(),
            clips_dir: clips,
            fonts: Vec::new(),
        };
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            media_mux: Some(&mut mm),
            ..ApiHost::default()
        };

        let err_inspect = op_media_inspect(
            &mut api,
            &mut host,
            &caller,
            &json!({ "folder": folder_handle, "path": "../../etc/passwd" }),
        )
        .unwrap_err();
        assert_eq!(err_inspect.code, errors::NOT_GRANTED);

        let err_cut_trav = op_mux_cut(
            &mut api,
            &mut host,
            &caller,
            &json!({ "folder": folder_handle, "path": "../escape.mkv", "startMs": 0, "endMs": 5000 }),
        )
        .unwrap_err();
        assert_eq!(err_cut_trav.code, errors::NOT_GRANTED);

        let err_dash = op_mux_cut(
            &mut api,
            &mut host,
            &caller,
            &json!({ "folder": folder_handle, "path": "-evil.mkv", "startMs": 0, "endMs": 5000 }),
        )
        .unwrap_err();
        assert_eq!(err_dash.code, errors::INVALID_PARAMS);

        let err_sub = op_mux_cut(
            &mut api,
            &mut host,
            &caller,
            &json!({ "folder": folder_handle, "path": "episode.ass", "startMs": 0, "endMs": 5000 }),
        )
        .unwrap_err();
        assert_eq!(err_sub.code, errors::INVALID_PARAMS);

        let err_hss_ch =
            op_mux_plan(&mut api, &mut host, &caller, &json!({ "chapters": "hss" })).unwrap_err();
        assert_eq!(err_hss_ch.code, errors::INVALID_PARAMS);

        let err_subset = op_mux_plan(
            &mut api,
            &mut host,
            &caller,
            &json!({ "subsetFonts": true }),
        )
        .unwrap_err();
        assert_eq!(err_subset.code, errors::INVALID_PARAMS);

        let err_exists = op_mux_cut(
            &mut api,
            &mut host,
            &caller,
            &json!({ "folder": folder_handle, "path": "existing.mkv", "startMs": 0, "endMs": 5000 }),
        )
        .unwrap_err();
        assert_eq!(err_exists.code, errors::REFUSED);
        assert_eq!(err_exists.data["reason"], "exists");
        assert_eq!(fs::read(&existing).unwrap(), b"keep-me");

        let err_audio_cap = op_media_extract_audio(
            &mut api,
            &mut host,
            &caller,
            &json!({ "startMs": 0, "endMs": MAX_AUDIO_EXTRACT_MS + 1 }),
        )
        .unwrap_err();
        assert_eq!(err_audio_cap.code, errors::INVALID_PARAMS);

        let err_burn_cap = op_media_burn_clip(
            &mut api,
            &mut host,
            &caller,
            &json!({ "startMs": 0, "endMs": 61_000 }),
        )
        .unwrap_err();
        assert_eq!(err_burn_cap.code, errors::INVALID_PARAMS);

        let err_burn_hard = op_media_burn_clip(
            &mut api,
            &mut host,
            &caller,
            &json!({ "startMs": 0, "endMs": 10_000, "maxDurationMs": 200_000 }),
        )
        .unwrap_err();
        assert_eq!(err_burn_hard.code, errors::INVALID_PARAMS);

        let err_vsf_fast = op_media_burn_clip(
            &mut api,
            &mut host,
            &caller,
            &json!({ "startMs": 0, "endMs": 5_000, "renderer": "vsfiltermod", "mode": "fast" }),
        )
        .unwrap_err();
        assert_eq!(err_vsf_fast.code, errors::INVALID_PARAMS);

        let err_clip = op_clips_read(&host, &json!({ "clipId": "../secret" })).unwrap_err();
        assert_eq!(err_clip.code, errors::INVALID_PARAMS);

        let _ = fs::remove_dir_all(&ws);
    }

    struct TwoPassSlowMuxHost {
        active_video: PathBuf,
        pending: Option<MuxJobSpec>,
        done: Option<ApiResult>,
    }

    impl MediaMuxHost for TwoPassSlowMuxHost {
        fn active_video_path(&self) -> Option<PathBuf> {
            Some(self.active_video.clone())
        }
        fn run_mux(&mut self, spec: MuxJobSpec) -> Option<ApiResult> {
            if let Some(res) = self.done.clone() {
                return Some(res);
            }
            self.pending = Some(spec);
            None
        }
    }

    #[test]
    fn mux_cut_two_pass_slow_work_replay_succeeds_with_overwrite_false() {
        let Some(fixture) = fixture_webm() else {
            return;
        };
        let Ok(mkv) = find_mkvtoolnix(None, None) else {
            return;
        };
        let ws = temp_workspace("slow-replay");
        let local_video = ws.join("sample.webm");
        fs::copy(&fixture, &local_video).unwrap();

        let mut api = Api::new();
        let caller = Caller {
            id: "ai:slow".to_owned(),
            reviewed: true,
            ..Caller::default()
        };
        let folder_handle = api.grant_folder(&caller.id, &ws.to_string_lossy(), true);
        let mut docs = TestDocs::new();
        let mut files = TestFiles {
            places: AppPlaces::default(),
        };
        let mut mm = TwoPassSlowMuxHost {
            active_video: local_video,
            pending: None,
            done: None,
        };
        let params = json!({
            "folder": folder_handle,
            "path": "replayed.mkv",
            "startMs": 0,
            "endMs": 500,
        });

        let pass1 = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                files: Some(&mut files),
                media_mux: Some(&mut mm),
                ..ApiHost::default()
            };
            op_mux_cut(&mut api, &mut host, &caller, &params)
        };
        assert_eq!(pass1.unwrap_err().code, errors::BUSY);
        let queued = mm.pending.take().unwrap();
        let worker_result = execute_mux_run(&queued, &mkv, None, |_| {});
        assert!(worker_result.is_ok());
        assert!(ws.join("replayed.mkv").is_file());
        mm.done = Some(worker_result);

        let pass2 = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                files: Some(&mut files),
                media_mux: Some(&mut mm),
                ..ApiHost::default()
            };
            op_mux_cut(&mut api, &mut host, &caller, &params)
        }
        .unwrap();
        assert!(pass2["bytes"].as_u64().unwrap() > 0);

        mm.done = None;
        let pass3 = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                files: Some(&mut files),
                media_mux: Some(&mut mm),
                ..ApiHost::default()
            };
            op_mux_cut(&mut api, &mut host, &caller, &params)
        };
        assert_eq!(pass3.unwrap_err().code, errors::BUSY);
        let queued_again = mm.pending.take().unwrap();
        let conflict = execute_mux_run(&queued_again, &mkv, None, |_| {}).unwrap_err();
        assert_eq!(conflict.code, errors::REFUSED);
        assert_eq!(conflict.data["reason"], "exists");

        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn end_to_end_inspect_extract_mux_cut_and_dual_renderer_burn_clip() {
        let Some(fixture) = fixture_webm() else {
            return;
        };
        let (Ok(mkv), Ok(_ff)) = (find_mkvtoolnix(None, None), find_ffmpeg(None, None)) else {
            return;
        };
        let ws = temp_workspace("e2e");
        let clips = ws.join("ai/clips");
        let local_video = ws.join("sample.webm");
        fs::copy(&fixture, &local_video).unwrap();

        let mut api = Api::new();
        let caller = Caller {
            id: "ai:e2e".to_owned(),
            reviewed: true,
            ..Caller::default()
        };
        let folder_handle = api.grant_folder(&caller.id, &ws.to_string_lossy(), true);

        let mut docs = TestDocs::new();
        let mut files = TestFiles {
            places: AppPlaces::default(),
        };
        let mut mm = LocalTestMediaMux {
            active_video: Some(local_video.clone()),
            renderer_name: "vsfiltermod_textsub".to_owned(),
            clips_dir: clips,
            fonts: vec![CollectedMuxFont {
                name: "TestFont.ttf".to_owned(),
                path: None,
                bytes: b"\x00\x01\x00\x00FAKEFONT".to_vec().into(),
            }],
        };
        let mut host = ApiHost {
            documents: Some(&mut docs),
            files: Some(&mut files),
            media_mux: Some(&mut mm),
            ..ApiHost::default()
        };

        let inspected = op_media_inspect(&mut api, &mut host, &caller, &json!({})).unwrap();
        assert!(!inspected["tracks"].as_array().unwrap().is_empty());
        assert!(inspected["width"].as_u64().unwrap_or(0) > 0);

        let extracted = op_media_extract_audio(
            &mut api,
            &mut host,
            &caller,
            &json!({ "startMs": 0, "endMs": 500, "format": "wav", "inlineAudio": true }),
        )
        .unwrap();
        let audio_clip_id = extracted["clipId"].as_str().unwrap().to_owned();
        assert!(is_valid_clip_id(&audio_clip_id));
        assert_eq!(extracted["uri"], format!("hikari://clips/{audio_clip_id}"));
        assert_eq!(extracted["mimeType"], "audio/wav");
        assert!(extracted["data"].as_str().is_some_and(|d| !d.is_empty()));

        let read_back = op_clips_read(&host, &json!({ "clipId": audio_clip_id })).unwrap();
        assert_eq!(read_back["mimeType"], "audio/wav");

        let planned = op_mux_plan(
            &mut api,
            &mut host,
            &caller,
            &json!({
                "folder": folder_handle,
                "path": "cut.mkv",
                "startMs": 0,
                "endMs": 500,
                "subtitleLanguage": "en",
                "subtitleName": "English",
            }),
        )
        .unwrap();
        assert_eq!(planned["isCut"], true);
        assert_eq!(planned["split"], "parts:00:00:00.000-00:00:00.500");
        let argv = planned["argv"].as_array().unwrap();
        assert!(argv.iter().any(|v| v == "--split"));
        assert!(argv.iter().any(|v| v == "parts:00:00:00.000-00:00:00.500"));

        let cut = op_mux_cut(
            &mut api,
            &mut host,
            &caller,
            &json!({
                "folder": folder_handle,
                "path": "cut.mkv",
                "startMs": 0,
                "endMs": 500,
                "subtitleLanguage": "en",
                "subtitleName": "English",
            }),
        )
        .unwrap();
        assert!(cut["bytes"].as_u64().unwrap() > 0);
        let cut_file = ws.join("cut.mkv");
        assert!(cut_file.is_file());
        let verified = read_source(&mkv, &cut_file, None).unwrap();
        assert!(
            verified
                .tracks
                .iter()
                .any(|t| t.track_type == TrackType::Video)
        );
        assert!(
            verified
                .tracks
                .iter()
                .any(|t| t.track_type == TrackType::Subtitles)
        );
        assert!(
            verified
                .attachments
                .iter()
                .any(|a| a.file_name == "TestFont.ttf")
        );

        let exact_clip = op_media_burn_clip(
            &mut api,
            &mut host,
            &caller,
            &json!({
                "startMs": 0,
                "endMs": 500,
                "renderer": "active",
                "mode": "exact",
                "format": "mp4",
            }),
        )
        .unwrap();
        assert_eq!(exact_clip["renderer"], "vsfiltermod");
        assert_eq!(exact_clip["mode"], "exact");
        assert_eq!(exact_clip["mimeType"], "video/mp4");
        assert!(exact_clip["bytes"].as_u64().unwrap() > 0);

        let fast_clip = op_media_burn_clip(
            &mut api,
            &mut host,
            &caller,
            &json!({
                "startMs": 500,
                "endMs": 1000,
                "renderer": "ffmpeg-libass",
                "mode": "fast",
                "format": "webm",
            }),
        )
        .unwrap();
        assert_eq!(fast_clip["renderer"], "ffmpeg-libass");
        assert_eq!(fast_clip["mode"], "fast");
        assert_eq!(fast_clip["mimeType"], "video/webm");
        assert!(fast_clip["bytes"].as_u64().unwrap() > 0);

        let listed = op_clips_list(&host).unwrap();
        assert_eq!(listed["clips"].as_array().unwrap().len(), 3);

        let _ = fs::remove_dir_all(&ws);
    }
}
