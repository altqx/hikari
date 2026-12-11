use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mux::{
    ChapterSourceChoice, MuxAttachmentPlan, MuxError, MuxPlan, MuxProblem, MuxSource, MuxTrackPlan,
    TrackFlags, TrackType, font_mime_type,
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
    let preset: MuxPreset = toml::from_str(toml_str).map_err(|e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!("Invalid mux preset TOML: {e}"),
        )
    })?;
    Ok(ProjectMuxConfig {
        default_preset: preset,
        preset: BTreeMap::new(),
        files: BTreeMap::new(),
    })
}

/// Applies `preset` rules to `source` tracks and external compiled subtitle tracks to build a [`MuxPlan`].
pub fn build_plan_from_preset(
    preset: &MuxPreset,
    source_path: &Path,
    source: &MuxSource,
    external_subtitles: &[(&Path, Option<&str>, Option<&str>)],
    output_path: PathBuf,
) -> Result<MuxPlan, MuxError> {
    if !source.has_video() {
        return Err(MuxError::new(
            MuxProblem::InvalidInput,
            "Source file has no video track.",
        ));
    }

    let mut tracks = Vec::new();
    for st in &source.tracks {
        let mut plan = MuxTrackPlan {
            source_file: source_path.to_path_buf(),
            source_track_id: st.id,
            track_type: st.track_type,
            codec: st.codec.clone(),
            keep: !st.from_earlier_hikarisub_mux,
            from_source: true,
            name: st.name.clone(),
            language: Some(st.effective_language().to_owned()),
            flags: st.flags,
            delay_ms: None,
            stretch_by: None,
            default_duration: None,
            timestamps_file: None,
            charset: None,
            cues: None,
            compression: None,
            additional_options: Vec::new(),
        };
        if st.track_type == TrackType::Subtitles && plan.flags.default.is_none() {
            plan.flags.default = Some(false);
        }
        apply_first_matching_rule(&preset.rule, &mut plan);
        tracks.push(plan);
    }

    for &(sub_path, name, lang) in external_subtitles {
        if is_hss_path(sub_path) {
            return Err(MuxError::new(
                MuxProblem::HssForbidden,
                "A .hss can't go in the MKV. Compile it to ASS before muxing.",
            ));
        }
        let mut plan = MuxTrackPlan {
            source_file: sub_path.to_path_buf(),
            source_track_id: 0,
            track_type: TrackType::Subtitles,
            codec: "SubStationAlpha".to_owned(),
            keep: true,
            from_source: false,
            name: name.map(str::to_owned),
            language: lang.map(str::to_owned).or_else(|| Some("und".to_owned())),
            flags: TrackFlags {
                default: Some(true),
                enabled: Some(true),
                ..TrackFlags::default()
            },
            delay_ms: None,
            stretch_by: None,
            default_duration: None,
            timestamps_file: None,
            charset: None,
            cues: None,
            compression: None,
            additional_options: Vec::new(),
        };
        apply_first_matching_rule(&preset.rule, &mut plan);
        tracks.push(plan);
    }

    let additional_options = split_shell_options(&preset.options);
    Ok(MuxPlan {
        output_path,
        title: preset.title.clone().or_else(|| source.title.clone()),
        deterministic_seed: None,
        tracks,
        keep_source_attachments: true,
        attachments: Vec::new(),
        chapters_choice: preset.chapters.unwrap_or(ChapterSourceChoice::Video),
        chapters_file: None,
        global_tags_file: None,
        legacy_font_types: preset.legacy_font_types,
        webm_mode: false,
        stop_after_video_ends: false,
        split_args: Vec::new(),
        additional_options,
        input_hash: None,
    })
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
        subset_fonts: false,
        options: plan.additional_options.join(" "),
        rule: rules,
    }
}

