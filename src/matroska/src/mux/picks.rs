use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mux::error::refuse_redirected_messages;
use crate::mux::presets::{Expand, NamePatterns, stays_inside};
use crate::mux::recipes::{TRACK_PROPERTIES, bad_recipe, join_shell_options, split_shell_options};
use crate::mux::{
    AddedFile, ChapterSourceChoice, MuxAttachmentPlan, MuxError, MuxPlan, MuxSource, MuxTrackPlan,
    OutputTokens, SourceAttachmentPlan, TrackFlags, TrackType, expand_output_pattern, expand_title,
    font_mime_type,
};

const THIS: &str = "this";
const SOURCE: &str = "source";
const TRACK: &str = "track";
const ATTACHMENT: &str = "attachment";

/// The choices made for one file's mux: a `.hss`'s `[mux]` blocks, or a `.ass`'s
/// `[mux.files."<path>"]` table. What it leaves out comes from the preset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct MuxPicks {
    pub source: Option<String>,
    /// The files that go on where the source video ends.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub append: Vec<String>,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachment: Vec<AttachmentPicks>,
}

/// An attachment of the output, by its name there. Without a `file` it is one of the video's or a
/// font that the subtitles use, which is kept unless `drop` is set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct AttachmentPicks {
    pub name: String,
    #[serde(skip_serializing_if = "is_off")]
    pub drop: bool,
    pub file: Option<String>,
    pub sha256: Option<String>,
    pub mime: Option<String>,
    pub description: Option<String>,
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
    /// The other files that were read for the mux.
    pub added: &'a [AddedFile],
    pub attached: &'a [AttachedFile],
    /// Set for picks that aren't trusted: they add no options, and use no file outside it.
    pub confined_to: Option<&'a Path>,
}

impl PicksPlace<'_> {
    fn file(&self, named: &str) -> PathBuf {
        named_file(self.folder, named)
    }

    fn added(&self, named: &str) -> Option<&AddedFile> {
        let file = without_detours(&self.file(named));
        let mut added = self.added.iter();
        added.find(|added| without_detours(&added.file) == file)
    }
}

/// The path without its `.` and `..`, found without looking at the disk.
fn without_detours(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        let goes_up = part == Component::ParentDir;
        let has_parent = matches!(plain.components().next_back(), Some(Component::Normal(_)));
        if goes_up && has_parent {
            plain.pop();
        } else if part != Component::CurDir {
            plain.push(part);
        }
    }
    plain
}

/// The file that picks name from `folder`, with either system's separators.
pub fn named_file(folder: &Path, named: &str) -> PathBuf {
    folder.join(named.replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR))
}

/// A file that picks attach, as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedFile {
    pub file: PathBuf,
    pub sha256: String,
}

/// The picks that the plan doesn't have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PicksLeftOut {
    /// The keys of tracks that aren't there.
    pub unmatched: Vec<String>,
    pub options: bool,
    pub output: bool,
    pub files: bool,
    /// The names of attachments whose files are missing or have changed.
    pub attachments: Vec<String>,
    /// Track fields that this version doesn't know.
    pub fields: Vec<String>,
    /// Name parts of the output and the title that this version doesn't know.
    pub name_parts: Vec<String>,
}

impl PicksLeftOut {
    pub fn and(mut self, other: Self) -> Self {
        self.unmatched.extend(other.unmatched);
        self.attachments.extend(other.attachments);
        self.fields.extend(other.fields);
        self.name_parts.extend(other.name_parts);
        self.options |= other.options;
        self.output |= other.output;
        self.files |= other.files;
        self
    }
}

impl MuxPicks {
    /// The other files whose tracks these picks name, as they name them.
    pub fn files(&self) -> BTreeSet<&str> {
        let keys = self.track.iter().map(|track| TrackKey::parse(&track.key));
        keys.filter_map(|key| match key {
            TrackKey::File { file, .. } => Some(file),
            _ => None,
        })
        .collect()
    }

    /// Every file that these picks read besides the video, as they name it.
    pub fn read_files(&self) -> BTreeSet<&str> {
        let of_tracks = self.track.iter();
        let of_tracks = of_tracks.flat_map(|track| [&track.timestamps, &track.tags]);
        let attached = self.attachment.iter().map(|picks| &picks.file);
        let others = of_tracks.chain(attached);
        let others = others.chain([&self.global_tags, &self.segment_info]);
        let mut files = self.files();
        files.extend(others.filter_map(|file| file.as_deref()));
        files
    }

    /// Whether it sets more than a file's source, output, title and chapters, and its tracks' names,
    /// languages and places.
    pub fn sets_more_than_the_basics(&self) -> bool {
        let basics = |track: &TrackPicks| TrackPicks {
            key: track.key.clone(),
            drop: track.drop,
            name: track.name.clone(),
            language: track.language.clone(),
            ..TrackPicks::default()
        };
        *self
            != Self {
                source: self.source.clone(),
                output: self.output.clone(),
                title: self.title.clone(),
                chapters: self.chapters,
                track: self.track.iter().map(basics).collect(),
                ..Self::default()
            }
    }

    /// These picks as `old`, their table until now, with the keys this version doesn't know.
    pub fn over_table(&self, old: &toml::Table) -> Result<toml::Table, MuxError> {
        let table = |value: Result<toml::Table, toml::ser::Error>| value.map_err(bad_recipe);
        let before: Self = old.clone().try_into().map_err(bad_recipe)?;
        let mut now = table(toml::Table::try_from(self))?;
        let same_key = |a: &TrackPicks, b: &TrackPicks| a.key == b.key;
        let tracks = items_over(old.get(TRACK), &before.track, &self.track, same_key)?;
        let same_name = |a: &AttachmentPicks, b: &AttachmentPicks| a.name == b.name;
        let attachments = items_over(
            old.get(ATTACHMENT),
            &before.attachment,
            &self.attachment,
            same_name,
        )?;
        for (key, items) in [(TRACK, tracks), (ATTACHMENT, attachments)] {
            if !items.is_empty() {
                now.insert(key.to_owned(), toml::Value::Array(items));
            }
        }
        Ok(table_over(
            old,
            &table(toml::Table::try_from(&before))?,
            now,
        ))
    }
}

