use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::slice;

use gpui::{App, BorrowAppContext as _, Entity, Global, SharedString, Subscription, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_video::{VideoSnapshotMode, video_open_policy_from_settings};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    BarCommand, CommandError, CommandRegistry, DocumentSessionEntity, InlineBarAction,
    InlineBarSeverity, InlineBarSpec, MessageBoxOutcome, MessageBoxSpec, MessageChoice,
    MessageChoiceRole, NoticeSeverity, PushButtonKind, SettingsHandle, WorkspaceHandle,
    active_shell_window, ask_question, command_window, file_name, inline_bar_order,
    post_undo_notice, register_inline_bar_source, shell_window_handle, window_value,
};
use hikari_subtitle::SubtitleFormat;
use hikari_tools::resample::{ResampleOptions, ResolutionChoice, script_resolution};
use hikari_tools::script_resolution::Resolution as ScriptResolution;
use hikari_tools_ui::change_resolution_with_notices;
use hikari_video::properties::{
    LayoutResMismatch, Resolution, VideoColour, VideoOpenAutoAction, VideoOpenPlan,
    VideoOpenPrompt, VideoOpenWarning, VideoPropertyAction, apply_video_open_auto_actions,
    evaluate_video_open_checks, recommended_matrix,
};
use hikari_video::sources::is_dummy_video;
use serde_json::{Value, json};

use crate::lifecycle::{Answer, Sizes, ask_resolution, close_resolution_question, numbers};
use crate::media_commands::{post_error_notice, translate, translate_args};
use crate::media_tabs::media_path;
use crate::tab_media::tab_media;
use crate::video_wiring::LiveVideoHandle;
use crate::window_media::{default_window_state, for_window, media_window, window_video_panel};

const ANSWER: &str = "app.video_question.answer";
const ACCEPT: &str = "accept";
const LEAVE: &str = "leave";
const MORE: &str = "more";

struct Question {
    spec: MessageBoxSpec,
    actions: Vec<(&'static str, VideoOpenAutoAction, i64)>,
    setting: &'static str,
    left: SettingValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Subtitles,
    Size,
    Matrix,
    Layout,
    UntaggedMatrix,
    Hdr,
}

enum Ask {
    Subtitles { subtitles: PathBuf, video: PathBuf },
    Size(Sizes),
    Prompt(VideoOpenPrompt),
    Warning(VideoOpenWarning),
}

impl Ask {
    fn kind(&self) -> Kind {
        match self {
            Self::Subtitles { .. } => Kind::Subtitles,
            Self::Size(_) => Kind::Size,
            Self::Prompt(
                VideoOpenPrompt::MissingMatrix { .. } | VideoOpenPrompt::MatrixMismatch { .. },
            ) => Kind::Matrix,
            Self::Prompt(
                VideoOpenPrompt::MissingLayoutResolution { .. }
                | VideoOpenPrompt::LayoutResolutionMismatch { .. },
            ) => Kind::Layout,
            Self::Warning(VideoOpenWarning::UntaggedMatrix { .. }) => Kind::UntaggedMatrix,
            Self::Warning(VideoOpenWarning::HdrOrWideGamut) => Kind::Hdr,
        }
    }
}

struct Offer {
    id: u64,
    video: PathBuf,
    subtitles: PathBuf,
}

struct Asked {
    id: u64,
    video: PathBuf,
    waiting: Vec<Kind>,
}

struct Compared {
    question: Shown,
    _edits: Subscription,
}

#[derive(Default)]
struct VideoQuestions {
    last_id: u64,
    offers: HashMap<DocumentId, Offer>,
    asked: HashMap<DocumentId, Asked>,
    compared: Option<Compared>,
}

impl Global for VideoQuestions {}

impl VideoQuestions {
    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shown {
    window: WindowId,
    document: DocumentId,
    asked: u64,
    kind: Kind,
}

#[derive(Default)]
struct UncheckedVideo(bool);

pub(crate) fn install(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(ANSWER, answer_from_bar);
    });
    register_inline_bar_source(inline_bar_order::VIDEO_QUESTION, question_bar, cx);
}

pub(crate) fn check_opened_video(cx: &mut App) {
    default_window_state::<UncheckedVideo>(cx).0 = true;
    check_waiting_video(cx);
}

