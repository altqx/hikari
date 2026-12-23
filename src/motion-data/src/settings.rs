use hikari_document::DocumentSession;
use hikari_settings::{SetError, Settings, SettingsStorage, ids};
use serde_json::{Map, Value, json};

use crate::motion_data::{
    ExtendFailure, FrameTimes, LineVisible, MotionFollow, MotionOptions, SeriesFits,
    extend_tracked_lines,
};
use crate::motion_fit::ExtendAt;

const MAX_SETTINGS_JSON_BYTES: usize = 64 * 1024;
const MIN_EXTEND_FRAMES: i32 = 1;
const MAX_EXTEND_FRAMES: i32 = 999;
const MIN_BLUR_PERCENT: i32 = 0;
const MAX_BLUR_PERCENT: i32 = 1000;

/// Remembered options for Extend Tracked Lines, persisted in `tracking.extendOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtendTrackingOptions {
    pub frames: i32,
    pub after: bool,
    pub origin: bool,
}

impl Default for ExtendTrackingOptions {
    fn default() -> Self {
        Self {
            frames: 4,
            after: false,
            origin: true,
        }
    }
}

impl ExtendTrackingOptions {
    pub fn extend_at(self) -> ExtendAt {
        if self.after {
            ExtendAt::End
        } else {
            ExtendAt::Start
        }
    }

    pub fn from_json(raw: &str) -> Self {
        let mut out = Self::default();
        if raw.is_empty() || raw.len() > MAX_SETTINGS_JSON_BYTES {
            return out;
        }
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
            return out;
        };
        if let Some(frames) = map.get("frames").and_then(Value::as_i64)
            && let Ok(n) = i32::try_from(frames)
        {
            out.frames = n.clamp(MIN_EXTEND_FRAMES, MAX_EXTEND_FRAMES);
        }
        if let Some(after) = map.get("after").and_then(Value::as_bool) {
            out.after = after;
        }
        if let Some(origin) = map.get("origin").and_then(Value::as_bool) {
            out.origin = origin;
        }
        out
    }

    pub fn to_json(self) -> String {
        json!({
            "frames": self.frames.clamp(MIN_EXTEND_FRAMES, MAX_EXTEND_FRAMES),
            "after": self.after,
            "origin": self.origin,
        })
        .to_string()
    }

    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self::from_json(&settings.text(ids::TRACKING_EXTEND_OPTIONS))
    }

    pub fn save_to_settings<S: SettingsStorage>(
        self,
        settings: &mut Settings<S>,
    ) -> Result<(), SetError> {
        settings.set(ids::TRACKING_EXTEND_OPTIONS, self.to_json())
    }
}

/// Runs [`extend_tracked_lines`] with `options` and persists them to `tracking.extendOptions` on success.
pub fn extend_tracked_lines_with_settings<S: SettingsStorage>(
    session: &mut DocumentSession,
    settings: &mut Settings<S>,
    times: &FrameTimes,
    options: ExtendTrackingOptions,
    visible: LineVisible<'_>,
) -> Result<SeriesFits, ExtendFailure> {
    let clamped = ExtendTrackingOptions {
        frames: options.frames.clamp(MIN_EXTEND_FRAMES, MAX_EXTEND_FRAMES),
        ..options
    };
    let fits = extend_tracked_lines(
        session,
        times,
        clamped.frames,
        clamped.extend_at(),
        clamped.origin,
        visible,
    )?;
    let _ = clamped.save_to_settings(settings);
    Ok(fits)
}

/// Remembered Apply Motion Data dialog options, persisted in `tracking.motionOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionSettings {
    pub x: bool,
    pub y: bool,
    pub absolute: bool,
    pub scale: bool,
    pub rotation: bool,
    pub origin: bool,
    pub border: bool,
    pub shadow: bool,
    pub blur: bool,
    pub blur_percent: i32,
    pub rect_clips: bool,
    pub vector_clips: bool,
    pub rect_to_vector: bool,
    pub clips_only: bool,
    pub clip_data: bool,
    pub bake: bool,
    pub linear: bool,
    pub extrapolate: bool,
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            x: true,
            y: true,
            absolute: false,
            scale: true,
            rotation: false,
            origin: false,
            border: true,
            shadow: true,
            blur: true,
            blur_percent: 100,
            rect_clips: true,
            vector_clips: true,
            rect_to_vector: false,
            clips_only: false,
            clip_data: false,
            bake: true,
            linear: false,
            extrapolate: false,
        }
    }
}