/// `now` with the keys of `old` that aren't in `before`, which is `old` as this version reads it.
fn table_over(old: &toml::Table, before: &toml::Table, now: toml::Table) -> toml::Table {
    let mut new = old.clone();
    new.retain(|key, _| now.contains_key(key) || !before.contains_key(key));
    new.extend(now);
    new
}

/// [`table_over`] for each of `now`, with the first of `before` that is the same and not used yet.
fn items_over<T: Serialize>(
    old: Option<&toml::Value>,
    before: &[T],
    now: &[T],
    is_same: impl Fn(&T, &T) -> bool,
) -> Result<Vec<toml::Value>, MuxError> {
    let table = |item: &T| toml::Table::try_from(item).map_err(bad_recipe);
    let old = old.and_then(toml::Value::as_array).into_iter().flatten();
    let old = old.filter_map(toml::Value::as_table).zip(before);
    let mut old: Vec<Option<(&toml::Table, &T)>> = old.map(Some).collect();
    let items = now.iter().map(|item| {
        let same = |old: &&mut Option<(&toml::Table, &T)>| {
            old.is_some_and(|(_, before)| is_same(before, item))
        };
        let own = old.iter_mut().find(same).and_then(Option::take);
        Ok(toml::Value::Table(match own {
            Some((old, before)) => table_over(old, &table(before)?, table(item)?),
            None => table(item)?,
        }))
    });
    items.collect()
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
        let file = place.file(file.as_deref()?);
        let allowed = place
            .confined_to
            .is_none_or(|folder| stays_inside(&file, folder));
        left_out.files |= !allowed;
        allowed.then_some(file)
    };

    let mut expanded = |pattern: &Option<String>, expand: Expand| {
        let pattern = pattern.as_deref();
        match pattern.map(|pattern| expand(pattern, place.tokens)) {
            Some(Err(MuxError::UnknownNamePart { part })) => {
                left_out.name_parts.push(format!("{{{part}}}"));
                Ok(None)
            }
            expanded => expanded.transpose(),
        }
    };
    let output = expanded(&picks.output, expand_output_pattern)?;
    let title = expanded(&picks.title, expand_title)?;
    if let Some(output) = output {
        let output = place.file(&output);
        let allowed = place
            .confined_to
            .is_none_or(|folder| stays_inside(&output, folder));
        left_out.output = !allowed;
        if allowed {
            plan.output_path = output;
        }
    }
    if let Some(title) = title {
        plan.title = Some(title).filter(|title| !title.is_empty());
    }
    plan.chapters_choice = ChapterSourceChoice::first_available(
        picks.chapters.or(Some(plan.chapters_choice)),
        plan.chapters_file.is_some(),
        place.source.chapter_count > 0,
    );
    plan.legacy_font_types |= picks.legacy_font_types;
    plan.subset_fonts |= picks.subset_fonts;
    if !picks.append.is_empty() {
        let named = picks.append.iter().filter(|file| !file.trim().is_empty());
        let named = named.cloned().map(Some);
        let appended = named.filter_map(|file| allowed_file(&file, &mut left_out));
        plan.appended = appended.collect();
    }
    let tags = allowed_file(&picks.global_tags, &mut left_out);
    plan.global_tags_file = tags.or(plan.global_tags_file.take());
    let info = allowed_file(&picks.segment_info, &mut left_out);
    plan.segment_info_file = info.or(plan.segment_info_file.take());
    if let Some(split) = &picks.split {
        plan.split = Some(split.clone()).filter(|split| !split.trim().is_empty());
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
    let mut picked = Vec::with_capacity(picks.track.len());
    for (picks, at) in picks.track.iter().zip(keys) {
        let Some(mut track) = at.and_then(|at| rest[at].take()) else {
            let is_outside = |folder| match TrackKey::parse(&picks.key) {
                TrackKey::File { file, .. } => !stays_inside(&place.file(file), folder),
                _ => false,
            };
            if place.confined_to.is_some_and(is_outside) {
                left_out.files = true;
            } else {
                left_out.unmatched.push(picks.key.clone());
            }
            continue;
        };
        let options = allowed_options(&picks.options, &mut left_out)?;
        apply_to_track(picks, &mut track, &mut left_out.fields);
        track.additional_options.extend(options);
        let timestamps = allowed_file(&picks.timestamps, &mut left_out);
        track.timestamps_file = timestamps.or(track.timestamps_file.take());
        let tags = allowed_file(&picks.tags, &mut left_out);
        track.tags_file = tags.or(track.tags_file.take());
        picked.push(track);
    }
    let is_source_av = |track: &MuxTrackPlan| {
        track.from_source && matches!(track.track_type, TrackType::Video | TrackType::Audio)
    };
    if picked.iter().any(is_source_av) {
        plan.tracks.extend(picked);
        plan.tracks.extend(rest.into_iter().flatten());
    } else {
        let (source_av, other): (Vec<_>, Vec<_>) =
            rest.into_iter().flatten().partition(is_source_av);
        plan.tracks.extend(source_av);
        plan.tracks.extend(picked);
        plan.tracks.extend(other);
    }

    for picks in &picks.attachment {
        plan.attachments.retain(|before| before.name != picks.name);
        let in_sources = plan.source_attachments.iter_mut();
        let in_sources = in_sources.filter(|attachment| attachment.name == picks.name);
        if picks.file.is_none() || picks.drop {
            in_sources.for_each(|attachment| attachment.keep = !picks.drop);
            continue;
        }
        let Some(path) = allowed_file(&picks.file, &mut left_out) else {
            continue;
        };
        let wanted = picks.sha256.as_ref();
        let is_it = |attached: &AttachedFile| {
            attached.file == path && wanted.is_none_or(|sha256| *sha256 == attached.sha256)
        };
        if !place.attached.iter().any(is_it) {
            left_out.attachments.push(picks.name.clone());
            continue;
        }
        in_sources.for_each(|attachment| attachment.keep = false);
        let mime = picks.mime.clone();
        plan.attachments.push(MuxAttachmentPlan {
            path,
            mime_type: mime.unwrap_or_else(|| mime_type_of(&picks.name).to_owned()),
            name: picks.name.clone(),
            description: picks.description.clone(),
            keep: true,
            is_font: false,
        });
    }
    Ok(left_out)
}