pub(crate) fn check_waiting_video(cx: &mut App) {
    let window = media_window(cx);
    if window == active_shell_window(cx)
        && !shows_loading_tab(window, cx)
        && std::mem::take(&mut default_window_state::<UncheckedVideo>(cx).0)
    {
        compare_with_subtitles(cx);
    }
}

fn shows_loading_tab(window: WindowId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>().is_some_and(|ws| {
        let ws = ws.0.read(cx);
        ws.active_in(window).is_some_and(|id| ws.is_loading(id))
    })
}

fn shown_document(window: WindowId, cx: &App) -> Option<DocumentId> {
    let workspace = cx.try_global::<WorkspaceHandle>()?;
    workspace.0.read(cx).active_in(window)
}

fn session_of(document: DocumentId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?;
    workspace.0.read(cx).session_entity(document)
}

/// Offers the subtitles found beside a video the user opened, in the tab that got the video.
pub(crate) fn offer_subtitles(subtitles: PathBuf, video: PathBuf, window: WindowId, cx: &mut App) {
    let Some(document) = shown_document(window, cx) else {
        return;
    };
    forget_closed_documents(cx);
    let questions = cx.default_global::<VideoQuestions>();
    let offer = Offer {
        id: questions.next_id(),
        video: media_path(video),
        subtitles,
    };
    questions.offers.insert(document, offer);
    cx.refresh_windows();
}

pub(crate) fn forget_answers(document: DocumentId, cx: &mut App) {
    cx.default_global::<VideoQuestions>()
        .asked
        .remove(&document);
    close_outdated_comparison(cx);
}

pub(crate) fn document_replaced(old: DocumentId, new: DocumentId, cx: &mut App) {
    let questions = cx.default_global::<VideoQuestions>();
    if let Some(offer) = questions.offers.remove(&old) {
        questions.offers.insert(new, offer);
    }
    if let Some(asked) = questions.asked.remove(&old) {
        questions.asked.insert(new, asked);
    }
    close_outdated_comparison(cx);
}

fn forget_closed_documents(cx: &mut App) {
    let open = cx
        .try_global::<WorkspaceHandle>()
        .map(|ws| ws.0.read(cx).open_documents().to_vec())
        .unwrap_or_default();
    let questions = cx.default_global::<VideoQuestions>();
    questions
        .offers
        .retain(|document, _| open.contains(document));
    questions
        .asked
        .retain(|document, _| open.contains(document));
}

fn compare_with_subtitles(cx: &mut App) {
    let window = media_window(cx);
    let Some((document, video)) = shown_document(window, cx).zip(shown_video_in(window, cx)) else {
        return;
    };
    if pending_offer(document, cx).is_some() {
        return;
    }
    let Some((auto_actions, asks)) = checks(document, &video, cx) else {
        return;
    };
    apply(document, &auto_actions, cx);
    forget_closed_documents(cx);
    let questions = cx.default_global::<VideoQuestions>();
    let is_known = |asked: &Asked| asked.video == video.0;
    if !questions.asked.get(&document).is_some_and(is_known) {
        let asked = Asked {
            id: questions.next_id(),
            video: video.0,
            waiting: asks.iter().map(Ask::kind).collect(),
        };
        questions.asked.insert(document, asked);
    }
    close_outdated_comparison(cx);
    cx.refresh_windows();
}

fn checks(
    document: DocumentId,
    (video, size, colour): &ShownVideo,
    cx: &App,
) -> Option<(Vec<VideoOpenAutoAction>, Vec<Ask>)> {
    let policy = cx
        .try_global::<SettingsHandle>()
        .map(|h| video_open_policy_from_settings(h.0.read(cx)))
        .unwrap_or_default();
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session(document, cx)?;
    let mut plan = if is_dummy(video) {
        VideoOpenPlan::default()
    } else {
        evaluate_video_open_checks(session.document(), *size, *colour, policy)
    };
    let video = tools_size(*size);
    let asks_size = !policy.dont_ask_for_bad_resolution
        && workspace.destination(document).is_some()
        && session.document().parts().format == SubtitleFormat::Ass;
    let mut asks = Vec::new();
    if asks_size && script_resolution(session.document()) != video {
        let asked = plan.prompts.len();
        plan.prompts
            .retain(|p| !matches!(p, VideoOpenPrompt::MissingLayoutResolution { .. }));
        asks.push(Ask::Size(Sizes {
            subtitles: script_resolution(session.document()),
            video,
            missing_layout: plan.prompts.len() < asked,
        }));
    }
    asks.extend(plan.prompts.into_iter().map(Ask::Prompt));
    asks.extend(plan.warnings.into_iter().map(Ask::Warning));
    Some((plan.auto_actions, asks))
}