/// Builds the exact `@options.json` argument vector for `mkvmerge --gui-mode @options.json`.
///
/// Validates that no `.hss` file enters as a track or attachment and that `output_path` never
/// replaces any input file (Q939).
pub fn build_mkvmerge_options(plan: &MuxPlan) -> Result<Vec<String>, MuxError> {
    if plan.output_path.as_os_str().is_empty() {
        return Err(MuxError::new(
            MuxProblem::InvalidInput,
            "Output path cannot be empty.",
        ));
    }

    let mut args = vec!["--output".to_owned(), path_str(&plan.output_path)];

    if let Some(seed) = plan.deterministic_seed {
        args.push("--deterministic".to_owned());
        args.push(seed.to_string());
    }
    if let Some(title) = &plan.title
        && !title.is_empty()
    {
        args.push("--title".to_owned());
        args.push(title.clone());
    }
    if plan.webm_mode {
        args.push("--webm".to_owned());
    }
    if plan.stop_after_video_ends {
        args.push("--stop-after-video-ends".to_owned());
    }
    args.extend(plan.split_args.iter().cloned());

    if let Some(tags) = &plan.global_tags_file {
        args.push("--global-tags".to_owned());
        args.push(path_str(tags));
    }

    match plan.chapters_choice {
        ChapterSourceChoice::Hss => {
            if let Some(chap) = &plan.chapters_file {
                args.push("--chapters".to_owned());
                args.push(path_str(chap));
            }
        }
        ChapterSourceChoice::Video => {}
        ChapterSourceChoice::None => {
            args.push("--no-chapters".to_owned());
        }
    }

    let mut file_order: Vec<PathBuf> = Vec::new();
    for track in &plan.tracks {
        if is_hss_path(&track.source_file) {
            return Err(MuxError::new(
                MuxProblem::HssForbidden,
                "A .hss can't go in the MKV. Add its compiled ASS instead.",
            ));
        }
        if paths_equal(&track.source_file, &plan.output_path) {
            return Err(MuxError::new(
                MuxProblem::OutputReplacesInput,
                "The output would replace an input.",
            ));
        }
        if !file_order.contains(&track.source_file) {
            file_order.push(track.source_file.clone());
        }
    }

    let mut track_order_spec: Vec<String> = Vec::new();
    for (file_idx, file) in file_order.iter().enumerate() {
        let file_tracks: Vec<&MuxTrackPlan> = plan
            .tracks
            .iter()
            .filter(|t| &t.source_file == file)
            .collect();
        let kept_video: Vec<String> = kept_ids(&file_tracks, TrackType::Video);
        let kept_audio: Vec<String> = kept_ids(&file_tracks, TrackType::Audio);
        let kept_subs: Vec<String> = kept_ids(&file_tracks, TrackType::Subtitles);

        push_track_filter(&mut args, "--video-tracks", "--no-video", &kept_video);
        push_track_filter(&mut args, "--audio-tracks", "--no-audio", &kept_audio);
        push_track_filter(&mut args, "--subtitle-tracks", "--no-subtitles", &kept_subs);
        if file_idx == 0 && !plan.keep_source_attachments {
            args.push("--no-attachments".to_owned());
        }
        if file_idx == 0 && plan.chapters_choice == ChapterSourceChoice::Hss {
            args.push("--no-chapters".to_owned());
        }

        for t in &file_tracks {
            if !t.keep {
                continue;
            }
            let tid = t.source_track_id;
            if let Some(lang) = &t.language
                && !lang.is_empty()
            {
                args.push("--language".to_owned());
                args.push(format!("{tid}:{lang}"));
            }
            if let Some(name) = &t.name {
                args.push("--track-name".to_owned());
                args.push(format!("{tid}:{name}"));
            }
            push_flag(&mut args, "--default-track-flag", tid, t.flags.default);
            push_flag(&mut args, "--track-enabled-flag", tid, t.flags.enabled);
            push_flag(&mut args, "--forced-display-flag", tid, t.flags.forced);
            push_flag(
                &mut args,
                "--hearing-impaired-flag",
                tid,
                t.flags.hearing_impaired,
            );
            push_flag(
                &mut args,
                "--visual-impaired-flag",
                tid,
                t.flags.visual_impaired,
            );
            push_flag(
                &mut args,
                "--text-descriptions-flag",
                tid,
                t.flags.text_descriptions,
            );
            push_flag(&mut args, "--original-flag", tid, t.flags.original);
            push_flag(&mut args, "--commentary-flag", tid, t.flags.commentary);
            if let Some(delay) = t.delay_ms {
                args.push("--sync".to_owned());
                if let Some(stretch) = &t.stretch_by {
                    args.push(format!("{tid}:{delay},{stretch}"));
                } else {
                    args.push(format!("{tid}:{delay}"));
                }
            }
            if let Some(dur) = &t.default_duration {
                args.push("--default-duration".to_owned());
                args.push(format!("{tid}:{dur}"));
            }
            if let Some(ts) = &t.timestamps_file {
                args.push("--timestamps".to_owned());
                args.push(format!("{tid}:{}", path_str(ts)));
            }
            if let Some(cs) = &t.charset {
                args.push("--sub-charset".to_owned());
                args.push(format!("{tid}:{cs}"));
            }
            if let Some(cues) = &t.cues {
                args.push("--cues".to_owned());
                args.push(format!("{tid}:{cues}"));
            }
            if let Some(comp) = &t.compression {
                args.push("--compression".to_owned());
                args.push(format!("{tid}:{comp}"));
            }
            args.extend(t.additional_options.iter().cloned());
        }

        args.push("(".to_owned());
        args.push(path_str(file));
        args.push(")".to_owned());
    }

    for t in &plan.tracks {
        if !t.keep {
            continue;
        }
        if let Some(file_idx) = file_order.iter().position(|f| f == &t.source_file) {
            track_order_spec.push(format!("{file_idx}:{}", t.source_track_id));
        }
    }

    for att in &plan.attachments {
        if !att.keep {
            continue;
        }
        if is_hss_path(&att.path) {
            return Err(MuxError::new(
                MuxProblem::HssForbidden,
                "A .hss can't go in the MKV. Add it as subtitles to mux its compiled ASS.",
            ));
        }
        if paths_equal(&att.path, &plan.output_path) {
            return Err(MuxError::new(
                MuxProblem::OutputReplacesInput,
                "The output would replace an input.",
            ));
        }
        let mime = if att.is_font {
            font_mime_type(&att.name, plan.legacy_font_types).to_owned()
        } else {
            att.mime_type.clone()
        };
        args.push("--attachment-name".to_owned());
        args.push(att.name.clone());
        args.push("--attachment-mime-type".to_owned());
        args.push(mime);
        if let Some(desc) = &att.description
            && !desc.is_empty()
        {
            args.push("--attachment-description".to_owned());
            args.push(desc.clone());
        }
        args.push("--attach-file".to_owned());
        args.push(path_str(&att.path));
    }

    if !track_order_spec.is_empty() {
        args.push("--track-order".to_owned());
        args.push(track_order_spec.join(","));
    }

    args.extend(plan.additional_options.iter().cloned());
    Ok(args)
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
) -> Result<ExportedRecipeBundle, MuxError> {
    let options = build_mkvmerge_options(plan)?;
    let options_json = serde_json::to_string_pretty(&options)
        .map_err(|e| MuxError::new(MuxProblem::InvalidInput, format!("JSON encode error: {e}")))?;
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
    pub not_imported: Vec<String>,
}

