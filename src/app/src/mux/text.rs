use std::path::{Path, PathBuf};

use gpui::{App, SharedString};
use hikari_fonts::FontError;
use hikari_hss::{GeneratorFailure, IncludeError};
use hikari_hss_compile::{Problem, ProblemKind};
use hikari_matroska::mux::mtxcfg::NotImported;
use hikari_matroska::mux::picks::PicksLeftOut;
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::runner::MuxRunOutcome;
use hikari_matroska::mux::{MuxError, MuxMismatch, TrackFlag, TrackMismatch, TrackType};
use hikari_mkv_panel::chapter_time;
use hikari_mkv_panel::chapters::nearest_ms;

use super::batch::NotQueued;
use super::fonts::{FontCheck, FontCheckError, FontTicks};
use super::hss::{FromHss, NotCompiled};
use super::presets::PresetUnread;
use super::template::preset_name;
use super::{LeftOut, NotAdded};
use crate::lifecycle::dialog_window::{tr, tr_args, tr_count};
use crate::problem_text::problem_text;

pub(super) fn name(file: &Path) -> String {
    file.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1e9)
}

pub(super) fn not_compiled(why: &NotCompiled, title: &str, cx: &App) -> SharedString {
    let about = |id: &str| tr_args(cx, id, &[("file", title.to_owned())]);
    match why {
        NotCompiled::Refused(problem) => refused(problem, cx),
        NotCompiled::Stopped => error(&MuxError::Cancelled, cx),
        NotCompiled::ReadOnly => about("matroska-mux-hss-read-only"),
        NotCompiled::NotSaveable => about("matroska-mux-hss-not-saveable"),
    }
}

fn refused(problem: &Problem, cx: &App) -> SharedString {
    let id = match &problem.kind {
        ProblemKind::Generator(GeneratorFailure::LuaNotAllowed) => {
            "matroska-mux-hss-lua-not-allowed"
        }
        ProblemKind::Generator(GeneratorFailure::NoFrameTimes) => "matroska-mux-hss-no-frame-times",
        _ => "matroska-mux-hss-problem",
    };
    let args = [
        ("file", name(&problem.file)),
        ("line", problem.line.to_string()),
        ("why", problem_text(&problem.kind, cx).to_string()),
    ];
    tr_args(cx, id, &args)
}

