use std::cmp::Ordering;

use hikari_ass::{
    ConversionOptions, ConversionReport, ConversionResult, convert_document,
    convert_document_with_collate,
};
use hikari_document::SubtitleDocument;
use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};
use hikari_subtitle::SubtitleFormat;

use crate::style_manager::{StyleCatalogs, default_style};

/// Fallback frame rate used when no video is loaded during conversion.
pub const DEFAULT_VIDEO_FPS: f64 = 23.976;

/// Error returned when conversion settings cannot produce a valid [`ConversionOptions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversionSettingsError {
    InvalidFrameRate,
}

/// Structured summary of an ASS conversion report and the target style name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssConversionSummary {
    pub report: ConversionReport,
    pub style: Vec<u8>,
}

impl AssConversionSummary {
    pub fn has_changes(&self) -> bool {
        let r = self.report;
        r.comments_removed > 0
            || r.drawings_cleared > 0
            || r.empty_removed > 0
            || r.duplicates_removed > 0
            || r.reordered
            || r.text_changed > 0
            || r.fields_dropped > 0
            || r.markers_dropped > 0
            || r.times_changed > 0
    }
}

struct RawConversionSettings {
    fps_from_video: bool,
    fps_text: String,
    prefix: String,
    new_end_times: bool,
    time_per_character: i64,
    resolution_width: String,
    resolution_height: String,
    style: String,
    style_catalog: String,
}

fn sanitize_script_info_value(text: String) -> Vec<u8> {
    text.bytes().filter(|&b| b != b'\r' && b != b'\n').collect()
}

fn valid_video_fps(video_frame_ms: Option<f64>) -> Option<f64> {
    let ms = video_frame_ms?;
    if !ms.is_finite() || ms <= 0.0 {
        return None;
    }
    let fps = 1000.0 / ms;
    fps.is_finite().then_some(fps)
}

fn resolve_conversion_options(
    raw: RawConversionSettings,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
) -> Result<ConversionOptions, ConversionSettingsError> {
    let detected_video_fps = valid_video_fps(video_frame_ms);
    let fps = if raw.fps_from_video {
        if let Some(video_fps) = detected_video_fps {
            video_fps
        } else {
            raw.fps_text
                .trim()
                .parse::<f64>()
                .map_err(|_| ConversionSettingsError::InvalidFrameRate)?
        }
    } else {
        raw.fps_text
            .trim()
            .parse::<f64>()
            .map_err(|_| ConversionSettingsError::InvalidFrameRate)?
    };
    if !fps.is_finite() || !(1.0..=1000.0).contains(&fps) {
        return Err(ConversionSettingsError::InvalidFrameRate);
    }

    let style_name = raw.style.into_bytes();
    let catalog_name = raw.style_catalog.into_bytes();
    let style = catalogs
        .find(&catalog_name, &style_name)
        .unwrap_or_else(|| default_style(style_name));

    Ok(ConversionOptions {
        fps,
        video_fps: detected_video_fps.unwrap_or(DEFAULT_VIDEO_FPS),
        prefix: raw.prefix.into_bytes(),
        new_end_times: raw.new_end_times,
        time_per_character: raw
            .time_per_character
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        resolution_width: sanitize_script_info_value(raw.resolution_width),
        resolution_height: sanitize_script_info_value(raw.resolution_height),
        style,
    })
}

/// Returns whether `convert.showSettings` is enabled in `settings`.
pub fn show_conversion_settings<S: SettingsStorage>(settings: &Settings<S>) -> bool {
    settings.boolean(ids::CONVERT_SHOW_SETTINGS)
}

/// Returns whether `convert.showSettings` is enabled in `hub` for `window`.
pub fn show_conversion_settings_for_window(hub: &Hub, window: WindowId) -> bool {
    hub.boolean(ids::CONVERT_SHOW_SETTINGS, window)
}

