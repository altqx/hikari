use std::path::Path;

use crate::mux::check::check_against_plan;
use crate::mux::error::refuse_redirected_messages;
use crate::mux::recipes::refuse_hss;
use crate::mux::runner::MuxRunOutcome;
use crate::mux::tool::{DONE_WITH_WARNINGS, path_argument, run_to_its_end, tool_name};
use crate::mux::{
    ChapterSourceChoice, LEGACY_FONT_TYPES_MIN_VERSION, MkvToolNixTools, MuxError, MuxPlan,
    MuxSource, MuxTrackPlan, SourceTrack, TrackFlags, read_source,
};

type Flag = (&'static str, fn(&TrackFlags) -> Option<bool>, bool);

/// Every flag but Default, with what a file that doesn't have it means.
const FLAGS: [Flag; 7] = [
    ("flag-enabled", |flags| flags.enabled, true),
    ("flag-forced", |flags| flags.forced, false),
    (
        "flag-hearing-impaired",
        |flags| flags.hearing_impaired,
        false,
    ),
    ("flag-visual-impaired", |flags| flags.visual_impaired, false),
    (
        "flag-text-descriptions",
        |flags| flags.text_descriptions,
        false,
    ),
    ("flag-original", |flags| flags.original, false),
    ("flag-commentary", |flags| flags.commentary, false),
];

/// Whether `plan` only changes what mkvpropedit can change in its video: the title, the names,
/// languages, flags and tags of tracks, the chapters and the attachments.
pub fn can_edit_in_place(plan: &MuxPlan, source: &MuxSource) -> bool {
    let kept = || plan.tracks.iter().filter(|track| track.keep);
    let has_every_track = kept()
        .map(|track| (track.from_source, track.source_track_id))
        .eq(source.tracks.iter().map(|track| (true, track.id)));
    let is_header_only = |track: &MuxTrackPlan| {
        let plain = MuxTrackPlan {
            from_source: true,
            name: track.name.clone(),
            language: track.language.clone(),
            flags: track.flags,
            tags_file: track.tags_file.clone(),
            source_bytes: track.source_bytes,
            ..MuxTrackPlan::new(
                &track.source_file,
                track.source_track_id,
                track.track_type,
                &track.codec,
            )
        };
        *track == plain
    };
    source.container_type == "Matroska"
        && has_every_track
        && kept().all(is_header_only)
        && plan.segment_info_file.is_none()
        && plan.additional_options.is_empty()
        && plan.split_args.is_empty()
        && !plan.webm_mode
        && !plan.stop_after_video_ends
}

/// The arguments that make mkvpropedit turn `video` into what `plan` would mux.
pub fn propedit_args(
    plan: &MuxPlan,
    video: &Path,
    source: &MuxSource,
    tools: &MkvToolNixTools,
) -> Result<Vec<String>, MuxError> {
    let mut args = vec![path_argument(video)];
    let mut push = |option: &str, value: String| args.extend([option.to_owned(), value]);
    let title = plan.title.as_deref().unwrap_or_default();
    if title != source.title.as_deref().unwrap_or_default() {
        push("--edit", "info".to_owned());
        push_text(&mut push, "title", title);
    }
    let kept = plan.tracks.iter().filter(|track| track.keep);
    for (at, (track, own)) in kept.zip(&source.tracks).enumerate() {
        let selector = format!("track:{}", at + 1);
        push("--edit", selector.clone());
        push_header(&mut push, track, own);
        if let Some(tags) = &track.tags_file {
            push("--tags", format!("{selector}:{}", path_argument(tags)));
        }
    }
    if let Some(tags) = &plan.global_tags_file {
        push("--tags", format!("global:{}", path_argument(tags)));
    }
    match (plan.chapters_choice, &plan.chapters_file) {
        (ChapterSourceChoice::Hss, Some(file)) => push("--chapters", path_argument(file)),
        (ChapterSourceChoice::None, _) if source.chapter_count > 0 => {
            push("--chapters", String::new());
        }
        _ => {}
    }
    for gone in plan.source_attachments.iter().filter(|one| !one.keep) {
        let mut own = source.attachments.iter();
        let uid = own.find(|own| own.id == gone.id).and_then(|own| own.uid);
        let selector = uid.map_or(gone.id.to_string(), |uid| format!("={uid}"));
        push("--delete-attachment", selector);
    }
    for added in plan.attachments.iter().filter(|added| added.keep) {
        refuse_hss(&added.path)?;
        let mime_type = added.written_mime_type(plan.legacy_font_types);
        push("--attachment-name", added.name.clone());
        push("--attachment-mime-type", mime_type.to_owned());
        if let Some(description) = &added.description {
            push("--attachment-description", description.clone());
        }
        push("--add-attachment", path_argument(&added.path));
    }
    if plan.legacy_font_types && tools.version >= LEGACY_FONT_TYPES_MIN_VERSION {
        args.push("--enable-legacy-font-mime-types".to_owned());
    }
    refuse_redirected_messages(&args)?;
    Ok(args)
}

fn push_text(push: &mut impl FnMut(&str, String), property: &str, text: &str) {
    if text.is_empty() {
        push("--delete", property.to_owned());
    } else {
        push("--set", format!("{property}={text}"));
    }
}

fn push_header(push: &mut impl FnMut(&str, String), track: &MuxTrackPlan, own: &SourceTrack) {
    if let Some(name) = &track.name
        && name != own.name.as_deref().unwrap_or_default()
    {
        push_text(push, "name", name);
    }
    if let Some(language) = &track.language
        && language != own.effective_language()
    {
        push("--set", format!("language={language}"));
    }
    let is_default = track.flags.default.or(own.flags.default);
    let mut set = |flag: &str, on: bool| push("--set", format!("{flag}={}", u8::from(on)));
    set("flag-default", is_default.unwrap_or(true));
    for (name, flag, when_missing) in FLAGS {
        let is_new = |on: &bool| *on != flag(&own.flags).unwrap_or(when_missing);
        if let Some(on) = flag(&track.flags).filter(is_new) {
            set(name, on);
        }
    }
}

/// Changes `video` itself into what `plan` would mux, and checks it. `source` is the video as the
/// plan was made for it.
pub fn edit_in_place(
    tools: &MkvToolNixTools,
    plan: &MuxPlan,
    video: &Path,
    source: &MuxSource,
) -> Result<MuxRunOutcome, MuxError> {
    let program = tools.mkvpropedit.as_deref().ok_or(MuxError::ToolMissing)?;
    let args = propedit_args(plan, video, source, tools)?;
    if read_source(tools, video, None)? != *source {
        return Err(MuxError::VideoChanged {
            file: video.to_path_buf(),
        });
    }
    let answer = run_to_its_end(program, &args)?;
    let said = answer.text();
    if answer.exit_code > DONE_WITH_WARNINGS {
        return Err(MuxError::ToolFailed {
            tool: tool_name(program),
            said,
        });
    }
    let has_warnings = answer.exit_code == DONE_WITH_WARNINGS;
    Ok(MuxRunOutcome {
        exit_code: answer.exit_code,
        final_output: video.to_path_buf(),
        partial_output: None,
        warnings: said
            .lines()
            .filter(|_| has_warnings)
            .map(str::to_owned)
            .collect(),
        errors: Vec::new(),
        mismatches: check_against_plan(tools, plan, video, None)?,
        log_lines: Vec::new(),
        crc32: None,
        whole_fonts: Vec::new(),
    })
}