pub(super) fn error(error: &MuxError, cx: &App) -> SharedString {
    let with = |id: &str, args: &[(&str, String)]| tr_args(cx, id, args);
    match error {
        MuxError::ToolMissing => tr(cx, "matroska-mux-error-tool-missing"),
        MuxError::ToolTooOld { found, needed } => with(
            "matroska-mux-error-tool-too-old",
            &[("found", found.to_string()), ("needed", needed.to_string())],
        ),
        MuxError::ToolNotStarted { tool, reason } => with(
            "matroska-mux-error-tool-not-started",
            &[("tool", tool.clone()), ("reason", reason.clone())],
        ),
        MuxError::ToolFailed { tool, said } => with(
            "matroska-mux-error-tool-failed",
            &[("tool", tool.clone()), ("said", said.clone())],
        ),
        MuxError::ToolTimedOut { tool } => with(
            "matroska-mux-error-tool-timed-out",
            &[("tool", tool.clone())],
        ),
        MuxError::NoVideo => tr(cx, "matroska-mux-error-no-video"),
        MuxError::NoOutput => tr(cx, "matroska-mux-error-choose-output"),
        MuxError::OutputReplacesInput => tr(cx, "matroska-mux-error-output-replaces-input"),
        MuxError::OutputExists { files } => match files.as_slice() {
            [file] => with("matroska-mux-error-output-exists", &[("file", name(file))]),
            _ => with(
                "matroska-mux-error-outputs-exist",
                &[("files", names(files))],
            ),
        },
        MuxError::PartIsLink { file } => {
            with("matroska-mux-error-part-is-link", &[("file", name(file))])
        }
        MuxError::NumberInName { file } => with(
            "matroska-mux-error-number-in-name",
            &[("file", file.display().to_string())],
        ),
        MuxError::NotPutBack { files, reason } => {
            let files = files.iter().map(|file| file.display().to_string());
            let files = files.collect::<Vec<_>>().join(", ");
            with(
                "matroska-mux-error-not-put-back",
                &[("files", files), ("reason", reason.clone())],
            )
        }
        MuxError::VideoChanged { file } => {
            with("matroska-mux-error-video-changed", &[("file", name(file))])
        }
        MuxError::VideoInQueue { file } => {
            with("matroska-mux-error-video-in-queue", &[("file", name(file))])
        }
        MuxError::VideoInUse { file } => {
            with("matroska-mux-error-video-in-use", &[("file", name(file))])
        }
        MuxError::StretchWithAppended => tr(cx, "matroska-mux-error-stretch-appended"),
        MuxError::OutputBusy { file } => {
            with("matroska-mux-error-output-busy", &[("file", name(file))])
        }
        MuxError::OutputIsSubtitles { file } => with(
            "matroska-mux-error-output-is-subtitles",
            &[("file", name(file))],
        ),
        MuxError::LeadsOutside { file } => with(
            "matroska-mux-error-leads-outside",
            &[("file", file.display().to_string())],
        ),
        MuxError::QueueElsewhere => tr(cx, "matroska-mux-error-queue-elsewhere"),
        MuxError::Crashed => tr(cx, "matroska-mux-error-crashed"),
        MuxError::OutputInQueue { file } => with(
            "matroska-mux-error-output-in-queue",
            &[("file", name(file))],
        ),
        MuxError::NotEnoughSpace { needed, free } => with(
            "matroska-mux-error-not-enough-space",
            &[("needed", gigabytes(*needed)), ("free", gigabytes(*free))],
        ),
        MuxError::HssForbidden { .. } => tr(cx, "matroska-mux-error-hss-forbidden"),
        MuxError::UnsupportedSource { file } => with(
            "matroska-mux-error-unsupported-source",
            &[("file", name(file))],
        ),
        MuxError::Unreadable { file, reason } => with(
            "matroska-mux-error-unreadable",
            &[
                ("file", file.display().to_string()),
                ("reason", reason.clone()),
            ],
        ),
        MuxError::NotWritable { file, reason } => with(
            "matroska-mux-error-not-writable",
            &[
                ("file", file.display().to_string()),
                ("reason", reason.clone()),
            ],
        ),
        MuxError::UnknownNamePart { part } => with(
            "matroska-mux-error-unknown-name-part",
            &[("part", format!("{{{part}}}"))],
        ),
        MuxError::BadSplit { split } => {
            with("matroska-mux-error-bad-split", &[("split", split.clone())])
        }
        MuxError::MessagesRedirected => tr(cx, "matroska-mux-error-messages-redirected"),
        MuxError::UnknownTrackProperty { name } => with(
            "matroska-mux-error-unknown-track-property",
            &[("name", name.clone())],
        ),
        MuxError::BadChapters { reason } => with(
            "matroska-mux-error-bad-chapters",
            &[("reason", reason.clone())],
        ),
        MuxError::ChapterWithoutEnd { start_ns } => {
            let time = chapter_time(nearest_ms(*start_ns)).to_string();
            with("matroska-mux-error-chapter-without-end", &[("time", time)])
        }
        MuxError::BadRecipe { reason } => with(
            "matroska-mux-error-bad-recipe",
            &[("reason", reason.clone())],
        ),
        MuxError::BadMtxcfg { reason } => with(
            "matroska-mux-error-bad-mtxcfg",
            &[("reason", reason.clone())],
        ),
        MuxError::UnsupportedMtxcfgVersion { version } => with(
            "matroska-mux-error-mtxcfg-version",
            &[("version", version.to_string())],
        ),
        MuxError::BadQueueFile { reason } => with(
            "matroska-mux-error-bad-queue",
            &[("reason", reason.clone())],
        ),
        MuxError::NotNameable { file } => with(
            "matroska-mux-error-not-nameable",
            &[("file", file.display().to_string())],
        ),
        MuxError::BadArgument { argument } => with(
            "matroska-mux-error-bad-argument",
            &[("argument", argument.clone())],
        ),
        MuxError::BadJobs { value, max } => with(
            "matroska-mux-error-bad-jobs",
            &[("value", value.clone()), ("max", max.to_string())],
        ),
        MuxError::MissingArgument { after } => with(
            "matroska-mux-error-missing-argument",
            &[("after", after.clone())],
        ),
        MuxError::Cancelled => tr(cx, "matroska-mux-error-cancelled"),
    }
}

