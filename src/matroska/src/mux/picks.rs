use std::collections::BTreeMap;
use std::mem;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mux::error::refuse_redirected_messages;
use crate::mux::presets::{pattern_for, stays_inside};
use crate::mux::recipes::{TRACK_PROPERTIES, bad_recipe, split_shell_options};
use crate::mux::{
    ChapterSourceChoice, MuxError, MuxPlan, MuxSource, MuxTrackPlan, OutputTokens, TrackType,
    expand_output_pattern, expand_title,
};

const THIS: &str = "this";
const SOURCE: &str = "source";

/// The choices made for one file's mux: a `.hss`'s `[mux]` blocks, or a `.ass`'s
/// `[mux.files."<path>"]` table. What it leaves out comes from the preset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct MuxPicks {
    pub source: Option<String>,
    pub output: Option<String>,
    pub title: Option<String>,
    pub chapters: Option<ChapterSourceChoice>,
    #[serde(skip_serializing_if = "is_off")]
    pub legacy_font_types: bool,
    #[serde(skip_serializing_if = "is_off")]
    pub subset_fonts: bool,
    pub global_tags: Option<String>,
    pub segment_info: Option<String>,
    pub split: Option<String>,
    pub options: Option<String>,
    /// In the order of the output's tracks. The ones it doesn't name follow.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub track: Vec<TrackPicks>,
}

/// What differs from the preset for one track. A track with picks is kept unless `drop` is set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct TrackPicks {
    /// `this`, `source <type> [<language>] [<n>]`, or another file's relative path.
    pub key: String,
    #[serde(skip_serializing_if = "is_off")]
    pub drop: bool,
    pub name: Option<String>,
    pub language: Option<String>,
    pub default: Option<bool>,
    pub forced: Option<bool>,
    pub enabled: Option<bool>,
    pub hearing_impaired: Option<bool>,
    pub visual_impaired: Option<bool>,
    pub text_descriptions: Option<bool>,
    pub original: Option<bool>,
    pub commentary: Option<bool>,
    pub delay_ms: Option<i64>,
    pub stretch: Option<String>,
    pub default_duration: Option<String>,
    pub timestamps: Option<String>,
    pub character_set: Option<String>,
    pub cues: Option<String>,
    pub compression: Option<String>,
    pub tags: Option<String>,
    pub options: Option<String>,
    /// mkvmerge's video and audio properties, each one of [`TRACK_PROPERTIES`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
}

fn is_off(switch: &bool) -> bool {
    !switch
}

/// The files and names that picks are about.
#[derive(Debug, Clone, Copy)]
pub struct PicksPlace<'a> {
    pub source: &'a MuxSource,
    /// The compiled ASS of the file that has the picks.
    pub this: &'a Path,
    /// The folder of that file, for relative paths.
    pub folder: &'a Path,
    pub tokens: &'a OutputTokens,
    /// Set for picks that aren't trusted: they add no options, and use no file outside it.
    pub confined_to: Option<&'a Path>,
}

/// The picks that the plan doesn't have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PicksLeftOut {
    /// The keys of tracks that aren't there.
    pub unmatched: Vec<String>,
    pub options: bool,
    pub output: bool,
    pub files: bool,
}