fn pending_offer(document: DocumentId, cx: &App) -> Option<&Offer> {
    let offer = cx.try_global::<VideoQuestions>()?.offers.get(&document)?;
    let video = offer.video.to_string_lossy().into_owned();
    let is_still_wanted =
        tab_media(document, cx).is_some_and(|media| [&media.video, &media.audio].contains(&&video));
    is_still_wanted.then_some(offer)
}

fn shown_question(window: WindowId, cx: &App) -> Option<(Shown, Ask)> {
    let document = shown_document(window, cx)?;
    let found = |asked, ask: Ask| {
        let shown = Shown {
            window,
            document,
            asked,
            kind: ask.kind(),
        };
        (shown, ask)
    };
    if let Some(offer) = pending_offer(document, cx) {
        let ask = Ask::Subtitles {
            subtitles: offer.subtitles.clone(),
            video: offer.video.clone(),
        };
        return Some(found(offer.id, ask));
    }
    let asked = cx.try_global::<VideoQuestions>()?.asked.get(&document)?;
    if asked.waiting.is_empty() {
        return None;
    }
    let video = shown_video_in(window, cx).filter(|(path, _, _)| *path == asked.video)?;
    let (_, asks) = checks(document, &video, cx)?;
    let ask = asks
        .into_iter()
        .find(|ask| asked.waiting.contains(&ask.kind()))?;
    Some(found(asked.id, ask))
}

fn is_shown(question: Shown, cx: &App) -> bool {
    shown_question(question.window, cx).is_some_and(|(shown, _)| shown == question)
}

fn question_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let Some((shown, ask)) = shown_question(window, cx) else {
        return Vec::new();
    };
    let command = |choice: &str| {
        let args = json!({
            "asked": shown.asked,
            "question": format!("{:?}", shown.kind),
            "choice": choice,
        });
        BarCommand::with_args(ANSWER, args)
    };
    let button = |label: String, kind, choice: &str| InlineBarAction {
        icon_role: None,
        label,
        kind,
        enabled: true,
        command: command(choice),
    };
    let text_button = |label: &str, kind, choice| button(translate(label, cx).into(), kind, choice);
    let (primary, normal) = (PushButtonKind::Primary, PushButtonKind::Normal);
    let mut severity = InlineBarSeverity::Info;
    let (text, actions) = match ask {
        Ask::Subtitles { subtitles, .. } => (
            with("tabs-open-with-the-video", &[&file_name(&subtitles)], cx).to_string(),
            vec![
                text_button("video-open-subtitles-32f2f043", primary, ACCEPT),
                text_button("tabs-video-only", normal, LEAVE),
            ],
        ),
        Ask::Size(sizes) => (
            numbers(
                cx,
                "conversion-video-the-subtitles-were-laid",
                &[sizes.video, sizes.subtitles],
            )
            .to_string(),
            vec![
                text_button("conversion-resample", primary, ACCEPT),
                text_button("conversion-keep-as-is", normal, LEAVE),
                text_button("conversion-more-options", normal, MORE),
            ],
        ),
        Ask::Prompt(asked) => {
            let MessageBoxSpec { text, choices, .. } = prompt(asked, cx).spec;
            let (default, others): (Vec<_>, Vec<_>) =
                choices.into_iter().partition(|choice| choice.is_default);
            let choices = default.into_iter().chain(others).take(2);
            let mut actions: Vec<_> = choices
                .map(|choice| {
                    let kind = if choice.is_default { primary } else { normal };
                    button(choice.label, kind, &choice.id)
                })
                .collect();
            actions.push(text_button("conversion-more-options", normal, MORE));
            (text, actions)
        }
        Ask::Warning(warned) => {
            severity = InlineBarSeverity::Warning;
            let details = text_button("main-window-details", normal, MORE);
            (warning(warned, cx).spec.text, vec![details])
        }
    };
    vec![InlineBarSpec {
        key: format!("video-question-{:?}", shown.kind),
        severity,
        icon_role: None,
        text,
        progress: None,
        actions,
        close: Some(command(LEAVE)),
    }]
}