pub(super) fn font_error(why: &FontCheckError, cx: &App) -> SharedString {
    match why {
        FontCheckError::Mux(why) => error(why, cx),
        FontCheckError::Renderer(FontError::RendererUnavailable) => {
            tr(cx, "matroska-mux-error-no-renderer")
        }
        FontCheckError::Renderer(FontError::InvalidInput) => {
            tr(cx, "matroska-mux-error-not-drawable")
        }
        FontCheckError::Renderer(FontError::Cancelled) => tr(cx, "matroska-mux-error-cancelled"),
        FontCheckError::Renderer(FontError::Io(said)) => SharedString::from(said.clone()),
    }
}

/// Why the tracks of the file called `name` weren't added.
pub(super) fn not_added(why: &NotAdded, name: &str, cx: &App) -> SharedString {
    match why {
        NotAdded::Mux(why) => error(why, cx),
        NotAdded::Hss(why) => not_compiled(why, name, cx),
    }
}

pub(super) fn not_imported(what: &NotImported, cx: &App) -> SharedString {
    let id = match what {
        NotImported::AppendedFiles => "matroska-mux-not-imported-appended",
        NotImported::AudioEmphasis => "matroska-mux-not-imported-emphasis",
        NotImported::ChapterFile => "matroska-mux-not-imported-chapter-file",
        NotImported::ChapterGeneration => "matroska-mux-not-imported-generation",
        NotImported::Playlist => "matroska-mux-not-imported-playlist",
        NotImported::File(file) => {
            let args = [("file", file.display().to_string())];
            return tr_args(cx, "matroska-mux-not-imported-file", &args);
        }
    };
    tr(cx, id)
}

pub(super) fn track_type(kind: TrackType) -> &'static str {
    match kind {
        TrackType::Video => "matroska-mux-type-video",
        TrackType::Audio => "matroska-mux-type-audio",
        TrackType::Subtitles => "matroska-mux-type-subtitles",
        TrackType::Buttons => "matroska-mux-type-buttons",
    }
}

pub(super) fn on_or_off(on: bool) -> &'static str {
    if on {
        "matroska-mux-flag-on"
    } else {
        "matroska-mux-flag-off"
    }
}

pub(super) fn flag_name(flag: TrackFlag) -> &'static str {
    match flag {
        TrackFlag::Default => "matroska-mux-flag-default",
        TrackFlag::Enabled => "matroska-mux-flag-enabled",
        TrackFlag::Forced => "matroska-mux-flag-forced",
        TrackFlag::HearingImpaired => "matroska-mux-flag-hearing-impaired",
        TrackFlag::VisualImpaired => "matroska-mux-flag-visual-impaired",
        TrackFlag::TextDescriptions => "matroska-mux-flag-text-descriptions",
        TrackFlag::Original => "matroska-mux-flag-original",
        TrackFlag::Commentary => "matroska-mux-flag-commentary",
    }
}

/// How the fonts are, and whether that is a warning.
pub(super) fn fonts(check: &FontCheck, ticks: &FontTicks, cx: &App) -> (SharedString, bool) {
    let problems = [
        ("matroska-mux-fonts-missing", check.missing.len()),
        ("matroska-mux-fonts-substituted", check.substituted.len()),
        (
            "matroska-mux-fonts-without-characters",
            check.without_characters.len(),
        ),
    ];
    if let Some((id, count)) = problems.into_iter().find(|(_, count)| *count > 0) {
        return (tr_count(cx, id, count as i64, &[]), true);
    }
    if check.waits_for_a_tick(ticks) {
        return (tr(cx, "matroska-mux-fonts-left-out"), true);
    }
    match check.used() {
        0 => (tr(cx, "matroska-mux-fonts-none-used"), false),
        _ if !check.looks_the_same => (tr(cx, "matroska-mux-fonts-look-different"), true),
        used => (
            tr_count(cx, "matroska-mux-fonts-all-found", used as i64, &[]),
            false,
        ),
    }
}

/// What the plan doesn't have although the preset or the file asks for it.
pub(super) fn left_out(preset: LeftOut, picks: &PicksLeftOut, cx: &App) -> Vec<SharedString> {
    let left_out = [
        (preset.options, "matroska-mux-preset-options-left-out"),
        (preset.output, "matroska-mux-preset-output-left-out"),
        (picks.options, "matroska-mux-picks-options-left-out"),
        (
            picks.output || picks.files,
            "matroska-mux-picks-files-left-out",
        ),
    ];
    let mut notes: Vec<SharedString> = left_out
        .into_iter()
        .filter(|(is_left_out, _)| *is_left_out)
        .map(|(_, id)| tr(cx, id))
        .collect();
    if !picks.fields.is_empty() {
        let args = [("fields", picks.fields.join(", "))];
        notes.push(tr_args(cx, "matroska-mux-picks-unknown-fields", &args));
    }
    if !picks.attachments.is_empty() {
        let args = [("names", picks.attachments.join(", "))];
        notes.push(tr_args(cx, "matroska-mux-picks-attachments-gone", &args));
    }
    if !picks.name_parts.is_empty() {
        let args = [("parts", picks.name_parts.join(", "))];
        notes.push(tr_args(cx, "matroska-mux-picks-unknown-name-parts", &args));
    }
    notes
}