/// Builds [`ConversionOptions`] fresh from `settings`, resolving the conversion style from `catalogs`.
pub fn conversion_options_from_settings<S: SettingsStorage>(
    settings: &Settings<S>,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
) -> Result<ConversionOptions, ConversionSettingsError> {
    resolve_conversion_options(
        RawConversionSettings {
            fps_from_video: settings.boolean(ids::CONVERT_FPS_FROM_VIDEO),
            fps_text: settings.text(ids::CONVERT_FPS),
            prefix: settings.text(ids::CONVERT_ASS_TAGS_TO_INSERT_IN_LINE),
            new_end_times: settings.boolean(ids::CONVERT_NEW_END_TIMES),
            time_per_character: settings.integer(ids::CONVERT_TIME_PER_CHARACTER),
            resolution_width: settings.text(ids::CONVERT_RESOLUTION_WIDTH),
            resolution_height: settings.text(ids::CONVERT_RESOLUTION_HEIGHT),
            style: settings.text(ids::CONVERT_STYLE),
            style_catalog: settings.text(ids::CONVERT_STYLE_CATALOG),
        },
        catalogs,
        video_frame_ms,
    )
}

/// Builds [`ConversionOptions`] fresh from `hub` for `window`, resolving the conversion style from `catalogs`.
pub fn conversion_options_from_hub(
    hub: &Hub,
    window: WindowId,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
) -> Result<ConversionOptions, ConversionSettingsError> {
    resolve_conversion_options(
        RawConversionSettings {
            fps_from_video: hub.boolean(ids::CONVERT_FPS_FROM_VIDEO, window),
            fps_text: hub.text(ids::CONVERT_FPS, window),
            prefix: hub.text(ids::CONVERT_ASS_TAGS_TO_INSERT_IN_LINE, window),
            new_end_times: hub.boolean(ids::CONVERT_NEW_END_TIMES, window),
            time_per_character: hub.integer(ids::CONVERT_TIME_PER_CHARACTER, window),
            resolution_width: hub.text(ids::CONVERT_RESOLUTION_WIDTH, window),
            resolution_height: hub.text(ids::CONVERT_RESOLUTION_HEIGHT, window),
            style: hub.text(ids::CONVERT_STYLE, window),
            style_catalog: hub.text(ids::CONVERT_STYLE_CATALOG, window),
        },
        catalogs,
        video_frame_ms,
    )
}

/// Converts `source` to `target` using options read fresh from `settings` and `catalogs`.
pub fn convert_document_from_settings<S: SettingsStorage>(
    source: &SubtitleDocument,
    target: SubtitleFormat,
    settings: &Settings<S>,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
) -> Result<Option<ConversionResult>, ConversionSettingsError> {
    let options = conversion_options_from_settings(settings, catalogs, video_frame_ms)?;
    Ok(convert_document(source, target, &options))
}

/// Converts `source` to `target` using options read fresh from `settings`, with a custom text tiebreak.
pub fn convert_document_with_collate_from_settings<S: SettingsStorage>(
    source: &SubtitleDocument,
    target: SubtitleFormat,
    settings: &Settings<S>,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
    collate: impl FnMut(&[u8], &[u8]) -> Ordering,
) -> Result<Option<ConversionResult>, ConversionSettingsError> {
    let options = conversion_options_from_settings(settings, catalogs, video_frame_ms)?;
    Ok(convert_document_with_collate(
        source, target, &options, collate,
    ))
}

/// Converts `source` to `target` using options read fresh from `hub` for `window`.
pub fn convert_document_from_hub(
    source: &SubtitleDocument,
    target: SubtitleFormat,
    hub: &Hub,
    window: WindowId,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
) -> Result<Option<ConversionResult>, ConversionSettingsError> {
    let options = conversion_options_from_hub(hub, window, catalogs, video_frame_ms)?;
    Ok(convert_document(source, target, &options))
}