fn answer_from_bar(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    let asked = command_window(window.as_deref(), cx)
        .and_then(|window| shown_question(window, cx))
        .filter(|(shown, _)| {
            args.get("asked").and_then(Value::as_u64) == Some(shown.asked)
                && text("question") == format!("{:?}", shown.kind)
        });
    let Some((shown, ask)) = asked else {
        return Ok(json!({ "answered": false }));
    };
    let choice = text("choice");
    match ask {
        Ask::Subtitles { subtitles, video } if choice == ACCEPT => {
            crate::file_io::open_with_subtitles(subtitles, video, false, shown.window, cx);
        }
        Ask::Subtitles { .. } => {
            settle(shown, cx);
            for_window(shown.window, cx, compare_with_subtitles);
        }
        Ask::Size(sizes) if choice == MORE => show_comparison(shown, sizes, cx),
        Ask::Size(sizes) => {
            settle(shown, cx);
            if choice == ACCEPT {
                let answer = Answer {
                    choice: ResolutionChoice::Resample,
                    set_layout: sizes.missing_layout,
                    dont_ask: false,
                };
                fit_to_video(shown.document, sizes, &answer, cx);
            }
        }
        Ask::Prompt(asked) => answer_question(shown, prompt(asked, cx), choice, cx),
        Ask::Warning(warned) => answer_question(shown, warning(warned, cx), choice, cx),
    }
    Ok(json!({ "answered": choice != MORE }))
}

fn settle(question: Shown, cx: &mut App) {
    let questions = cx.default_global::<VideoQuestions>();
    if question.kind == Kind::Subtitles {
        questions.offers.remove(&question.document);
    } else if let Some(asked) = questions.asked.get_mut(&question.document) {
        asked.waiting.retain(|kind| *kind != question.kind);
    }
    close_outdated_comparison(cx);
    cx.refresh_windows();
}

fn show_comparison(question: Shown, sizes: Sizes, cx: &mut App) {
    let Some(session) = session_of(question.document, cx) else {
        return;
    };
    let compared = &cx.default_global::<VideoQuestions>().compared;
    if compared.as_ref().is_some_and(|c| c.question != question) {
        close_resolution_question(cx);
    }
    let edits = cx.observe(&session, |_, cx| cx.defer(close_outdated_comparison));
    cx.default_global::<VideoQuestions>().compared = Some(Compared {
        question,
        _edits: edits,
    });
    let picture = for_window(question.window, cx, |cx| {
        let panel = window_video_panel(cx)?;
        let panel = panel.read(cx);
        panel.capture_snapshot(VideoSnapshotMode::RawVideo, cx).ok()
    });
    let answered = move |answer: Answer, cx: &mut App| {
        let applies = is_shown(question, cx);
        if answer.dont_ask {
            let asks_no_more = SettingValue::Bool(true);
            remember(ids::VIDEO_DONT_ASK_FOR_BAD_RESOLUTION, asks_no_more, cx);
        }
        if applies {
            settle(question, cx);
            fit_to_video(question.document, sizes, &answer, cx);
        }
    };
    ask_resolution(sizes, picture.flatten(), answered, cx);
}

pub(crate) fn close_outdated_comparison(cx: &mut App) {
    let compared = &cx.default_global::<VideoQuestions>().compared;
    if let Some(question) = compared.as_ref().map(|compared| compared.question)
        && !is_shown(question, cx)
    {
        cx.default_global::<VideoQuestions>().compared = None;
        close_resolution_question(cx);
    }
}

fn answer_question(shown: Shown, question: Question, choice: &str, cx: &mut App) {
    let Question {
        spec,
        mut actions,
        setting,
        left,
    } = question;
    if choice != MORE {
        settle(shown, cx);
        if let Some(chosen) = actions.iter().position(|(id, _, _)| *id == choice) {
            apply_answer(shown.document, actions.swap_remove(chosen).1, cx);
        }
        return;
    }
    let answered = move |outcome: MessageBoxOutcome, cx: &mut App| {
        let applies = is_shown(shown, cx);
        let chosen = actions
            .into_iter()
            .find(|(id, _, _)| *id == outcome.choice_id);
        if outcome.dont_ask_again {
            let answer = chosen
                .as_ref()
                .map_or(left, |(_, _, value)| SettingValue::Int(*value));
            remember(setting, answer, cx);
        }
        if applies {
            settle(shown, cx);
            if let Some((_, action, _)) = chosen {
                apply_answer(shown.document, action, cx);
            }
        }
    };
    ask_question(shell_window_handle(shown.window, cx), spec, cx, answered);
}

