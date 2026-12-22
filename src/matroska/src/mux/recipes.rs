use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mux::error::refuse_redirected_messages;
use crate::mux::{
    ChapterSourceChoice, ENABLED_FLAG_MIN_VERSION, LEGACY_FONT_TYPES_MIN_VERSION,
    MkvToolNixVersion, MuxAttachmentPlan, MuxError, MuxPlan, MuxSource, MuxTrackPlan, OutputTokens,
    STOP_AFTER_VIDEO_MIN_VERSION, SourceAttachmentPlan, TrackFlags, TrackType, expand_title,
    is_same_file,
};

/// One track matching rule inside a [`MuxPreset`] (`[[mux.rule]]` in `project.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MuxRule {
    #[serde(rename = "type")]
    pub track_type: Option<TrackType>,
    pub language: Option<String>,
    pub from: Option<String>,
    pub keep: Option<bool>,
    pub name: Option<String>,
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
    #[serde(default)]
    pub legacy_font_types: bool,
    #[serde(default)]
    pub subset_fonts: bool,
    #[serde(default)]
    pub options: String,
    #[serde(default)]
    pub rule: Vec<MuxRule>,
}

/// Top-level `[mux]` table in `.hikari/project.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectMuxConfig {
    #[serde(flatten)]
    pub default_preset: MuxPreset,
    #[serde(default)]
    pub preset: BTreeMap<String, MuxPreset>,
    #[serde(default)]
    pub files: BTreeMap<String, MuxPlan>,
}

/// Parses a `[mux]` TOML preset or project mux configuration.
pub fn parse_mux_preset_toml(toml_str: &str) -> Result<ProjectMuxConfig, MuxError> {
    #[derive(Deserialize)]
    struct Wrapper {
        mux: Option<ProjectMuxConfig>,
    }
    if let Ok(w) = toml::from_str::<Wrapper>(toml_str)
        && let Some(cfg) = w.mux
    {
        return Ok(cfg);
    }
    let preset: MuxPreset = toml::from_str(toml_str).map_err(bad_recipe)?;
    Ok(ProjectMuxConfig {
        default_preset: preset,
        preset: BTreeMap::new(),
        files: BTreeMap::new(),
    })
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

    let mut tracks = Vec::new();
    for from in &source.tracks {
        let mut track = MuxTrackPlan {
            keep: !from.from_earlier_hikarisub_mux,
            from_source: true,
            name: from.name.clone(),
            language: Some(from.effective_language().to_owned()),
            flags: from.flags,
            source_bytes: from.bytes,
            ..MuxTrackPlan::new(
                inputs.source_file,
                from.id,
                from.track_type,
                from.codec.clone(),
            )
        };
        if from.track_type == TrackType::Subtitles {
            track.flags.default = Some(false);
        }
        apply_first_matching_rule(&preset.rule, &mut track);
        tracks.push(track);
    }
    for subtitle in inputs.subtitles {
        refuse_hss(subtitle.file)?;
        let mut track = MuxTrackPlan {
            name: subtitle.name.map(str::to_owned),
            language: Some(subtitle.language.unwrap_or("und").to_owned()),
            flags: TrackFlags {
                default: Some(true),
                enabled: Some(true),
                ..TrackFlags::default()
            },
            ..MuxTrackPlan::new(subtitle.file, 0, TrackType::Subtitles, "SubStationAlpha")
        };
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
        additional_options: split_shell_options(&preset.options),
        ..MuxPlan::default()
    })
}

fn refuse_hss(file: &Path) -> Result<(), MuxError> {
    if !is_hss_path(file) {
        return Ok(());
    }
    Err(MuxError::HssForbidden {
        file: file.to_path_buf(),
    })
}

fn bad_recipe(reason: impl std::fmt::Display) -> MuxError {
    MuxError::BadRecipe {
        reason: reason.to_string(),
    }
}

