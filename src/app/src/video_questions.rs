use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, SharedString};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_video::{VideoSnapshotMode, video_open_policy_from_settings, video_panel_in};
use hikari_seams::{TextMeasurePort, TextMeasureStyle};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    MediaSessionHandle, MessageBoxOutcome, MessageBoxSpec, MessageChoice, MessageChoiceRole,
    NoticeSeverity, ServiceRegistryGlobal, SettingsHandle, ToastLevel, WorkspaceHandle,
    active_shell_window, ask_question,
};
use hikari_subtitle::SubtitleFormat;
use hikari_tools::perspective;
use hikari_tools::resample::{
    ResampleOptions, ResolutionChoice, change_resolution, script_resolution,
};
use hikari_tools::script_resolution::Resolution as ScriptResolution;
use hikari_video::properties::{
    LayoutResMismatch, Resolution, VideoColour, VideoOpenAutoAction, VideoOpenPlan,
    VideoOpenPolicy, VideoOpenPrompt, VideoOpenWarning, VideoPropertyAction,
    apply_video_open_auto_actions, evaluate_video_open_checks,
};
use hikari_video::sources::is_dummy_video;

use crate::lifecycle::{Answer, Sizes, ask_resolution};
use crate::media_commands::{post_notice, translate, translate_args};
use crate::video_wiring::LiveVideoHandle;
use crate::window_media::{
    default_window_state, for_window, media_window, window_state, window_video_panel,
};
use crate::windows::handle_of;

