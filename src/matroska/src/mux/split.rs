use std::collections::BTreeSet;

use crate::mux::{MuxError, MuxPlan, MuxSource, TrackType};

/// The ways that mkvmerge splits an output, each with an example of its places.
pub const SPLIT_MODES: [(&str, &str); 7] = [
    ("size", "4G"),
    ("duration", "00:20:00"),
    ("timestamps", "00:05:00,00:21:30"),
    ("parts", "00:01:30-00:20:00"),
    ("parts-frames", "1-28800"),
    ("frames", "14400"),
    ("chapters", "all"),
];

/// The mode and the places of `size:4G`. `None` when mkvmerge wouldn't take it.
pub fn split_parts(split: &str) -> Option<(&'static str, &str)> {
    let (mode, places) = split.split_once(':')?;
    let (mode, _) = SPLIT_MODES.into_iter().find(|(known, _)| *known == mode)?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || ":.,-+".contains(c);
    (!places.is_empty() && places.chars().all(is_plain)).then_some((mode, places))
}

/// mkvmerge joins `parts:` into one file when every part after the first starts with a plus.
pub(super) fn makes_one_file(split: &str) -> bool {
    let places = split.split_once(':').map_or("", |(_, places)| places);
    keeps_only_some(split) && places.split(',').skip(1).all(|part| part.starts_with('+'))
}

pub(super) fn keeps_only_some(split: &str) -> bool {
    let mode = split.split(':').next().unwrap_or_default();
    ["parts", "parts-frames"].contains(&mode.to_ascii_lowercase().as_str())
}

/// Whether `mkvmerge --split` refuses to split tracks with this codec (notably FLAC).
pub fn is_unsplittable_split_codec(codec: &str) -> bool {
    codec.trim().to_ascii_lowercase().contains("flac")
}

/// How a split expression interacts with kept FLAC audio tracks (`mkvmerge --split` rejects FLAC).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlacSplitMode {
    FfmpegSinglePart { start_ms: i64, end_ms: i64 },
    Unsupported { split: String },
}

/// Whether `plan` keeps a source audio track whose codec `mkvmerge --split` rejects (FLAC).
pub fn plan_has_unsplittable_audio(plan: &MuxPlan) -> bool {
    plan.tracks.iter().any(|track| {
        track.from_source
            && track.keep
            && track.track_type == TrackType::Audio
            && is_unsplittable_split_codec(&track.codec)
    })
}

/// Determines whether `plan` requires the `ffmpeg` FLAC cut fallback or cannot be split as configured.
pub fn plan_flac_split_mode(plan: &MuxPlan) -> Option<FlacSplitMode> {
    let split = plan.split_expression()?;
    if !plan_has_unsplittable_audio(plan) {
        return None;
    }
    if plan.appended.is_empty()
        && let Some((start_ms, end_ms)) = parse_single_part_range_ms(split)
    {
        return Some(FlacSplitMode::FfmpegSinglePart { start_ms, end_ms });
    }
    Some(FlacSplitMode::Unsupported {
        split: split.to_owned(),
    })
}

/// Maps kept source tracks of `plan` to `ffmpeg -map 0:<type>:<index>` specifiers.
pub fn build_ffmpeg_stream_maps(
    source: &MuxSource,
    plan: &MuxPlan,
) -> Result<Vec<String>, MuxError> {
    let kept_ids: BTreeSet<u64> = plan
        .tracks
        .iter()
        .filter(|t| t.from_source && t.keep)
        .map(|t| t.source_track_id)
        .collect();
    let (mut v_idx, mut a_idx, mut s_idx) = (0usize, 0usize, 0usize);
    let mut maps = Vec::new();
    for track in &source.tracks {
        let spec = match track.track_type {
            TrackType::Video => {
                let idx = v_idx;
                v_idx += 1;
                Some(format!("0:v:{idx}"))
            }
            TrackType::Audio => {
                let idx = a_idx;
                a_idx += 1;
                Some(format!("0:a:{idx}"))
            }
            TrackType::Subtitles => {
                let idx = s_idx;
                s_idx += 1;
                Some(format!("0:s:{idx}"))
            }
            TrackType::Buttons => None,
        };
        if kept_ids.contains(&track.id) {
            let Some(map_spec) = spec else {
                return Err(MuxError::BadRecipe {
                    reason: "Button tracks cannot be cut with the ffmpeg FLAC fallback.".to_owned(),
                });
            };
            maps.push(map_spec);
        }
    }
    if maps.is_empty() {
        return Err(MuxError::BadRecipe {
            reason: "No kept source tracks remain to cut.".to_owned(),
        });
    }
    Ok(maps)
}