fn apply_first_matching_rule(rules: &[MuxRule], track: &mut MuxTrackPlan) {
    for rule in rules {
        if let Some(tt) = rule.track_type
            && tt != track.track_type
        {
            continue;
        }
        if let Some(from) = &rule.from {
            let want_source = from.eq_ignore_ascii_case("source");
            if want_source != track.from_source {
                continue;
            }
        }
        if let Some(lang_prefix) = &rule.language {
            let tl = track.language.as_deref().unwrap_or("und");
            if !bcp47_prefix_matches(tl, lang_prefix) {
                continue;
            }
        }
        if let Some(keep) = rule.keep {
            track.keep = keep;
        }
        if let Some(name) = &rule.name {
            track.name = Some(name.clone());
        }
        if let Some(d) = rule.default {
            track.flags.default = Some(d);
        }
        if let Some(e) = rule.enabled {
            track.flags.enabled = Some(e);
        }
        if let Some(f) = rule.forced {
            track.flags.forced = Some(f);
        }
        break;
    }
}

fn bcp47_prefix_matches(tag: &str, prefix: &str) -> bool {
    let t = tag.to_ascii_lowercase();
    let p = prefix.to_ascii_lowercase();
    t == p || t.starts_with(&format!("{p}-"))
}

/// Converts a concrete [`MuxPlan`] into a rule-based [`MuxPreset`] ("Save as template…").
pub fn preset_from_plan(plan: &MuxPlan, output_pattern: Option<String>) -> MuxPreset {
    let rules: Vec<MuxRule> = plan
        .tracks
        .iter()
        .map(|t| MuxRule {
            track_type: Some(t.track_type),
            language: t.language.clone(),
            from: t.from_source.then(|| "source".to_owned()),
            keep: Some(t.keep),
            name: t.name.clone(),
            default: t.flags.default,
            enabled: t.flags.enabled,
            forced: t.flags.forced,
        })
        .collect();
    MuxPreset {
        output: output_pattern,
        title: plan.title.clone(),
        chapters: Some(plan.chapters_choice),
        legacy_font_types: plan.legacy_font_types,
        subset_fonts: plan.subset_fonts,
        options: join_shell_options(&plan.additional_options),
        rule: rules,
    }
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
const REDUCE_TO_CORE: &str = "reduce-to-core";
const REMOVE_DIALOG_NORMALIZATION_GAIN: &str = "remove-dialog-normalization-gain";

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
    options.0.extend(plan.split_args.iter().cloned());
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
        options.push_alone("(");
        options.push_alone(&path_str(file));
        options.push_alone(")");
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
        .filter_map(|track| {
            let file = files.iter().position(|file| track.source_file == *file)?;
            Some(format!("{file}:{}", track.source_track_id))
        })
        .collect();
    if !order.is_empty() {
        options.push("--track-order", order.join(","));
    }
    options.0.extend(plan.additional_options.iter().cloned());
    refuse_redirected_messages(&options.0)?;
    Ok(options.0)
}

/// Which tracks, attachments and chapters mkvmerge takes from `file`.
fn push_selection(options: &mut Options, plan: &MuxPlan, file: &Path) {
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
    let attachments = || {
        plan.source_attachments
            .iter()
            .filter(|attachment| attachment.source_file == file)
    };
    if attachments().any(|attachment| !attachment.keep) {
        let kept = attachments().filter(|a| a.keep).map(|a| a.id);
        options.push_ids("--attachments", "--no-attachments", kept);
    }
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

/// Formats `mkvmerge` arguments into a single platform-quoted shell command line.
pub fn format_command_line(mkvmerge_program: &str, options: &[String]) -> String {
    let mut parts = Vec::with_capacity(options.len() + 1);
    parts.push(quote_arg(mkvmerge_program));
    for opt in options {
        parts.push(quote_arg(opt));
    }
    parts.join(" ")
}

/// Exported recipe artifacts (`<name>.mux.hss`, `<name>.options.json`, `<name>.command.txt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedRecipeBundle {
    pub mux_hss: String,
    pub options_json: String,
    pub command_txt: String,
}