struct Question {
    spec: MessageBoxSpec,
    actions: Vec<(&'static str, VideoOpenAutoAction, i64)>,
    setting: &'static str,
    left: SettingValue,
}

#[derive(Default)]
struct UncheckedVideo(bool);

/// Checks the video that just opened, or puts that off until its window is the active one.
pub(crate) fn check_opened_video(cx: &mut App) {
    default_window_state::<UncheckedVideo>(cx).0 = true;
    check_waiting_video(cx);
}

pub(crate) fn check_waiting_video(cx: &mut App) {
    if media_window(cx) == active_shell_window(cx)
        && std::mem::take(&mut default_window_state::<UncheckedVideo>(cx).0)
    {
        compare_with_subtitles(cx);
    }
}

/// qt-final's `checkShownVideo`: fixes what the settings say to fix and asks about the rest.
fn compare_with_subtitles(cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some((video, size, colour)) = shown_video(cx) else {
        return;
    };
    let policy = cx
        .try_global::<SettingsHandle>()
        .map(|h| video_open_policy_from_settings(h.0.read(cx)))
        .unwrap_or_default();
    let (document, window, mut plan, subtitles) = {
        let ws = ws.read(cx);
        let window = media_window(cx);
        let Some((document, session)) = ws
            .active_in(window)
            .and_then(|document| Some((document, ws.session(document, cx)?)))
        else {
            return;
        };
        let checks = VideoOpenPolicy {
            dont_ask_for_bad_resolution: true,
            ..policy
        };
        let plan = if is_dummy(&video) {
            VideoOpenPlan::default()
        } else {
            evaluate_video_open_checks(session.document(), size, colour, checks)
        };
        let asks_size = !policy.dont_ask_for_bad_resolution
            && ws.destination(document).is_some()
            && session.document().parts().format == SubtitleFormat::Ass;
        let subtitles = asks_size
            .then(|| script_resolution(session.document()))
            .filter(|&made| made != tools_size(size));
        (document, window, plan, subtitles)
    };
    apply(document, &plan.auto_actions, cx);
    let shown = Shown {
        document,
        window,
        video,
    };
    let Some(subtitles) = subtitles else {
        ask_all(questions(plan, cx), &shown, cx);
        return;
    };
    let asked = plan.prompts.len();
    plan.prompts
        .retain(|p| !matches!(p, VideoOpenPrompt::MissingLayoutResolution { .. }));
    let sizes = Sizes {
        subtitles,
        video: tools_size(size),
        missing_layout: plan.prompts.len() < asked,
    };
    let picture = window_video_panel(cx).and_then(|panel| {
        let panel = panel.read(cx);
        panel.capture_snapshot(VideoSnapshotMode::RawVideo, cx).ok()
    });
    let answered = move |answer: Answer, cx: &mut App| {
        if answer.dont_ask {
            let asks_no_more = SettingValue::Bool(true);
            remember(ids::VIDEO_DONT_ASK_FOR_BAD_RESOLUTION, asks_no_more, cx);
        }
        if shown.is_current(cx) {
            fit_to_video(document, sizes, &answer, cx);
        }
        ask_all(questions(plan, cx), &shown, cx);
    };
    ask_resolution(sizes, picture, answered, cx);
}

#[derive(Clone)]
struct Shown {
    document: DocumentId,
    window: WindowId,
    video: PathBuf,
}

impl Shown {
    fn is_current(&self, cx: &mut App) -> bool {
        for_window(self.window, cx, |cx| shown_video(cx))
            .flatten()
            .is_some_and(|(path, _, _)| path == self.video)
    }
}

fn ask_all(questions: Vec<Question>, shown: &Shown, cx: &mut App) {
    let over = video_panel_in(shown.window, cx)
        .and_then(|panel| panel.read(cx).fullscreen_window())
        .or_else(|| handle_of(shown.window, cx));
    for question in questions {
        let shown = shown.clone();
        let Question {
            spec,
            actions,
            setting,
            left,
        } = question;
        let answered = move |outcome: MessageBoxOutcome, cx: &mut App| {
            let chosen = actions
                .into_iter()
                .find(|(id, _, _)| *id == outcome.choice_id);
            if outcome.dont_ask_again {
                let answer = chosen
                    .as_ref()
                    .map_or(left, |(_, _, value)| SettingValue::Int(*value));
                remember(setting, answer, cx);
            }
            if let Some((_, action, _)) = chosen
                && shown.is_current(cx)
            {
                apply(shown.document, &[action], cx);
            }
        };
        ask_question(over, spec, cx, answered);
    }
}

fn tools_size(size: Resolution) -> ScriptResolution {
    ScriptResolution {
        width: size.width,
        height: size.height,
    }
}

struct Measure(Arc<dyn TextMeasurePort>);

impl perspective::TextMeasurePort for Measure {
    fn measure(&mut self, style: &[String], text: &str) -> Option<perspective::TextExtents> {
        let style = TextMeasureStyle::from_ass_style_fields(style);
        let size = self.0.measure(&style, text)?;
        Some(perspective::TextExtents {
            width: size.width,
            height: size.height,
            descent: size.descent,
            extlead: size.ext_lead,
        })
    }
}

/// qt-final's `matchVideoResolution`: one undo step, nothing if the script's size changed meanwhile.
fn fit_to_video(document: DocumentId, sizes: Sizes, answer: &Answer, cx: &mut App) {
    let video = sizes.video;
    if answer.choice == ResolutionChoice::Keep {
        if answer.set_layout {
            let layout = Resolution {
                width: video.width,
                height: video.height,
            };
            let action = VideoOpenAutoAction::SetLayoutResolution(layout);
            apply(document, &[action], cx);
        }
        return;
    }
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).session_entity(document));
    let Some(session) = session else {
        return;
    };
    let mut measure = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|services| Arc::clone(services.0.text_measure()))
        .filter(|port| !port.is_noop())
        .map(Measure);
    let fonts = cx
        .try_global::<MediaSessionHandle>()
        .map(|media| media.0.read(cx).font_environment().clone())
        .unwrap_or_default();
    let installed = measure.as_ref().map(|measure| Arc::clone(&measure.0));
    let leased = |name: &str| fonts.has_face_named(name);
    let falls_back = |font: &str, bold: bool, italic: bool, text: &str| {
        installed
            .as_deref()
            .is_some_and(|measure| fonts.may_fill_in(measure, font, bold, italic, text))
    };
    let (mut unscaled, mut unadjusted) = (0_i64, 0_i64);
    let done = session.update(cx, |entity, cx| {
        entity.update_session(cx, |s| {
            if script_resolution(s.document()) != sizes.subtitles {
                return Ok(());
            }
            let mut count_unscaled = |_: i32, _: &str, _: &str| unscaled += 1;
            let mut count_unadjusted = |_: i32| unadjusted += 1;
            let options = ResampleOptions {
                stretch: answer.choice == ResolutionChoice::Stretch,
                frame_height: video.height,
                layout: answer.set_layout.then_some(video),
                measure: perspective::TextMeasure {
                    port: measure
                        .as_mut()
                        .map(|port| port as &mut dyn perspective::TextMeasurePort),
                    leased: Some(&leased),
                    falls_back_to_leased: Some(&falls_back),
                },
                unscaled: Some(&mut count_unscaled),
                unadjusted: Some(&mut count_unadjusted),
                ..ResampleOptions::default()
            };
            let resample = answer.choice != ResolutionChoice::SizeOnly;
            change_resolution(s, sizes.subtitles, video, resample, options)
        })
    });
    if let Err(err) = done {
        eprintln!("subtitles not fitted to the video: {err:?}");
    }
    for (count, text) in [
        (unscaled, "conversion-value-s-could-not-be"),
        (unadjusted, "conversion-rotated-line-s-could-not"),
    ] {
        if count > 0 {
            let mut args = FluentArgs::new();
            args.set("count", count);
            let title = translate("conversion-resample-subtitles", cx);
            let text = translate_args(text, &args, cx);
            post_notice(ToastLevel::Warning, title, text, cx);
        }
    }
}