/// What a `.hss` has that the mux doesn't.
pub(super) fn hss_left_out(hss: Option<&FromHss>, cx: &App) -> Vec<SharedString> {
    let Some(hss) = hss else {
        return Vec::new();
    };
    let chapters = (hss.included_chapters_left_out)
        .then(|| tr(cx, "matroska-mux-hss-included-chapters-left-out"));
    let video = hss
        .unread_video
        .iter()
        .cloned()
        .map(ProblemKind::VideoNotRead);
    let fonts = hss.missing_fonts.iter().cloned();
    let fonts = video.chain(fonts.map(ProblemKind::FontNotFound));
    let fonts = fonts.map(|problem| problem_text(&problem, cx));
    chapters.into_iter().chain(fonts).collect()
}

pub(super) fn preset_unread(why: &PresetUnread, cx: &App) -> SharedString {
    let first_line = |reason: &str| reason.lines().next().unwrap_or_default().to_owned();
    match why {
        PresetUnread::ProjectFile { file, line, reason } => {
            let mut file = file.display().to_string();
            if *line > 0 {
                file.push_str(&format!(":{line}"));
            }
            let args = [("file", file), ("reason", first_line(reason))];
            tr_args(cx, "matroska-mux-project-file-unreadable", &args)
        }
        PresetUnread::Preset { id, reason } => {
            let name = preset_name(id, cx).to_string();
            let args = [("name", name), ("reason", first_line(reason))];
            tr_args(cx, "matroska-mux-preset-unreadable", &args)
        }
    }
}

/// Why an episode called `name` was not queued.
pub(super) fn not_queued(why: &NotQueued, name: &str, cx: &App) -> SharedString {
    match why {
        NotQueued::NoVideo => tr(cx, "matroska-mux-not-queued-no-video"),
        NotQueued::VideoOutside => tr(cx, "matroska-mux-picks-video-outside"),
        NotQueued::VideoMissing(video) => tr_args(
            cx,
            "matroska-mux-picks-video-missing",
            &[("file", video.clone())],
        ),
        NotQueued::NotAdded(file, why) => not_added(why, &self::name(file), cx),
        NotQueued::TracksGone(tracks) => tr_args(
            cx,
            "matroska-mux-error-picked-tracks-gone",
            &[("tracks", tracks.join(", "))],
        ),
        NotQueued::ChoicesLeftOut => tr(cx, "matroska-mux-not-queued-choices-left-out"),
        NotQueued::SameOutput => tr(cx, "matroska-mux-not-queued-same-output"),
        NotQueued::SeriesUnread(IncludeError::NotFound(file)) => tr_args(
            cx,
            "matroska-mux-not-queued-series-missing",
            &[("file", file.clone())],
        ),
        NotQueued::SeriesUnread(_) => tr(cx, "matroska-mux-not-queued-series-unreadable"),
        NotQueued::NotOurs(output) => tr_args(
            cx,
            "matroska-mux-not-queued-not-ours",
            &[("file", names(output))],
        ),
        NotQueued::NotCompiled(why) => not_compiled(why, name, cx),
        NotQueued::Mux(why) => error(why, cx),
        NotQueued::Fonts(why) => font_error(why, cx),
    }
}

pub(super) fn parts_made(outcome: &MuxRunOutcome, cx: &App) -> Option<SharedString> {
    let count = outcome.outputs.len();
    (count > 1).then(|| tr_count(cx, "matroska-mux-done-parts", count as i64, &[]))
}

fn names(files: &[PathBuf]) -> String {
    let names: Vec<String> = files.iter().map(|file| name(file)).collect();
    names.join(", ")
}