fn read_bool(map: &Map<String, Value>, key: &str, fallback: bool) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

fn read_blur_percent(map: &Map<String, Value>, fallback: i32) -> i32 {
    let Some(val) = map.get("blurPercent") else {
        return fallback;
    };
    if let Some(n) = val.as_i64()
        && let Ok(i) = i32::try_from(n)
    {
        return i.clamp(MIN_BLUR_PERCENT, MAX_BLUR_PERCENT);
    }
    if let Some(f) = val.as_f64()
        && f.is_finite()
    {
        return (f.round() as i32).clamp(MIN_BLUR_PERCENT, MAX_BLUR_PERCENT);
    }
    fallback
}

impl MotionSettings {
    pub fn from_json(raw: &str) -> Self {
        let defaults = Self::default();
        if raw.is_empty() || raw.len() > MAX_SETTINGS_JSON_BYTES {
            return defaults;
        }
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
            return defaults;
        };
        Self {
            x: read_bool(&map, "x", defaults.x),
            y: read_bool(&map, "y", defaults.y),
            absolute: read_bool(&map, "absolute", defaults.absolute),
            scale: read_bool(&map, "scale", defaults.scale),
            rotation: read_bool(&map, "rotation", defaults.rotation),
            origin: read_bool(&map, "origin", defaults.origin),
            border: read_bool(&map, "border", defaults.border),
            shadow: read_bool(&map, "shadow", defaults.shadow),
            blur: read_bool(&map, "blur", defaults.blur),
            blur_percent: read_blur_percent(&map, defaults.blur_percent),
            rect_clips: read_bool(&map, "rectClips", defaults.rect_clips),
            vector_clips: read_bool(&map, "vectorClips", defaults.vector_clips),
            rect_to_vector: read_bool(&map, "rectToVector", defaults.rect_to_vector),
            clips_only: read_bool(&map, "clipsOnly", defaults.clips_only),
            clip_data: read_bool(&map, "clipData", defaults.clip_data),
            bake: read_bool(&map, "bake", defaults.bake),
            linear: read_bool(&map, "linear", defaults.linear),
            extrapolate: read_bool(&map, "extrapolate", defaults.extrapolate),
        }
    }

    pub fn to_json(self) -> String {
        json!({
            "x": self.x,
            "y": self.y,
            "absolute": self.absolute,
            "scale": self.scale,
            "rotation": self.rotation,
            "origin": self.origin,
            "border": self.border,
            "shadow": self.shadow,
            "blur": self.blur,
            "blurPercent": self.blur_percent.clamp(MIN_BLUR_PERCENT, MAX_BLUR_PERCENT),
            "rectClips": self.rect_clips,
            "vectorClips": self.vector_clips,
            "rectToVector": self.rect_to_vector,
            "clipsOnly": self.clips_only,
            "clipData": self.clip_data,
            "bake": self.bake,
            "linear": self.linear,
            "extrapolate": self.extrapolate,
        })
        .to_string()
    }

    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self::from_json(&settings.text(ids::TRACKING_MOTION_OPTIONS))
    }

    pub fn save_to_settings<S: SettingsStorage>(
        self,
        settings: &mut Settings<S>,
    ) -> Result<(), SetError> {
        settings.set(ids::TRACKING_MOTION_OPTIONS, self.to_json())
    }

    /// These settings with everything `options` holds.
    pub fn with_motion_options(self, options: &MotionOptions) -> Self {
        let follow = &options.main;
        Self {
            x: follow.x,
            y: follow.y,
            absolute: options.absolute,
            scale: follow.scale,
            rotation: follow.rotation,
            origin: options.origin,
            border: options.border,
            shadow: options.shadow,
            blur: options.blur,
            blur_percent: (options.blur_scale * 100.0).round() as i32,
            rect_clips: follow.rect_clips,
            vector_clips: follow.vector_clips,
            rect_to_vector: follow.rect_to_vector,
            clips_only: options.clips_only,
            clip_data: options.clip_track.is_some(),
            bake: options.bake_transforms,
            linear: options.linear,
            extrapolate: self.extrapolate,
        }
    }

    pub fn to_motion_options(self, relative_frame: i32) -> MotionOptions {
        let follow = MotionFollow {
            relative_frame: relative_frame.max(1),
            x: self.x,
            y: self.y,
            scale: self.scale,
            rotation: self.rotation,
            rect_clips: self.rect_clips,
            vector_clips: self.vector_clips,
            rect_to_vector: self.rect_to_vector,
        };
        MotionOptions {
            main: follow.clone(),
            absolute: self.absolute,
            origin: self.origin,
            border: self.border,
            shadow: self.shadow,
            blur: self.blur,
            blur_scale: f64::from(self.blur_percent.clamp(MIN_BLUR_PERCENT, MAX_BLUR_PERCENT))
                / 100.0,
            clips_only: self.clips_only,
            bake_transforms: self.bake,
            linear: self.linear,
            clip_track: None,
            clip: follow,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_settings::MemoryStorage;

    #[test]
    fn extend_options_roundtrips_through_settings_and_clamps_bounds() {
        let mut settings = Settings::new(MemoryStorage::default());
        assert_eq!(
            ExtendTrackingOptions::from_settings(&settings),
            ExtendTrackingOptions::default()
        );

        let custom = ExtendTrackingOptions {
            frames: 24,
            after: true,
            origin: false,
        };
        custom.save_to_settings(&mut settings).unwrap();
        assert_eq!(ExtendTrackingOptions::from_settings(&settings), custom);
        assert_eq!(custom.extend_at(), ExtendAt::End);

        let clamped_low = ExtendTrackingOptions::from_json(r#"{"frames": -5, "origin": false}"#);
        assert_eq!(clamped_low.frames, 1);
        assert!(!clamped_low.after);
        assert!(!clamped_low.origin);

        let clamped_high = ExtendTrackingOptions::from_json(r#"{"frames": 99999, "after": true}"#);
        assert_eq!(clamped_high.frames, 999);
        assert!(clamped_high.after);
        assert!(clamped_high.origin);

        assert_eq!(
            ExtendTrackingOptions::from_json("{not valid json"),
            ExtendTrackingOptions::default()
        );
        let huge = format!(r#"{{"frames": 10, "pad": "{}"}}"#, "x".repeat(70_000));
        assert_eq!(
            ExtendTrackingOptions::from_json(&huge),
            ExtendTrackingOptions::default()
        );
    }

    #[test]
    fn motion_settings_roundtrips_through_settings_and_converts_to_motion_options() {
        let mut settings = Settings::new(MemoryStorage::default());
        assert_eq!(
            MotionSettings::from_settings(&settings),
            MotionSettings::default()
        );

        let custom = MotionSettings {
            x: false,
            y: true,
            absolute: true,
            scale: false,
            rotation: true,
            origin: true,
            border: false,
            shadow: false,
            blur: true,
            blur_percent: 250,
            rect_clips: false,
            vector_clips: true,
            rect_to_vector: true,
            clips_only: true,
            clip_data: true,
            bake: false,
            linear: true,
            extrapolate: true,
        };
        custom.save_to_settings(&mut settings).unwrap();
        let loaded = MotionSettings::from_settings(&settings);
        assert_eq!(loaded, custom);

        let opts = loaded.to_motion_options(7);
        assert_eq!(opts.main.relative_frame, 7);
        assert!(!opts.main.x && opts.main.y && opts.main.rotation);
        assert!(opts.absolute && opts.origin && opts.clips_only && opts.linear);
        assert!(!opts.bake_transforms);
        assert!((opts.blur_scale - 2.5).abs() < 1e-9);

        let bad_types =
            MotionSettings::from_json(r#"{"x": "no", "blurPercent": 99999, "linear": true}"#);
        assert!(bad_types.x);
        assert_eq!(bad_types.blur_percent, 1000);
        assert!(bad_types.linear);

        let huge = format!(r#"{{"linear": true, "pad": "{}"}}"#, "a".repeat(70_000));
        assert_eq!(MotionSettings::from_json(&huge), MotionSettings::default());
    }
}
