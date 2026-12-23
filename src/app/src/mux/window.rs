use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, FocusHandle, FontWeight,
    IntoElement, ParentElement, Render, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_fonts::FontServicePort;
use hikari_fonts_ui::FontServiceGlobal;
use hikari_matroska::mux::picks::PicksLeftOut;
use hikari_matroska::mux::presets::{PresetId, preset_from_plan};
use hikari_matroska::mux::queue::MuxJobState;
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome, run_mkvmerge};
use hikari_matroska::mux::{
    ChapterSourceChoice, MkvToolNixTools, MuxError, MuxPlan, MuxSource, TrackType, is_same_file,
};
use hikari_settings::ids;
use hikari_shell::controls::{
    ComboBox, EditableComboBox, FooterRole, ProgressBar, RadioButton, TextField,
};
use hikari_shell::{
    CommandRegistry, FileDialogCallback, FileDialogOutcome, FileDialogRole, FileDialogService,
    FileFilter, LogSeverity, OpenFileRequest, OpenFolderRequest, SaveFileRequest, SettingsHandle,
    dialog_text_size, log_notice, video_filters,
};
use hikari_tools_ui::is_valid_language_tag;
use serde_json::Value;

use super::fonts::{
    FontCheck, FontCheckError, FontInputs, FontPlace, FontProof, FontTicks, MuxFont, check_fonts,
    is_ticked, unchecked,
};
use super::hashes::input_hash;
use super::hss::chapter_count;
use super::picks::{Choices, FilePicks, KeptIn, NotRemembered, PickedVideo};
use super::presets::{NotSaved, PresetList};
use super::queue::{self, NewJob};
use super::template::{TemplateForm, preset_name};
use super::{
    CountedMux, LeftOut, Planned, Script, Video, chosen_folder, find_tools, fonts_in_folders,
    on_own_thread, plan_for_file, read_video, text, tidied,
};
use crate::lifecycle::dialog_window::{
    DialogChrome, DialogSpec, check_box, close_window, dialog_chrome, footer, icon,
    icon_text_button, open_dialog, palette, plain_button, primary_button, retitle_with_language,
    tr, tr_args, tr_count,
};

pub(super) const MUX_WINDOW: &str = "muxToMkv";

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
    SavingTemplate(TemplateForm),
    AskingToReplace {
        for_queue: bool,
    },
    Queuing,
    Running {
        percent: Option<u8>,
        cancel: Arc<AtomicBool>,
        asking_to_stop: bool,
    },
    Finished(Box<MuxRunOutcome>),
}

enum Fonts {
    Checking {
        cancel: Arc<AtomicBool>,
    },
    Checked(FontCheck),
    NotChecked {
        why: Option<FontCheckError>,
        attach: FontCheck,
    },
}

impl Fonts {
    fn check(&self) -> Option<&FontCheck> {
        match self {
            Self::Checking { .. } => None,
            Self::Checked(check) | Self::NotChecked { attach: check, .. } => Some(check),
        }
    }