fn tools_size(size: Resolution) -> ScriptResolution {
    ScriptResolution {
        width: size.width,
        height: size.height,
    }
}

fn fit_to_video(document: DocumentId, sizes: Sizes, answer: &Answer, cx: &mut App) {
    let video = sizes.video;
    if answer.choice == ResolutionChoice::Keep {
        if answer.set_layout {
            let layout = Resolution {
                width: video.width,
                height: video.height,
            };
            apply_answer(
                document,
                VideoOpenAutoAction::SetLayoutResolution(layout),
                cx,
            );
        }
        return;
    }
    let resample = answer.choice != ResolutionChoice::SizeOnly;
    let done = if resample {
        "conversion-the-subtitles-now-fit"
    } else {
        "conversion-the-script-resolution-is-now"
    };
    let options = ResampleOptions {
        stretch: answer.choice == ResolutionChoice::Stretch,
        frame_height: video.height,
        layout: answer.set_layout.then_some(video),
        ..ResampleOptions::default()
    };
    let change = |session: &Entity<DocumentSessionEntity>, cx: &mut App| {
        script_resolution(session.read(cx).document()) == sizes.subtitles
            && change_resolution_with_notices(
                session,
                sizes.subtitles,
                video,
                resample,
                options,
                cx,
            )
            .is_ok()
    };
    take_step(document, numbers(cx, done, &[video]), change, cx);
}

fn apply_answer(document: DocumentId, action: VideoOpenAutoAction, cx: &mut App) {
    let done = match &action {
        VideoOpenAutoAction::SetMatrix(matrix) => {
            with("main-window-the-ycbcr-matrix-is-now", &[matrix], cx)
        }
        VideoOpenAutoAction::ConvertMatrix(matrix) => {
            with("main-window-the-colours-were-converted", &[matrix], cx)
        }
        VideoOpenAutoAction::SetLayoutResolution(layout) => with(
            "main-window-the-layout-resolution-is-now",
            &[&size(*layout)],
            cx,
        ),
    };
    let change = |session: &Entity<DocumentSessionEntity>, cx: &mut App| {
        session.update(cx, |entity, cx| {
            entity
                .update_session(cx, |s| {
                    apply_video_open_auto_actions(s, slice::from_ref(&action))
                })
                .is_ok()
        })
    };
    take_step(document, done, change, cx);
}

fn take_step(
    document: DocumentId,
    done: SharedString,
    change: impl FnOnce(&Entity<DocumentSessionEntity>, &mut App) -> bool,
    cx: &mut App,
) {
    let Some(session) = session_of(document, cx) else {
        return;
    };
    let steps = |cx: &App| {
        let session = session.read(cx).session();
        session.history_cursor() + session.dropped_steps()
    };
    let before = steps(cx);
    let title = translate("conversion-open-video", cx);
    if !change(&session, cx) {
        let refused = translate("grid-nothing-was-changed", cx);
        post_error_notice(title, refused, cx);
    } else if steps(cx) != before {
        post_undo_notice(&session, title, done, cx);
    }
}

type ShownVideo = (PathBuf, Resolution, VideoColour);

fn shown_video_in(window: WindowId, cx: &App) -> Option<ShownVideo> {
    let live = &window_value::<LiveVideoHandle>(window, cx)?.0;
    let (path, meta) = live.path_and_metadata()?;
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

pub(crate) fn shown_video_matrix(cx: &App) -> Option<String> {
    let (_, size, colour) = shown_video_in(media_window(cx), cx)?;
    Some(recommended_matrix(colour, size.width, size.height))
}

fn is_dummy(path: &Path) -> bool {
    is_dummy_video(&path.to_string_lossy())
}

fn apply(document: DocumentId, actions: &[VideoOpenAutoAction], cx: &mut App) {
    if actions.is_empty() {
        return;
    }
    if let Some(session) = session_of(document, cx) {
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

fn prompt(prompt: VideoOpenPrompt, cx: &App) -> Question {
    const SET: i64 = VideoPropertyAction::Set as i64;
    const OTHER: i64 = VideoPropertyAction::SetToPlayResOrConvert as i64;
    let mut left = SettingValue::Int(VideoPropertyAction::Ignore as i64);
    let mut leave_is_default = false;
    let (title, text, detail, leave, actions, setting) = match prompt {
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
    Question {
        spec,
        actions,
        setting,
        left,
    }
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
