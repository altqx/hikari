use std::path::PathBuf;

use super::error::refuse_redirected_messages;
use super::recipes::{
    REDUCE_TO_CORE, REMOVE_DIALOG_NORMALIZATION_GAIN, join_shell_options, split_shell_options,
};
use super::{MuxTrackPlan, TrackType};

/// What a track can have besides its name, language and flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackField {
    Compression,
    Tags,
    Delay,
    Stretch,
    DefaultDuration,
    Timestamps,
    CharacterSet,
    Cues,
    Options,
    /// One of [`TRACK_PROPERTIES`](super::recipes::TRACK_PROPERTIES).
    Property(&'static str),
}

/// How a field is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    File,
    Switch,
    /// mkvmerge's values, besides none.
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldGroup {
    General,
    Timing,
    Video,
    Colour,
    Projection,
    Audio,
    Subtitles,
    Miscellaneous,
}

use TrackField::Property;

const GENERAL: &[TrackField] = &[TrackField::Tags, TrackField::Compression];
const TIMING: &[TrackField] = &[
    TrackField::Delay,
    TrackField::Stretch,
    TrackField::DefaultDuration,
    TrackField::Timestamps,
];
const VIDEO: &[TrackField] = &[
    Property("display-dimensions"),
    Property("aspect-ratio"),
    Property("aspect-ratio-factor"),
    Property("cropping"),
    Property("field-order"),
    Property("stereo-mode"),
    Property("fix-bitstream-timing-information"),
];
const COLOUR: &[TrackField] = &[
    Property("colour-matrix-coefficients"),
    Property("colour-bits-per-channel"),
    Property("chroma-subsample"),
    Property("cb-subsample"),
    Property("chroma-siting"),
    Property("colour-range"),
    Property("colour-transfer-characteristics"),
    Property("colour-primaries"),
    Property("max-content-light"),
    Property("max-frame-light"),
    Property("chromaticity-coordinates"),
    Property("white-colour-coordinates"),
    Property("max-luminance"),
    Property("min-luminance"),
];
const PROJECTION: &[TrackField] = &[
    Property("projection-type"),
    Property("projection-private"),
    Property("projection-pose-yaw"),
    Property("projection-pose-pitch"),
    Property("projection-pose-roll"),
];
const AUDIO: &[TrackField] = &[
    Property("aac-is-sbr"),
    Property(REDUCE_TO_CORE),
    Property(REMOVE_DIALOG_NORMALIZATION_GAIN),
];
const SUBTITLES: &[TrackField] = &[TrackField::CharacterSet];
const MISCELLANEOUS: &[TrackField] = &[TrackField::Cues, TrackField::Options];