/// What to say below the headline of a mux that ended.
pub(super) fn notes_of(outcome: &MuxRunOutcome, cx: &App) -> Vec<SharedString> {
    let own = |lines: &[String]| -> Vec<SharedString> {
        lines.iter().cloned().map(SharedString::from).collect()
    };
    let mut notes = match outcome.state() {
        MuxJobState::DoneWithWarnings => own(&outcome.warnings),
        MuxJobState::Failed => {
            let mut lines = own(&outcome.errors);
            lines.extend(outcome.mismatches.iter().map(|m| mismatch(m, cx)));
            if lines.is_empty() {
                lines = own(&outcome.log_lines);
            }
            match outcome.outputs.as_slice() {
                [] => {}
                [_] => lines.push(tr(cx, "matroska-mux-partial-kept")),
                parts => lines.push(tr_args(
                    cx,
                    "matroska-mux-partial-parts-kept",
                    &[("files", names(parts))],
                )),
            }
            lines
        }
        _ => Vec::new(),
    };
    if !outcome.old_parts.is_empty() {
        let args = [("files", names(&outcome.old_parts))];
        notes.push(tr_args(cx, "matroska-mux-old-parts", &args));
    }
    if !outcome.other_parts.is_empty() {
        let args = [("files", names(&outcome.other_parts))];
        notes.push(tr_args(cx, "matroska-mux-other-parts", &args));
    }
    notes.extend(whole_fonts(&outcome.whole_fonts, cx));
    notes
}

pub(super) fn whole_fonts(fonts: &[String], cx: &App) -> Option<SharedString> {
    let args = [("fonts", fonts.join(", "))];
    (!fonts.is_empty()).then(|| tr_args(cx, "matroska-mux-fonts-whole", &args))
}

pub(super) fn mismatch(mismatch: &MuxMismatch, cx: &App) -> SharedString {
    let differs = |id: &str, expected: String, found: String| {
        tr_args(cx, id, &[("expected", expected), ("found", found)])
    };
    match mismatch {
        MuxMismatch::CouldNotCheck(why) => tr_args(
            cx,
            "matroska-mux-check-not-possible",
            &[("reason", error(why, cx).to_string())],
        ),
        MuxMismatch::Title { expected, found } => {
            differs("matroska-mux-check-title", expected.clone(), found.clone())
        }
        MuxMismatch::TrackCount { expected, found } => differs(
            "matroska-mux-check-track-count",
            expected.to_string(),
            found.to_string(),
        ),
        MuxMismatch::EditionCount { expected, found } => differs(
            "matroska-mux-check-edition-count",
            expected.to_string(),
            found.to_string(),
        ),
        MuxMismatch::Track { number, what } => track(*number, what, cx),
        MuxMismatch::AttachmentMissing { name } => tr_args(
            cx,
            "matroska-mux-check-attachment-missing",
            &[("name", name.clone())],
        ),
        MuxMismatch::AttachmentDiffers { name } => tr_args(
            cx,
            "matroska-mux-check-attachment-differs",
            &[("name", name.clone())],
        ),
        MuxMismatch::AttachmentNotLeftOut { name } => tr_args(
            cx,
            "matroska-mux-check-attachment-not-left-out",
            &[("name", name.clone())],
        ),
        MuxMismatch::Edition { number } => tr_args(
            cx,
            "matroska-mux-check-edition",
            &[("number", number.to_string())],
        ),
        MuxMismatch::Fonts { number } => tr_args(
            cx,
            "matroska-mux-check-fonts",
            &[("number", number.to_string())],
        ),
        MuxMismatch::InputHash => tr(cx, "matroska-mux-check-input-hash"),
    }
}

fn track(number: usize, what: &TrackMismatch, cx: &App) -> SharedString {
    let on_off = |on: bool| tr(cx, on_or_off(on)).to_string();
    let (what, expected, found) = match what {
        TrackMismatch::Type { expected, found } => (
            "matroska-mux-field-type",
            tr(cx, track_type(*expected)).to_string(),
            tr(cx, track_type(*found)).to_string(),
        ),
        TrackMismatch::Codec { expected, found } => {
            ("matroska-mux-field-codec", expected.clone(), found.clone())
        }
        TrackMismatch::Name { expected, found } => {
            ("matroska-mux-field-name", expected.clone(), found.clone())
        }
        TrackMismatch::Language { expected, found } => (
            "matroska-mux-field-language",
            expected.clone(),
            found.clone(),
        ),
        TrackMismatch::Flag {
            flag: which,
            expected,
            found,
        } => (flag_name(*which), on_off(*expected), on_off(*found)),
    };
    tr_args(
        cx,
        "matroska-mux-check-track",
        &[
            ("number", number.to_string()),
            ("what", tr(cx, what).to_string()),
            ("expected", expected),
            ("found", found),
        ],
    )
}