    fn stop(&self) {
        if let Self::Checking { cancel } = self {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// What a window starts with.
pub(super) enum Start {
    File {
        picks: Result<Option<FilePicks>, String>,
        video: Option<PathBuf>,
    },
    /// A job taken back from the queue.
    Job(Box<MuxPlan>),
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
    video: Option<Video>,
    presets: PresetList,
    preset: Option<PresetId>,
    left_out: LeftOut,
    picks: Option<FilePicks>,
    picks_unreadable: Option<String>,
    picks_left_out: PicksLeftOut,
    picked_video: Option<PickedVideo>,
    first_video: Option<PathBuf>,
    remembers: bool,
    /// The plans of the preset the next window starts with, without and with the file's choices.
    without_own: MuxPlan,
    as_kept: MuxPlan,
    template_failure: Option<SharedString>,
    plan: MuxPlan,
    fields: Vec<TrackFields>,
    fonts: Fonts,
    font_inputs: Option<Arc<FontInputs>>,
    font_ticks: FontTicks,
    /// The plan of the job the window took back, until its video is read.
    taken: Option<Box<MuxPlan>>,
    ticks_from: Option<Box<MuxPlan>>,
    fonts_shown: bool,
    title: Entity<InputState>,
    output: Entity<InputState>,
    step: Step,
    stage: Stage,
    problem: Option<MuxError>,
    chooser_failure: Option<String>,
}

/// A field for a language tag, with the common ones in a list.
pub(crate) fn language_box(
    id: impl Into<ElementId>,
    field: &Entity<InputState>,
    cx: &App,
) -> EditableComboBox {
    let languages = COMMON_LANGUAGES
        .iter()
        .map(|(tag, name)| SharedString::from(format!("{tag} · {}", tr(cx, name))));
    let picks = field.clone();
    EditableComboBox::new(id, field, languages.collect::<Vec<_>>())
        .aria_label(tr(cx, "matroska-mux-field-language"))
        .on_select(move |picked, window, cx| pick_language(&picks, picked, window, cx))
}

pub(crate) fn pick_language(
    field: &Entity<InputState>,
    picked: usize,
    window: &mut Window,
    cx: &mut App,
) {
    field.update(cx, |field, cx| {
        field.set_value(COMMON_LANGUAGES[picked].0, window, cx);
        // gpui-component's `set_value` emits no `Change`.
        cx.emit(InputEvent::Change);
    });
}

impl MuxWindow {
    pub(super) fn open(script: Script, presets: PresetList, start: Start, cx: &mut App) {
        let (picks, video, taken) = match start {
            Start::File { picks, video } => (picks, video, None),
            Start::Job(plan) => (
                Ok(None),
                plan.video_file().map(Path::to_path_buf),
                Some(plan),
            ),
        };
        let (picks, picks_unreadable) = match picks {
            Ok(picks) => (picks, None),
            Err(why) => (None, Some(why)),
        };
        let picked_video = picks.as_ref().and_then(FilePicks::video);
        let video = match &picked_video {
            Some(PickedVideo::Here(video)) => Some(video.clone()),
            _ => video,
        };
        let preset = presets.first().filter(|_| taken.is_none());
        let named = [("arg1", script.title.clone())];
        let title = move |cx: &App| tr_args(cx, "matroska-mux-window-title-of", &named);
        let spec = DialogSpec {
            id: MUX_WINDOW,
            title: title(cx),
            width: 900.0,
            height: 600.0,
            resizable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx: &mut Context<Self>| {
            retitle_with_language(title, window, cx);
            let weak = cx.entity().downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                weak.update(cx, |this, cx| this.may_close(cx))
                    .unwrap_or(true)
            });
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let mut this = Self {
                focus,
                script: Arc::new(script),
                tools: None,
                reading: None,
                read_count: 0,
                video: None,
                preset,
                presets,
                left_out: LeftOut::default(),
                picks,
                picks_unreadable,
                picks_left_out: PicksLeftOut::default(),
                picked_video,
                first_video: video.clone(),
                remembers: true,
                without_own: MuxPlan::default(),
                as_kept: MuxPlan::default(),
                template_failure: None,
                plan: MuxPlan::default(),
                fields: Vec::new(),
                fonts: Fonts::NotChecked {
                    why: None,
                    attach: FontCheck::default(),
                },
                font_inputs: None,
                font_ticks: FontTicks::new(),
                taken,
                ticks_from: None,
                fonts_shown: false,
                title: cx.new(|cx| InputState::new(window, cx)),
                output: cx.new(|cx| InputState::new(window, cx)),
                step: Step::Subtitles,
                stage: Stage::Editing,
                problem: None,
                chooser_failure: None,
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
        let video = on_own_thread(move || read_video(&tools, video, &script));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(video) = video.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.read_count != read {
                    return;
                }
                this.reading = None;
                let shown = video.and_then(|video| this.show(video, window, cx));
                if let Err(problem) = shown {
                    this.step = Step::Video;
                    this.problem = Some(problem);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn show(
        &mut self,
        video: Video,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), MuxError> {
        let preset = self.preset.clone();
        let of_job = self
            .taken
            .take_if(|plan| plan.video_file() == Some(video.file.as_path()));
        self.ticks_from = of_job.clone();
        let planned = match of_job {
            Some(plan) => Ok(Planned {
                without_own: (*plan).clone(),
                plan: *plan,
                ..Planned::default()
            }),
            None => self.plan_for(&video, preset.as_ref()),
        };
        let (planned, problem) = match planned {
            Err(problem) if preset.is_some() => {
                self.preset = None;
                (self.plan_for(&video, None)?, Some(problem))
            }
            planned => (planned?, None),
        };
        let first = self.presets.first();
        let start = self.plan_for(&video, first.as_ref());
        let start = start.or_else(|_| self.plan_for(&video, None))?;
        self.without_own = start.without_own;
        self.as_kept = start.plan;
        self.video = Some(video);
        self.font_inputs = None;
        self.use_plan(planned, window, cx);
        self.problem = problem;
        Ok(())
    }

    fn plan_for(&self, video: &Video, preset: Option<&PresetId>) -> Result<Planned, MuxError> {
        let allowed = preset.and_then(|id| self.presets.allowed(id));
        plan_for_file(
            allowed.unwrap_or_default(),
            self.picks.as_ref(),
            video,
            &self.script,
        )
    }

    fn choose_preset(
        &mut self,
        preset: Option<PresetId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let planned = self
            .video
            .as_ref()
            .map(|video| self.plan_for(video, preset.as_ref()));
        match planned {
            Some(Err(problem)) => self.problem = Some(problem),
            Some(Ok(planned)) => {
                self.preset = preset;
                self.ticks_from = None;
                self.problem = None;
                self.use_plan(planned, window, cx);
            }
            None => self.preset = preset,
        }
        cx.notify();
    }

    fn use_plan(&mut self, planned: Planned, window: &mut Window, cx: &mut Context<Self>) {
        let plan = planned.plan;
        self.left_out = planned.preset_left_out;
        self.picks_left_out = planned.picks_left_out;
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
        self.plan = plan;
        self.font_ticks.clear();
        self.check_the_fonts(cx);
    }

    fn check_the_fonts(&mut self, cx: &mut Context<Self>) {
        let (Some(tools), Some(source)) = (self.tools.clone(), self.source().cloned()) else {
            return;
        };
        self.fonts.stop();
        let Some(service) = font_service(cx) else {
            self.fonts = Fonts::NotChecked {
                why: None,
                attach: unchecked(&self.script),
            };
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.fonts = Fonts::Checking {
            cancel: Arc::clone(&cancel),
        };
        let in_folders = fonts_in_folders(cx);
        let known = self.font_inputs.clone();
        let plan = self.plan.clone();
        let script = Arc::clone(&self.script);
        let stop = Arc::clone(&cancel);
        let checked = on_own_thread(move || {
            let inputs = match known {
                Some(inputs) => inputs,
                None => Arc::new(FontInputs::read(
                    &tools,
                    &source,
                    &plan,
                    &script.fonts,
                    &script.folder,
                    in_folders,
                    &stop,
                )?),
            };
            let check = check_fonts(service.as_ref(), &inputs, &plan, &stop)?;
            Ok::<_, FontCheckError>((inputs, check))
        });
        cx.spawn(async move |this, cx| {
            let Ok(checked) = checked.await else { return };
            let _ = this.update(cx, |this, cx| {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                this.fonts = match checked {
                    Ok((inputs, check)) => {
                        this.font_inputs = Some(inputs);
                        Fonts::Checked(check)
                    }
                    Err(why) => Fonts::NotChecked {
                        why: Some(why),
                        attach: unchecked(&this.script),
                    },
                };
                if let Some((plan, check)) = this.ticks_from.take().zip(this.fonts.check()) {
                    this.font_ticks = check.ticks_in(&plan);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn is_read(&self) -> bool {
        self.video.is_some() && self.reading.is_none()
    }

    fn source(&self) -> Option<&MuxSource> {
        self.video.as_ref().map(|video| &video.source)
    }

    pub(super) fn change_template(&mut self, change: impl FnOnce(&mut TemplateForm)) {
        if let Stage::SavingTemplate(form) = &mut self.stage {
            change(form);
        }
    }

    fn ask_for_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.template_failure = None;
        let form = TemplateForm::new(self.preset.as_ref(), &self.presets, window, cx);
        self.stage = Stage::SavingTemplate(form);
        cx.notify();
    }

    fn save_template(&mut self, cx: &mut Context<Self>) {
        let (Stage::SavingTemplate(form), Some(video)) = (&self.stage, &self.video) else {
            return;
        };
        let Ok(id) = form.target(&self.presets, cx) else {
            return;
        };
        let used = self.preset.as_ref().and_then(|id| self.presets.get(id));
        let used = used.cloned().unwrap_or_default();
        let plan = self.current_plan(cx);
        let folder = self.script.output_folder(&video.file);
        let output = plan.output_path.strip_prefix(&folder);
        let output = output.unwrap_or(&plan.output_path).to_string_lossy();
        let output = output.replace(std::path::MAIN_SEPARATOR, "/");
        let mut template = preset_from_plan(&plan, &video.source, &used, &output, &video.tokens);
        if self.left_out.options && self.preset.as_ref() == Some(&id) {
            template.options = used.options;
        }
        match self.presets.save(&id, &template) {
            Ok(()) => {
                self.preset = Some(id);
                self.stage = Stage::Editing;
            }
            Err(why) => {
                self.template_failure = Some(match why {
                    NotSaved::WouldLoseText => tr(cx, "matroska-mux-template-would-lose-text"),
                    NotSaved::Io(error) => error.to_string().into(),
                });
            }
        }
        cx.notify();
    }

    /// The plan with what the fields hold now.
    fn current_plan(&self, cx: &App) -> MuxPlan {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let mut plan = self.plan.clone();
        for (track, fields) in plan.tracks.iter_mut().zip(&self.fields) {
            track.name = Some(text(&fields.name));
            track.language = Some(text(&fields.language));
        }
        if let Some(fonts) = self.fonts.check() {
            fonts.apply(&self.font_ticks, &mut plan);
        }
        plan.title = Some(text(&self.title));
        let output = text(&self.output);
        plan.output_path = match &self.video {
            Some(video) if !output.is_empty() => {
                self.script.output_folder(&video.file).join(output)
            }
            _ => PathBuf::from(output),
        };
        tidied(plan)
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
            Step::Video if self.video.is_none() || !keeps(TrackType::Video) => {
                Some(tr(cx, "matroska-mux-error-no-video"))
            }
            Step::Video if !self.picks_left_out.unmatched.is_empty() => Some(tr_args(
                cx,
                "matroska-mux-error-picked-tracks-gone",
                &[("tracks", self.picks_left_out.unmatched.join(", "))],
            )),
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
            && self.fonts.check().is_some()
            && STEPS
                .iter()
                .all(|(step, _)| self.problem_of(*step, plan, cx).is_none())
    }

    fn remember(&mut self, plan: &MuxPlan, cx: &mut Context<Self>) {
        let (Some(picks), Some(video)) = (&mut self.picks, &self.video) else {
            return;
        };
        if !self.remembers {
            return;
        }
        let choices = Choices {
            plan,
            without_own: &self.without_own,
            as_kept: &self.as_kept,
            video,
            is_new_video: self.first_video.as_ref() != Some(&video.file),
            script: &self.script,
        };
        let undo_name = tr(cx, "matroska-mux-remember-undo");
        match picks.remember(choices, &undo_name, cx) {
            Ok(()) => {
                self.as_kept = plan.clone();
                self.first_video = Some(video.file.clone());
            }
            Err(why) => {
                let title = tr(cx, "matroska-mux-not-remembered");
                let why = match why {
                    NotRemembered::Choices(why) => text::error(&why, cx),
                    NotRemembered::FileClosed => tr(cx, "matroska-mux-not-remembered-closed"),
                    NotRemembered::ChangedMeanwhile => {
                        tr(cx, "matroska-mux-not-remembered-changed")
                    }
                    NotRemembered::WouldLoseText => {
                        tr(cx, "matroska-mux-not-remembered-would-lose-text")
                    }
                    NotRemembered::NotWritten => tr(cx, "matroska-mux-not-remembered-unwritten"),
                };
                log_notice(cx, LogSeverity::Warning, title, why);
            }
        }
    }

    fn mux(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut plan = self.current_plan(cx);
        let Some(tools) = self.tools.clone().filter(|_| self.can_mux(&plan, cx)) else {
            return;
        };
        let document = self.script.document.as_deref();
        let problem = if document.is_some_and(|document| is_same_file(document, &plan.output_path))
        {
            Some(MuxError::OutputReplacesInput)
        } else if queue::will_write(&plan.output_path, cx) {
            Some(MuxError::OutputInQueue {
                file: plan.output_path.clone(),
            })
        } else {
            None
        };
        if problem.is_some() {
            self.stage = Stage::Editing;
            self.problem = problem;
            cx.notify();
            return;
        }
        self.remember(&plan, cx);
        let cancel = Arc::new(AtomicBool::new(false));
        self.problem = None;
        self.stage = Stage::Running {
            percent: None,
            cancel: Arc::clone(&cancel),
            asking_to_stop: false,
        };
        let (sender, mut progress) = mpsc::unbounded();
        let script = Arc::clone(&self.script);
        let proof = match (&self.fonts, &self.font_inputs, font_service(cx)) {
            (Fonts::Checked(check), Some(inputs), Some(service)) => {
                FontProof::new(&service, inputs, check, &self.font_ticks, &plan)
            }
            _ => None,
        };
        let outcome = on_own_thread(move || {
            let _keep_until_done = (script, CountedMux::new());
            let mut last = None;
            let report = |message: &GuiMessage| {
                if let GuiMessage::Progress(percent) = message
                    && last.replace(*percent) != Some(*percent)
                {
                    let _ = sender.unbounded_send(*percent);
                }
            };
            let check_the_fonts = |muxed: &Path| match &proof {
                Some(proof) => proof.check(&tools, muxed, &cancel),
                None => Ok(Vec::new()),
            };
            plan.input_hash = Some(input_hash(&plan, &cancel)?);
            run_mkvmerge(
                &tools,
                &plan,
                replace,
                Some(&cancel),
                report,
                check_the_fonts,
            )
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

    fn add_to_queue(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let plan = self.current_plan(cx);
        if !self.can_mux(&plan, cx) {
            return;
        }
        let output = &plan.output_path;
        self.problem = None;
        if !replace && (output.symlink_metadata().is_ok() || queue::will_write(output, cx)) {
            self.stage = Stage::AskingToReplace { for_queue: true };
            cx.notify();
            return;
        }
        self.remember(&plan, cx);
        self.stage = Stage::Queuing;
        let proves_fonts = match &self.fonts {
            Fonts::Checked(check) => check.may_be_proven(&self.font_ticks),
            _ => false,
        };
        let job = NewJob {
            plan,
            script: Arc::clone(&self.script),
            proves_fonts,
            may_replace: replace,
        };
        let added = queue::add(job, cx);
        cx.spawn_in(window, async move |this, cx| {
            let added = added.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.stage = Stage::Editing;
                match added {
                    Ok(Ok(())) => {
                        close_window(window);
                        cx.defer(show_the_queue);
                    }
                    Ok(Err(problem)) => this.problem = Some(problem),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, outcome: Result<MuxRunOutcome, MuxError>) {
        self.stage = match outcome {
            Ok(outcome) => Stage::Finished(Box::new(outcome)),
            Err(MuxError::OutputExists { .. }) => Stage::AskingToReplace { for_queue: false },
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
            Stage::AskingToReplace { .. } | Stage::SavingTemplate(_) => {
                self.stage = Stage::Editing;
            }
            Stage::Queuing => {}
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
        let shown = self.video.as_ref().map(|video| video.file.as_path());
        let start = shown.and_then(Path::parent);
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
            let video = this.video.as_ref().map(|video| video.file.clone());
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
                let shown = self.video.as_ref().map(|video| &video.file);
                let Some(video) = self.reading.as_ref().or(shown) else {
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
                let tracks = tr_count(cx, "matroska-mux-subtitle-tracks", count, &[]);
                let (fonts, _) = self.font_summary(cx);
                SharedString::from(format!("{tracks} · {fonts}"))
            }
            Step::Chapters => match plan.chapters_choice {
                ChapterSourceChoice::Video => {
                    let count = self.source().map_or(0, |s| s.chapter_count) as i64;
                    tr_count(cx, "matroska-mux-chapters-from-video", count, &[])
                }
                ChapterSourceChoice::Hss => {
                    let hss = self.script.hss.as_ref();
                    let count = hss.map_or(0, |hss| chapter_count(&hss.chapters)) as i64;
                    tr_count(cx, "matroska-mux-chapters-from-hss", count, &[])
                }
                ChapterSourceChoice::None => tr(cx, "matroska-mux-no-chapters"),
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
        let is_read = self.is_read();
        let problem = self
            .problem_of(step, plan, cx)
            .filter(|_| is_read || step == Step::Video && self.reading.is_none());
        let summary = (is_read || step == Step::Video).then(|| self.summary(step, plan, cx));
        let fonts_differ = step == Step::Subtitles && is_read && self.font_summary(cx).1;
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
            None if fonts_differ => div().children(icon(
                "notice-warning",
                14.0,
                p.raw_warning,
                p.raw_warning,
                window,
                cx,
            )),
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
                Step::Subtitles => self.subtitles_step(plan, window, cx),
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
        let file = self
            .video
            .as_ref()
            .map(|video| video.file.display().to_string());
        let weak = cx.entity().downgrade();
        let gone = !self.picks_left_out.unmatched.is_empty();
        let leave_out = gone.then(|| {
            plain_button(
                "mux-leave-out-gone",
                tr(cx, "matroska-mux-leave-out-gone"),
                true,
                cx,
                move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.picks_left_out.unmatched.clear();
                        cx.notify();
                    });
                },
            )
        });
        self.tracks(plan, &|kind| kind != TrackType::Subtitles, cx)
            .children(leave_out.map(|button| div().flex().child(button)))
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

    fn subtitles_step(&self, plan: &MuxPlan, window: &Window, cx: &mut Context<Self>) -> Div {
        self.tracks(plan, &|kind| kind == TrackType::Subtitles, cx)
            .children(self.video.is_some().then(|| self.font_line(window, cx)))
            .children(self.fonts_shown.then(|| self.font_rows(cx)))
    }

    /// How the fonts are, and whether that is a warning.
    fn font_summary(&self, cx: &App) -> (SharedString, bool) {
        let count = |id: &str, count: usize| tr_count(cx, id, count as i64, &[]);
        match &self.fonts {
            Fonts::Checking { .. } => (tr(cx, "matroska-mux-fonts-checking"), false),
            Fonts::NotChecked { .. } => (tr(cx, "matroska-mux-fonts-not-checked"), true),
            Fonts::Checked(check) if !check.missing.is_empty() => (
                count("matroska-mux-fonts-missing", check.missing.len()),
                true,
            ),
            Fonts::Checked(check) if !check.substituted.is_empty() => (
                count("matroska-mux-fonts-substituted", check.substituted.len()),
                true,
            ),
            Fonts::Checked(check) if !check.without_characters.is_empty() => (
                count(
                    "matroska-mux-fonts-without-characters",
                    check.without_characters.len(),
                ),
                true,
            ),
            Fonts::Checked(check) if check.waits_for_a_tick(&self.font_ticks) => {
                (tr(cx, "matroska-mux-fonts-left-out"), true)
            }
            Fonts::Checked(check) if check.used() == 0 => {
                (tr(cx, "matroska-mux-fonts-none-used"), false)
            }
            Fonts::Checked(check) if !check.looks_the_same => {
                (tr(cx, "matroska-mux-fonts-look-different"), true)
            }
            Fonts::Checked(check) => (count("matroska-mux-fonts-all-found", check.used()), false),
        }
    }

    fn font_line(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (summary, is_warning) = self.font_summary(cx);
        let reason = match &self.fonts {
            Fonts::NotChecked { why: Some(why), .. } => Some(text::font_error(why, cx)),
            _ => None,
        };
        let (role, colour) = if is_warning {
            ("notice-warning", p.raw_warning)
        } else {
            ("karaoke-check", p.raw_accent)
        };
        let is_checking = matches!(self.fonts, Fonts::Checking { .. });
        let status = (!is_checking).then(|| icon(role, 14.0, colour, colour, window, cx));
        let has_rows = self.fonts.check().is_some_and(FontCheck::has_rows);
        let weak = cx.entity().downgrade();
        let show = has_rows.then(|| {
            let label = if self.fonts_shown {
                "matroska-mux-fonts-hide"
            } else {
                "matroska-mux-fonts-show"
            };
            plain_button(
                "mux-fonts-show",
                tr(cx, label),
                true,
                cx,
                move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.fonts_shown = !this.fonts_shown;
                        cx.notify();
                    });
                },
            )
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(status.flatten())
            .child(div().text_color(p.muted).child(summary))
            .children(reason.map(|reason| div().min_w_0().truncate().child(reason)))
            .children(show)
    }

    fn font_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let mut rows = div().flex().flex_col().gap(px(4.0));
        let Some(check) = self.fonts.check() else {
            return rows;
        };
        let row = |name: AnyElement, note: SharedString, colour| {
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(div().w(px(300.0)).min_w_0().truncate().child(name))
                .child(div().min_w_0().truncate().text_color(colour).child(note))
        };
        let (danger, warning) = (p.raw_danger.to_hsla(), p.raw_warning.to_hsla());
        for family in &check.missing {
            let name = family.clone().into_any_element();
            let note = tr(cx, "matroska-mux-font-not-on-this-computer");
            rows = rows.child(row(name, note, danger));
        }
        for family in &check.substituted {
            let name = family.clone().into_any_element();
            let note = tr(cx, "matroska-mux-font-drawn-with-another");
            rows = rows.child(row(name, note, warning));
        }
        for (family, characters) in &check.without_characters {
            let name = family.clone().into_any_element();
            let note = tr_args(
                cx,
                "matroska-mux-font-has-no-characters",
                &[("characters", characters.clone())],
            );
            rows = rows.child(row(name, note, warning));
        }
        for (index, font) in check.fonts.iter().enumerate() {
            let weak = cx.entity().downgrade();
            let place = font.place.clone();
            let ticked = is_ticked(font, &self.font_ticks);
            let name = SharedString::from(font.name.clone());
            let tick = check_box(("mux-font", index), ticked, name, move |_, cx| {
                let place = place.clone();
                let _ = weak.update(cx, |this, cx| {
                    this.font_ticks.insert(place, !ticked);
                    cx.notify();
                });
            });
            let colour = if font.used && font.restricted {
                warning
            } else {
                p.muted
            };
            rows = rows.child(row(tick.into_any_element(), font_note(font, cx), colour));
        }
        rows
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
                .text_size(dialog_text_size(11.0, cx))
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
            .source()
            .and_then(|source| {
                let mut tracks = source.tracks.iter();
                tracks.find(|from| from.id == track.source_track_id)
            })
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
                let Some(track) = this.plan.tracks.get_mut(index) else {
                    return;
                };
                track.keep = !track.keep;
                if track.track_type == TrackType::Subtitles {
                    this.check_the_fonts(cx);
                }
                cx.notify();
            });
        });
        let picker =
            language_box(("mux-language", index), &fields.language, cx).disabled(!track.keep);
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
        let in_video = self.source().is_some_and(|source| source.chapter_count > 0);
        let why_no_hss = match &self.script.hss {
            None => Some("matroska-mux-chapters-need-hss"),
            Some(hss) if hss.chapters.is_empty() => Some("matroska-mux-chapters-empty"),
            Some(_) => None,
        };
        let choices = [
            (
                ChapterSourceChoice::Hss,
                "matroska-mux-chapters-hss",
                why_no_hss,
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

    fn remember_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let label = match self.picks.as_ref()?.kept_in.as_ref()? {
            KeptIn::Hss(_) => tr_args(
                cx,
                "matroska-mux-remember-in-file",
                &[("file", self.script.title.clone())],
            ),
            KeptIn::Project { .. } => tr(cx, "matroska-mux-remember-in-project"),
        };
        let weak = cx.entity().downgrade();
        let tick = check_box("mux-remember", self.remembers, label, move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.remembers = !this.remembers;
                cx.notify();
            });
        });
        Some(tick.into_any_element())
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
            .children(self.remember_box(cx))
    }

    fn template_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let can_save = self.presets.has_project() || self.presets.has_personal_folder();
        plain_button(
            "mux-save-template",
            tr(cx, "matroska-mux-save-template"),
            can_save,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.ask_for_template(window, cx));
            },
        )
        .into_any_element()
    }

    fn preset_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let mut choices = vec![None];
        choices.extend(self.presets.names().cloned().map(Some));
        if choices.len() == 1 {
            return None;
        }
        let names = choices
            .iter()
            .map(|choice| match choice {
                Some(id) => preset_name(id, cx),
                None => tr(cx, "matroska-mux-preset-default"),
            })
            .collect();
        let current = choices.iter().position(|choice| *choice == self.preset);
        let weak = cx.entity().downgrade();
        let label = tr(cx, "matroska-mux-preset");
        let picker = ComboBox::new("mux-preset", names, current)
            .aria_label(label.clone())
            .min_width(200.0)
            .on_select(move |index, window, cx| {
                let Some(preset) = choices.get(index).cloned() else {
                    return;
                };
                let _ = weak.update(cx, |this, cx| this.choose_preset(preset, window, cx));
            });
        Some(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(10.0))
                .child(div().text_color(palette(cx).muted).child(label))
                .child(picker),
        )
    }

    /// What isn't in the output although the script or the preset has it, and which presets don't work.
    fn notes(&self, window: &Window, cx: &App) -> Vec<Div> {
        let p = palette(cx);
        let left_out = [
            (
                self.left_out.options,
                "matroska-mux-preset-options-left-out",
            ),
            (self.left_out.output, "matroska-mux-preset-output-left-out"),
            (
                self.picks_left_out.options,
                "matroska-mux-picks-options-left-out",
            ),
            (
                self.picks_left_out.output || self.picks_left_out.files,
                "matroska-mux-picks-files-left-out",
            ),
            (
                self.picked_video == Some(PickedVideo::Outside),
                "matroska-mux-picks-video-outside",
            ),
            (
                self.picks_left_out.split,
                "matroska-mux-picks-split-left-out",
            ),
            (
                !(self.picks_left_out.options || self.picks_left_out.files)
                    && self
                        .picks
                        .as_ref()
                        .is_some_and(FilePicks::sets_more_than_shown),
                "matroska-mux-picks-set-more",
            ),
        ];
        let mut notes: Vec<SharedString> = left_out
            .into_iter()
            .filter(|(is_left_out, _)| *is_left_out)
            .map(|(_, id)| tr(cx, id))
            .collect();
        if let Some(PickedVideo::Missing(video)) = &self.picked_video {
            let args = [("file", video.clone())];
            notes.push(tr_args(cx, "matroska-mux-picks-video-missing", &args));
        }
        if !self.picks_left_out.fields.is_empty() {
            let args = [("fields", self.picks_left_out.fields.join(", "))];
            notes.push(tr_args(cx, "matroska-mux-picks-unknown-fields", &args));
        }
        if !self.picks_left_out.name_parts.is_empty() {
            let args = [("parts", self.picks_left_out.name_parts.join(", "))];
            notes.push(tr_args(cx, "matroska-mux-picks-unknown-name-parts", &args));
        }
        if let Some(hss) = &self.script.hss {
            if hss.effects_left_out > 0 {
                let count = hss.effects_left_out as i64;
                notes.push(tr_count(
                    cx,
                    "matroska-mux-hss-effects-left-out",
                    count,
                    &[],
                ));
            }
            if hss.included_chapters_left_out {
                notes.push(tr(cx, "matroska-mux-hss-included-chapters-left-out"));
            }
        }
        notes.extend(self.picks_unreadable.iter().map(|reason| {
            let first_line = reason.lines().next().unwrap_or_default().to_owned();
            tr_args(
                cx,
                "matroska-mux-picks-unreadable",
                &[("reason", first_line)],
            )
        }));
        notes.extend(self.presets.unreadable().iter().map(|(id, reason)| {
            let first_line = reason.lines().next().unwrap_or_default().to_owned();
            let name = preset_name(id, cx).to_string();
            let args = [("name", name), ("reason", first_line)];
            tr_args(cx, "matroska-mux-preset-unreadable", &args)
        }));
        notes
            .into_iter()
            .map(|note| {
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .text_color(p.muted)
                    .children(icon(
                        "notice-warning",
                        14.0,
                        p.raw_warning,
                        p.raw_warning,
                        window,
                        cx,
                    ))
                    .child(div().flex_1().min_w_0().child(note))
            })
            .collect()
    }

    /// One line of news over the steps: a problem, a question or how the mux went.
    fn news(&self, plan: &MuxPlan, window: &Window, cx: &App) -> Option<AnyElement> {
        let p = palette(cx);
        let (role, colour, heading, lines) = match (&self.stage, &self.problem) {
            (Stage::AskingToReplace { .. }, _) => {
                let output = &plan.output_path;
                let file = output.file_name().unwrap_or_default();
                let file = file.to_string_lossy().into_owned();
                let question = if queue::will_write(output, cx) {
                    "matroska-mux-output-is-queued"
                } else {
                    "matroska-mux-error-output-exists"
                };
                (
                    "notice-warning",
                    p.raw_warning,
                    tr_args(cx, question, &[("file", file)]),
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
            (Stage::SavingTemplate(_), _) => (
                "notice-error",
                p.raw_danger,
                tr_args(
                    cx,
                    "matroska-mux-template-not-saved",
                    &[("reason", self.template_failure.clone()?.to_string())],
                ),
                Vec::new(),
            ),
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
            Stage::Editing => {
                let start = primary_button(
                    "mux-start",
                    tr(cx, "matroska-mux-start"),
                    can_mux,
                    cx,
                    act(|this, window, cx| this.mux(false, window, cx)),
                );
                let add = plain_button(
                    "mux-add-to-queue",
                    tr(cx, "matroska-mux-add-to-queue"),
                    can_mux && queue::is_here(cx),
                    cx,
                    act(|this, window, cx| this.add_to_queue(false, window, cx)),
                );
                return footer(vec![
                    (FooterRole::Accept, start.into_any_element()),
                    (FooterRole::Action, add.into_any_element()),
                    (FooterRole::Reject, close(cx)),
                ]);
            }
            Stage::Queuing => return Vec::new(),
            Stage::SavingTemplate(form) => (
                primary_button(
                    "mux-template-save",
                    tr(cx, "matroska-mux-template-save"),
                    form.target(&self.presets, cx).is_ok(),
                    cx,
                    act(|this, _, cx| this.save_template(cx)),
                ),
                plain_button(
                    "mux-template-cancel",
                    tr(cx, "matroska-cancel"),
                    true,
                    cx,
                    act(Self::escape),
                )
                .into_any_element(),
            ),
            Stage::AskingToReplace { .. } => (
                primary_button(
                    "mux-replace",
                    tr(cx, "matroska-mux-replace"),
                    can_mux,
                    cx,
                    act(|this, window, cx| {
                        if matches!(this.stage, Stage::AskingToReplace { for_queue: true }) {
                            this.add_to_queue(true, window, cx);
                        } else {
                            this.mux(true, window, cx);
                        }
                    }),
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
                        act(Self::escape),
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

    fn leading(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let percent = match &self.stage {
            Stage::Running { percent, .. } => percent,
            Stage::Editing if self.is_read() => return vec![self.template_button(cx)],
            _ => return Vec::new(),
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

fn show_the_queue(cx: &mut App) {
    let _ = CommandRegistry::dispatch_global("GLOBAL_SHOW_MUX_QUEUE", &Value::Null, None, cx);
}

pub(super) fn font_service(cx: &App) -> Option<Arc<dyn FontServicePort>> {
    let service = cx.try_global::<FontServiceGlobal>()?;
    Some(Arc::clone(&service.0))
}

fn font_note(font: &MuxFont, cx: &App) -> SharedString {
    let id = match &font.place {
        _ if !font.used => "matroska-mux-font-unused",
        _ if font.restricted => "matroska-mux-font-restricted",
        FontPlace::InVideo(_) => "matroska-mux-font-in-the-video",
        FontPlace::New(_) => "matroska-mux-font-for-subtitles",
    };
    tr(cx, id)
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
    let file = |id: &str| {
        let name = outcome.final_output.file_name().unwrap_or_default();
        tr_args(cx, id, &[("file", name.to_string_lossy().into_owned())])
    };
    let (role, colour, heading) = match outcome.state() {
        MuxJobState::DoneWithWarnings => (
            "notice-warning",
            p.raw_warning,
            file("matroska-mux-done-with-warnings"),
        ),
        MuxJobState::Failed => ("notice-error", p.raw_danger, file("matroska-mux-failed")),
        _ => ("karaoke-check", p.raw_accent, file("matroska-mux-done")),
    };
    (role, colour, heading, text::notes_of(outcome, cx))
}

impl Drop for MuxWindow {
    fn drop(&mut self) {
        self.fonts.stop();
        if let Stage::Running { cancel, .. } = &self.stage {
            cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl Render for MuxWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plan = self.current_plan(cx);
        let can_mux = self.can_mux(&plan, cx);
        let shows_steps = matches!(
            self.stage,
            Stage::Editing | Stage::Queuing | Stage::Running { .. }
        );
        let mut steps = div().flex().flex_col().gap(px(8.0));
        if shows_steps && self.tools.is_some() {
            for (index, (step, heading)) in STEPS.into_iter().enumerate() {
                steps = steps.child(self.card(index + 1, step, heading, &plan, window, cx));
            }
        }
        let (presets, notes) = if matches!(self.stage, Stage::Editing) && self.tools.is_some() {
            (self.preset_row(cx), self.notes(window, cx))
        } else {
            (None, Vec::new())
        };
        let template = match &self.stage {
            Stage::SavingTemplate(form) => Some(form.view(&self.presets, cx)),
            _ => None,
        };
        let body = div()
            .id("mux-steps")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .overflow_y_scroll()
            .children(presets)
            .children(self.news(&plan, window, cx))
            .children(notes)
            .children(template)
            .child(steps);
        let chrome = DialogChrome {
            body: vec![body.into_any_element()],
            leading: self.leading(cx),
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