fn apply_to_track(picks: &TrackPicks, track: &mut MuxTrackPlan, unknown: &mut Vec<String>) {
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
        let known = name.replace("color", "colour");
        if TRACK_PROPERTIES.contains(&known.as_str()) {
            track.properties.retain(|(other, _)| *other != known);
            track.properties.push((known, value.clone()));
        } else {
            unknown.push(name.clone());
        }
    }
}

enum TrackKey<'a> {
    This,
    Source {
        kind: TrackType,
        language: Option<&'a str>,
        number: usize,
    },
    File {
        file: &'a str,
        number: usize,
    },
}

impl<'a> TrackKey<'a> {
    fn parse(key: &'a str) -> Self {
        let numbered = key.rsplit_once('#').and_then(|(file, number)| {
            let number = number.parse().ok().filter(|number| *number > 0)?;
            Some(Self::File { file, number })
        });
        let file = numbered.unwrap_or(Self::File {
            file: key,
            number: 1,
        });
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
            return file;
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
                None => return file,
            },
            _ => return file,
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
        TrackKey::File { file, number } => {
            let added = place.added(file)?;
            let id = added.source.tracks.get(number - 1)?.id;
            tracks.iter().position(|track| {
                !track.from_source
                    && track.source_file == added.muxed
                    && track.source_track_id == id
            })
        }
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

fn key_of(
    track: &MuxTrackPlan,
    place: PicksPlace<'_>,
    relative: &impl Fn(&Path) -> Option<String>,
) -> Option<String> {
    if !track.from_source {
        if track.source_file == place.this {
            return Some(THIS.to_owned());
        }
        let mut added = place.added.iter();
        let added = added.find(|added| added.muxed == track.source_file)?;
        let mut tracks = added.source.tracks.iter();
        let at = tracks.position(|own| own.id == track.source_track_id)?;
        let mut key = relative(&added.file)?;
        if !matches!(TrackKey::parse(&key), TrackKey::File { .. }) {
            key.insert_str(0, "./");
        }
        if added.source.tracks.len() > 1 || key.contains('#') {
            key.push_str(&format!("#{}", at + 1));
        }
        return Some(key);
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
    /// What the preset a file starts with, and a series file for a `.hss`, gives.
    pub without: &'a MuxPlan,
    /// `without` with `own` applied.
    pub with: &'a MuxPlan,
    pub own: &'a MuxPicks,
    pub names: &'a NamePatterns,
    /// The fonts that the font check found, by name, and whether the user keeps one or leaves it
    /// out against the check.
    pub fonts: &'a [(String, Option<bool>)],
}

/// `before.own` with the choices that `plan` has changed since. What the window doesn't show stays,
/// and so do the picks of tracks that aren't there. `relative` gives an output's path from the
/// file's folder; one that has none, or that would be read as a pattern, isn't kept.
pub fn changed_picks(
    plan: &MuxPlan,
    before: PicksBefore<'_>,
    place: PicksPlace<'_>,
    relative: impl Fn(&Path) -> Option<String>,
) -> Result<MuxPicks, MuxError> {
    let PicksBefore {
        without,
        with,
        own,
        names,
        ..
    } = before;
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
    let mut picks = own.clone();
    picks.output = if plan.output_path == with.output_path {
        own.output.clone()
    } else if plan.output_path == without.output_path {
        None
    } else {
        relative(&plan.output_path).and_then(|output| names.of_output(&output, place.tokens))
    };
    let options = [
        &plan.additional_options,
        &with.additional_options,
        &without.additional_options,
    ];
    picks.options = pick(options, &own.options, |options| {
        Ok(join_shell_options(options))
    })?;
    let named = |file: &Option<PathBuf>| match file {
        Some(file) => relative(file)
            .map(Some)
            .ok_or_else(|| MuxError::NotNameable { file: file.clone() }),
        None => Ok(None),
    };
    let named_pick = |files: [&Option<PathBuf>; 3], own: &Option<String>| {
        let pick = pick(files, &own.clone().map(Some), named)?;
        Ok::<_, MuxError>(pick.flatten())
    };
    picks.global_tags = named_pick(
        [
            &plan.global_tags_file,
            &with.global_tags_file,
            &without.global_tags_file,
        ],
        &own.global_tags,
    )?;
    picks.segment_info = named_pick(
        [
            &plan.segment_info_file,
            &with.segment_info_file,
            &without.segment_info_file,
        ],
        &own.segment_info,
    )?;
    let appended = [&plan.appended, &with.appended, &without.appended];
    let own_appended = Some(own.append.clone());
    let appended = pick(appended, &own_appended, |files| {
        if files.is_empty() {
            return Ok(vec![String::new()]);
        }
        let name = |file: &PathBuf| {
            relative(file).ok_or_else(|| MuxError::NotNameable { file: file.clone() })
        };
        files.iter().map(name).collect()
    })?;
    picks.append = appended.unwrap_or_default();
    picks.split = pick(
        [&plan.split, &with.split, &without.split],
        &own.split,
        |split| Ok(split.clone().unwrap_or_default()),
    )?;
    picks.legacy_font_types |= plan.legacy_font_types && !with.legacy_font_types;
    picks.subset_fonts |= plan.subset_fonts && !with.subset_fonts;
    picks.title = pick(
        [&plan.title, &with.title, &without.title],
        &own.title,
        |title| match title.as_deref().unwrap_or_default() {
            "" => Ok(String::new()),
            title => {
                let pattern = names.of_title(title, place.tokens);
                pattern.ok_or_else(|| MuxError::UnknownNamePart {
                    part: title.to_owned(),
                })
            }
        },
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

    picks.attachment = changed_attachments(plan, before, place, &relative)?;

    if shows_same_tracks(plan, with, place) {
        return Ok(picks);
    }
    let no_picks = TrackPicks::default();
    let mut tracks = Vec::with_capacity(plan.tracks.len());
    let first_order: Vec<_> = without
        .tracks
        .iter()
        .filter(|track| track.from_source || track.source_file == place.this)
        .map(place_of)
        .collect();
    let mut differ = false;
    for track in &plan.tracks {
        if track.from_source && track.track_type == TrackType::Buttons {
            continue;
        }
        let same = |other: &&MuxTrackPlan| place_of(other) == place_of(track);
        let of_added = place
            .added
            .iter()
            .filter(|_| !track.from_source)
            .flat_map(AddedFile::tracks)
            .find(|added| same(&added));
        let find = |plan: &'_ MuxPlan| plan.tracks.iter().find(same).cloned();
        let shown = find(with).or_else(|| of_added.clone());
        let first = find(without).or(of_added);
        let (Some(shown), Some(first)) = (shown, first) else {
            return Err(bad_recipe(track.source_file.display()));
        };
        let key = key_of(track, place, &relative).ok_or_else(|| MuxError::NotNameable {
            file: track.source_file.clone(),
        })?;
        let own = own
            .track
            .iter()
            .find(|own| is_same_track(own, &key, track, with, place));
        let is_added = !track.from_source && track.source_file != place.this;
        if is_added && !track.keep && own.is_none() {
            continue;
        }
        let own = own.unwrap_or(&no_picks);
        let flag = |of: fn(&TrackFlags) -> Option<bool>, own: Option<bool>| {
            let [now, with, without] = [track, &shown, &first].map(|track| of(&track.flags));
            match now {
                None => own,
                _ if now == with => own,
                _ if now == without => None,
                _ => now,
            }
        };
        fn value<T: Clone + PartialEq>(
            of: fn(&MuxTrackPlan) -> &Option<T>,
            [now, with, without]: [&MuxTrackPlan; 3],
            own: &Option<T>,
        ) -> Option<T> {
            let now = of(now);
            if now == of(with) {
                own.clone()
            } else if now == of(without) {
                None
            } else {
                now.clone()
            }
        }
        let of = [track, &shown, &first];
        let picks = TrackPicks {
            default: flag(|flags| flags.default, own.default),
            forced: flag(|flags| flags.forced, own.forced),
            enabled: flag(|flags| flags.enabled, own.enabled),
            hearing_impaired: flag(|flags| flags.hearing_impaired, own.hearing_impaired),
            visual_impaired: flag(|flags| flags.visual_impaired, own.visual_impaired),
            text_descriptions: flag(|flags| flags.text_descriptions, own.text_descriptions),
            original: flag(|flags| flags.original, own.original),
            commentary: flag(|flags| flags.commentary, own.commentary),
            key: if own.key.is_empty() {
                key
            } else {
                own.key.clone()
            },
            drop: !track.keep,
            name: pick(
                [&name_of(track), &name_of(&shown), &name_of(&first)],
                &own.name,
                |name| Ok((*name).to_owned()),
            )?,
            language: pick(
                [&track.language, &shown.language, &first.language],
                &own.language,
                |language| Ok(language.clone().unwrap_or_default()),
            )?,
            delay_ms: value(|track| &track.delay_ms, of, &own.delay_ms),
            stretch: value(|track| &track.stretch_by, of, &own.stretch),
            default_duration: value(|track| &track.default_duration, of, &own.default_duration),
            character_set: value(|track| &track.charset, of, &own.character_set),
            cues: value(|track| &track.cues, of, &own.cues),
            compression: value(|track| &track.compression, of, &own.compression),
            timestamps: named_pick(of.map(|track| &track.timestamps_file), &own.timestamps)?,
            tags: named_pick(of.map(|track| &track.tags_file), &own.tags)?,
            options: pick(
                of.map(|track| &track.additional_options),
                &own.options,
                |options| {
                    let own = options.strip_prefix(first.additional_options.as_slice());
                    Ok(join_shell_options(own.unwrap_or(options)))
                },
            )?,
            properties: changed_properties(of, &own.properties),
        };
        let is_plain = picks
            == TrackPicks {
                key: picks.key.clone(),
                drop: picks.drop,
                ..TrackPicks::default()
            };
        differ |= !is_plain
            || track.keep != first.keep
            || first_order.get(tracks.len()) != Some(&place_of(track));
        tracks.push(picks);
    }
    if differ || !own.track.is_empty() {
        picks.track = with_the_ones_left(tracks, &own.track);
    }
    Ok(picks)
}

/// Complete reusable recipe choices for `plan`, omitting `source` so each episode keeps its own video.
pub fn export_picks(
    plan: &MuxPlan,
    before: PicksBefore<'_>,
    place: PicksPlace<'_>,
    relative: impl Fn(&Path) -> Option<String>,
) -> Result<MuxPicks, MuxError> {
    let PicksBefore { without, names, .. } = before;
    let output =
        relative(&plan.output_path).and_then(|output| names.of_output(&output, place.tokens));
    let title = plan
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .and_then(|title| names.of_title(title, place.tokens));
    let named = |file: &Option<PathBuf>| match file {
        Some(file) => relative(file)
            .map(Some)
            .ok_or_else(|| MuxError::NotNameable { file: file.clone() }),
        None => Ok(None),
    };
    let append = plan
        .appended
        .iter()
        .map(|file| relative(file).ok_or_else(|| MuxError::NotNameable { file: file.clone() }))
        .collect::<Result<Vec<_>, _>>()?;
    let options =
        (!plan.additional_options.is_empty()).then(|| join_shell_options(&plan.additional_options));
    let attachment = changed_attachments(plan, before, place, &relative)?;

    let mut tracks = Vec::with_capacity(plan.tracks.len());
    for track in &plan.tracks {
        if track.from_source && track.track_type == TrackType::Buttons {
            continue;
        }
        let is_added = !track.from_source && track.source_file != place.this;
        if is_added && !track.keep {
            continue;
        }
        let same = |other: &&MuxTrackPlan| place_of(other) == place_of(track);
        let first = without
            .tracks
            .iter()
            .find(same)
            .cloned()
            .or_else(|| {
                place
                    .added
                    .iter()
                    .filter(|_| !track.from_source)
                    .flat_map(AddedFile::tracks)
                    .find(|added| same(&added))
            })
            .unwrap_or_else(|| track.clone());
        let key = key_of(track, place, &relative).ok_or_else(|| MuxError::NotNameable {
            file: track.source_file.clone(),
        })?;
        let flag = |of: fn(&TrackFlags) -> Option<bool>, emit_value: bool| {
            let now = of(&track.flags);
            let was = of(&first.flags);
            if now == Some(emit_value) || now != was {
                now
            } else {
                None
            }
        };
        let properties: BTreeMap<String, String> = track
            .properties
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        tracks.push(TrackPicks {
            key,
            drop: !track.keep,
            name: track.name.clone().filter(|name| !name.is_empty()),
            language: track.language.clone().filter(|language| {
                !language.is_empty()
                    && (language != "und" || first.language.as_deref() != Some("und"))
            }),
            default: flag(|flags| flags.default, true),
            forced: flag(|flags| flags.forced, true),
            enabled: flag(|flags| flags.enabled, false),
            hearing_impaired: flag(|flags| flags.hearing_impaired, true),
            visual_impaired: flag(|flags| flags.visual_impaired, true),
            text_descriptions: flag(|flags| flags.text_descriptions, true),
            original: flag(|flags| flags.original, true),
            commentary: flag(|flags| flags.commentary, true),
            delay_ms: track.delay_ms,
            stretch: track.stretch_by.clone(),
            default_duration: track.default_duration.clone(),
            timestamps: named(&track.timestamps_file)?,
            character_set: track.charset.clone(),
            cues: track.cues.clone(),
            compression: track.compression.clone(),
            tags: named(&track.tags_file)?,
            options: (!track.additional_options.is_empty())
                .then(|| join_shell_options(&track.additional_options)),
            properties,
        });
    }

    Ok(MuxPicks {
        source: None,
        append,
        output,
        title,
        chapters: Some(plan.chapters_choice),
        legacy_font_types: plan.legacy_font_types,
        subset_fonts: plan.subset_fonts,
        global_tags: named(&plan.global_tags_file)?,
        segment_info: named(&plan.segment_info_file)?,
        split: plan.split.clone().filter(|split| !split.trim().is_empty()),
        options,
        track: tracks,
        attachment,
    })
}

fn changed_properties(
    [now, with, without]: [&MuxTrackPlan; 3],
    own: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let value = |track: &MuxTrackPlan, name: &str| {
        let mut all = track.properties.iter();
        all.find(|(other, _)| other == name)
            .map(|(_, value)| value.clone())
    };
    let mut picks = own.clone();
    for name in TRACK_PROPERTIES {
        let now = value(now, name);
        if now == value(with, name) {
            continue;
        }
        picks.retain(|own, _| own.replace("color", "colour") != name);
        if let Some(now) = now.clone().filter(|_| now != value(without, name)) {
            picks.insert(name.to_owned(), now);
        }
    }
    picks
}

fn changed_attachments(
    plan: &MuxPlan,
    before: PicksBefore<'_>,
    place: PicksPlace<'_>,
    relative: impl Fn(&Path) -> Option<String>,
) -> Result<Vec<AttachmentPicks>, MuxError> {
    let PicksBefore {
        without,
        with,
        own,
        fonts,
        ..
    } = before;
    let mut picks = own.attachment.clone();
    let added = |plan: &'_ MuxPlan| {
        let added = plan.attachments.iter().filter(|added| !added.is_font);
        added.cloned().collect::<Vec<_>>()
    };
    let (now, old) = (added(plan), added(with));
    let is_of = |picks: &AttachmentPicks, path: &Path| {
        let file = picks.file.as_deref();
        file.is_some_and(|file| place.file(file) == path)
    };
    for gone in &old {
        if now.iter().any(|now| now.path == gone.path) {
            continue;
        }
        picks.retain(|picks| !is_of(picks, &gone.path));
        if added(without).iter().any(|series| series.name == gone.name) {
            keep_attachment(&mut picks, &gone.name, false, None);
        }
    }
    for new in now.iter().filter(|new| !old.contains(new)) {
        let file = relative(&new.path).ok_or_else(|| MuxError::NotNameable {
            file: new.path.clone(),
        })?;
        let mut attached = place.attached.iter().rev();
        let attached = attached.find(|attached| attached.file == new.path);
        let changed = AttachmentPicks {
            name: new.name.clone(),
            drop: false,
            file: Some(file),
            sha256: attached.map(|attached| attached.sha256.clone()),
            mime: Some(new.mime_type.clone()).filter(|mime| mime != mime_type_of(&new.name)),
            description: new.description.clone().filter(|text| !text.is_empty()),
        };
        match picks.iter_mut().find(|picks| is_of(picks, &new.path)) {
            Some(picks) => *picks = changed,
            None => picks.push(changed),
        }
    }
    let kept_in = |plan: &MuxPlan, attachment: &SourceAttachmentPlan| {
        let mut all = plan.source_attachments.iter();
        all.find(|other| other.id == attachment.id && other.source_file == attachment.source_file)
            .is_some_and(|other| other.keep)
    };
    for attachment in &plan.source_attachments {
        let name = &attachment.name;
        let is_elsewhere = fonts.iter().any(|(font, _)| font == name)
            || now.iter().any(|added| added.name == *name);
        if !is_elsewhere && attachment.keep != kept_in(with, attachment) {
            let first = kept_in(without, attachment);
            keep_attachment(&mut picks, name, attachment.keep, Some(first));
        }
    }
    let names: BTreeSet<&String> = fonts.iter().map(|(name, _)| name).collect();
    for name in names {
        let of_name = fonts.iter().filter(|(font, _)| font == name);
        match of_name.filter_map(|(_, keep)| *keep).next() {
            Some(keep) => keep_attachment(&mut picks, name, keep, None),
            None => keep_attachment(&mut picks, name, true, Some(true)),
        }
    }
    Ok(picks)
}

/// Says that the attachment called `name` is kept or left out, unless that is so `without` it.
fn keep_attachment(
    picks: &mut Vec<AttachmentPicks>,
    name: &str,
    keep: bool,
    without: Option<bool>,
) {
    let plain = AttachmentPicks {
        name: name.to_owned(),
        ..AttachmentPicks::default()
    };
    let own = picks
        .iter()
        .position(|picks| picks.name == name && picks.file.is_none());
    if without == Some(keep) {
        if let Some(own) = own {
            picks[own].drop = false;
            if picks[own] == plain {
                picks.remove(own);
            }
        }
        return;
    }
    match own {
        Some(own) => picks[own].drop = !keep,
        None => picks.push(AttachmentPicks {
            drop: !keep,
            ..plain
        }),
    }
}

/// `name`, numbered when it is one of `taken`, which are in lower case. Players that write
/// attachments to a folder would lose one of two files with one name.
pub fn free_name(name: &str, taken: &BTreeSet<String>) -> String {
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) => (stem, format!(".{ending}")),
        None => (name, String::new()),
    };
    let numbered = (2..).map(|number| format!("{stem} ({number}){ending}"));
    std::iter::once(name.to_owned())
        .chain(numbered)
        .find(|name| !taken.contains(&name.to_lowercase()))
        .unwrap_or_default()
}