fn shown_video(cx: &App) -> Option<(PathBuf, Resolution, VideoColour)> {
    let live = &window_state::<LiveVideoHandle>(cx)?.0;
    let (path, meta, _, _) = live.timeline_snapshot()?;
    let path = path?;
    let size = Resolution {
        width: meta.width,
        height: meta.height,
    };
    let colour = VideoColour {
        color_space: meta.color_space,
        color_range: meta.color_range,
        primaries: meta.primaries,
        transfer: meta.transfer,
    };
    Some((path, size, colour))
}

fn is_dummy(path: &Path) -> bool {
    is_dummy_video(&path.to_string_lossy())
}

fn apply(document: DocumentId, actions: &[VideoOpenAutoAction], cx: &mut App) {
    if actions.is_empty() {
        return;
    }
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).session_entity(document));
    if let Some(session) = session {
        let done = session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| apply_video_open_auto_actions(s, actions))
        });
        if let Err(err) = done {
            eprintln!("video properties not set: {err:?}");
        }
    }
}

fn remember(setting: &str, value: SettingValue, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
        && let Err(err) = settings.update(cx, |s, cx| s.set(setting, value, cx))
    {
        eprintln!("{setting} not saved: {err:?}");
    }
}

fn questions(plan: VideoOpenPlan, cx: &App) -> Vec<Question> {
    let warnings = plan.warnings.into_iter().map(|w| warning(w, cx));
    let prompts = plan.prompts.into_iter().filter_map(|p| prompt(p, cx));
    warnings.chain(prompts).collect()
}

fn warning(warning: VideoOpenWarning, cx: &App) -> Question {
    let (title, text, detail, setting) = match warning {
        VideoOpenWarning::UntaggedMatrix { assumed } => (
            "main-window-untagged-video",
            "main-window-the-video-doesn-t-say",
            with(
                "main-window-hikarisub-guesses-but-other-players",
                &[&assumed],
                cx,
            ),
            ids::VIDEO_UNTAGGED_MATRIX_WARNING,
        ),
        VideoOpenWarning::HdrOrWideGamut => (
            "main-window-hdr-or-wide-gamut-video",
            "main-window-the-video-has-hdr-or",
            translate("main-window-ordinary-subtitles-work-on-it", cx),
            ids::VIDEO_HDR_WARNING,
        ),
    };
    let mut spec = message(title, translate(text, cx), detail, cx);
    spec.severity = NoticeSeverity::Warning;
    Question {
        spec,
        actions: Vec::new(),
        setting,
        left: SettingValue::Bool(false),
    }
}

