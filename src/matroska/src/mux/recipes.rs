use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mux::error::refuse_redirected_messages;
use crate::mux::split::split_parts;
use crate::mux::{
    ChapterSourceChoice, ENABLED_FLAG_MIN_VERSION, LEGACY_FONT_TYPES_MIN_VERSION,
    MkvToolNixVersion, MuxError, MuxPlan, MuxSource, MuxTrackPlan, OutputTokens,
    STOP_AFTER_VIDEO_MIN_VERSION, SourceAttachmentPlan, SourceTrack, TrackFlags, TrackType,
    expand_title, is_same_file,
};

/// One track matching rule inside a [`MuxPreset`] (`[[mux.rule]]` in `project.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxRule {
    #[serde(rename = "type")]
    pub track_type: Option<TrackType>,
    pub language: Option<String>,
    /// `source` for the video's own tracks, `this` for the added subtitles.
    pub from: Option<String>,
    pub keep: Option<bool>,
    pub name: Option<String>,
    /// The language to give the track; `language` only selects it.
    #[serde(rename = "set-language")]
    pub set_language: Option<String>,
    pub default: Option<bool>,
    pub enabled: Option<bool>,
    pub forced: Option<bool>,
}

/// Rule-based mux preset stored in `.hikari/project.toml` (`[mux]` / `[mux.preset."<name>"]`) or `mux-presets/`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MuxPreset {
    pub output: Option<String>,
    pub title: Option<String>,
    pub chapters: Option<ChapterSourceChoice>,
    #[serde(default, skip_serializing_if = "is_off")]
    pub legacy_font_types: bool,
    #[serde(default, skip_serializing_if = "is_off")]
    pub subset_fonts: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub options: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rule: Vec<MuxRule>,
}

pub(super) fn is_off(switch: &bool) -> bool {
    !switch
}

/// A subtitle file to add to the source's own tracks.
#[derive(Debug, Clone, Copy)]
pub struct AddedSubtitle<'a> {
    pub file: &'a Path,
    pub name: Option<&'a str>,
    pub language: Option<&'a str>,
}

/// What a preset's rules are applied to.
#[derive(Debug, Clone, Copy)]
pub struct MuxInputs<'a> {
    pub source_file: &'a Path,
    pub source: &'a MuxSource,
    pub subtitles: &'a [AddedSubtitle<'a>],
    /// The chapters of the `.hss`, written as a chapter file.
    pub hss_chapters: Option<&'a Path>,
    pub tokens: &'a OutputTokens,
}

/// Applies `preset` to the inputs. `output_path` has its name parts filled in already.
pub fn build_plan_from_preset(
    preset: &MuxPreset,
    inputs: MuxInputs<'_>,
    output_path: PathBuf,
) -> Result<MuxPlan, MuxError> {
    let source = inputs.source;
    if !source.has_video() {
        return Err(MuxError::NoVideo);
    }
    let additional_options = split_shell_options(&preset.options);
    refuse_redirected_messages(&additional_options)?;

    let mut tracks = Vec::new();
    for from in &source.tracks {
        let mut track = track_from_source(inputs.source_file, from);
        apply_first_matching_rule(&preset.rule, &mut track);
        tracks.push(track);
    }
    for subtitle in inputs.subtitles {
        refuse_hss(subtitle.file)?;
        let mut track = track_to_add(subtitle.file, subtitle.name, subtitle.language);
        apply_first_matching_rule(&preset.rule, &mut track);
        tracks.push(track);
    }

    let title = match &preset.title {
        Some(pattern) => Some(expand_title(pattern, inputs.tokens)?),
        None => source.title.clone(),
    };
    let source_attachments = source
        .attachments
        .iter()
        .map(|attachment| SourceAttachmentPlan {
            source_file: inputs.source_file.to_path_buf(),
            id: attachment.id,
            name: attachment.file_name.clone(),
            size: attachment.size,
            keep: true,
        })
        .collect();
    let chapters_choice = ChapterSourceChoice::first_available(
        preset.chapters,
        inputs.hss_chapters.is_some(),
        source.chapter_count > 0,
    );
    Ok(MuxPlan {
        output_path,
        title,
        tracks,
        source_attachments,
        chapters_choice,
        chapters_file: inputs.hss_chapters.map(Path::to_path_buf),
        legacy_font_types: preset.legacy_font_types,
        subset_fonts: preset.subset_fonts,
        additional_options,
        ..MuxPlan::default()
    })
}