/// Puts `picks` over the plan that a preset gave.
pub fn apply_picks(
    picks: &MuxPicks,
    place: PicksPlace<'_>,
    plan: &mut MuxPlan,
) -> Result<PicksLeftOut, MuxError> {
    let mut left_out = PicksLeftOut::default();
    let allowed_options = |options: &Option<String>, left_out: &mut PicksLeftOut| {
        let options = split_shell_options(options.as_deref().unwrap_or_default());
        if place.confined_to.is_some() && !options.is_empty() {
            left_out.options = true;
            return Ok(Vec::new());
        }
        refuse_redirected_messages(&options)?;
        Ok(options)
    };
    let allowed_file = |file: &Option<String>, left_out: &mut PicksLeftOut| {
        let file = place.folder.join(file.as_deref()?);
        let allowed = place
            .confined_to
            .is_none_or(|folder| stays_inside(&file, folder));
        left_out.files |= !allowed;
        allowed.then_some(file)
    };

    if let Some(pattern) = &picks.output {
        let output = place
            .folder
            .join(expand_output_pattern(pattern, place.tokens)?);
        let allowed = place
            .confined_to
            .is_none_or(|folder| stays_inside(&output, folder));
        left_out.output = !allowed;
        if allowed {
            plan.output_path = output;
        }
    }
    if let Some(title) = &picks.title {
        plan.title = Some(expand_title(title, place.tokens)?).filter(|title| !title.is_empty());
    }
    plan.chapters_choice = ChapterSourceChoice::first_available(
        picks.chapters.or(Some(plan.chapters_choice)),
        plan.chapters_file.is_some(),
        place.source.chapter_count > 0,
    );
    plan.legacy_font_types |= picks.legacy_font_types;
    plan.subset_fonts |= picks.subset_fonts;
    let tags = allowed_file(&picks.global_tags, &mut left_out);
    plan.global_tags_file = tags.or(plan.global_tags_file.take());
    let info = allowed_file(&picks.segment_info, &mut left_out);
    plan.segment_info_file = info.or(plan.segment_info_file.take());
    if let Some(split) = &picks.split {
        plan.split_args = vec!["--split".to_owned(), split.clone()];
    }
    if picks.options.is_some() {
        let options = allowed_options(&picks.options, &mut left_out)?;
        if !left_out.options {
            plan.additional_options = options;
        }
    }

    let mut rest: Vec<Option<MuxTrackPlan>> =
        mem::take(&mut plan.tracks).into_iter().map(Some).collect();
    let keys: Vec<Option<usize>> = {
        let tracks: Vec<&MuxTrackPlan> = rest.iter().flatten().collect();
        let find = |picks: &TrackPicks| track_of_key(&picks.key, &tracks, place);
        picks.track.iter().map(find).collect()
    };
    for (picks, at) in picks.track.iter().zip(keys) {
        let Some(mut track) = at.and_then(|at| rest[at].take()) else {
            left_out.unmatched.push(picks.key.clone());
            continue;
        };
        let options = allowed_options(&picks.options, &mut left_out)?;
        apply_to_track(picks, &mut track)?;
        track.additional_options.extend(options);
        let timestamps = allowed_file(&picks.timestamps, &mut left_out);
        track.timestamps_file = timestamps.or(track.timestamps_file.take());
        let tags = allowed_file(&picks.tags, &mut left_out);
        track.tags_file = tags.or(track.tags_file.take());
        plan.tracks.push(track);
    }
    plan.tracks.extend(rest.into_iter().flatten());
    Ok(left_out)
}

fn apply_to_track(picks: &TrackPicks, track: &mut MuxTrackPlan) -> Result<(), MuxError> {
    fn over<T: Clone>(pick: &Option<T>, value: &mut Option<T>) {
        if pick.is_some() {
            value.clone_from(pick);
        }
    }
    track.keep = !picks.drop;
    over(&picks.name, &mut track.name);
    over(&picks.language, &mut track.language);
    over(&picks.default, &mut track.flags.default);
    over(&picks.forced, &mut track.flags.forced);
    over(&picks.enabled, &mut track.flags.enabled);
    over(&picks.hearing_impaired, &mut track.flags.hearing_impaired);
    over(&picks.visual_impaired, &mut track.flags.visual_impaired);
    over(&picks.text_descriptions, &mut track.flags.text_descriptions);
    over(&picks.original, &mut track.flags.original);
    over(&picks.commentary, &mut track.flags.commentary);
    over(&picks.delay_ms, &mut track.delay_ms);
    over(&picks.stretch, &mut track.stretch_by);
    over(&picks.default_duration, &mut track.default_duration);
    over(&picks.character_set, &mut track.charset);
    over(&picks.cues, &mut track.cues);
    over(&picks.compression, &mut track.compression);
    for (name, value) in &picks.properties {
        if !TRACK_PROPERTIES.contains(&name.as_str()) {
            return Err(MuxError::UnknownTrackProperty { name: name.clone() });
        }
        track.properties.retain(|(known, _)| known != name);
        track.properties.push((name.clone(), value.clone()));
    }
    Ok(())
}

enum TrackKey<'a> {
    This,
    Source {
        kind: TrackType,
        language: Option<&'a str>,
        number: usize,
    },
    File,
}

impl<'a> TrackKey<'a> {
    fn parse(key: &'a str) -> Self {
        let mut parts = key.split_whitespace();
        let first = parts.next();
        if first == Some(THIS) && parts.next().is_none() {
            return Self::This;
        }
        let kind = parts.next().and_then(|kind| match kind {
            "video" => Some(TrackType::Video),
            "audio" => Some(TrackType::Audio),
            "subtitles" => Some(TrackType::Subtitles),
            _ => None,
        });
        let Some(kind) = kind.filter(|_| first == Some(SOURCE)) else {
            return Self::File;
        };
        let rest: Vec<&str> = parts.collect();
        let number = |part: &str| part.parse::<usize>().ok().filter(|number| *number > 0);
        let (language, number) = match rest[..] {
            [] => (None, 1),
            [only] => match number(only) {
                Some(number) => (None, number),
                None => (Some(only), 1),
            },
            [language, last] => match number(last) {
                Some(number) => (Some(language), number),
                None => return Self::File,
            },
            _ => return Self::File,
        };
        Self::Source {
            kind,
            language,
            number,
        }
    }
}