fn prompt(prompt: VideoOpenPrompt, cx: &App) -> Option<Question> {
    const SET: i64 = VideoPropertyAction::Set as i64;
    const OTHER: i64 = VideoPropertyAction::SetToPlayResOrConvert as i64;
    let mut left = SettingValue::Int(VideoPropertyAction::Ignore as i64);
    let mut leave_is_default = false;
    let (title, text, detail, leave, actions, setting) = match prompt {
        VideoOpenPrompt::ResolutionMismatch(_) => return None,
        VideoOpenPrompt::MissingMatrix { recommended } => (
            "main-window-set-the-ycbcr-matrix",
            translate("main-window-the-subtitles-have-no-ycbcr", cx),
            with(
                "main-window-if-they-are-for-this-4321a742",
                &[&recommended],
                cx,
            ),
            translate("main-window-leave-unset", cx),
            vec![(
                "set",
                with("main-window-set-to", &[&recommended], cx),
                VideoOpenAutoAction::SetMatrix(recommended),
                SET,
            )],
            ids::VIDEO_MISSING_MATRIX,
        ),
        VideoOpenPrompt::MatrixMismatch {
            script,
            recommended,
            convertible,
        } => {
            let mut actions = vec![(
                "set",
                with("main-window-set-to", &[&recommended], cx),
                VideoOpenAutoAction::SetMatrix(recommended.clone()),
                SET,
            )];
            if convertible {
                actions.push((
                    "convert",
                    with(
                        "main-window-convert-colours-and-set-to",
                        &[&recommended],
                        cx,
                    ),
                    VideoOpenAutoAction::ConvertMatrix(recommended.clone()),
                    OTHER,
                ));
            }
            (
                "main-window-ycbcr-matrix-mismatch",
                with(
                    "main-window-the-video-s-ycbcr-matrix",
                    &[&recommended, &script],
                    cx,
                ),
                if convertible {
                    with(
                        "main-window-if-this-video-s-colours-5c4dd57e",
                        &[&script],
                        cx,
                    )
                } else {
                    translate("main-window-if-this-video-s-colours-97eedc29", cx)
                },
                with("main-window-keep", &[&script], cx),
                actions,
                ids::VIDEO_MATRIX_MISMATCH,
            )
        }
        VideoOpenPrompt::MissingLayoutResolution { video, play } => (
            "main-window-set-the-layout-resolution",
            translate("main-window-the-subtitles-have-no-layout", cx),
            with(
                "main-window-if-they-are-for-this-79dfc5f4",
                &[&size(video), &size(play)],
                cx,
            ),
            translate("main-window-leave-unset", cx),
            vec![
                (
                    "set",
                    with("main-window-set-to-the-video-s", &[&size(video)], cx),
                    VideoOpenAutoAction::SetLayoutResolution(video),
                    SET,
                ),
                (
                    "play",
                    with(
                        "main-window-set-to-the-script-resolution",
                        &[&size(play)],
                        cx,
                    ),
                    VideoOpenAutoAction::SetLayoutResolution(play),
                    OTHER,
                ),
            ],
            ids::VIDEO_MISSING_LAYOUT_RES,
        ),
        VideoOpenPrompt::LayoutResolutionMismatch {
            layout,
            video,
            aspect_changed,
        } => {
            left = SettingValue::Int(LayoutResMismatch::Never as i64);
            leave_is_default = true;
            (
                "main-window-layout-resolution-mismatch",
                with(
                    "main-window-the-video-is-and-the",
                    &[&size(video), &size(layout)],
                    cx,
                ),
                translate(
                    if aspect_changed {
                        "main-window-their-aspect-ratios-differ-set"
                    } else {
                        "main-window-this-is-usually-fine-if"
                    },
                    cx,
                ),
                with("main-window-keep", &[&size(layout)], cx),
                vec![(
                    "set",
                    with("main-window-set-to-the-video-s", &[&size(video)], cx),
                    VideoOpenAutoAction::SetLayoutResolution(video),
                    LayoutResMismatch::Never as i64,
                )],
                ids::VIDEO_LAYOUT_RES_MISMATCH,
            )
        }
    };
    let mut spec = message(title, text, detail, cx);
    let choice = |id: &str, label: &SharedString, role, default| {
        MessageChoice::new(id, label.to_string(), role, default)
    };
    spec.choices = vec![choice(
        "leave",
        &leave,
        MessageChoiceRole::Reject,
        leave_is_default,
    )];
    for (i, (id, label, _, _)) in actions.iter().enumerate() {
        let default = i == 0 && !leave_is_default;
        spec.choices
            .push(choice(id, label, MessageChoiceRole::Action, default));
    }
    let actions = actions
        .into_iter()
        .map(|(id, _, action, value)| (id, action, value))
        .collect();
    Some(Question {
        spec,
        actions,
        setting,
        left,
    })
}

fn message(title: &str, text: SharedString, detail: SharedString, cx: &App) -> MessageBoxSpec {
    MessageBoxSpec {
        title: translate(title, cx).to_string(),
        text: text.to_string(),
        detail: Some(detail.to_string()),
        dont_ask: true,
        ..MessageBoxSpec::default()
    }
}

fn with(id: &str, values: &[&str], cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    for (i, value) in values.iter().enumerate() {
        args.set(format!("arg{}", i + 1), (*value).to_owned());
    }
    translate_args(id, &args, cx)
}

fn size(size: Resolution) -> String {
    format!("{} × {}", size.width, size.height)
}