/// A source's track as it is muxed without a rule for it.
pub(super) fn track_from_source(source_file: &Path, from: &SourceTrack) -> MuxTrackPlan {
    let mut track = MuxTrackPlan {
        keep: !from.from_earlier_hikarisub_mux,
        from_source: true,
        name: from.name.clone(),
        language: Some(from.effective_language().to_owned()),
        flags: from.flags,
        source_bytes: from.bytes,
        ..MuxTrackPlan::new(source_file, from.id, from.track_type, from.codec.clone())
    };
    if from.track_type == TrackType::Subtitles {
        track.flags.default = Some(false);
    } else {
        track.flags.default = from.flags.default.filter(|&on| on);
    }
    track
}

/// An added subtitle file's track as it is muxed without a rule for it.
pub(super) fn track_to_add(
    file: &Path,
    name: Option<&str>,
    language: Option<&str>,
) -> MuxTrackPlan {
    MuxTrackPlan {
        name: name.map(str::to_owned),
        language: Some(language.unwrap_or("und").to_owned()),
        flags: TrackFlags {
            default: Some(true),
            enabled: Some(true),
            ..TrackFlags::default()
        },
        ..MuxTrackPlan::new(file, 0, TrackType::Subtitles, "SubStationAlpha")
    }
}

pub(super) fn refuse_hss(file: &Path) -> Result<(), MuxError> {
    if !is_hss_path(file) {
        return Ok(());
    }
    Err(MuxError::HssForbidden {
        file: file.to_path_buf(),
    })
}

pub(super) fn bad_recipe(reason: impl std::fmt::Display) -> MuxError {
    MuxError::BadRecipe {
        reason: reason.to_string(),
    }
}

fn apply_first_matching_rule(rules: &[MuxRule], track: &mut MuxTrackPlan) {
    let Some(rule) = rules.iter().find(|rule| rule.matches(track)) else {
        return;
    };
    track.keep = rule.keep.unwrap_or(track.keep);
    track.name = rule.name.clone().or_else(|| track.name.take());
    track.language = rule.set_language.clone().or_else(|| track.language.take());
    track.flags.default = rule.default.or(track.flags.default);
    track.flags.enabled = rule.enabled.or(track.flags.enabled);
    track.flags.forced = rule.forced.or(track.flags.forced);
}

/// The video and audio properties a track can have: mkvmerge's option names, in the spelling
/// that MKVToolNix 54 knows too.
pub const TRACK_PROPERTIES: [&str; 29] = [
    "display-dimensions",
    "aspect-ratio",
    "aspect-ratio-factor",
    "cropping",
    "field-order",
    "stereo-mode",
    "colour-matrix-coefficients",
    "colour-bits-per-channel",
    "chroma-subsample",
    "cb-subsample",
    "chroma-siting",
    "colour-range",
    "colour-transfer-characteristics",
    "colour-primaries",
    "max-content-light",
    "max-frame-light",
    "chromaticity-coordinates",
    "white-colour-coordinates",
    "max-luminance",
    "min-luminance",
    "projection-type",
    "projection-private",
    "projection-pose-yaw",
    "projection-pose-pitch",
    "projection-pose-roll",
    "fix-bitstream-timing-information",
    "aac-is-sbr",
    REDUCE_TO_CORE,
    REMOVE_DIALOG_NORMALIZATION_GAIN,
];
pub(super) const REDUCE_TO_CORE: &str = "reduce-to-core";
pub(super) const REMOVE_DIALOG_NORMALIZATION_GAIN: &str = "remove-dialog-normalization-gain";