/// Parses a single-part `parts:<start>-<end>` expression into `(start_ms, end_ms)`.
pub fn parse_single_part_range_ms(split: &str) -> Option<(i64, i64)> {
    let (mode, places) = split_parts(split)?;
    if mode != "parts" || places.contains(',') {
        return None;
    }
    let (start_raw, end_raw) = places.split_once('-')?;
    if end_raw.contains('-') {
        return None;
    }
    let start_ms = parse_mkvmerge_timestamp_ms(start_raw)?;
    let end_ms = parse_mkvmerge_timestamp_ms(end_raw)?;
    (end_ms > start_ms).then_some((start_ms, end_ms))
}

fn parse_mkvmerge_timestamp_ms(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.starts_with('+') {
        return None;
    }
    let (hms, frac) = match raw.split_once('.') {
        Some((l, r)) => (l, Some(r)),
        None => (raw, None),
    };
    let parts: Vec<&str> = hms.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [s] => (0i64, 0i64, s.parse::<i64>().ok()?),
        [m, s] => (0i64, m.parse::<i64>().ok()?, s.parse::<i64>().ok()?),
        [h, m, s] => (
            h.parse::<i64>().ok()?,
            m.parse::<i64>().ok()?,
            s.parse::<i64>().ok()?,
        ),
        _ => return None,
    };
    if hours < 0 || minutes < 0 || seconds < 0 {
        return None;
    }
    let millis = match frac {
        None => 0i64,
        Some(f) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => {
            let mut padded = f.to_owned();
            while padded.len() < 3 {
                padded.push('0');
            }
            padded[..3].parse::<i64>().ok()?
        }
        Some(_) => return None,
    };
    hours
        .checked_mul(3_600_000)?
        .checked_add(minutes.checked_mul(60_000)?)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::MuxTrackPlan;

    #[test]
    fn flac_split_mode_classifies_single_part_and_unsupported_splits() {
        let mut video = MuxTrackPlan::new("bd.mkv", 0, TrackType::Video, "HEVC");
        video.from_source = true;
        let mut flac = MuxTrackPlan::new("bd.mkv", 1, TrackType::Audio, "FLAC");
        flac.from_source = true;
        let mut plan = MuxPlan {
            tracks: vec![video, flac],
            split: Some("parts:00:00:01.500-00:00:04.250".to_owned()),
            ..MuxPlan::default()
        };
        assert_eq!(
            plan_flac_split_mode(&plan),
            Some(FlacSplitMode::FfmpegSinglePart {
                start_ms: 1500,
                end_ms: 4250,
            })
        );

        plan.split = Some("size:1G".to_owned());
        assert_eq!(
            plan_flac_split_mode(&plan),
            Some(FlacSplitMode::Unsupported {
                split: "size:1G".to_owned(),
            })
        );

        plan.split = Some("parts:00:00:01-00:00:02,+00:00:03-00:00:04".to_owned());
        assert!(matches!(
            plan_flac_split_mode(&plan),
            Some(FlacSplitMode::Unsupported { .. })
        ));

        plan.tracks[1].codec = "AAC".to_owned();
        assert_eq!(plan_flac_split_mode(&plan), None);
    }
}