/// The fields that a track of this type can have, by group.
pub fn field_groups(kind: TrackType) -> Vec<(FieldGroup, &'static [TrackField])> {
    let own: &[(FieldGroup, &'static [TrackField])] = match kind {
        TrackType::Video => &[
            (FieldGroup::Video, VIDEO),
            (FieldGroup::Colour, COLOUR),
            (FieldGroup::Projection, PROJECTION),
        ],
        TrackType::Audio => &[(FieldGroup::Audio, AUDIO)],
        TrackType::Subtitles => &[(FieldGroup::Subtitles, SUBTITLES)],
        TrackType::Buttons => &[],
    };
    let mut groups = vec![(FieldGroup::General, GENERAL), (FieldGroup::Timing, TIMING)];
    groups.extend_from_slice(own);
    groups.push((FieldGroup::Miscellaneous, MISCELLANEOUS));
    groups
}

impl TrackField {
    pub fn kind(self) -> FieldKind {
        match self {
            Self::Tags | Self::Timestamps => FieldKind::File,
            Self::Compression => FieldKind::Choice(&["none", "zlib"]),
            Self::Cues => FieldKind::Choice(&["none", "iframes", "all"]),
            Property("aac-is-sbr" | "fix-bitstream-timing-information") => {
                FieldKind::Choice(&["0", "1"])
            }
            Property("colour-range" | "projection-type") => {
                FieldKind::Choice(&["0", "1", "2", "3"])
            }
            Property(REDUCE_TO_CORE | REMOVE_DIALOG_NORMALIZATION_GAIN) => FieldKind::Switch,
            _ => FieldKind::Text,
        }
    }

    /// The field as text, empty when the track doesn't have it.
    pub fn text(self, track: &MuxTrackPlan) -> String {
        let file = |file: &Option<PathBuf>| {
            let file = file.as_ref();
            file.map(|file| file.to_string_lossy().into_owned())
        };
        let text = match self {
            Self::Compression => track.compression.clone(),
            Self::Tags => file(&track.tags_file),
            Self::Delay => track.delay_ms.map(|delay| delay.to_string()),
            Self::Stretch => track.stretch_by.clone(),
            Self::DefaultDuration => track.default_duration.clone(),
            Self::Timestamps => file(&track.timestamps_file),
            Self::CharacterSet => track.charset.clone(),
            Self::Cues => track.cues.clone(),
            Self::Options => Some(join_shell_options(&track.additional_options)),
            Property(name) => {
                let mut all = track.properties.iter();
                all.find(|(other, _)| other == name)
                    .map(|(_, value)| value.clone())
            }
        };
        text.unwrap_or_default()
    }

    /// Changes the field, or answers `false` and changes nothing when mkvmerge can't read `text`.
    #[must_use]
    pub fn set(self, track: &mut MuxTrackPlan, text: &str) -> bool {
        let text = text.trim();
        if !text.is_empty() && !self.reads(text) {
            return false;
        }
        let value = Some(text.to_owned()).filter(|text| !text.is_empty());
        match self {
            Self::Compression => track.compression = value,
            Self::Tags => track.tags_file = value.map(PathBuf::from),
            Self::Delay => track.delay_ms = text.parse().ok(),
            Self::Stretch => track.stretch_by = value,
            Self::DefaultDuration => track.default_duration = value,
            Self::Timestamps => track.timestamps_file = value.map(PathBuf::from),
            Self::CharacterSet => track.charset = value,
            Self::Cues => track.cues = value,
            Self::Options => track.additional_options = split_shell_options(text),
            Property(name) => {
                track.properties.retain(|(other, _)| other != name);
                track
                    .properties
                    .extend(value.map(|value| (name.to_owned(), value)));
            }
        }
        true
    }

    fn reads(self, text: &str) -> bool {
        match self {
            Self::Delay => text.parse::<i64>().is_ok(),
            Self::Stretch | Property("aspect-ratio" | "aspect-ratio-factor") => is_ratio(text),
            Self::DefaultDuration => is_duration(text),
            Self::Options => refuse_redirected_messages(&split_shell_options(text)).is_ok(),
            Property("display-dimensions") => text
                .split_once('x')
                .is_some_and(|(width, height)| is_whole(width) && is_whole(height)),
            Property("cropping") => is_list(text, 4),
            Property("chroma-subsample" | "cb-subsample" | "chroma-siting") => is_list(text, 2),
            Property("white-colour-coordinates") => is_list(text, 2),
            Property("chromaticity-coordinates") => is_list(text, 6),
            Property("projection-private") => {
                text.len() % 2 == 0 && text.bytes().all(|b| b.is_ascii_hexdigit())
            }
            Property(_) => text.parse::<f64>().is_ok_and(f64::is_finite),
            _ => !text.contains(['\n', '\r']),
        }
    }
}

fn is_whole(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_number(text: &str) -> bool {
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    is_whole(whole) && is_whole(part)
}

fn is_ratio(text: &str) -> bool {
    let (over, under) = text.split_once('/').unwrap_or((text, "1"));
    is_number(over) && is_number(under)
}

fn is_list(text: &str, count: usize) -> bool {
    text.split(',').count() == count && text.split(',').all(is_number)
}

/// A time per frame such as `41.7ms`, or a frame rate such as `24000/1001p`.
fn is_duration(text: &str) -> bool {
    let units = ["ns", "us", "ms", "s"];
    let is_time = units
        .iter()
        .any(|unit| text.strip_suffix(unit).is_some_and(is_number));
    is_time || is_ratio(text.trim_end_matches("fps").trim_end_matches(['p', 'i']))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::recipes::TRACK_PROPERTIES;

    #[test]
    fn each_field_is_read_back_as_written_and_a_value_mkvmerge_refuses_changes_nothing() {
        let kinds = [TrackType::Video, TrackType::Audio, TrackType::Subtitles];
        let fields: Vec<TrackField> = kinds
            .into_iter()
            .flat_map(field_groups)
            .flat_map(|(_, fields)| fields.iter().copied())
            .collect();
        for name in TRACK_PROPERTIES {
            assert!(fields.contains(&Property(name)), "{name}");
        }
        let mut track = MuxTrackPlan::new("a.mkv", 0, TrackType::Video, "HEVC");
        let good = [
            (TrackField::Delay, "-120"),
            (TrackField::Stretch, "25/23.976"),
            (TrackField::DefaultDuration, "24000/1001p"),
            (TrackField::DefaultDuration, "41.7ms"),
            (TrackField::Options, "--no-track-tags \"a b\""),
            (Property("display-dimensions"), "1920x1080"),
            (Property("cropping"), "0,8,0,8"),
            (Property("projection-pose-yaw"), "-12.5"),
            (
                Property("chromaticity-coordinates"),
                "0.6,0.3,0.1,0.2,0.3,0.4",
            ),
        ];
        for (field, text) in good {
            assert!(field.set(&mut track, text), "{text}");
            assert_eq!(field.text(&track), text);
        }
        let before = track.clone();
        let bad = [
            (TrackField::Delay, "1.5"),
            (TrackField::Stretch, "25/"),
            (TrackField::DefaultDuration, "24q"),
            (TrackField::Options, "--redirect-output a.txt"),
            (Property("display-dimensions"), "1920"),
            (Property("cropping"), "0,8,0"),
            (Property("max-luminance"), "bright"),
        ];
        for (field, text) in bad {
            assert!(!field.set(&mut track, text), "{text}");
        }
        assert_eq!(track, before);
        assert!(TrackField::Delay.set(&mut track, ""));
        assert_eq!(track.delay_ms, None);
    }
}