/// Writes the plan as options for this version of mkvmerge.
///
/// Refuses a `.hss` as a track or attachment, and an output that is one of the inputs (Q939).
pub fn build_mkvmerge_options(
    plan: &MuxPlan,
    version: MkvToolNixVersion,
) -> Result<Vec<String>, MuxError> {
    if plan.output_path.as_os_str().is_empty() {
        return Err(MuxError::NoOutput);
    }
    let needs = |needed: MkvToolNixVersion| {
        if version >= needed {
            return Ok(());
        }
        Err(MuxError::ToolTooOld {
            found: version,
            needed,
        })
    };
    let mut options = Options::default();
    options.push_file("--output", &plan.output_path);
    if let Some(seed) = plan.deterministic_seed {
        options.push("--deterministic", seed.to_string());
    }
    if let Some(title) = plan.title.as_ref().filter(|title| !title.is_empty()) {
        options.push("--title", title.clone());
    }
    if plan.webm_mode {
        options.push_alone("--webm");
    }
    if plan.stop_after_video_ends {
        needs(STOP_AFTER_VIDEO_MIN_VERSION)?;
        options.push_alone("--stop-after-video-ends");
    }
    if plan.legacy_font_types {
        needs(LEGACY_FONT_TYPES_MIN_VERSION)?;
        options.push_alone("--enable-legacy-font-mime-types");
    }
    if let Some(split) = &plan.split {
        split_parts(split).ok_or_else(|| MuxError::BadSplit {
            split: split.clone(),
        })?;
        options.push("--split", split.clone());
    }
    if let Some(tags) = &plan.global_tags_file {
        options.push_file("--global-tags", tags);
    }
    if let Some(info) = &plan.segment_info_file {
        options.push_file("--segmentinfo", info);
    }
    if let Some(chapters) = &plan.chapters_file
        && plan.chapters_choice == ChapterSourceChoice::Hss
    {
        options.push_file("--chapters", chapters);
    }

    let files = plan.track_files();
    let video = plan.video_file();
    for file in &files {
        refuse_hss(file)?;
        if is_same_file(file, &plan.output_path) {
            return Err(MuxError::OutputReplacesInput);
        }
        push_selection(&mut options, plan, file);
        for track in &plan.tracks {
            if track.keep && track.source_file == *file {
                if track.flags.enabled == Some(false) {
                    needs(ENABLED_FLAG_MIN_VERSION)?;
                }
                push_track(&mut options, track, version >= ENABLED_FLAG_MIN_VERSION)?;
            }
        }
        options.push_input(file);
        if Some(*file) == video {
            for appended in &plan.appended {
                refuse_hss(appended)?;
                if is_same_file(appended, &plan.output_path) {
                    return Err(MuxError::OutputReplacesInput);
                }
                push_tracks(&mut options, plan, file);
                push_delays(&mut options, plan, file)?;
                push_chapters(&mut options, plan, file);
                options.push_alone("--no-attachments");
                options.push_alone("+");
                options.push_input(appended);
            }
        }
    }

    for attachment in plan.attachments.iter().filter(|a| a.keep) {
        refuse_hss(&attachment.path)?;
        if is_same_file(&attachment.path, &plan.output_path) {
            return Err(MuxError::OutputReplacesInput);
        }
        options.push("--attachment-name", attachment.name.clone());
        options.push(
            "--attachment-mime-type",
            attachment
                .written_mime_type(plan.legacy_font_types)
                .to_owned(),
        );
        if let Some(description) = attachment.description.as_ref().filter(|d| !d.is_empty()) {
            options.push("--attachment-description", description.clone());
        }
        options.push_file("--attach-file", &attachment.path);
    }

    let order: Vec<String> = plan
        .tracks
        .iter()
        .filter(|track| track.keep)
        .map(|track| {
            let before = files.iter().take_while(|file| track.source_file != **file);
            let places = before.map(|file| match Some(*file) == video {
                true => 1 + plan.appended.len(),
                false => 1,
            });
            let place: usize = places.sum();
            format!("{place}:{}", track.source_track_id)
        })
        .collect();
    if !order.is_empty() {
        options.push("--track-order", order.join(","));
    }
    let of_tracks = plan
        .tracks
        .iter()
        .flat_map(|track| &track.additional_options);
    let twice = plan
        .additional_options
        .iter()
        .filter(|_| plan.split.is_some());
    let mut misplaced = of_tracks.chain(twice);
    if let Some(split) = misplaced.find(|option| *option == "--split") {
        return Err(MuxError::BadArgument {
            argument: split.clone(),
        });
    }
    options.0.extend(plan.additional_options.iter().cloned());
    refuse_redirected_messages(&options.0)?;
    Ok(options.0)
}