/// Imports a MKVToolNix GUI `.mtxcfg` file (JSON or legacy INI, versions 1–3).
pub fn import_mtxcfg(bytes: &[u8]) -> Result<ImportedMtxcfg, MuxError> {
    let text = std::str::from_utf8(bytes).map_err(|e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!(".mtxcfg is not valid UTF-8: {e}"),
        )
    })?;
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    if trimmed.starts_with('{') {
        import_mtxcfg_json(trimmed)
    } else if trimmed.starts_with('[') {
        import_mtxcfg_ini(trimmed)
    } else {
        Err(MuxError::new(
            MuxProblem::InvalidInput,
            "Unrecognized .mtxcfg encoding (expected JSON object or INI section).",
        ))
    }
}

fn import_mtxcfg_json(text: &str) -> Result<ImportedMtxcfg, MuxError> {
    let v: Value = serde_json::from_str(text).map_err(|e| {
        MuxError::new(
            MuxProblem::InvalidInput,
            format!("Invalid .mtxcfg JSON: {e}"),
        )
    })?;
    let version = v.get("version").and_then(Value::as_u64).unwrap_or(1) as u32;
    if version > 3 {
        return Err(MuxError::new(
            MuxProblem::UnsupportedMtxcfgVersion,
            format!("Unsupported .mtxcfg version {version}; maximum supported version is 3."),
        ));
    }

    let mut plan = MuxPlan {
        keep_source_attachments: true,
        ..MuxPlan::default()
    };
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
            not_imported.push(
                "Chapter generation kept as --generate-chapters additional option; consider Every N minutes.".to_owned(),
            );
        }
        if let Some(fmt) = non_empty_str(global.get("chapterCueNameFormat")) {
            plan.additional_options
                .push("--cue-chapter-name-format".to_owned());
            plan.additional_options.push(fmt);
            not_imported.push("Chapter cue name format kept as additional option.".to_owned());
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
                not_imported.push("Playlists aren't supported.".to_owned());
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
                    source_file: file_path.clone(),
                    source_track_id: t.get("id").and_then(Value::as_u64).unwrap_or(0),
                    track_type,
                    codec: non_empty_str(t.get("codec")).unwrap_or_default(),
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
                    additional_options: non_empty_str(t.get("additionalOptions"))
                        .map(|s| split_shell_options(&s))
                        .unwrap_or_default(),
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
        return Err(MuxError::new(
            MuxProblem::UnsupportedMtxcfgVersion,
            format!("Unsupported .mtxcfg version {version}; maximum supported version is 3."),
        ));
    }

    let mut plan = MuxPlan {
        keep_source_attachments: true,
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
            plan.tracks.push(MuxTrackPlan {
                source_file: PathBuf::from(&file_name),
                source_track_id: kv
                    .get(&(tsec.clone(), "id".to_owned()))
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                track_type: tt,
                codec: kv
                    .get(&(tsec.clone(), "codec".to_owned()))
                    .cloned()
                    .unwrap_or_default(),
                keep: kv
                    .get(&(tsec.clone(), "muxThis".to_owned()))
                    .map(|s| s != "false")
                    .unwrap_or(true),
                from_source: idx == 0,
                name: kv
                    .get(&(tsec.clone(), "name".to_owned()))
                    .filter(|s| !s.is_empty())
                    .cloned(),
                language: kv
                    .get(&(tsec.clone(), "language".to_owned()))
                    .filter(|s| !s.is_empty())
                    .cloned(),
                flags: TrackFlags::default(),
                delay_ms: None,
                stretch_by: None,
                default_duration: None,
                timestamps_file: None,
                charset: None,
                cues: None,
                compression: None,
                additional_options: Vec::new(),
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

fn kept_ids(tracks: &[&MuxTrackPlan], tt: TrackType) -> Vec<String> {
    tracks
        .iter()
        .filter(|t| t.keep && t.track_type == tt)
        .map(|t| t.source_track_id.to_string())
        .collect()
}

fn push_track_filter(args: &mut Vec<String>, keep_flag: &str, none_flag: &str, ids: &[String]) {
    if ids.is_empty() {
        args.push(none_flag.to_owned());
    } else {
        args.push(keep_flag.to_owned());
        args.push(ids.join(","));
    }
}

fn push_flag(args: &mut Vec<String>, flag: &str, tid: u64, value: Option<bool>) {
    if let Some(b) = value {
        args.push(flag.to_owned());
        args.push(format!("{tid}:{}", if b { "1" } else { "0" }));
    }
}

fn is_hss_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("hss"))
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn split_shell_options(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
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
