use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_matroska::mux::runner::{GuiMessage, MuxJobState, MuxRunOutcome, run_mkvmerge};
use hikari_matroska::mux::{
    ChapterSourceChoice, MkvToolNixTools, MuxError, MuxPlan, MuxSource, TrackType,
};
use hikari_settings::ids;
use hikari_shell::controls::{EditableComboBox, FooterRole, ProgressBar, RadioButton, TextField};
use hikari_shell::{
    FileDialogCallback, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter,
    OpenFileRequest, OpenFolderRequest, SaveFileRequest, SettingsHandle, video_filters,
};
use hikari_tools_ui::is_valid_language_tag;

use super::{Prepared, Script, chosen_folder, find_tools, on_own_thread, prepare, text};
use crate::lifecycle::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, check_box, close_window, dialog_chrome, footer, icon,
    icon_text_button, open_dialog, palette, plain_button, primary_button, tr, tr_args, tr_count,
};

const COMMON_LANGUAGES: [(&str, &str); 24] = [
    ("ar", "matroska-mux-language-ar"),
    ("de", "matroska-mux-language-de"),
    ("en", "matroska-mux-language-en"),
    ("es", "matroska-mux-language-es"),
    ("es-419", "matroska-mux-language-es-419"),
    ("fr", "matroska-mux-language-fr"),
    ("hi", "matroska-mux-language-hi"),
    ("id", "matroska-mux-language-id"),
    ("it", "matroska-mux-language-it"),
    ("ja", "matroska-mux-language-ja"),
    ("ko", "matroska-mux-language-ko"),
    ("ms", "matroska-mux-language-ms"),
    ("nl", "matroska-mux-language-nl"),
    ("pl", "matroska-mux-language-pl"),
    ("pt", "matroska-mux-language-pt"),
    ("pt-BR", "matroska-mux-language-pt-br"),
    ("ru", "matroska-mux-language-ru"),
    ("ta", "matroska-mux-language-ta"),
    ("th", "matroska-mux-language-th"),
    ("tr", "matroska-mux-language-tr"),
    ("uk", "matroska-mux-language-uk"),
    ("vi", "matroska-mux-language-vi"),
    ("zh-Hans", "matroska-mux-language-zh-hans"),
    ("zh-Hant", "matroska-mux-language-zh-hant"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Video,
    Subtitles,
    Chapters,
    Output,
}

const STEPS: [(Step, &str); 4] = [
    (Step::Video, "matroska-mux-step-video"),
    (Step::Subtitles, "matroska-mux-step-subtitles"),
    (Step::Chapters, "matroska-mux-step-chapters"),
    (Step::Output, "matroska-mux-step-output"),
];

enum Stage {
    Editing,
    AskingToReplace,
    Running {
        percent: Option<u8>,
        cancel: Arc<AtomicBool>,
        asking_to_stop: bool,
    },
    Finished(Box<MuxRunOutcome>),
}

struct TrackFields {
    name: Entity<InputState>,
    language: Entity<InputState>,
}

pub(super) struct MuxWindow {
    focus: FocusHandle,
    script: Arc<Script>,
    tools: Option<MkvToolNixTools>,
    /// The video being read, and which answer still counts.
    reading: Option<PathBuf>,
    read_count: u64,
    video: Option<PathBuf>,
    source: Option<MuxSource>,
    plan: MuxPlan,
    fields: Vec<TrackFields>,
    title: Entity<InputState>,
    output: Entity<InputState>,
    step: Step,
    stage: Stage,
    problem: Option<MuxError>,
    chooser_failure: Option<String>,
    languages: Vec<SharedString>,
}

impl MuxWindow {
    pub(super) fn open(script: Script, video: Option<PathBuf>, cx: &mut App) {
        let title = tr_args(
            cx,
            "matroska-mux-window-title-of",
            &[("arg1", script.title.clone())],
        );
        let spec = DialogSpec {
            id: "muxToMkv",
            title,
            width: 900.0,
            height: 600.0,
            resizable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx: &mut Context<Self>| {
            let weak = cx.entity().downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                weak.update(cx, |this, cx| this.may_close(cx))
                    .unwrap_or(true)
            });
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let languages = COMMON_LANGUAGES
                .iter()
                .map(|(tag, name)| SharedString::from(format!("{tag} · {}", tr(cx, name))))
                .collect();
            let mut this = Self {
                focus,
                script: Arc::new(script),
                tools: None,
                reading: None,
                read_count: 0,
                video: None,
                source: None,
                plan: MuxPlan::default(),
                fields: Vec::new(),
                title: cx.new(|cx| InputState::new(window, cx)),
                output: cx.new(|cx| InputState::new(window, cx)),
                step: Step::Subtitles,
                stage: Stage::Editing,
                problem: None,
                chooser_failure: None,
                languages,
            };
            this.look_for_tools(video, window, cx);
            this
        });
    }

    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Stage::Running { asking_to_stop, .. } = &mut self.stage else {
            return true;
        };
        *asking_to_stop = true;
        cx.notify();
        false
    }

    fn look_for_tools(
        &mut self,
        video: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = chosen_folder(cx);
        let found = on_own_thread(move || find_tools(folder.as_deref()));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(found) = found.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                match found {
                    Ok(tools) => {
                        this.tools = Some(tools);
                        this.problem = None;
                        match video {
                            Some(video) => this.read_video(video, window, cx),
                            None => this.step = Step::Video,
                        }
                    }
                    Err(problem) => this.problem = Some(problem),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn read_video(&mut self, video: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        self.read_count += 1;
        let read = self.read_count;
        self.reading = Some(video.clone());
        self.problem = None;
        let script = Arc::clone(&self.script);
        let file = video.clone();
        let prepared = on_own_thread(move || prepare(&tools, &file, &script));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(prepared) = prepared.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.read_count != read {
                    return;
                }
                this.reading = None;
                match prepared {
                    Ok(prepared) => this.show(video, prepared, window, cx),
                    Err(problem) => {
                        this.step = Step::Video;
                        this.problem = Some(problem);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn show(
        &mut self,
        video: PathBuf,
        prepared: Prepared,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Prepared { source, plan } = prepared;
        let mut field = |text: &str| {
            let text = text.to_owned();
            cx.new(|cx| InputState::new(window, cx).default_value(text))
        };
        self.fields = plan
            .tracks
            .iter()
            .map(|track| TrackFields {
                name: field(track.name.as_deref().unwrap_or_default()),
                language: field(track.language.as_deref().unwrap_or_default()),
            })
            .collect();
        self.title = field(plan.title.as_deref().unwrap_or_default());
        self.output = field(&plan.output_path.to_string_lossy());
        self.video = Some(video);
        self.source = Some(source);
        self.plan = plan;
    }

    /// The plan with what the fields hold now.
    fn current_plan(&self, cx: &App) -> MuxPlan {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let mut plan = self.plan.clone();
        for (track, fields) in plan.tracks.iter_mut().zip(&self.fields) {
            track.name = Some(text(&fields.name));
            track.language = Some(text(&fields.language)).filter(|tag| !tag.is_empty());
        }
        plan.title = Some(text(&self.title)).filter(|title| !title.is_empty());
        let output = text(&self.output);
        plan.output_path = match &self.video {
            Some(video) if !output.is_empty() => self.script.output_folder(video).join(output),
            _ => PathBuf::from(output),
        };
        if !plan.output_path.as_os_str().is_empty() && plan.output_path.extension().is_none() {
            plan.output_path.set_extension("mkv");
        }
        plan
    }

    fn problem_of(&self, step: Step, plan: &MuxPlan, cx: &App) -> Option<SharedString> {
        let keeps = |kind| {
            plan.tracks
                .iter()
                .any(|track| track.keep && track.track_type == kind)
        };
        let bad_language = |of_step: &dyn Fn(TrackType) -> bool| {
            let bad = plan.tracks.iter().find(|track| {
                track.keep
                    && of_step(track.track_type)
                    && !is_valid_language_tag(track.language.as_deref().unwrap_or_default())
            })?;
            Some(tr_args(
                cx,
                "matroska-mux-error-language",
                &[("tag", bad.language.clone().unwrap_or_default())],
            ))
        };
        match step {
            Step::Video if self.source.is_none() || !keeps(TrackType::Video) => {
                Some(tr(cx, "matroska-mux-error-no-video"))
            }
            Step::Video => bad_language(&|kind| kind != TrackType::Subtitles),
            Step::Subtitles => bad_language(&|kind| kind == TrackType::Subtitles),
            Step::Chapters => None,
            Step::Output if plan.output_path.as_os_str().is_empty() => {
                Some(tr(cx, "matroska-mux-error-choose-output"))
            }
            Step::Output => None,
        }
    }

    fn can_mux(&self, plan: &MuxPlan, cx: &App) -> bool {
        self.tools.is_some()
            && self.reading.is_none()
            && STEPS
                .iter()
                .all(|(step, _)| self.problem_of(*step, plan, cx).is_none())
    }

    fn mux(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let plan = self.current_plan(cx);
        let Some(tools) = self.tools.clone().filter(|_| self.can_mux(&plan, cx)) else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.problem = None;
        self.stage = Stage::Running {
            percent: None,
            cancel: Arc::clone(&cancel),
            asking_to_stop: false,
        };
        let (sender, mut progress) = mpsc::unbounded();
        let script = Arc::clone(&self.script);
        let outcome = on_own_thread(move || {
            let _keep_until_done = script;
            let mut last = None;
            run_mkvmerge(&tools, &plan, replace, Some(&cancel), |message| {
                if let GuiMessage::Progress(percent) = message
                    && last.replace(*percent) != Some(*percent)
                {
                    let _ = sender.unbounded_send(*percent);
                }
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(now) = progress.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Stage::Running { percent, .. } = &mut this.stage {
                        *percent = Some(now);
                        cx.notify();
                    }
                });
            }
            let Ok(outcome) = outcome.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.finish(outcome);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, outcome: Result<MuxRunOutcome, MuxError>) {
        self.stage = match outcome {
            Ok(outcome) => Stage::Finished(Box::new(outcome)),
            Err(MuxError::OutputExists { .. }) => Stage::AskingToReplace,
            Err(MuxError::Cancelled) => Stage::Editing,
            Err(problem) => {
                self.problem = Some(problem);
                Stage::Editing
            }
        };
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Stage::Running { cancel, .. } = &self.stage {
            cancel.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.stage {
            Stage::Editing | Stage::Finished(_) => close_window(window),
            Stage::AskingToReplace => self.stage = Stage::Editing,
            Stage::Running { asking_to_stop, .. } => *asking_to_stop = !*asking_to_stop,
        }
        cx.notify();
    }

    fn browse_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = OpenFileRequest {
            role: FileDialogRole::Video,
            prompt_ftl: Cow::Borrowed("matroska-mux-choose-video"),
            filters: video_filters(),
            multiple: false,
            initial_dir: None,
        };
        let start = self.video.as_deref().and_then(Path::parent);
        let start = start.map(Path::to_path_buf).unwrap_or_default();
        let prompt = tr(cx, &request.prompt_ftl);
        let done = self.on_picked(window, cx, |this, video, window, cx| {
            this.read_video(video, window, cx);
        });
        if let Some(dialogs) = dialogs(cx) {
            dialogs.open_files(request, start, prompt, cx, done);
        }
    }

    fn browse_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let output = self.current_plan(cx).output_path;
        let request = SaveFileRequest {
            role: FileDialogRole::Custom("muxOutput"),
            prompt_ftl: Cow::Borrowed("matroska-mux-choose-output"),
            filters: vec![FileFilter::new("matroska-mux-mkv-files", ["mkv"])],
            suggested_name: output
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            default_extension: Some("mkv".to_owned()),
            initial_dir: None,
        };
        let start = output
            .ancestors()
            .skip(1)
            .find(|folder| folder.is_dir())
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let prompt = tr(cx, &request.prompt_ftl);
        let done = self.on_picked(window, cx, |this, file, window, cx| {
            let file = file.to_string_lossy().into_owned();
            this.output
                .update(cx, |field, cx| field.set_value(file, window, cx));
        });
        if let Some(dialogs) = dialogs(cx) {
            dialogs.save_file(request, start, prompt, cx, done);
        }
    }

    fn locate_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = OpenFolderRequest {
            role: FileDialogRole::Custom("mkvToolNix"),
            prompt_ftl: Cow::Borrowed("matroska-mux-choose-mkvtoolnix"),
            multiple: false,
            initial_dir: None,
        };
        let prompt = tr(cx, &request.prompt_ftl);
        let done = self.on_picked(window, cx, |this, folder, window, cx| {
            if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                let folder = folder.to_string_lossy().into_owned();
                settings.update(cx, |settings, cx| {
                    let _ = settings.set(ids::MUX_MKVTOOLNIX_FOLDER, folder, cx);
                });
            }
            let video = this.video.clone();
            this.look_for_tools(video, window, cx);
        });
        if let Some(dialogs) = dialogs(cx) {
            dialogs.open_folders(request, PathBuf::new(), prompt, cx, done);
        }
    }

    fn on_picked(
        &self,
        window: &Window,
        cx: &Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) -> FileDialogCallback {
        let weak = cx.entity().downgrade();
        let handle = window.window_handle();
        Box::new(move |outcome, cx| {
            let failure = match &outcome {
                FileDialogOutcome::Error(reason) => Some(reason.clone()),
                FileDialogOutcome::Selected(_) | FileDialogOutcome::Cancelled => None,
            };
            let _ = weak.update(cx, |this, cx| {
                this.chooser_failure = failure;
                cx.notify();
            });
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    then(this, path, window, cx);
                    cx.notify();
                });
            });
        })
    }

    fn summary(&self, step: Step, plan: &MuxPlan, cx: &App) -> SharedString {
        let kept = |kind: TrackType| {
            plan.tracks
                .iter()
                .filter(move |track| track.keep && track.track_type == kind)
        };
        match step {
            Step::Video => {
                let Some(video) = self.reading.as_ref().or(self.video.as_ref()) else {
                    return tr(cx, "matroska-mux-no-video-selected");
                };
                let name = video.file_name().unwrap_or_default().to_string_lossy();
                if self.reading.is_some() {
                    return tr_args(cx, "matroska-mux-reading", &[("file", name.into_owned())]);
                }
                let audio: Vec<&str> = kept(TrackType::Audio)
                    .map(|track| track.language.as_deref().unwrap_or("und"))
                    .collect();
                let mut args = vec![
                    ("arg1", name.into_owned()),
                    ("arg2", kept(TrackType::Video).count().to_string()),
                ];
                if audio.is_empty() {
                    return tr_args(cx, "matroska-mux-video-summary", &args);
                }
                args.push(("arg3", audio.len().to_string()));
                args.push(("arg4", audio.join(", ")));
                tr_args(cx, "matroska-mux-video-audio-summary", &args)
            }
            Step::Subtitles => {
                let count = kept(TrackType::Subtitles).count() as i64;
                tr_count(cx, "matroska-mux-subtitle-tracks", count, &[])
            }
            Step::Chapters => match plan.chapters_choice {
                ChapterSourceChoice::Video => {
                    let count = self.source.as_ref().map_or(0, |s| s.chapter_count) as i64;
                    tr_count(cx, "matroska-mux-chapters-from-video", count, &[])
                }
                ChapterSourceChoice::Hss | ChapterSourceChoice::None => {
                    tr(cx, "matroska-mux-no-chapters")
                }
            },
            Step::Output => {
                let id = if plan.output_path.exists() {
                    "matroska-mux-output-already-exists"
                } else {
                    "matroska-mux-output-new-file"
                };
                let output = with_its_folder(&plan.output_path);
                tr_args(cx, id, &[("arg1", output)])
            }
        }
    }

    fn card(
        &self,
        number: usize,
        step: Step,
        heading: &str,
        plan: &MuxPlan,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let editing = matches!(self.stage, Stage::Editing);
        let open = editing && self.step == step;
        let is_read = self.source.is_some() && self.reading.is_none();
        let problem = self
            .problem_of(step, plan, cx)
            .filter(|_| is_read || step == Step::Video && self.reading.is_none());
        let summary = (is_read || step == Step::Video).then(|| self.summary(step, plan, cx));
        let status = match problem {
            Some(problem) => div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_color(p.raw_danger.to_hsla())
                .children(icon(
                    "notice-warning",
                    14.0,
                    p.raw_danger,
                    p.raw_danger,
                    window,
                    cx,
                ))
                .child(problem),
            None if !is_read => div(),
            None => div().children(icon(
                "karaoke-check",
                14.0,
                p.raw_accent,
                p.raw_accent,
                window,
                cx,
            )),
        };
        let header = div()
            .id(("mux-step", number))
            .flex()
            .items_center()
            .gap(px(10.0))
            .h(px(38.0))
            .px(px(12.0))
            .when(editing, |header| {
                header
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.step = step;
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .size(px(20.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if open { p.accent } else { p.raised })
                    .text_color(if open { p.on_accent } else { p.muted })
                    .child(number.to_string()),
            )
            .child(
                div()
                    .w(px(90.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(cx, heading)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(p.muted)
                    .children(summary),
            )
            .child(status);
        let body = open.then(|| {
            let body = match step {
                Step::Video => self.video_step(plan, window, cx),
                Step::Subtitles => self.subtitles_step(plan, cx),
                Step::Chapters => self.chapters_step(plan, cx),
                Step::Output => self.output_step(cx),
            };
            body.p(px(12.0)).border_t_1().border_color(p.line)
        });
        div()
            .rounded(px(5.0))
            .border_1()
            .border_color(p.line)
            .child(header)
            .children(body)
    }

    fn video_step(&self, plan: &MuxPlan, window: &Window, cx: &mut Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let browse = icon_text_button(
            "mux-browse-video",
            "open-video",
            tr(cx, "matroska-mux-browse"),
            self.tools.is_some(),
            window,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.browse_video(window, cx));
            },
        );
        let file = self.video.as_ref().map(|video| video.display().to_string());
        self.tracks(plan, &|kind| kind != TrackType::Subtitles, cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(browse)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(palette(cx).muted)
                            .children(file),
                    ),
            )
    }

    fn subtitles_step(&self, plan: &MuxPlan, cx: &mut Context<Self>) -> Div {
        self.tracks(plan, &|kind| kind == TrackType::Subtitles, cx)
            .child(
                div()
                    .text_color(palette(cx).muted)
                    .child(tr(cx, "matroska-mux-fonts-not-checked")),
            )
    }

    fn tracks(
        &self,
        plan: &MuxPlan,
        shown: &dyn Fn(TrackType) -> bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = palette(cx).muted;
        let head = |width: f32, id: &str| div().w(px(width)).child(tr(cx, id));
        let mut rows = div().flex().flex_col().gap(px(8.0)).child(
            div()
                .flex()
                .gap(px(10.0))
                .text_size(px(BODY_TEXT_PX * 11.0 / 13.0))
                .text_color(muted)
                .child(head(210.0, "matroska-mux-field-track"))
                .child(head(180.0, "matroska-mux-field-name"))
                .child(head(230.0, "matroska-mux-field-language")),
        );
        for (index, (track, fields)) in plan.tracks.iter().zip(&self.fields).enumerate() {
            if shown(track.track_type) {
                rows = rows.child(self.track_row(index, track, fields, cx));
            }
        }
        rows
    }

    fn track_row(
        &self,
        index: usize,
        track: &hikari_matroska::mux::MuxTrackPlan,
        fields: &TrackFields,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = if track.from_source {
            SharedString::from(format!(
                "{} · {}",
                tr(cx, text::track_type(track.track_type)),
                track.codec
            ))
        } else {
            SharedString::from(self.script.title.clone())
        };
        let was_muxed_before = self
            .source
            .as_ref()
            .and_then(|source| source.tracks.get(index))
            .is_some_and(|from| track.from_source && from.from_earlier_hikarisub_mux);
        let note = if !track.from_source {
            Some("matroska-mux-from-this-file")
        } else if was_muxed_before {
            Some("matroska-mux-from-an-earlier-mux")
        } else {
            None
        };
        let weak = cx.entity().downgrade();
        let keep = check_box(("mux-keep", index), track.keep, label, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                if let Some(track) = this.plan.tracks.get_mut(index) {
                    track.keep = !track.keep;
                }
                cx.notify();
            });
        });
        let language = fields.language.clone();
        let picker = EditableComboBox::new(
            ("mux-language", index),
            &fields.language,
            self.languages.clone(),
        )
        .aria_label(tr(cx, "matroska-mux-field-language"))
        .disabled(!track.keep)
        .on_select(move |picked, window, cx| {
            let tag = COMMON_LANGUAGES[picked].0;
            language.update(cx, |field, cx| field.set_value(tag, window, cx));
        });
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().w(px(210.0)).min_w_0().child(keep))
            .child(
                div().w(px(180.0)).child(
                    TextField::new(("mux-name", index), &fields.name)
                        .aria_label(tr(cx, "matroska-mux-field-name"))
                        .disabled(!track.keep),
                ),
            )
            .child(div().w(px(230.0)).child(picker))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(palette(cx).muted)
                    .children(note.map(|id| tr(cx, id))),
            )
    }

    fn chapters_step(&self, plan: &MuxPlan, cx: &mut Context<Self>) -> Div {
        let muted = palette(cx).muted;
        let in_video = self
            .source
            .as_ref()
            .is_some_and(|source| source.chapter_count > 0);
        let choices = [
            (
                ChapterSourceChoice::Hss,
                "matroska-mux-chapters-hss",
                Some("matroska-mux-chapters-need-hss"),
            ),
            (
                ChapterSourceChoice::Video,
                "matroska-mux-chapters-video",
                (!in_video).then_some("matroska-mux-video-has-no-chapters"),
            ),
            (
                ChapterSourceChoice::None,
                "matroska-mux-chapters-none",
                None,
            ),
        ];
        let mut rows = div().flex().flex_col().gap(px(6.0));
        for (index, (choice, label, why_off)) in choices.into_iter().enumerate() {
            let weak = cx.entity().downgrade();
            let radio = RadioButton::radio(("mux-chapters", index), tr(cx, label))
                .checked(plan.chapters_choice == choice)
                .disabled(why_off.is_some())
                .on_toggle(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.plan.chapters_choice = choice;
                        cx.notify();
                    });
                });
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(radio)
                    .child(
                        div()
                            .text_color(muted)
                            .children(why_off.map(|id| tr(cx, id))),
                    ),
            );
        }
        rows
    }

    fn output_step(&self, cx: &mut Context<Self>) -> Div {
        let label = |id: &str| div().w(px(90.0)).child(tr(cx, id));
        let weak = cx.entity().downgrade();
        let browse = plain_button(
            "mux-browse-output",
            tr(cx, "matroska-mux-browse"),
            true,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.browse_output(window, cx));
            },
        );
        let row = || div().flex().items_center().gap(px(10.0));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                row()
                    .child(label("matroska-mux-field-file"))
                    .child(
                        div().flex_1().child(
                            TextField::new("mux-output", &self.output)
                                .aria_label(tr(cx, "matroska-mux-field-file")),
                        ),
                    )
                    .child(browse),
            )
            .child(
                row().child(label("matroska-mux-field-title")).child(
                    div().flex_1().child(
                        TextField::new("mux-title", &self.title)
                            .aria_label(tr(cx, "matroska-mux-field-title")),
                    ),
                ),
            )
    }

    /// One line of news over the steps: a problem, a question or how the mux went.
    fn news(&self, plan: &MuxPlan, window: &Window, cx: &App) -> Option<AnyElement> {
        let p = palette(cx);
        let (role, colour, heading, lines) = match (&self.stage, &self.problem) {
            (Stage::AskingToReplace, _) => {
                let file = plan.output_path.file_name().unwrap_or_default();
                let file = file.to_string_lossy().into_owned();
                (
                    "notice-warning",
                    p.raw_warning,
                    tr_args(cx, "matroska-mux-error-output-exists", &[("file", file)]),
                    Vec::new(),
                )
            }
            (
                Stage::Running {
                    asking_to_stop: true,
                    ..
                },
                _,
            ) => (
                "notice-warning",
                p.raw_warning,
                tr(cx, "matroska-mux-stop-question"),
                Vec::new(),
            ),
            (Stage::Finished(outcome), _) => finished(outcome, cx),
            (_, Some(problem)) => (
                "notice-error",
                p.raw_danger,
                text::error(problem, cx),
                Vec::new(),
            ),
            _ => (
                "notice-error",
                p.raw_danger,
                tr_args(
                    cx,
                    "matroska-mux-error-chooser",
                    &[("reason", self.chooser_failure.clone()?)],
                ),
                Vec::new(),
            ),
        };
        let mut column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(heading));
        for line in lines {
            column = column.child(div().text_color(p.muted).child(line));
        }
        Some(
            div()
                .id("mux-news")
                .flex()
                .items_start()
                .gap(px(10.0))
                .p(px(12.0))
                .max_h(px(180.0))
                .overflow_y_scroll()
                .rounded(px(5.0))
                .bg(p.raised)
                .children(icon(role, 16.0, colour, colour, window, cx))
                .child(column)
                .into_any_element(),
        )
    }

    fn buttons(&self, can_mux: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        type Act = fn(&mut MuxWindow, &mut Window, &mut Context<MuxWindow>);
        let act = |act: Act| {
            let weak = cx.entity().downgrade();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| act(this, window, cx));
            }
        };
        let close = |cx: &App| {
            plain_button(
                "mux-close",
                tr(cx, "matroska-mux-close"),
                true,
                cx,
                |_, w, _| {
                    close_window(w);
                },
            )
            .into_any_element()
        };
        let (primary, other) = match &self.stage {
            Stage::Editing if self.tools.is_none() && self.problem.is_some() => (
                primary_button(
                    "mux-locate",
                    tr(cx, "matroska-mux-locate"),
                    true,
                    cx,
                    act(Self::locate_tools),
                ),
                close(cx),
            ),
            Stage::Editing => (
                primary_button(
                    "mux-start",
                    tr(cx, "matroska-mux-start"),
                    can_mux,
                    cx,
                    act(|this, window, cx| this.mux(false, window, cx)),
                ),
                close(cx),
            ),
            Stage::AskingToReplace => (
                primary_button(
                    "mux-replace",
                    tr(cx, "matroska-mux-replace"),
                    can_mux,
                    cx,
                    act(|this, window, cx| this.mux(true, window, cx)),
                ),
                plain_button(
                    "mux-keep-old",
                    tr(cx, "matroska-cancel"),
                    true,
                    cx,
                    act(Self::escape),
                )
                .into_any_element(),
            ),
            Stage::Running { asking_to_stop, .. } if *asking_to_stop => (
                primary_button(
                    "mux-keep-on",
                    tr(cx, "matroska-mux-keep-muxing"),
                    true,
                    cx,
                    act(Self::escape),
                ),
                plain_button(
                    "mux-stop",
                    tr(cx, "matroska-mux-stop"),
                    true,
                    cx,
                    act(|this, _, cx| this.stop(cx)),
                )
                .into_any_element(),
            ),
            Stage::Running { .. } => {
                return vec![
                    plain_button(
                        "mux-cancel",
                        tr(cx, "matroska-cancel"),
                        true,
                        cx,
                        act(|this, _, cx| this.stop(cx)),
                    )
                    .into_any_element(),
                ];
            }
            Stage::Finished(outcome) => {
                let file = match &outcome.partial_output {
                    Some(partial) => partial.clone(),
                    None => outcome.final_output.clone(),
                };
                let reveal = primary_button(
                    "mux-show",
                    tr(cx, "matroska-mux-show-in-folder"),
                    file.exists(),
                    cx,
                    move |_, _, cx| cx.reveal_path(&file),
                );
                let back = plain_button(
                    "mux-back",
                    tr(cx, "matroska-mux-back"),
                    true,
                    cx,
                    act(|this, _, cx| {
                        this.stage = Stage::Editing;
                        cx.notify();
                    }),
                );
                return footer(vec![
                    (FooterRole::Accept, reveal.into_any_element()),
                    (FooterRole::Action, back.into_any_element()),
                    (FooterRole::Reject, close(cx)),
                ]);
            }
        };
        footer(vec![
            (FooterRole::Accept, primary.into_any_element()),
            (FooterRole::Reject, other),
        ])
    }

    fn progress(&self, cx: &App) -> Vec<AnyElement> {
        let Stage::Running { percent, .. } = &self.stage else {
            return Vec::new();
        };
        let label = match percent {
            Some(100) => tr(cx, "matroska-mux-checking"),
            Some(percent) => SharedString::from(format!("{percent} %")),
            None => tr(cx, "matroska-mux-state-running"),
        };
        let fraction = percent
            .filter(|percent| *percent < 100)
            .map(|percent| f32::from(percent) / 100.0);
        vec![
            div()
                .w(px(260.0))
                .child(ProgressBar::new("mux-progress", fraction))
                .into_any_element(),
            div()
                .text_color(palette(cx).muted)
                .child(label)
                .into_any_element(),
        ]
    }
}