/// Converts `source` to `target` using options read fresh from `hub` for `window`, with a custom text tiebreak.
pub fn convert_document_with_collate_from_hub(
    source: &SubtitleDocument,
    target: SubtitleFormat,
    hub: &Hub,
    window: WindowId,
    catalogs: &StyleCatalogs,
    video_frame_ms: Option<f64>,
    collate: impl FnMut(&[u8], &[u8]) -> Ordering,
) -> Result<Option<ConversionResult>, ConversionSettingsError> {
    let options = conversion_options_from_hub(hub, window, catalogs, video_frame_ms)?;
    Ok(convert_document_with_collate(
        source, target, &options, collate,
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    use hikari_ass::{SaveOptions, encode_subtitle, load_subtitle};
    use hikari_document::SubtitleDocument;
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};
    use hikari_subtitle::SubtitleFormat;

    use super::{
        AssConversionSummary, ConversionSettingsError, conversion_options_from_hub,
        conversion_options_from_settings, convert_document_from_hub,
        convert_document_from_settings, show_conversion_settings,
        show_conversion_settings_for_window,
    };
    use crate::style_manager::{StyleCatalogs, Tier, default_style};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-tools-conv-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn conversion_reads_all_settings_and_applies_them_to_roundtrip_output() {
        let dir = temp_dir("apply");
        let mut catalogs = StyleCatalogs::new(dir.clone());
        assert!(catalogs.create(b"Cinema".to_vec(), Tier::Mine));
        let mut cinema_style = default_style(b"Dialogue".to_vec());
        cinema_style.fontname = b"Noto Sans".to_vec();
        cinema_style.fontsize = b"52".to_vec();
        catalogs.styles_mut().push(cinema_style.clone());
        assert!(catalogs.save());

        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        hub.set(ids::CONVERT_STYLE_CATALOG, "Cinema").unwrap();
        hub.set(ids::CONVERT_STYLE, "Dialogue").unwrap();
        hub.set(ids::CONVERT_RESOLUTION_WIDTH, "1920").unwrap();
        hub.set(ids::CONVERT_RESOLUTION_HEIGHT, "1080").unwrap();
        hub.set(ids::CONVERT_ASS_TAGS_TO_INSERT_IN_LINE, r"{\an8}")
            .unwrap();
        hub.set(ids::CONVERT_NEW_END_TIMES, true).unwrap();
        hub.set(ids::CONVERT_TIME_PER_CHARACTER, 150_i64).unwrap();
        hub.set(ids::CONVERT_FPS, "25").unwrap();
        hub.set(ids::CONVERT_FPS_FROM_VIDEO, true).unwrap();

        let srt = SubtitleDocument::new(
            load_subtitle(
                b"1\r\n00:00:01,000 --> 00:00:02,000\r\nHello world\r\n",
                "srt",
            )
            .expect("load srt")
            .document,
        );
        let converted = convert_document_from_hub(
            &srt,
            SubtitleFormat::Ass,
            &hub,
            window,
            &catalogs,
            Some(20.0),
        )
        .expect("valid fps")
        .expect("srt converts to ass");

        let ass_text = String::from_utf8(encode_subtitle(
            converted.document.parts(),
            SaveOptions::default(),
        ))
        .expect("utf8");
        assert!(ass_text.contains("PlayResX: 1920"), "{ass_text}");
        assert!(ass_text.contains("PlayResY: 1080"), "{ass_text}");
        assert!(
            ass_text.contains("Style: Dialogue,Noto Sans,52,"),
            "{ass_text}"
        );

        let line = converted.document.lines().next().expect("converted line");
        assert_eq!(line.style.as_slice(), b"Dialogue");
        assert_eq!(line.text.as_slice(), br"{\an8}Hello world");
        assert_eq!(line.start.value.microseconds() / 1000, 1000);
        assert_eq!(
            line.end.value.microseconds() / 1000,
            1000 + 150 * br"{\an8}Hello world".len() as i64
        );

        let summary = AssConversionSummary {
            report: converted.report,
            style: b"Dialogue".to_vec(),
        };
        assert!(summary.has_changes());

        hub.set(ids::CONVERT_NEW_END_TIMES, false).unwrap();
        let mdvd_video_fps = convert_document_from_hub(
            &converted.document,
            SubtitleFormat::MicroDvd,
            &hub,
            window,
            &catalogs,
            Some(20.0),
        )
        .expect("valid video fps")
        .expect("ass converts to mdvd");
        let mdvd_video_text = String::from_utf8(encode_subtitle(
            mdvd_video_fps.document.parts(),
            SaveOptions::default(),
        ))
        .expect("utf8");
        assert!(mdvd_video_text.starts_with("{50}"), "{mdvd_video_text}");

        hub.set(ids::CONVERT_FPS_FROM_VIDEO, false).unwrap();
        let mdvd_fixed_fps = convert_document_from_hub(
            &converted.document,
            SubtitleFormat::MicroDvd,
            &hub,
            window,
            &catalogs,
            Some(20.0),
        )
        .expect("valid fixed fps")
        .expect("ass converts to mdvd");
        let mdvd_fixed_text = String::from_utf8(encode_subtitle(
            mdvd_fixed_fps.document.parts(),
            SaveOptions::default(),
        ))
        .expect("utf8");
        assert!(mdvd_fixed_text.starts_with("{25}"), "{mdvd_fixed_text}");

        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        settings
            .set(ids::CONVERT_STYLE_CATALOG, "MissingCatalog")
            .unwrap();
        settings.set(ids::CONVERT_STYLE, "FallbackStyle").unwrap();
        settings.set(ids::CONVERT_FPS, "24").unwrap();
        settings.set(ids::CONVERT_FPS_FROM_VIDEO, false).unwrap();

        let opts = conversion_options_from_settings(&settings, &catalogs, Some(20.0))
            .expect("fallback style options");
        assert_eq!(opts.fps, 24.0);
        assert_eq!(opts.video_fps, 50.0);
        assert_eq!(opts.style.name.as_slice(), b"FallbackStyle");
        assert_eq!(opts.style.fontname.as_slice(), b"Noto Sans");

        settings
            .set(ids::CONVERT_ASS_TAGS_TO_INSERT_IN_LINE, r"{\an8}")
            .unwrap();
        let from_settings =
            convert_document_from_settings(&srt, SubtitleFormat::Ass, &settings, &catalogs, None)
                .expect("valid")
                .expect("srt converts to ass");
        let srt_line = from_settings.document.lines().next().unwrap();
        assert_eq!(srt_line.style.as_slice(), b"FallbackStyle");
        assert_eq!(srt_line.text.as_slice(), br"{\an8}Hello world");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn conversion_rejects_invalid_frame_rates_and_scrubs_header_newlines() {
        let dir = temp_dir("invalid");
        let catalogs = StyleCatalogs::new(dir.clone());
        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);

        for bad_fps in ["0", "-5", "1000.5", "not-a-number", "NaN", "inf"] {
            hub.set(ids::CONVERT_FPS, bad_fps).unwrap();
            hub.set(ids::CONVERT_FPS_FROM_VIDEO, false).unwrap();
            assert_eq!(
                conversion_options_from_hub(&hub, window, &catalogs, None),
                Err(ConversionSettingsError::InvalidFrameRate),
                "expected invalid fps for `{bad_fps}`"
            );
        }

        hub.set(ids::CONVERT_FPS_FROM_VIDEO, true).unwrap();
        hub.set(ids::CONVERT_FPS, "0").unwrap();
        assert_eq!(
            conversion_options_from_hub(&hub, window, &catalogs, Some(0.0)),
            Err(ConversionSettingsError::InvalidFrameRate)
        );
        assert_eq!(
            conversion_options_from_hub(&hub, window, &catalogs, Some(0.5)),
            Err(ConversionSettingsError::InvalidFrameRate)
        );

        hub.set(ids::CONVERT_FPS, "23.976").unwrap();
        hub.set(ids::CONVERT_FPS_FROM_VIDEO, false).unwrap();
        hub.set(ids::CONVERT_RESOLUTION_WIDTH, "1280\r\nInjected: 1")
            .unwrap();
        hub.set(ids::CONVERT_RESOLUTION_HEIGHT, "720\nBad: 2")
            .unwrap();
        let opts = conversion_options_from_hub(&hub, window, &catalogs, None).expect("valid");
        assert_eq!(opts.resolution_width.as_slice(), b"1280Injected: 1");
        assert_eq!(opts.resolution_height.as_slice(), b"720Bad: 2");

        assert!(!show_conversion_settings_for_window(&hub, window));
        hub.set(ids::CONVERT_SHOW_SETTINGS, true).unwrap();
        assert!(show_conversion_settings_for_window(&hub, window));

        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        assert!(!show_conversion_settings(&settings));
        settings.set(ids::CONVERT_SHOW_SETTINGS, true).unwrap();
        assert!(show_conversion_settings(&settings));

        let _ = fs::remove_dir_all(&dir);
    }
}