const fn kind_name(kind: TrackType) -> Option<&'static str> {
    match kind {
        TrackType::Video => Some("video"),
        TrackType::Audio => Some("audio"),
        TrackType::Subtitles => Some("subtitles"),
        TrackType::Buttons => None,
    }
}

fn track_of_key(key: &str, tracks: &[&MuxTrackPlan], place: PicksPlace<'_>) -> Option<usize> {
    match TrackKey::parse(key) {
        TrackKey::This => tracks
            .iter()
            .position(|track| !track.from_source && track.source_file == place.this),
        TrackKey::Source {
            kind,
            language,
            number,
        } => {
            let id = source_tracks(place.source, kind, language).nth(number - 1)?;
            tracks
                .iter()
                .position(|track| track.from_source && track.source_track_id == id)
        }
        TrackKey::File => None,
    }
}

fn source_tracks<'a>(
    source: &'a MuxSource,
    kind: TrackType,
    language: Option<&'a str>,
) -> impl Iterator<Item = u64> + 'a {
    source
        .tracks
        .iter()
        .filter(move |track| track.track_type == kind)
        .filter(move |track| {
            language.is_none_or(|prefix| has_language(track.effective_language(), prefix))
        })
        .map(|track| track.id)
}

/// Whether BCP 47 `prefix` covers `language`.
pub(super) fn has_language(language: &str, prefix: &str) -> bool {
    let (language, prefix) = (language.to_ascii_lowercase(), prefix.to_ascii_lowercase());
    language
        .strip_prefix(&prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

fn key_of(track: &MuxTrackPlan, place: PicksPlace<'_>) -> Option<String> {
    if !track.from_source {
        return (track.source_file == place.this).then(|| THIS.to_owned());
    }
    let id = track.source_track_id;
    let own = place.source.tracks.iter().find(|own| own.id == id)?;
    let kind = kind_name(own.track_type)?;
    let language = Some(own.effective_language()).filter(|language| *language != "und");
    let at = source_tracks(place.source, own.track_type, language).position(|own| own == id)?;
    let mut key = format!("{SOURCE} {kind}");
    for part in language
        .map(str::to_owned)
        .into_iter()
        .chain((at > 0).then(|| (at + 1).to_string()))
    {
        key.push(' ');
        key.push_str(&part);
    }
    Some(key)
}

/// A plan before and after its own picks, to tell which choices are new.
#[derive(Debug, Clone, Copy)]
pub struct PicksBefore<'a> {
    /// What the preset, and a series file for a `.hss`, gave.
    pub without: &'a MuxPlan,
    /// `without` with `own` applied.
    pub with: &'a MuxPlan,
    pub own: &'a MuxPicks,
}

/// `before.own` with the choices that `plan` has changed since. What the window doesn't show stays.
pub fn changed_picks(
    plan: &MuxPlan,
    before: PicksBefore<'_>,
    place: PicksPlace<'_>,
) -> Result<MuxPicks, MuxError> {
    let PicksBefore { without, with, own } = before;
    fn pick<T: PartialEq, P: Clone>(
        [now, with, without]: [&T; 3],
        own: &Option<P>,
        write: impl FnOnce(&T) -> Result<P, MuxError>,
    ) -> Result<Option<P>, MuxError> {
        if now == with {
            Ok(own.clone())
        } else if now == without {
            Ok(None)
        } else {
            write(now).map(Some)
        }
    }
    let as_pattern = |text: &str| {
        if text.is_empty() {
            return Ok(String::new());
        }
        pattern_for(text, place.tokens).ok_or_else(|| MuxError::UnknownNamePart {
            part: text.to_owned(),
        })
    };
    let output_name = |output: &PathBuf| {
        let relative = output.strip_prefix(place.folder).unwrap_or(output);
        as_pattern(
            &relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/"),
        )
    };
    let mut picks = own.clone();
    picks.output = pick(
        [&plan.output_path, &with.output_path, &without.output_path],
        &own.output,
        output_name,
    )?;
    picks.title = pick(
        [&plan.title, &with.title, &without.title],
        &own.title,
        |title| as_pattern(title.as_deref().unwrap_or_default()),
    )?;
    picks.chapters = pick(
        [
            &plan.chapters_choice,
            &with.chapters_choice,
            &without.chapters_choice,
        ],
        &own.chapters,
        |choice| Ok(*choice),
    )?;

    let key = |track: &MuxTrackPlan| key_of(track, place);
    let no_picks = TrackPicks::default();
    let mut tracks = Vec::with_capacity(plan.tracks.len());
    let mut differ = plan.tracks.len() != without.tracks.len();
    for (at, track) in plan.tracks.iter().enumerate() {
        let same = |other: &&MuxTrackPlan| {
            (other.from_source, &other.source_file, other.source_track_id)
                == (track.from_source, &track.source_file, track.source_track_id)
        };
        let shown = with.tracks.iter().find(same);
        let first = without.tracks.iter().find(same);
        let (Some(key), Some(shown), Some(first)) = (key(track), shown, first) else {
            return Err(bad_recipe(track.source_file.display()));
        };
        let own = own
            .track
            .iter()
            .find(|own| is_same_track(own, &key, shown, with, place))
            .unwrap_or(&no_picks);
        let picks = TrackPicks {
            key: if own.key.is_empty() {
                key
            } else {
                own.key.clone()
            },
            drop: !track.keep,
            name: pick(
                [&name_of(track), &name_of(shown), &name_of(first)],
                &own.name,
                |name| Ok((*name).to_owned()),
            )?,
            language: pick(
                [&track.language, &shown.language, &first.language],
                &own.language,
                |language| Ok(language.clone().unwrap_or_default()),
            )?,
            ..own.clone()
        };
        let is_plain = picks
            == TrackPicks {
                key: picks.key.clone(),
                drop: picks.drop,
                ..TrackPicks::default()
            };
        differ |= !is_plain
            || track.keep != first.keep
            || !without.tracks.get(at).is_some_and(|first| same(&first));
        tracks.push(picks);
    }
    picks.track = if differ { tracks } else { Vec::new() };
    Ok(picks)
}

fn name_of(track: &MuxTrackPlan) -> &str {
    track.name.as_deref().unwrap_or_default()
}

fn is_same_track(
    own: &TrackPicks,
    key: &str,
    shown: &MuxTrackPlan,
    with: &MuxPlan,
    place: PicksPlace<'_>,
) -> bool {
    let tracks: Vec<&MuxTrackPlan> = with.tracks.iter().collect();
    own.key == key
        || track_of_key(&own.key, &tracks, place).is_some_and(|at| std::ptr::eq(tracks[at], shown))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::recipes::{AddedSubtitle, MuxInputs, MuxPreset, build_plan_from_preset};
    use crate::mux::{SourceTrack, TrackFlags};

    fn source() -> MuxSource {
        let track = |id, track_type, language: &str| SourceTrack {
            id,
            track_type,
            codec: "any".into(),
            name: None,
            language_bcp47: Some(language.into()),
            language_legacy: None,
            flags: TrackFlags::default(),
            pixel_width: None,
            pixel_height: None,
            bytes: None,
            from_earlier_hikarisub_mux: id == 5,
        };
        MuxSource {
            supported: true,
            tracks: vec![
                track(0, TrackType::Video, "und"),
                track(1, TrackType::Audio, "ja"),
                track(2, TrackType::Audio, "ja"),
                track(3, TrackType::Audio, "en-GB"),
                track(4, TrackType::Subtitles, "en"),
                track(5, TrackType::Subtitles, "pl"),
            ],
            ..MuxSource::default()
        }
    }

    fn preset_plan(source: &MuxSource, tokens: &OutputTokens) -> MuxPlan {
        let subtitle = AddedSubtitle {
            file: Path::new("/tmp/w/subtitles.ass"),
            name: None,
            language: Some("pl"),
        };
        let inputs = MuxInputs {
            source_file: Path::new("/show/raws/ep04.mkv"),
            source,
            subtitles: &[subtitle],
            hss_chapters: None,
            tokens,
        };
        let output = PathBuf::from("/show/mux/ep04.mkv");
        build_plan_from_preset(&MuxPreset::default(), inputs, output).unwrap()
    }

    fn place<'a>(source: &'a MuxSource, tokens: &'a OutputTokens) -> PicksPlace<'a> {
        PicksPlace {
            source,
            this: Path::new("/tmp/w/subtitles.ass"),
            folder: Path::new("/show"),
            tokens,
            confined_to: None,
        }
    }

    #[test]
    fn the_choices_in_a_window_come_back_from_the_file() {
        let source = source();
        let tokens = OutputTokens {
            video: "ep04".into(),
            ..OutputTokens::default()
        };
        let place = place(&source, &tokens);
        let without = preset_plan(&source, &tokens);
        let unchanged = PicksBefore {
            without: &without,
            with: &without,
            own: &MuxPicks::default(),
        };
        let none = changed_picks(&without, unchanged, place).unwrap();
        assert_eq!(none, MuxPicks::default());

        let mut plan = without.clone();
        plan.title = Some("Odcinek 4".into());
        plan.output_path = "/show/done/ep04 PL.mkv".into();
        plan.tracks[2].name = Some("Commentary".into());
        plan.tracks[4].keep = false;
        plan.tracks[5].keep = true;
        let picks = changed_picks(&plan, unchanged, place).unwrap();
        let keys: Vec<&str> = picks.track.iter().map(|track| track.key.as_str()).collect();
        let expected = [
            "source video",
            "source audio ja",
            "source audio ja 2",
            "source audio en-GB",
            "source subtitles en",
            "source subtitles pl",
            "this",
        ];
        assert_eq!(keys, expected);
        assert_eq!(picks.output.as_deref(), Some("done/{video} PL.mkv"));

        let written = toml::to_string(&picks).unwrap();
        let mut read: MuxPicks = toml::from_str(&written).unwrap();
        assert_eq!(read, picks);
        let mut again = without.clone();
        let left_out = apply_picks(&read, place, &mut again).unwrap();
        assert_eq!((again.clone(), left_out), (plan, PicksLeftOut::default()));

        read.track[2].delay_ms = Some(-40);
        read.track[2].name = Some("Old".into());
        let mut with = without.clone();
        apply_picks(&read, place, &mut with).unwrap();
        let mut plan = with.clone();
        plan.tracks[2].name = None;
        plan.title.clone_from(&without.title);
        let before = PicksBefore {
            without: &without,
            with: &with,
            own: &read,
        };
        let picks = changed_picks(&plan, before, place).unwrap();
        assert_eq!((&picks.title, &picks.track[2].name), (&None, &None));
        assert_eq!(picks.track[2].delay_ms, Some(-40));
        plan.title = Some("{4}".into());
        assert!(changed_picks(&plan, before, place).is_err());
    }

    #[test]
    fn picks_order_the_tracks_and_name_the_ones_that_are_gone() {
        let source = source();
        let tokens = OutputTokens::default();
        let mut plan = preset_plan(&source, &tokens);
        let pick = |key: &str| TrackPicks {
            key: key.into(),
            ..TrackPicks::default()
        };
        let gone = ["source audio de", "source audio ja 3", "extra/more.mka#1"];
        let here = ["source audio en", "this"];
        let picks = MuxPicks {
            track: here.into_iter().chain(gone).map(pick).collect(),
            ..MuxPicks::default()
        };
        let left_out = apply_picks(&picks, place(&source, &tokens), &mut plan).unwrap();
        assert_eq!(left_out.unmatched, gone);
        let order: Vec<_> = plan
            .tracks
            .iter()
            .map(|track| (track.from_source, track.source_track_id))
            .collect();
        let rest = [0, 1, 2, 4, 5].map(|id| (true, id));
        assert_eq!(order[..2], [(true, 3), (false, 0)]);
        assert_eq!(order[2..], rest);
    }

    #[test]
    fn untrusted_picks_add_no_options_and_use_no_file_outside_their_folder() {
        let source = source();
        let tokens = OutputTokens::default();
        let folder = std::env::temp_dir().join(format!("hikari-picks-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut plan = preset_plan(&source, &tokens);
        let before = plan.clone();
        let picks = MuxPicks {
            output: Some("../elsewhere.mkv".into()),
            options: Some("--no-cues".into()),
            segment_info: Some("../info.xml".into()),
            track: vec![TrackPicks {
                key: "source video".into(),
                options: Some("--no-chapters".into()),
                tags: Some("/etc/passwd".into()),
                ..TrackPicks::default()
            }],
            ..MuxPicks::default()
        };
        let confined = PicksPlace {
            folder: &folder,
            confined_to: Some(&folder),
            ..place(&source, &tokens)
        };
        let left_out = apply_picks(&picks, confined, &mut plan).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(plan, before);
        let all = PicksLeftOut {
            unmatched: Vec::new(),
            options: true,
            output: true,
            files: true,
        };
        assert_eq!(left_out, all);
    }
}