fn with_its_folder(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    let folder = file.parent().and_then(Path::file_name).unwrap_or_default();
    Path::new(folder).join(name).display().to_string()
}

fn dialogs(cx: &App) -> Option<Arc<dyn hikari_shell::FileDialogBackend>> {
    let dialogs = cx.try_global::<FileDialogService>()?;
    Some(Arc::clone(dialogs.backend()))
}

fn finished(
    outcome: &MuxRunOutcome,
    cx: &App,
) -> (
    &'static str,
    hikari_theme::Colour,
    SharedString,
    Vec<SharedString>,
) {
    let p = palette(cx);
    let own = |lines: &[String]| -> Vec<SharedString> {
        lines.iter().cloned().map(SharedString::from).collect()
    };
    let file = |id: &str| {
        let name = outcome.final_output.file_name().unwrap_or_default();
        tr_args(cx, id, &[("file", name.to_string_lossy().into_owned())])
    };
    match outcome.state() {
        MuxJobState::DoneWithWarnings => (
            "notice-warning",
            p.raw_warning,
            file("matroska-mux-done-with-warnings"),
            own(&outcome.warnings),
        ),
        MuxJobState::Failed => {
            let mut lines = own(&outcome.errors);
            lines.extend(outcome.mismatches.iter().map(|m| text::mismatch(m, cx)));
            if lines.is_empty() {
                lines = own(&outcome.log_lines);
            }
            if outcome.partial_output.is_some() {
                lines.push(tr(cx, "matroska-mux-partial-kept"));
            }
            (
                "notice-error",
                p.raw_danger,
                file("matroska-mux-failed"),
                lines,
            )
        }
        _ => (
            "karaoke-check",
            p.raw_accent,
            file("matroska-mux-done"),
            Vec::new(),
        ),
    }
}

impl Drop for MuxWindow {
    fn drop(&mut self) {
        if let Stage::Running { cancel, .. } = &self.stage {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl Render for MuxWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plan = self.current_plan(cx);
        let can_mux = self.can_mux(&plan, cx);
        let shows_steps = matches!(self.stage, Stage::Editing | Stage::Running { .. });
        let mut steps = div().flex().flex_col().gap(px(8.0));
        if shows_steps && self.tools.is_some() {
            for (index, (step, heading)) in STEPS.into_iter().enumerate() {
                steps = steps.child(self.card(index + 1, step, heading, &plan, window, cx));
            }
        }
        let body = div()
            .id("mux-steps")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .overflow_y_scroll()
            .children(self.news(&plan, window, cx))
            .child(steps);
        let chrome = DialogChrome {
            body: vec![body.into_any_element()],
            leading: self.progress(cx),
            buttons: self.buttons(can_mux, cx),
            flush: false,
        };
        let escaping = cx.entity().downgrade();
        dialog_chrome(
            chrome,
            &self.focus,
            cx,
            move |window, cx| {
                let _ = escaping.update(cx, |this, cx| this.escape(window, cx));
            },
            |_, _| {},
        )
    }
}