/// Which tracks, attachments and chapters mkvmerge takes from `file`.
fn push_selection(options: &mut Options, plan: &MuxPlan, file: &Path) {
    push_tracks(options, plan, file);
    let attachments = || {
        plan.source_attachments
            .iter()
            .filter(|attachment| attachment.source_file == file)
    };
    if attachments().any(|attachment| !attachment.keep) {
        let kept = attachments().filter(|a| a.keep).map(|a| a.id);
        options.push_ids("--attachments", "--no-attachments", kept);
    }
    push_chapters(options, plan, file);
}

fn push_tracks(options: &mut Options, plan: &MuxPlan, file: &Path) {
    for (track_type, some, none) in [
        (TrackType::Video, "--video-tracks", "--no-video"),
        (TrackType::Audio, "--audio-tracks", "--no-audio"),
        (TrackType::Subtitles, "--subtitle-tracks", "--no-subtitles"),
        (TrackType::Buttons, "--button-tracks", "--no-buttons"),
    ] {
        let kept = plan
            .tracks
            .iter()
            .filter(|t| t.keep && t.track_type == track_type && t.source_file == file)
            .map(|t| t.source_track_id);
        options.push_ids(some, none, kept);
    }
}

// mkvmerge starts an appended file where the one before it ended, without that one's delay. It
// would stretch the place where the file starts too, so a stretch can't go on.
fn push_delays(options: &mut Options, plan: &MuxPlan, file: &Path) -> Result<(), MuxError> {
    let kept = plan.tracks.iter().filter(|track| track.keep);
    for track in kept.filter(|track| track.source_file == file) {
        if track.stretch_by.is_some() {
            return Err(MuxError::StretchWithAppended);
        }
        if let Some(delay) = track.delay_ms.filter(|delay| *delay != 0) {
            options.push("--sync", format!("{}:{delay}", track.source_track_id));
        }
    }
    Ok(())
}

fn push_chapters(options: &mut Options, plan: &MuxPlan, file: &Path) {
    let takes_chapters =
        plan.chapters_choice == ChapterSourceChoice::Video && plan.video_file() == Some(file);
    if !takes_chapters {
        options.push_alone("--no-chapters");
    }
}

fn push_track(
    options: &mut Options,
    track: &MuxTrackPlan,
    has_enabled_flag: bool,
) -> Result<(), MuxError> {
    let id = track.source_track_id;
    if let Some(language) = track.language.as_ref().filter(|l| !l.is_empty()) {
        options.push("--language", format!("{id}:{language}"));
    }
    if let Some(name) = &track.name {
        options.push("--track-name", format!("{id}:{name}"));
    }
    let flags = &track.flags;
    for (flag, value) in [
        ("--default-track", flags.default),
        (
            "--track-enabled-flag",
            flags.enabled.filter(|_| has_enabled_flag),
        ),
        ("--forced-track", flags.forced),
        ("--hearing-impaired-flag", flags.hearing_impaired),
        ("--visual-impaired-flag", flags.visual_impaired),
        ("--text-descriptions-flag", flags.text_descriptions),
        ("--original-flag", flags.original),
        ("--commentary-flag", flags.commentary),
    ] {
        if let Some(on) = value {
            options.push(flag, format!("{id}:{}", u8::from(on)));
        }
    }
    if track.delay_ms.is_some() || track.stretch_by.is_some() {
        let delay = track.delay_ms.unwrap_or(0);
        let stretch = track.stretch_by.as_ref();
        let stretch = stretch.map_or_else(String::new, |by| format!(",{by}"));
        options.push("--sync", format!("{id}:{delay}{stretch}"));
    }
    for (option, value) in [
        ("--default-duration", &track.default_duration),
        ("--sub-charset", &track.charset),
        ("--cues", &track.cues),
        ("--compression", &track.compression),
    ] {
        if let Some(value) = value {
            options.push(option, format!("{id}:{value}"));
        }
    }
    for (option, file) in [
        ("--timestamps", &track.timestamps_file),
        ("--tags", &track.tags_file),
    ] {
        if let Some(file) = file {
            options.push(option, format!("{id}:{}", path_str(file)));
        }
    }
    for (name, value) in &track.properties {
        let known = name.replace("color", "colour");
        if !TRACK_PROPERTIES.contains(&known.as_str()) {
            return Err(MuxError::UnknownTrackProperty { name: name.clone() });
        }
        let is_a_switch = [REDUCE_TO_CORE, REMOVE_DIALOG_NORMALIZATION_GAIN];
        if !is_a_switch.contains(&known.as_str()) {
            options.push(&format!("--{known}"), format!("{id}:{value}"));
        } else if value != "no" {
            options.push(&format!("--{known}"), id.to_string());
        }
    }
    options.0.extend(track.additional_options.iter().cloned());
    Ok(())
}