/// The MIME type of an attachment that names none, by the ending of its name.
pub fn mime_type_of(name: &str) -> &'static str {
    let ending = Path::new(name).extension().unwrap_or_default();
    match ending.to_ascii_lowercase().to_str().unwrap_or_default() {
        "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2" => font_mime_type(name, false),
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "txt" | "nfo" => "text/plain",
        "xml" => "text/xml",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn place_of(track: &MuxTrackPlan) -> (bool, &Path, u64) {
    (track.from_source, &track.source_file, track.source_track_id)
}

fn shows_same_tracks(plan: &MuxPlan, with: &MuxPlan, place: PicksPlace<'_>) -> bool {
    let is_shown =
        |track: &&MuxTrackPlan| track.keep || track.from_source || track.source_file == place.this;
    let shown = |plan: &MuxPlan| -> Vec<MuxTrackPlan> {
        let tracks = plan.tracks.iter().filter(is_shown).cloned();
        tracks
            .map(|mut track| {
                track.name = track.name.filter(|name| !name.is_empty());
                track
            })
            .collect()
    };
    shown(plan) == shown(with)
}

/// Puts each of `own` that `tracks` lacks behind the one it follows there. Two of `own` may have
/// the same key.
fn with_the_ones_left(tracks: Vec<TrackPicks>, own: &[TrackPicks]) -> Vec<TrackPicks> {
    let mut tracks: Vec<(TrackPicks, bool)> =
        tracks.into_iter().map(|track| (track, false)).collect();
    let mut after = 0;
    for own in own {
        let is_it = |(track, is_found): &(TrackPicks, bool)| !is_found && track.key == own.key;
        after = match tracks.iter().position(is_it) {
            Some(at) => {
                tracks[at].1 = true;
                at + 1
            }
            None => {
                tracks.insert(after, (own.clone(), true));
                after + 1
            }
        };
    }
    tracks.into_iter().map(|(track, _)| track).collect()
}

fn name_of(track: &MuxTrackPlan) -> &str {
    track.name.as_deref().unwrap_or_default()
}

fn is_same_track(
    own: &TrackPicks,
    key: &str,
    track: &MuxTrackPlan,
    with: &MuxPlan,
    place: PicksPlace<'_>,
) -> bool {
    let tracks: Vec<&MuxTrackPlan> = with.tracks.iter().collect();
    own.key == key
        || track_of_key(&own.key, &tracks, place)
            .is_some_and(|at| place_of(tracks[at]) == place_of(track))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mux::recipes::{AddedSubtitle, MuxInputs, MuxPreset, build_plan_from_preset};
    use crate::mux::{SourceAttachment, SourceTrack};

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
            minimum_timestamp_ns: None,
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
            added: &[],
            attached: &[],
            confined_to: None,
        }
    }

    fn in_show(file: &Path) -> Option<String> {
        let relative = file.strip_prefix("/show").ok()?;
        Some(relative.to_string_lossy().into_owned())
    }

    #[test]
    fn a_mux_with_nothing_changed_keeps_the_picks_and_one_change_keeps_the_ones_not_found() {
        let source = source();
        let tokens = OutputTokens::default();
        let without = preset_plan(&source, &tokens);
        let track = |key: &str, name: Option<&str>| TrackPicks {
            key: key.into(),
            name: name.map(str::to_owned),
            ..TrackPicks::default()
        };
        let mut own = MuxPicks {
            split: Some("size:4G".into()),
            title: Some("{show} 4".into()),
            track: vec![
                track("extra/more.mka#1", Some("More")),
                track("source audio ja", Some("Japanese")),
                track("source audio ja", Some("Commentary")),
                track("source audio de", None),
            ],
            ..MuxPicks::default()
        };
        own.track[1].properties = BTreeMap::from([
            ("later-field".into(), "7".into()),
            ("color-range".into(), "1".into()),
        ]);
        let place = place(&source, &tokens);
        let mut with = without.clone();
        let left_out = apply_picks(&own, place, &mut with).unwrap();
        let not_found = ["extra/more.mka#1", "source audio ja", "source audio de"];
        assert_eq!(left_out.unmatched, not_found);
        assert_eq!(left_out.fields, ["later-field"]);
        assert_eq!(left_out.name_parts, ["{show}"]);
        assert_eq!(with.title, without.title);
        assert_eq!(with.tracks[0].properties[0].0, "colour-range");
        let before = PicksBefore {
            without: &without,
            with: &with,
            own: &own,
            names: &NamePatterns::default(),
            fonts: &[],
        };
        assert_eq!(changed_picks(&with, before, place, in_show).unwrap(), own);

        let mut plan = with.clone();
        plan.tracks[0].name = Some("日本語".into());
        plan.tracks[1].flags.default = Some(true);
        plan.output_path = "/elsewhere/out.mkv".into();
        let picks = changed_picks(&plan, before, place, in_show).unwrap();
        assert_eq!((&picks.output, &picks.title), (&None, &own.title));
        assert_eq!(picks.track[0], own.track[0]);
        assert_eq!(picks.track[1].name.as_deref(), Some("日本語"));
        assert_eq!(picks.track[1].properties, own.track[1].properties);
        assert_eq!(picks.track[2..4], own.track[2..4]);
        assert_eq!(picks.track[4].default, Some(true));
        plan.output_path = "/show/{group}/ep04.mkv".into();
        let picks = changed_picks(&plan, before, place, in_show).unwrap();
        assert_eq!((picks.output, picks.track.len()), (None, 10));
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
            names: &NamePatterns::default(),
            fonts: &[],
        };
        let none = changed_picks(&without, unchanged, place, in_show).unwrap();
        assert_eq!(none, MuxPicks::default());

        let mut plan = without.clone();
        plan.title = Some("Odcinek 4".into());
        plan.output_path = "/show/done/ep04 PL.mkv".into();
        plan.tracks[2].name = Some("Commentary".into());
        plan.tracks[4].keep = false;
        plan.tracks[5].keep = true;
        let picks = changed_picks(&plan, unchanged, place, in_show).unwrap();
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
            names: &NamePatterns::default(),
            fonts: &[],
        };
        let picks = changed_picks(&plan, before, place, in_show).unwrap();
        assert_eq!((&picks.title, &picks.track[2].name), (&None, &None));
        assert_eq!(picks.track[2].delay_ms, Some(-40));
        plan.title = Some("{4}".into());
        assert!(changed_picks(&plan, before, place, in_show).is_err());
    }

    #[test]
    fn a_file_can_turn_off_what_its_series_splits_and_appends() {
        let (source, tokens) = (source(), OutputTokens::default());
        let place = place(&source, &tokens);
        let mut with_series = preset_plan(&source, &tokens);
        with_series.split = Some("size:1G".into());
        with_series.appended = vec!["/show/raws/ep04b.mkv".into()];
        let before = PicksBefore {
            without: &with_series,
            with: &with_series,
            own: &MuxPicks::default(),
            names: &NamePatterns::default(),
            fonts: &[],
        };
        let mut plan = with_series.clone();
        plan.split = None;
        plan.appended.clear();
        let picks = changed_picks(&plan, before, place, in_show).unwrap();
        let mut again = with_series.clone();
        let left_out = apply_picks(&picks, place, &mut again).unwrap();
        assert_eq!((again, left_out), (plan, PicksLeftOut::default()));
    }

    #[test]
    fn tracks_of_another_file_and_every_field_come_back_from_the_file() {
        let (video, tokens) = (source(), OutputTokens::default());
        let mut extra = source();
        extra.tracks.truncate(2);
        let added = [AddedFile {
            file: "/show/subs/../../raws/more.mka".into(),
            muxed: "/show/subs/../../raws/more.mka".into(),
            source: extra,
            language: None,
        }];
        let relative = |file: &Path| {
            Some(match file.strip_prefix("/show/subs/../..") {
                Ok(inner) => format!("../../{}", inner.display()),
                Err(_) => file.file_name()?.to_string_lossy().into_owned(),
            })
        };
        let place = PicksPlace {
            folder: Path::new("/show/subs"),
            added: &added,
            attached: &[],
            ..place(&video, &tokens)
        };
        let mut without = preset_plan(&video, &tokens);
        without.output_path = "/show/subs/ep04.mkv".into();
        without.tracks.extend(added[0].tracks());
        let own = MuxPicks::default();
        let before = PicksBefore {
            without: &without,
            with: &without,
            own: &own,
            names: &NamePatterns::default(),
            fonts: &[],
        };
        let changed = |plan: &MuxPlan| changed_picks(plan, before, place, relative).unwrap();
        assert_eq!(changed(&without), own);

        let mut plan = without.clone();
        plan.global_tags_file = Some("/show/subs/tags.xml".into());
        let audio = plan.tracks.last_mut().unwrap();
        audio.keep = true;
        audio.delay_ms = Some(-120);
        audio.stretch_by = Some("25/24".into());
        audio.default_duration = Some("24p".into());
        audio.charset = Some("UTF-8".into());
        audio.cues = Some("all".into());
        audio.compression = Some("none".into());
        audio.timestamps_file = Some("/show/subs/times.txt".into());
        audio.tags_file = Some("/show/subs/track.xml".into());
        audio.additional_options = vec!["--no-track-tags".into(), "a b".into()];
        audio.properties = vec![("aac-is-sbr".into(), "1".into())];
        let picks = changed(&plan);
        assert_eq!(picks.files(), BTreeSet::from(["../../raws/more.mka"]));
        assert_eq!(picks.track.last().unwrap().key, "../../raws/more.mka#2");
        let mut again = without.clone();
        let left_out = apply_picks(&picks, place, &mut again).unwrap();
        assert_eq!(left_out, PicksLeftOut::default());
        let kept = |plan: &MuxPlan| -> Vec<MuxTrackPlan> {
            let tracks = plan.tracks.iter().filter(|track| track.keep);
            tracks.cloned().collect()
        };
        assert_eq!(kept(&again), kept(&plan));
        assert_eq!(again.global_tags_file, plan.global_tags_file);
    }

    #[test]
    fn attachments_come_back_by_name_and_only_with_the_same_content() {
        let mut source = source();
        source.attachments = ["cover.jpg", "used.ttf", "unused.ttf"]
            .into_iter()
            .zip(1..)
            .map(|(name, id)| SourceAttachment {
                id,
                file_name: name.into(),
                content_type: String::new(),
                description: None,
                size: 1,
                uid: None,
            })
            .collect();
        let tokens = OutputTokens::default();
        let attached = [AttachedFile {
            file: "/show/art/cover.jpg".into(),
            sha256: "ab".into(),
        }];
        let place = PicksPlace {
            attached: &attached,
            ..place(&source, &tokens)
        };
        let without = preset_plan(&source, &tokens);
        let changed = |plan: &MuxPlan, with: &MuxPlan, own: &MuxPicks, fonts: &[_]| {
            let before = PicksBefore {
                without: &without,
                with,
                own,
                names: &NamePatterns::default(),
                fonts,
            };
            changed_picks(plan, before, place, in_show).unwrap()
        };
        let mut plan = without.clone();
        plan.source_attachments[0].keep = false;
        plan.source_attachments[2].keep = false;
        plan.attachments.push(MuxAttachmentPlan {
            path: attached[0].file.clone(),
            name: "cover.jpg".into(),
            mime_type: "image/jpeg".into(),
            description: Some("Ours".into()),
            keep: true,
            is_font: false,
        });
        let by_the_check = [
            ("used.ttf".to_owned(), None),
            ("unused.ttf".to_owned(), None),
        ];
        let none = MuxPicks::default();
        let picks = changed(&plan, &without, &none, &by_the_check);
        let [cover] = &picks.attachment[..] else {
            panic!("{picks:?}");
        };
        assert_eq!(cover.file.as_deref(), Some("art/cover.jpg"));
        assert_eq!((cover.sha256.as_deref(), &cover.mime), (Some("ab"), &None));
        let by_hand = [
            ("used.ttf".to_owned(), Some(false)),
            ("unused.ttf".to_owned(), None),
        ];
        let picks = changed(&plan, &without, &picks, &by_hand);
        assert!(picks.attachment[1].drop && picks.attachment[1].name == "used.ttf");

        let mut with = without.clone();
        let left_out = apply_picks(&picks, place, &mut with).unwrap();
        assert_eq!(left_out, PicksLeftOut::default());
        assert_eq!(with.attachments, plan.attachments);
        let kept: Vec<bool> = with.source_attachments.iter().map(|a| a.keep).collect();
        assert_eq!(kept, [false, false, true]);
        assert_eq!(changed(&with, &with, &picks, &by_hand), picks);
        let mut removed = with.clone();
        removed.attachments.clear();
        removed.source_attachments[0].keep = true;
        let fewer = changed(&removed, &with, &picks, &by_hand);
        assert_eq!(fewer.attachment, picks.attachment[1..]);

        let mut other = picks.clone();
        other.attachment[0].sha256 = Some("cd".into());
        let mut with = without.clone();
        let left_out = apply_picks(&other, place, &mut with).unwrap();
        assert_eq!(left_out.attachments, ["cover.jpg"]);
        assert!(with.attachments.is_empty() && with.source_attachments[0].keep);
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
            track: vec![
                TrackPicks {
                    key: "source video".into(),
                    options: Some("--no-chapters".into()),
                    tags: Some("/etc/passwd".into()),
                    ..TrackPicks::default()
                },
                TrackPicks {
                    key: "../more.mka#1".into(),
                    ..TrackPicks::default()
                },
            ],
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
            options: true,
            output: true,
            files: true,
            ..PicksLeftOut::default()
        };
        assert_eq!(left_out, all);
    }

    #[test]
    fn mux_track_this_keeps_video_and_audio_ahead_and_preserves_default_flags() {
        use crate::mux::MkvToolNixVersion;
        use crate::mux::recipes::build_mkvmerge_options;

        let newest = MkvToolNixVersion::new(104, 0);
        let has_pair = |opts: &[String], flag: &str, value: &str| {
            opts.windows(2).any(|pair| pair == [flag, value])
        };

        for source_default in [Some(false), Some(true), None] {
            let mut src = source();
            src.tracks.truncate(2);
            src.tracks[0].flags.default = source_default;
            src.tracks[1].flags.default = source_default;

            let tokens = OutputTokens::default();
            let mut plan = preset_plan(&src, &tokens);
            let picks = MuxPicks {
                track: vec![TrackPicks {
                    key: "this".into(),
                    name: Some("Thai".into()),
                    language: Some("th".into()),
                    default: Some(true),
                    ..TrackPicks::default()
                }],
                ..MuxPicks::default()
            };
            let left_out = apply_picks(&picks, place(&src, &tokens), &mut plan).unwrap();
            assert_eq!(left_out, PicksLeftOut::default());

            let types: Vec<TrackType> = plan.tracks.iter().map(|t| t.track_type).collect();
            assert_eq!(
                types,
                [TrackType::Video, TrackType::Audio, TrackType::Subtitles]
            );
            let opts = build_mkvmerge_options(&plan, newest).unwrap();
            assert!(has_pair(&opts, "--track-order", "0:0,0:1,1:0"), "{opts:?}");
            assert!(!has_pair(&opts, "--default-track", "0:0"), "{opts:?}");
            assert!(!has_pair(&opts, "--default-track", "1:0"), "{opts:?}");
            if source_default == Some(true) {
                assert!(has_pair(&opts, "--default-track", "1:1"), "{opts:?}");
            }
        }

        let mut src = source();
        src.tracks.truncate(2);
        src.tracks[0].flags.default = Some(true);
        let tokens = OutputTokens::default();
        let mut explicit_clear = preset_plan(&src, &tokens);
        let clear_picks = MuxPicks {
            track: vec![
                TrackPicks {
                    key: "source video".into(),
                    default: Some(false),
                    ..TrackPicks::default()
                },
                TrackPicks {
                    key: "this".into(),
                    name: Some("Thai".into()),
                    language: Some("th".into()),
                    default: Some(true),
                    ..TrackPicks::default()
                },
            ],
            ..MuxPicks::default()
        };
        apply_picks(&clear_picks, place(&src, &tokens), &mut explicit_clear).unwrap();
        let opts = build_mkvmerge_options(&explicit_clear, newest).unwrap();
        assert!(has_pair(&opts, "--default-track", "0:0"), "{opts:?}");
    }

    #[test]
    fn export_picks_writes_complete_reusable_recipe_even_for_default_plan() {
        let mut src = source();
        src.tracks.truncate(2);
        src.tracks[0].flags.default = Some(true);
        src.tracks[1].flags.default = Some(true);
        let tokens = OutputTokens {
            video: "ep04".into(),
            ..OutputTokens::default()
        };
        let place = place(&src, &tokens);
        let without = preset_plan(&src, &tokens);
        let before = PicksBefore {
            without: &without,
            with: &without,
            own: &MuxPicks::default(),
            names: &NamePatterns::default(),
            fonts: &[],
        };
        assert_eq!(
            changed_picks(&without, before, place, in_show).unwrap(),
            MuxPicks::default()
        );

        let exported = export_picks(&without, before, place, in_show).unwrap();
        assert_eq!(exported.source, None);
        assert_eq!(exported.output.as_deref(), Some("mux/{video}.mkv"));
        assert_eq!(exported.chapters, Some(without.chapters_choice));
        let keys: Vec<&str> = exported.track.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(keys, ["source video", "source audio ja", "this"]);
        assert_eq!(exported.track[2].language.as_deref(), Some("pl"));
        assert_eq!(exported.track[2].default, Some(true));

        let mut reapplied = without.clone();
        let left_out = apply_picks(&exported, place, &mut reapplied).unwrap();
        assert_eq!(left_out, PicksLeftOut::default());
        assert_eq!(reapplied, without);
    }
}