/// Generates the three side-by-side Export Recipe files (Q929/Q946).
pub fn export_recipe_bundle(
    plan: &MuxPlan,
    mkvmerge_program: &str,
    version: MkvToolNixVersion,
) -> Result<ExportedRecipeBundle, MuxError> {
    let options = build_mkvmerge_options(plan, version)?;
    let options_json = serde_json::to_string_pretty(&options).map_err(bad_recipe)?;
    let command_txt = format_command_line(mkvmerge_program, &options);

    let mut mux_hss = String::from("[mux]\n");
    mux_hss.push_str(&format!("output: {}\n", path_str(&plan.output_path)));
    if let Some(title) = &plan.title {
        mux_hss.push_str(&format!("title: {title}\n"));
    }
    let ch = match plan.chapters_choice {
        ChapterSourceChoice::Hss => "hss",
        ChapterSourceChoice::Video => "video",
        ChapterSourceChoice::None => "none",
    };
    mux_hss.push_str(&format!("chapters: {ch}\n"));
    for (idx, t) in plan.tracks.iter().enumerate() {
        mux_hss.push_str(&format!("\n[mux-track track-{idx}]\n"));
        mux_hss.push_str(&format!("source: {}\n", path_str(&t.source_file)));
        mux_hss.push_str(&format!("id: {}\n", t.source_track_id));
        mux_hss.push_str(&format!("keep: {}\n", t.keep));
        if let Some(lang) = &t.language {
            mux_hss.push_str(&format!("language: {lang}\n"));
        }
        if let Some(name) = &t.name {
            mux_hss.push_str(&format!("name: {name}\n"));
        }
    }
    Ok(ExportedRecipeBundle {
        mux_hss,
        options_json,
        command_txt,
    })
}

/// Result of importing a MKVToolNix GUI `.mtxcfg` file (JSON or INI, versions 1–3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedMtxcfg {
    pub version: u32,
    pub plan: MuxPlan,
    pub not_imported: Vec<NotImported>,
}

/// A setting of the `.mtxcfg` file that has no field of its own in a recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotImported {
    Playlist,
    /// Kept as `--generate-chapters`.
    ChapterGeneration,
    /// Kept as `--cue-chapter-name-format`.
    ChapterCueNames,
}

fn bad_mtxcfg(reason: impl std::fmt::Display) -> MuxError {
    MuxError::BadMtxcfg {
        reason: reason.to_string(),
    }
}

/// Imports a MKVToolNix GUI `.mtxcfg` file (JSON or legacy INI, versions 1–3).
pub fn import_mtxcfg(bytes: &[u8]) -> Result<ImportedMtxcfg, MuxError> {
    let text = std::str::from_utf8(bytes).map_err(bad_mtxcfg)?;
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    if trimmed.starts_with('{') {
        import_mtxcfg_json(trimmed)
    } else if trimmed.starts_with('[') {
        import_mtxcfg_ini(trimmed)
    } else {
        Err(bad_mtxcfg("neither JSON nor INI"))
    }
}