#[derive(Default)]
struct Options(Vec<String>);

impl Options {
    fn push_alone(&mut self, option: &str) {
        self.0.push(option.to_owned());
    }

    fn push(&mut self, option: &str, value: String) {
        self.0.extend([option.to_owned(), value]);
    }

    fn push_input(&mut self, file: &Path) {
        for part in ["(", &path_str(file), ")"] {
            self.push_alone(part);
        }
    }

    fn push_file(&mut self, option: &str, file: &Path) {
        self.push(option, path_str(file));
    }

    fn push_ids(&mut self, some: &str, none: &str, ids: impl Iterator<Item = u64>) {
        let ids: Vec<String> = ids.map(|id| id.to_string()).collect();
        if ids.is_empty() {
            self.push_alone(none);
        } else {
            self.push(some, ids.join(","));
        }
    }
}

/// The arguments as one command line: for PowerShell on Windows, and for a POSIX shell elsewhere.
pub fn format_command_line(mkvmerge_program: &str, options: &[String]) -> String {
    let quote = if cfg!(windows) {
        quote_for_powershell
    } else {
        quote_for_posix
    };
    let program = quote(mkvmerge_program);
    let program = cfg!(windows)
        .then(|| "&".to_owned())
        .into_iter()
        .chain([program]);
    let parts = program.chain(options.iter().map(|option| quote(option)));
    parts.collect::<Vec<_>>().join(" ")
}

fn is_hss_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("hss"))
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub(super) fn split_shell_options(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                current.get_or_insert_default();
            }
            None if ch.is_whitespace() => out.extend(current.take()),
            _ => current.get_or_insert_default().push(ch),
        }
    }
    out.extend(current);
    out
}

/// Writes options as [`split_shell_options`] reads them.
pub(super) fn join_shell_options(options: &[String]) -> String {
    let quoted = options.iter().map(|option| {
        let is_plain = !option.is_empty()
            && !option.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'');
        if is_plain {
            option.clone()
        } else {
            format!("\"{}\"", option.replace('"', r#""'"'""#))
        }
    });
    quoted.collect::<Vec<_>>().join(" ")
}

fn is_plain_option(argument: &str) -> bool {
    argument.strip_prefix("--").is_some_and(|name| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

fn quote_for_posix(argument: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=,".contains(c);
    if !argument.is_empty() && argument.chars().all(is_plain) {
        return argument.to_owned();
    }
    format!("'{}'", argument.replace('\'', "'\\''"))
}

/// PowerShell ends a quoted text at typographic quotes too, and Windows PowerShell leaves the
/// quotes in it to the program that reads its command line.
fn quote_for_powershell(argument: &str) -> String {
    if is_plain_option(argument) {
        return argument.to_owned();
    }
    let mut quoted = String::from("'");
    let mut backslashes = 0;
    for c in argument.chars() {
        if c == '"' {
            quoted.extend(std::iter::repeat_n('\\', backslashes + 1));
        }
        backslashes = if c == '\\' { backslashes + 1 } else { 0 };
        quoted.push(c);
        if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
            quoted.push(c);
        }
    }
    if argument.contains(char::is_whitespace) {
        quoted.extend(std::iter::repeat_n('\\', backslashes));
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_name_stays_text_in_powershell() {
        for (name, quoted) in [
            ("0:$(calc) & x", "'0:$(calc) & x'"),
            ("0:it’s 'this'; calc", "'0:it’’s ''this''; calc'"),
            (r#"0:a\" --attach-file b"#, r#"'0:a\\\" --attach-file b'"#),
            (r"C:\my show\", r"'C:\my show\\'"),
            ("--no-audio", "--no-audio"),
            ("--x;calc", "'--x;calc'"),
        ] {
            assert_eq!(quote_for_powershell(name), quoted);
        }
    }
}