fn import_mtxcfg_json(text: &str) -> Result<ImportedMtxcfg, MuxError> {
    let v: Value = serde_json::from_str(text).map_err(bad_mtxcfg)?;
    let version = v.get("version").and_then(Value::as_u64).unwrap_or(1) as u32;
    if version > 3 {
        return Err(MuxError::UnsupportedMtxcfgVersion { version });
    }

    let mut plan = MuxPlan::default();
    let mut not_imported = Vec::new();

    if let Some(global) = v.get("global") {
        plan.title = non_empty_str(global.get("title"));
        if let Some(dest) = non_empty_str(global.get("destination")) {
            plan.output_path = PathBuf::from(dest);
        }
        if let Some(tags) = non_empty_str(global.get("globalTags")) {
            plan.global_tags_file = Some(PathBuf::from(tags));
        }
        if let Some(ch) = non_empty_str(global.get("chapters")) {
            plan.chapters_choice = ChapterSourceChoice::Hss;
            plan.chapters_file = Some(PathBuf::from(ch));
        }
        plan.webm_mode = global
            .get("webmMode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        plan.stop_after_video_ends = global
            .get("stopAfterVideoEnds")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(extra) = non_empty_str(global.get("additionalOptions")) {
            plan.additional_options.extend(split_shell_options(&extra));
        }
        if let Some(gen_mode) = non_empty_str(global.get("chapterGenerationMode"))
            && gen_mode != "none"
        {
            let interval = non_empty_str(global.get("chapterGenerationInterval"))
                .unwrap_or_else(|| "5m".to_owned());
            plan.additional_options
                .push("--generate-chapters".to_owned());
            plan.additional_options
                .push(format!("{gen_mode}:{interval}"));
            if let Some(tmpl) = non_empty_str(global.get("chapterGenerationNameTemplate")) {
                plan.additional_options
                    .push("--generate-chapters-name-template".to_owned());
                plan.additional_options.push(tmpl);
            }
            not_imported.push(NotImported::ChapterGeneration);
        }
        if let Some(fmt) = non_empty_str(global.get("chapterCueNameFormat")) {
            plan.additional_options
                .push("--cue-chapter-name-format".to_owned());
            plan.additional_options.push(fmt);
            not_imported.push(NotImported::ChapterCueNames);
        }
    }

    if let Some(input) = v.get("input") {
        for (file_idx, file) in input
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if file.get("isPlaylist").and_then(Value::as_bool) == Some(true) {
                not_imported.push(NotImported::Playlist);
                continue;
            }
            let file_name = non_empty_str(file.get("fileName")).unwrap_or_default();
            let file_path = PathBuf::from(&file_name);
            for t in file
                .get("tracks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let track_type = match t.get("type").and_then(Value::as_str).unwrap_or("") {
                    "video" => TrackType::Video,
                    "audio" => TrackType::Audio,
                    "subtitles" => TrackType::Subtitles,
                    "buttons" => TrackType::Buttons,
                    _ => continue,
                };
                let flag_if_set = |flag_key: &str, set_key: &str| {
                    if t.get(set_key).and_then(Value::as_bool) == Some(true) {
                        t.get(flag_key).and_then(Value::as_bool)
                    } else {
                        None
                    }
                };
                let flags = TrackFlags {
                    default: flag_if_set("defaultTrackFlag", "defaultTrackFlagWasSet"),
                    enabled: flag_if_set("trackEnabledFlag", "trackEnabledFlagWasSet"),
                    forced: flag_if_set("forcedTrackFlag", "forcedTrackFlagWasSet"),
                    hearing_impaired: flag_if_set(
                        "hearingImpairedFlag",
                        "hearingImpairedFlagWasSet",
                    ),
                    visual_impaired: flag_if_set("visualImpairedFlag", "visualImpairedFlagWasSet"),
                    text_descriptions: flag_if_set(
                        "textDescriptionsFlag",
                        "textDescriptionsFlagWasSet",
                    ),
                    original: flag_if_set("originalFlag", "originalFlagWasSet"),
                    commentary: flag_if_set("commentaryFlag", "commentaryFlagWasSet"),
                };
                plan.tracks.push(MuxTrackPlan {
                    keep: t.get("muxThis").and_then(Value::as_bool).unwrap_or(true),
                    from_source: file_idx == 0,
                    name: non_empty_str(t.get("name")),
                    language: non_empty_str(t.get("language")),
                    flags,
                    delay_ms: non_empty_str(t.get("delay")).and_then(|s| s.parse().ok()),
                    stretch_by: non_empty_str(t.get("stretchBy")),
                    default_duration: non_empty_str(t.get("defaultDuration")),
                    timestamps_file: non_empty_str(t.get("timestamps")).map(PathBuf::from),
                    charset: non_empty_str(t.get("characterSet")),
                    cues: non_empty_str(t.get("cues")),
                    compression: non_empty_str(t.get("compression")),
                    tags_file: non_empty_str(t.get("tags")).map(PathBuf::from),
                    additional_options: non_empty_str(t.get("additionalOptions"))
                        .map(|s| split_shell_options(&s))
                        .unwrap_or_default(),
                    ..MuxTrackPlan::new(
                        file_path.clone(),
                        t.get("id").and_then(Value::as_u64).unwrap_or(0),
                        track_type,
                        non_empty_str(t.get("codec")).unwrap_or_default(),
                    )
                });
            }
        }

        for att in input
            .get("attachments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let path = PathBuf::from(non_empty_str(att.get("fileName")).unwrap_or_default());
            let name = non_empty_str(att.get("name")).unwrap_or_else(|| {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            let mime = non_empty_str(att.get("MIMEType"))
                .unwrap_or_else(|| "application/octet-stream".to_owned());
            plan.attachments.push(MuxAttachmentPlan {
                path,
                name,
                mime_type: mime.clone(),
                description: non_empty_str(att.get("description")),
                keep: true,
                is_font: mime.starts_with("font/")
                    || mime.contains("truetype")
                    || mime.contains("opentype"),
            });
        }
    }

    Ok(ImportedMtxcfg {
        version,
        plan,
        not_imported,
    })
}

fn import_mtxcfg_ini(text: &str) -> Result<ImportedMtxcfg, MuxError> {
    let mut section = String::new();
    let mut kv: BTreeMap<(String, String), String> = BTreeMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = sec.trim().to_owned();
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            kv.insert(
                (section.clone(), k.trim().to_owned()),
                v.trim().trim_matches('"').to_owned(),
            );
        }
    }

    let version: u32 = kv
        .get(&("General".to_owned(), "version".to_owned()))
        .or_else(|| kv.get(&(String::new(), "version".to_owned())))
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    if version > 3 {
        return Err(MuxError::UnsupportedMtxcfgVersion { version });
    }

    let mut plan = MuxPlan {
        title: kv
            .get(&("global".to_owned(), "title".to_owned()))
            .filter(|s| !s.is_empty())
            .cloned(),
        output_path: kv
            .get(&("global".to_owned(), "destination".to_owned()))
            .map(PathBuf::from)
            .unwrap_or_default(),
        webm_mode: kv
            .get(&("global".to_owned(), "webmMode".to_owned()))
            .is_some_and(|s| s == "true"),
        ..MuxPlan::default()
    };
    if let Some(extra) = kv
        .get(&("global".to_owned(), "additionalOptions".to_owned()))
        .filter(|s| !s.is_empty())
    {
        plan.additional_options.extend(split_shell_options(extra));
    }
    if let Some(ch) = kv
        .get(&("global".to_owned(), "chapters".to_owned()))
        .filter(|s| !s.is_empty())
    {
        plan.chapters_choice = ChapterSourceChoice::Hss;
        plan.chapters_file = Some(PathBuf::from(ch));
    }

    let file_count: usize = kv
        .get(&("input".to_owned(), "files\\numberOfEntries".to_owned()))
        .or_else(|| kv.get(&("input/files".to_owned(), "numberOfEntries".to_owned())))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    for idx in 0..file_count {
        let sec_prefix = format!("input/files/{idx}");
        let file_name = kv
            .get(&(sec_prefix.clone(), "fileName".to_owned()))
            .cloned()
            .unwrap_or_default();
        if file_name.is_empty() {
            continue;
        }
        let track_count: usize = kv
            .get(&(format!("{sec_prefix}/tracks"), "numberOfEntries".to_owned()))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        for tidx in 0..track_count {
            let tsec = format!("{sec_prefix}/tracks/{tidx}");
            let tt = match kv
                .get(&(tsec.clone(), "type".to_owned()))
                .map(String::as_str)
                .unwrap_or("")
            {
                "video" => TrackType::Video,
                "audio" => TrackType::Audio,
                "subtitles" => TrackType::Subtitles,
                "buttons" => TrackType::Buttons,
                _ => continue,
            };
            let value = |key: &str| kv.get(&(tsec.clone(), key.to_owned()));
            let text = |key: &str| value(key).filter(|s| !s.is_empty()).cloned();
            plan.tracks.push(MuxTrackPlan {
                keep: value("muxThis").is_none_or(|s| s != "false"),
                from_source: idx == 0,
                name: text("name"),
                language: text("language"),
                ..MuxTrackPlan::new(
                    file_name.clone(),
                    value("id").and_then(|s| s.parse().ok()).unwrap_or(0),
                    tt,
                    value("codec").cloned().unwrap_or_default(),
                )
            });
        }
    }

    Ok(ImportedMtxcfg {
        version,
        plan,
        not_imported: Vec::new(),
    })
}

fn non_empty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn is_hss_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("hss"))
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn split_shell_options(input: &str) -> Vec<String> {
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
fn join_shell_options(options: &[String]) -> String {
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

fn quote_arg(s: &str) -> String {
    if !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':' | '=' | ',')
        })
    {
        return s.to_owned();
    }
    if cfg!(windows) {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
