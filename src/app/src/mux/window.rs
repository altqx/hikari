use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, FocusHandle, FontWeight,
    IntoElement, ParentElement, Render, SharedString, Styled, WeakEntity, Window, div, prelude::*,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_fonts::FontServicePort;
use hikari_fonts_ui::FontServiceGlobal;
use hikari_hss_generate::Stop;
use hikari_matroska::mux::mtxcfg::NotImported;
use hikari_matroska::mux::picks::{
    AttachedFile, PicksLeftOut, free_name, mime_type_of, named_file,
};
use hikari_matroska::mux::presets::{NamePatterns, PresetId, preset_from_plan};
use hikari_matroska::mux::queue::{MuxJobState, QueuedOutput};
use hikari_matroska::mux::runner::{GuiMessage, MuxRunOutcome};
use hikari_matroska::mux::{
    ChapterSourceChoice, MayReplace, MkvToolNixTools, MuxAttachmentPlan, MuxError, MuxPlan,
    MuxSource, MuxTrackPlan, OutputTokens, TrackType, TypedName,
};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    ComboBox, EditableComboBox, FooterRole, ProgressBar, RadioButton, TextField,
};
use hikari_shell::{
    CommandRegistry, DocumentSessionEntity, FileDialogCallback, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, LogSeverity, OpenFileRequest, SaveFileRequest, WorkspaceHandle,
    active_settings_window, ask_before_close, dialog_text_size, log_notice, video_filters,
};
use hikari_tools_ui::is_valid_language_tag;
use serde_json::Value;

use super::advanced::{Advanced, View};
use super::fonts::{
    FontCheck, FontCheckError, FontInputs, FontPlace, FontProof, FontTicks, MuxFont, check_fonts,
    is_ticked, unchecked,
};
use super::hashes::input_hash;
use super::hss::chapter_count;
use super::in_place_view::EditQuestion;
use super::picks::{Choices, FilePicks, KeptIn, NotRemembered, PickedVideo};
use super::presets::{NotSaved, PresetList};
use super::queue::{self, NewJob};
use super::recipe::{Exported, Part};
use super::recipe_view::{exported_lines, file_names};
use super::subset;
use super::template::{TemplateForm, preset_name};
use super::{
    Added, CountedMux, LeftOut, OtherFiles, Planned, Script, Video, attached_file, chosen_folder,
    find_tools, fonts_in_folders, on_own_thread, plan_for_file, read_video, text, tidied,
    tools_row,
};
use crate::lifecycle::dialog_window::{
    DialogChrome, DialogSpec, check_box, close_window, dialog_chrome, footer, icon,
    icon_text_button, open_dialog, palette, plain_button, primary_button, retitle_with_language,
    row, tr, tr_args, tr_count,
};
use crate::line_generators::{MuxedVideo, SavedFileGenerators};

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

pub(super) enum Stage {
    Editing,
    SavingTemplate(TemplateForm),
    Exporting(Vec<Part>),
    AskingToReplaceExport {
        file: PathBuf,
        parts: Vec<Part>,
        taken: Vec<PathBuf>,
    },
    WritingExport {
        cancel: Arc<AtomicBool>,
    },
    Exported(Exported),
    AskingToReplace {
        for_queue: bool,
        replaces: MayReplace,
        queued: Vec<QueuedOutput>,
    },
    Queuing,
    Running {
        percent: Option<u8>,
        cancel: Arc<AtomicBool>,
        asking_to_stop: bool,
    },
    Finished(Box<MuxRunOutcome>),
    AskingToEditInPlace(Box<EditQuestion>),
    EditingInPlace {
        percent: Option<u8>,
        cancel: Arc<AtomicBool>,
    },
    EditedInPlace(Box<MuxRunOutcome>),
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
        picks: Result<Option<Box<FilePicks>>, String>,
        video: Option<PathBuf>,
        settings: Option<PathBuf>,
        session: Option<WeakEntity<DocumentSessionEntity>>,
    },
    /// A job taken back from the queue.
    Job {
        plan: Box<MuxPlan>,
        confined_to: Option<PathBuf>,
    },
}

pub(super) struct TrackFields {
    pub(super) name: Entity<InputState>,
    pub(super) language: Entity<InputState>,
}

impl TrackFields {
    pub(super) fn new(track: &MuxTrackPlan, window: &mut Window, cx: &mut App) -> Self {
        let mut field = |text: &Option<String>| {
            let text = text.clone().unwrap_or_default();
            cx.new(|cx| InputState::new(window, cx).default_value(text))
        };
        Self {
            name: field(&track.name),
            language: field(&track.language),
        }
    }
}

struct StopOnDrop(Stop);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

pub(super) struct MuxWindow {
    focus: FocusHandle,
    pub(super) script: Arc<Script>,
    session: Option<WeakEntity<DocumentSessionEntity>>,
    pub(super) tools: Option<MkvToolNixTools>,
    pub(super) reading: Option<PathBuf>,
    read_count: u64,
    /// Stops making the Lines of the files that are read now.
    making: Option<StopOnDrop>,
    pub(super) video: Option<Video>,
    presets: PresetList,
    preset: Option<PresetId>,
    left_out: LeftOut,
    pub(super) picks: Option<Box<FilePicks>>,
    job_confined_to: Option<PathBuf>,
    to_import: Option<PathBuf>,
    pub(super) not_imported: Vec<NotImported>,
    pub(super) imported_from_elsewhere: Vec<PathBuf>,
    pub(super) importing: Arc<AtomicBool>,
    picks_unreadable: Option<String>,
    picks_left_out: PicksLeftOut,
    picked_video: Option<PickedVideo>,
    first_video: Option<PathBuf>,
    remembers: bool,
    /// The plans of the preset the next window starts with, without and with the file's choices.
    without_own: MuxPlan,
    as_kept: MuxPlan,
    template_failure: Option<SharedString>,
    pub(super) plan: MuxPlan,
    pub(super) start: MuxPlan,
    pub(super) fields: Vec<TrackFields>,
    pub(super) advanced: Advanced,
    fonts: Fonts,
    font_inputs: Option<Arc<FontInputs>>,
    font_ticks: FontTicks,
    seen_output: RefCell<Option<(PathBuf, Option<PathBuf>)>>,
    pub(super) clicked_fonts: HashSet<FontPlace>,
    /// The plan of the job the window took back, until its video is read.
    taken: Option<Box<MuxPlan>>,
    ticks_from: Option<Box<MuxPlan>>,
    fonts_shown: bool,
    title: Entity<InputState>,
    output: Entity<InputState>,
    /// The last text that the app put in the field.
    shown_output: String,
    step: Step,
    pub(super) stage: Stage,
    pub(super) problem: Option<MuxError>,
    chooser_failure: Option<String>,
    not_added: Option<SharedString>,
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
    let tags = COMMON_LANGUAGES.map(|(tag, _)| tag.into()).to_vec();
    let picks = field.clone();
    EditableComboBox::new(id, field, languages.collect::<Vec<_>>())
        .values(tags)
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
        let mut job_confined_to = None;
        let (picks, video, to_import, taken, session) = match start {
            Start::File {
                picks,
                video,
                settings,
                session,
            } => (picks, video, settings, None, session),
            Start::Job { plan, confined_to } => {
                job_confined_to = confined_to;
                let video = plan.video_file().map(Path::to_path_buf);
                (Ok(None), video, None, Some(plan), None)
            }
        };
        let (picks, picks_unreadable) = match picks {
            Ok(picks) => (picks, None),
            Err(why) => (None, Some(why)),
        };
        let picked_video = picks.as_ref().and_then(|picks| picks.video());
        let video = match &picked_video {
            Some(PickedVideo::Here(video)) => Some(video.clone()),
            Some(_) => video,
            None => video.or_else(|| match picks.as_ref()?.header_video()? {
                PickedVideo::Here(video) => Some(video),
                PickedVideo::Outside | PickedVideo::Missing(_) => None,
            }),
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
            closable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx: &mut Context<Self>| {
            retitle_with_language(title, window, cx);
            let weak = cx.entity().downgrade();
            ask_before_close(window, cx, move |_, cx| {
                weak.update(cx, |this, cx| this.may_close(cx))
                    .unwrap_or(true)
            });
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let mut this = Self {
                focus,
                script: Arc::new(script),
                session,
                tools: None,
                reading: None,
                read_count: 0,
                making: None,
                video: None,
                preset,
                presets,
                left_out: LeftOut::default(),
                to_import,
                not_imported: Vec::new(),
                imported_from_elsewhere: Vec::new(),
                importing: Arc::default(),
                picks,
                job_confined_to,
                picks_unreadable,
                picks_left_out: PicksLeftOut::default(),
                picked_video,
                first_video: video.clone(),
                remembers: true,
                without_own: MuxPlan::default(),
                as_kept: MuxPlan::default(),
                template_failure: None,
                plan: MuxPlan::default(),
                start: MuxPlan::default(),
                fields: Vec::new(),
                advanced: Advanced::new(cx),
                fonts: Fonts::NotChecked {
                    why: None,
                    attach: FontCheck::default(),
                },
                font_inputs: None,
                font_ticks: FontTicks::new(),
                seen_output: RefCell::new(None),
                clicked_fonts: HashSet::new(),
                taken,
                ticks_from: None,
                fonts_shown: false,
                title: cx.new(|cx| InputState::new(window, cx)),
                output: cx.new(|cx| InputState::new(window, cx)),
                shown_output: String::new(),
                step: Step::Subtitles,
                stage: Stage::Editing,
                problem: None,
                chooser_failure: None,
                not_added: None,
            };
            this.make_room(window, cx);
            this.look_for_tools(video, window, cx);
            this
        });
    }

    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        match &mut self.stage {
            Stage::Running { asking_to_stop, .. } => *asking_to_stop = true,
            Stage::EditingInPlace { .. } => {}
            _ => return true,
        }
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
                        match (this.to_import.take(), video) {
                            (Some(settings), _) => this.import_settings(settings, window, cx),
                            (None, Some(video)) => this.read_video(video, window, cx),
                            (None, None) => this.show_the_video_step(),
                        }
                    }
                    Err(problem) => this.problem = Some(problem),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn show_the_video_step(&mut self) {
        self.step = Step::Video;
    }

    pub(super) fn may_import(&self) -> bool {
        self.tools.is_some() && self.reading.is_none()
    }

    pub(super) fn read_video(
        &mut self,
        video: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tools) = self.tools.clone() else {
            return;
        };
        self.read_count += 1;
        let read = self.read_count;
        self.reading = Some(video.clone());
        self.problem = None;
        let script = Arc::clone(&self.script);
        let of_job = self.taken.as_ref().map(|plan| OtherFiles {
            tracks: plan.added_files(&script.ass),
            attached: Vec::new(),
        });
        let other = of_job.unwrap_or_else(|| {
            let picks = self.picks.as_ref();
            picks.map(|picks| picks.other_files()).unwrap_or_default()
        });
        let lines = self.saved_lines(cx);
        let video = on_own_thread(move || read_video(&tools, video, other, &script, &lines));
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

    fn saved_lines(&mut self, cx: &App) -> SavedFileGenerators {
        let stop = Stop::default();
        self.making = Some(StopOnDrop(stop.clone()));
        SavedFileGenerators::for_app(active_settings_window(cx), stop, cx)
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
                as_kept: (*plan).clone(),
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
        self.as_kept = start.as_kept;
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
            self.picks.as_deref(),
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
            Some(Ok(mut planned)) => {
                for track in &mut planned.plan.tracks {
                    let is_same = |old: &&MuxTrackPlan| {
                        old.source_file == track.source_file
                            && old.source_track_id == track.source_track_id
                    };
                    let is_added = !track.from_source && track.source_file != self.script.ass;
                    if let Some(old) = self.plan.tracks.iter().find(is_same).filter(|_| is_added) {
                        track.keep = old.keep;
                    }
                }
                planned.plan.appended = mem::take(&mut self.plan.appended);
                planned.plan.attachments = mem::take(&mut self.plan.attachments);
                planned.plan.source_attachments = mem::take(&mut self.plan.source_attachments);
                self.preset = preset;
                self.ticks_from = None;
                self.problem = None;
                let start = mem::take(&mut self.start);
                self.use_plan(planned, window, cx);
                self.start.attachments = start.attachments;
                self.start.source_attachments = start.source_attachments;
            }
            None => self.preset = preset,
        }
        cx.notify();
    }

    fn use_plan(&mut self, planned: Planned, window: &mut Window, cx: &mut Context<Self>) {
        let plan = planned.plan;
        self.left_out = planned.preset_left_out;
        self.picks_left_out = planned.picks_left_out;
        let tracks = plan.tracks.iter();
        self.fields = tracks
            .map(|track| TrackFields::new(track, window, cx))
            .collect();
        let mut field = |text: &str| {
            let text = text.to_owned();
            cx.new(|cx| InputState::new(window, cx).default_value(text))
        };
        self.title = field(plan.title.as_deref().unwrap_or_default());
        self.shown_output = plan
            .output_path
            .to_string_lossy()
            .trim()
            .replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
        self.output = field(&self.shown_output);
        self.start = tidied(plan.clone());
        if let Stage::AskingToEditInPlace(_) = self.stage {
            self.stage = Stage::Editing;
        }
        self.plan = plan;
        self.show_plan_in_fields(window, cx);
        self.font_ticks.clear();
        self.clicked_fonts.clear();
        self.check_the_fonts(cx);
    }

    pub(super) fn add_files(
        &mut self,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(tools), Some(video)) = (self.tools.clone(), &self.video) else {
            return;
        };
        let is_new = |file: &PathBuf| {
            *file != video.file && video.added.iter().all(|added| added.file != *file)
        };
        let files: Vec<PathBuf> = files.into_iter().filter(is_new).collect();
        self.not_added = None;
        let Some(first) = files.first() else {
            return;
        };
        let (muxed, size) = (video.file.clone(), video.source.video_size());
        self.read_count += 1;
        let read = self.read_count;
        self.reading = Some(first.clone());
        self.problem = None;
        let script = Arc::clone(&self.script);
        let lines = self.saved_lines(cx);
        let added = on_own_thread(move || {
            let read = files.into_iter().map(|file| {
                let video = MuxedVideo { file: &muxed, size };
                let added = script.add(&tools, &file, &lines.of(&file, Some(video)));
                added.map_err(|why| (file, why))
            });
            read.collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let added = added.await.unwrap_or_default();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.read_count != read {
                    return;
                }
                this.reading = None;
                for added in added {
                    match added {
                        Ok(added) => this.add_tracks(added, window, cx),
                        Err((file, why)) => {
                            let name = file.file_name().unwrap_or_default().to_string_lossy();
                            this.not_added = Some(text::not_added(&why, &name, cx));
                        }
                    }
                }
                this.font_inputs = None;
                this.check_the_fonts(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn append_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let video = self.video.as_ref().map(|video| &video.file);
        for file in files {
            if Some(&file) != video && !self.plan.appended.contains(&file) {
                self.plan.appended.push(file);
            }
        }
        self.read_fonts_again(cx);
    }

    pub(super) fn remove_appended(&mut self, file: &Path, cx: &mut Context<Self>) {
        self.plan.appended.retain(|appended| appended != file);
        self.read_fonts_again(cx);
    }

    fn read_fonts_again(&mut self, cx: &mut Context<Self>) {
        self.font_inputs = None;
        self.check_the_fonts(cx);
        cx.notify();
    }

    fn add_tracks(&mut self, added: Added, window: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = &mut self.video else {
            return;
        };
        for mut track in added.file.tracks() {
            track.keep = true;
            self.fields.push(TrackFields::new(&track, window, cx));
            self.plan.tracks.push(track);
        }
        let attachments = added.file.attachments();
        self.plan.source_attachments.extend(attachments);
        video.push(added);
    }

    pub(super) fn may_remove(&self, muxed: &Path) -> bool {
        let named = self.picks.as_ref().map(|picks| picks.other_files());
        let named = named.unwrap_or_default().tracks;
        let added = self.video.iter().flat_map(|video| &video.added);
        let mut added = added.filter(|added| added.muxed == muxed);
        added.any(|added| !named.contains(&added.file))
    }

    pub(super) fn remove_file(
        &mut self,
        muxed: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(video) = &mut self.video else {
            return;
        };
        video.added.retain(|added| added.muxed != muxed);
        video.added_fonts.retain(|(file, _)| file != muxed);
        let tracks = mem::take(&mut self.plan.tracks).into_iter();
        let kept = tracks
            .zip(mem::take(&mut self.fields))
            .filter(|(track, _)| track.source_file != muxed);
        (self.plan.tracks, self.fields) = kept.unzip();
        let attachments = &mut self.plan.source_attachments;
        attachments.retain(|attachment| attachment.source_file != muxed);
        self.show_plan_in_fields(window, cx);
        self.read_fonts_again(cx);
    }

    pub(super) fn check_the_fonts(&mut self, cx: &mut Context<Self>) {
        let (Some(tools), Some(source)) = (self.tools.clone(), self.source().cloned()) else {
            return;
        };
        self.fonts.stop();
        let Some(service) = font_service(cx) else {
            self.fonts = Fonts::NotChecked {
                why: None,
                attach: self.every_font(),
            };
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.fonts = Fonts::Checking {
            cancel: Arc::clone(&cancel),
        };
        let in_folders = fonts_in_folders(active_settings_window(cx), cx);
        let known = self.font_inputs.clone();
        let plan = self.plan.clone();
        let script = Arc::clone(&self.script);
        let fonts = self.video.as_ref().map(|video| video.fonts_with(&script));
        let stop = Arc::clone(&cancel);
        let checked = on_own_thread(move || {
            let inputs = match known {
                Some(inputs) => inputs,
                None => Arc::new(FontInputs::read(
                    &tools,
                    &source,
                    &plan,
                    &fonts.unwrap_or_default(),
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
                        attach: this.every_font(),
                    },
                };
                if let Some(check) = this.fonts.check() {
                    let chosen = this.picks.as_ref().map(|picks| picks.chosen_attachments());
                    if let Some(plan) = this.ticks_from.take() {
                        this.font_ticks = check.ticks_in(&plan);
                    } else if this.font_ticks.is_empty() {
                        this.font_ticks = check.ticks_of(&chosen.unwrap_or_default());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn every_font(&self) -> FontCheck {
        let video = self.video.as_ref();
        let fonts = video.map(|video| video.fonts_with(&self.script));
        unchecked(&fonts.unwrap_or_default(), &self.script.folder)
    }

    fn confined_to(&self) -> Option<PathBuf> {
        let by_picks = self.picks.as_ref().and_then(|p| p.confined_to.clone());
        let preset = self.preset.as_ref();
        let by_preset = || self.presets.allowed(preset?)?.confined_to;
        by_picks
            .or_else(by_preset)
            .or_else(|| self.job_confined_to.clone())
    }

    pub(super) fn attach_files(
        &mut self,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_hss = |file: &&PathBuf| {
            let ending = file.extension();
            ending.is_some_and(|ending| ending.eq_ignore_ascii_case("hss"))
        };
        if let Some(file) = files.iter().find(is_hss) {
            self.problem = Some(MuxError::HssForbidden { file: file.clone() });
            return;
        }
        self.problem = None;
        let read = self.read_count;
        let read_files = on_own_thread(move || {
            let read = files.into_iter().map(attached_file);
            read.collect::<Result<Vec<_>, _>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(files) = read_files.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.read_count != read {
                    return;
                }
                match files {
                    Ok(files) => this.attach(files, window, cx),
                    Err(problem) => this.problem = Some(problem),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn attach(&mut self, files: Vec<AttachedFile>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(video) = &mut self.video else {
            return;
        };
        for attached in files {
            let name = attached.file.file_name().unwrap_or_default();
            let name = name.to_string_lossy().into_owned();
            let attachments = &mut self.plan.attachments;
            if attachments.iter().any(|a| a.path == attached.file) {
                continue;
            }
            let taken = attachments.iter().map(|a| a.name.to_lowercase()).collect();
            let name = free_name(&name, &taken);
            let in_sources = self.plan.source_attachments.iter_mut();
            for replaced in in_sources.filter(|attachment| attachment.name == name) {
                replaced.keep = false;
            }
            attachments.push(MuxAttachmentPlan {
                path: attached.file.clone(),
                mime_type: mime_type_of(&name).to_owned(),
                name,
                description: None,
                keep: true,
                is_font: false,
            });
            video.attached.push(attached);
        }
        self.show_plan_in_fields(window, cx);
    }

    pub(super) fn attachments_in_font_check(&self) -> Vec<usize> {
        let fonts = self
            .fonts
            .check()
            .into_iter()
            .flat_map(|check| &check.fonts);
        let places = fonts.filter_map(|font| match font.place {
            FontPlace::InVideo(index) => Some(index),
            FontPlace::New(_) => None,
        });
        places.collect()
    }

    pub(super) fn is_read(&self) -> bool {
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
        let mut plan = self.current_plan(cx);
        let script = &self.script.ass;
        plan.tracks
            .retain(|track| track.from_source || track.source_file == *script);
        let folder = self.script.output_folder(&video.file);
        let output = plan.output_path.strip_prefix(&folder);
        let output = output.unwrap_or(&plan.output_path).to_string_lossy();
        let output = output.replace(std::path::MAIN_SEPARATOR, "/");
        let names = self.names_in_use(cx);
        let mut template = preset_from_plan(&plan, &video.source, &names, &output, &video.tokens);
        if self.left_out.options && self.preset.as_ref() == Some(&id) {
            template.options = self.options_of_preset();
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

    fn options_of_preset(&self) -> String {
        let used = self.preset.as_ref().and_then(|id| self.presets.get(id));
        used.map(|used| used.options.clone()).unwrap_or_default()
    }

    pub(super) fn names_in_use(&self, cx: &App) -> NamePatterns {
        let mut names = NamePatterns::default();
        let typed = |field: &Entity<InputState>| {
            let typed = field.read(cx).value().trim().to_owned();
            Some(typed).filter(|typed| typed.contains('{'))
        };
        let output = typed(&self.output);
        let output = output.map(|output| output.replace(std::path::MAIN_SEPARATOR, "/"));
        names.add(output.as_deref(), typed(&self.title).as_deref());
        if let Some(picks) = &self.picks {
            picks.add_names_to(&mut names);
        }
        let preset = self.preset.as_ref();
        if let Some(preset) = preset.and_then(|id| self.presets.allowed(id)) {
            preset.add_names_to(&mut names);
        }
        names
    }

    fn typed_output(&self, cx: &App) -> Result<String, MuxError> {
        let typed = self.output.read(cx).value();
        let shown = &self.shown_output;
        self.typed_name(typed.trim(), shown, |name, tokens| name.output(tokens))
    }

    fn typed_title(&self, cx: &App) -> Result<String, MuxError> {
        let typed = self.title.read(cx).value();
        let shown = self.start.title.as_deref().unwrap_or_default();
        self.typed_name(typed.trim(), shown, |name, tokens| name.title(tokens))
    }

    fn typed_name(
        &self,
        typed: &str,
        shown: &str,
        fill: fn(TypedName<'_>, &OutputTokens) -> Result<String, MuxError>,
    ) -> Result<String, MuxError> {
        match &self.video {
            Some(video) => fill(TypedName { typed, shown }, &video.tokens),
            None => Ok(typed.to_owned()),
        }
    }

    /// The plan with what the fields hold now.
    pub(super) fn current_plan(&self, cx: &App) -> MuxPlan {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let mut plan = self.plan.clone();
        for (track, fields) in plan.tracks.iter_mut().zip(&self.fields) {
            track.name = Some(text(&fields.name));
            track.language = Some(text(&fields.language));
        }
        if let Some(fonts) = self.fonts.check() {
            fonts.apply(&self.font_ticks, &mut plan);
        }
        let title = self.typed_title(cx);
        plan.title = Some(title.unwrap_or_else(|_| text(&self.title)));
        let output = self.typed_output(cx);
        let output = output.unwrap_or_else(|_| text(&self.output));
        plan.output_path = match &self.video {
            Some(video) if !output.is_empty() => {
                named_file(&self.script.output_folder(&video.file), &output)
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
            Step::Chapters => {
                let refused = self.script.refuse_chapter_without_end(plan);
                refused.err().map(|why| text::error(&why, cx))
            }
            Step::Output if plan.output_path.as_os_str().is_empty() => {
                Some(tr(cx, "matroska-mux-error-choose-output"))
            }
            Step::Output => {
                let names = self.typed_output(cx).and_then(|_| self.typed_title(cx));
                names.err().map(|why| text::error(&why, cx))
            }
        }
    }

    pub(super) fn problems(&self, plan: &MuxPlan, cx: &App) -> Vec<SharedString> {
        let steps = STEPS.iter().filter(|_| self.is_read());
        steps
            .filter_map(|(step, _)| self.problem_of(*step, plan, cx))
            .collect()
    }

    pub(super) fn can_mux(&self, plan: &MuxPlan, cx: &App) -> bool {
        self.tools.is_some()
            && self.reading.is_none()
            && self.advanced.is_read(plan)
            && self.fonts.check().is_some()
            && STEPS
                .iter()
                .all(|(step, _)| self.problem_of(*step, plan, cx).is_none())
    }

    pub(super) fn fonts_against_the_check(&self) -> Vec<(String, Option<bool>)> {
        match &self.fonts {
            Fonts::Checked(check) => check.against_the_check(&self.font_ticks),
            _ => Vec::new(),
        }
    }

    fn remember(&mut self, plan: &MuxPlan, cx: &mut Context<Self>) {
        let fonts = self.fonts_against_the_check();
        let names = self.names_in_use(cx);
        let (Some(picks), Some(video)) = (&mut self.picks, &self.video) else {
            return;
        };
        if !self.remembers || picks.kept_in.is_none() {
            return;
        }
        let choices = Choices {
            plan,
            without_own: &self.without_own,
            as_kept: &self.as_kept,
            video,
            is_new_video: self.first_video.as_ref() != Some(&video.file),
            script: &self.script,
            names: &names,
            fonts: &fonts,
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

    fn ask_to_replace(
        &mut self,
        for_queue: bool,
        files: Vec<PathBuf>,
        queued: Vec<QueuedOutput>,
        cx: &mut Context<Self>,
    ) {
        let mut replaces = MayReplace::default();
        replaces.agree(files);
        self.stage = Stage::AskingToReplace {
            for_queue,
            replaces,
            queued,
        };
        cx.notify();
    }

    fn replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::AskingToReplace {
            for_queue,
            replaces,
            queued,
        } = &self.stage
        else {
            return;
        };
        let replaces = replaces.clone();
        if *for_queue {
            let jobs = queued.iter().map(|output| output.job).collect();
            self.add_to_queue(replaces, jobs, window, cx);
        } else {
            self.mux(replaces, window, cx);
        }
    }

    fn mux(&mut self, replaces: MayReplace, window: &mut Window, cx: &mut Context<Self>) {
        let mut plan = self.current_plan(cx);
        let Some(tools) = self.tools.clone().filter(|_| self.can_mux(&plan, cx)) else {
            return;
        };
        let own = self.script.refuse_wrong_plan(&plan, self.video.as_ref());
        let problem = if let Err(why) = own {
            Some(why)
        } else {
            let queued = queue::will_write(&plan, cx).into_iter().next();
            queued.map(|output| MuxError::OutputInQueue { file: output.file })
        };
        if problem.is_some() {
            self.stage = Stage::Editing;
            self.problem = problem;
            cx.notify();
            return;
        }
        let there = plan.existing_outputs();
        if !replaces.not_agreed(there.clone()).is_empty() {
            self.ask_to_replace(false, there, Vec::new(), cx);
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
        let proof = self.font_proof(&plan, cx);
        let agreed = replaces.clone();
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
            plan.input_hash = Some(input_hash(&plan, &cancel)?);
            subset::run(&tools, plan, proof, &replaces, &cancel, report)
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
            let outcome = outcome.await.unwrap_or(Err(MuxError::Crashed));
            let _ = this.update(cx, |this, cx| {
                this.finish(outcome, agreed);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn font_proof(&self, plan: &MuxPlan, cx: &App) -> Option<FontProof> {
        match (&self.fonts, &self.font_inputs, font_service(cx)) {
            (Fonts::Checked(check), Some(inputs), Some(service)) => {
                FontProof::new(&service, inputs, check, &self.font_ticks, plan)
            }
            _ => None,
        }
    }

    fn add_to_queue(
        &mut self,
        replaces: MayReplace,
        replaces_outputs_of: Vec<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let plan = self.current_plan(cx);
        if !self.can_mux(&plan, cx) {
            return;
        }
        self.problem = None;
        let own = self.script.refuse_wrong_plan(&plan, self.video.as_ref());
        if let Err(why) = own {
            self.stage = Stage::Editing;
            self.problem = Some(why);
            cx.notify();
            return;
        }
        let queued = queue::will_write(&plan, cx);
        let is_agreed = |output: &QueuedOutput| replaces_outputs_of.contains(&output.job);
        let there = plan.existing_outputs();
        let is_new = !replaces.not_agreed(there.clone()).is_empty();
        if is_new || !queued.iter().all(is_agreed) {
            self.ask_to_replace(true, there, queued, cx);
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
            fonts: self
                .video
                .as_ref()
                .map(|video| video.fonts_with(&self.script))
                .unwrap_or_default(),
            proves_fonts,
            replaces,
            replaces_outputs_of,
            confined_to: self.confined_to(),
        };
        let added = queue::add(job, cx);
        cx.spawn_in(window, async move |this, cx| {
            let added = added.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.stage = Stage::Editing;
                match added.unwrap_or(Err(MuxError::Crashed)) {
                    Ok(()) => {
                        close_window(window);
                        cx.defer(show_the_queue);
                    }
                    Err(problem) => this.problem = Some(problem),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn finish(&mut self, outcome: Result<MuxRunOutcome, MuxError>, mut agreed: MayReplace) {
        self.seen_output.replace(None);
        self.stage = match outcome {
            Ok(outcome) => Stage::Finished(Box::new(outcome)),
            Err(MuxError::OutputExists { files }) => {
                agreed.files.retain(|agreed| !files.contains(&agreed.file));
                agreed.agree(files);
                Stage::AskingToReplace {
                    for_queue: false,
                    replaces: agreed,
                    queued: Vec::new(),
                }
            }
            Err(problem) => {
                self.show_unless_cancelled(problem);
                Stage::Editing
            }
        };
    }

    pub(super) fn show_unless_cancelled(&mut self, problem: MuxError) {
        self.problem = Some(problem).filter(|problem| *problem != MuxError::Cancelled);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Stage::Running { cancel, .. } = &self.stage {
            cancel.store(true, Ordering::SeqCst);
        }
        cx.notify();
    }

    pub(super) fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.stage {
            Stage::Editing | Stage::Finished(_) | Stage::EditedInPlace(_) => close_window(window),
            Stage::AskingToReplace { .. }
            | Stage::SavingTemplate(_)
            | Stage::Exporting(_)
            | Stage::AskingToReplaceExport { .. }
            | Stage::AskingToEditInPlace(_)
            | Stage::Exported(_) => {
                self.problem = None;
                self.stage = Stage::Editing;
            }
            Stage::WritingExport { cancel } | Stage::EditingInPlace { cancel, .. } => {
                cancel.store(true, Ordering::SeqCst);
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
            this.shown_output.clone_from(&file);
            this.output
                .update(cx, |field, cx| field.set_value(file, window, cx));
        });
        if let Some(dialogs) = dialogs(cx) {
            dialogs.save_file(request, start, prompt, cx, done);
        }
    }

    fn locate_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = tools_row::folder_request();
        let prompt = tr(cx, &request.prompt_ftl);
        let done = self.on_picked(window, cx, |this, folder, window, cx| {
            tools_row::choose_folder(&folder, cx);
            let video = this
                .video
                .as_ref()
                .map(|video| video.file.clone())
                .or_else(|| this.first_video.clone());
            this.look_for_tools(video, window, cx);
        });
        if let Some(dialogs) = dialogs(cx) {
            dialogs.open_folders(request, PathBuf::new(), prompt, cx, done);
        }
    }

    pub(super) fn on_picked(
        &self,
        window: &Window,
        cx: &Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Window, &mut Context<Self>) + 'static,
    ) -> FileDialogCallback {
        self.on_all_picked(window, cx, |this, files, window, cx| {
            if let Some(file) = files.into_iter().next() {
                then(this, file, window, cx);
            }
        })
    }

    pub(super) fn on_all_picked(
        &self,
        window: &Window,
        cx: &Context<Self>,
        then: impl FnOnce(&mut Self, Vec<PathBuf>, &mut Window, &mut Context<Self>) + 'static,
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
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    then(this, paths, window, cx);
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
                let there = self.output_there(plan);
                let id = match there {
                    Some(_) => "matroska-mux-output-already-exists",
                    None => "matroska-mux-output-new-file",
                };
                let output = there.unwrap_or_else(|| plan.first_output());
                tr_args(cx, id, &[("arg1", with_its_folder(&output))])
            }
        }
    }

    fn output_there(&self, plan: &MuxPlan) -> Option<PathBuf> {
        let mut seen = self.seen_output.borrow_mut();
        let first = plan.first_output();
        if let Some((_, there)) = seen.as_ref().filter(|(of, _)| *of == first) {
            return there.clone();
        }
        let there = plan.existing_outputs().into_iter().next();
        *seen = Some((first, there.clone()));
        there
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
        let weak = cx.entity().downgrade();
        let add = icon_text_button(
            "mux-add-subtitles",
            "add",
            tr(cx, "matroska-mux-add-subtitles"),
            self.is_read(),
            window,
            cx,
            move |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.browse_files(window, cx));
            },
        );
        self.tracks(plan, &|kind| kind == TrackType::Subtitles, cx)
            .child(div().flex().child(add))
            .children(self.video.is_some().then(|| self.font_line(window, cx)))
            .children(self.fonts_shown.then(|| self.font_rows(cx)))
    }

    /// How the fonts are, and whether that is a warning.
    fn font_summary(&self, cx: &App) -> (SharedString, bool) {
        match &self.fonts {
            Fonts::Checking { .. } => (tr(cx, "matroska-mux-fonts-checking"), false),
            Fonts::NotChecked { .. } => (tr(cx, "matroska-mux-fonts-not-checked"), true),
            Fonts::Checked(check) => text::fonts(check, &self.font_ticks, cx),
        }
    }

    pub(super) fn font_line(&self, window: &Window, cx: &mut Context<Self>) -> Div {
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

    pub(super) fn font_rows(&self, cx: &mut Context<Self>) -> Div {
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
                    this.clicked_fonts.insert(place.clone());
                    this.font_ticks.insert(place, !ticked);
                    cx.notify();
                });
            });
            let colour = if font.used && font.restricted {
                warning
            } else {
                p.muted
            };
            rows = rows.child(row(
                tick.into_any_element(),
                font_note(font, self.plan.subset_fonts, cx),
                colour,
            ));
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
        track: &MuxTrackPlan,
        fields: &TrackFields,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = self.track_label(track, cx);
        let was_muxed_before = self
            .source()
            .and_then(|source| {
                let mut tracks = source.tracks.iter();
                tracks.find(|from| from.id == track.source_track_id)
            })
            .is_some_and(|from| track.from_source && from.from_earlier_hikarisub_mux);
        let note = if track.source_file == self.script.ass {
            Some("matroska-mux-from-this-file")
        } else if was_muxed_before {
            Some("matroska-mux-from-an-earlier-mux")
        } else {
            None
        };
        let weak = cx.entity().downgrade();
        let keep = check_box(("mux-keep", index), track.keep, label, move |_, cx| {
            let _ = weak.update(cx, |this, cx| this.toggle_track(index, cx));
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

    pub(super) fn chapters_step(&self, plan: &MuxPlan, cx: &mut Context<Self>) -> Div {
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
                        this.start.chapters_choice = ChapterSourceChoice::Video;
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
        let edit_target = self.hss_session(cx);
        let edit = plain_button(
            "mux-edit-chapters",
            tr(cx, "matroska-mux-edit-chapters"),
            edit_target.is_some(),
            cx,
            move |_, _, cx| {
                if let Some((window, session)) = edit_target.clone() {
                    crate::chapters_panel::editor::open(window, session, cx);
                }
            },
        );
        rows.child(div().flex().child(edit))
    }

    fn hss_session(&self, cx: &App) -> Option<(WindowId, Entity<DocumentSessionEntity>)> {
        if self.script.hss.is_none() {
            return None;
        }
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let session = self
            .session
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .or_else(|| {
                let file = self.script.document.as_deref()?;
                let id = workspace
                    .open_documents()
                    .iter()
                    .copied()
                    .find(|id| workspace.destination(*id) == Some(file))?;
                workspace.session_entity(id)
            })?;
        if !hikari_mkv_panel::chapters::can_hold_chapters(session.read(cx)) {
            return None;
        }
        let document = workspace.document_of(&session)?;
        let window = workspace.window_of(document)?;
        Some((window, session))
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

    pub(super) fn output_step(&self, cx: &mut Context<Self>) -> Div {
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
            row(cx)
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
        let mut notes = text::left_out(self.left_out, &self.picks_left_out, cx);
        if self.picked_video == Some(PickedVideo::Outside) {
            notes.push(tr(cx, "matroska-mux-picks-video-outside"));
        }
        if let Some(PickedVideo::Missing(video)) = &self.picked_video {
            let args = [("file", video.clone())];
            notes.push(tr_args(cx, "matroska-mux-picks-video-missing", &args));
        }
        for (file, why) in self.video.iter().flat_map(|video| &video.not_added) {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            notes.push(text::not_added(why, &name, cx));
        }
        let not_imported = self.not_imported.iter();
        notes.extend(not_imported.map(|what| text::not_imported(what, cx)));
        if let Some(picks) = &self.picks {
            let folder = picks.folder.display();
            for file in &self.imported_from_elsewhere {
                let file = file.display().to_string();
                let args = [("file", file), ("folder", folder.to_string())];
                notes.push(tr_args(cx, "matroska-mux-imported-file", &args));
            }
            for options in picks.imported_options() {
                let args = [("options", options)];
                notes.push(tr_args(cx, "matroska-mux-imported-options", &args));
            }
        }
        let sets_more = self
            .picks
            .as_ref()
            .map(|picks| picks.sets_more_than_shown());
        let is_left_out = self.picks_left_out.options || self.picks_left_out.files;
        let is_simple = self.advanced.view == View::Simple;
        if sets_more == Some(true) && !is_left_out && is_simple {
            notes.push(tr(cx, "matroska-mux-picks-set-more"));
        }
        notes.extend(text::hss_left_out(self.script.hss.as_ref(), cx));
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
    fn news(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let p = palette(cx);
        let (role, colour, heading, lines) = match (&self.stage, &self.problem) {
            (
                Stage::AskingToReplace {
                    replaces, queued, ..
                },
                _,
            ) => {
                let files = replaces.files.iter().map(|agreed| agreed.file.clone());
                let files: Vec<PathBuf> = files.collect();
                let exists = |file: &PathBuf| {
                    let file = text::name(file);
                    tr_args(cx, "matroska-mux-error-output-exists", &[("file", file)])
                };
                let (question, lines) = if let Some(first) = queued.first() {
                    let args = [("file", text::name(&first.file))];
                    let question = match queued.as_slice() {
                        [one] if !one.has_other_parts => {
                            tr_args(cx, "matroska-mux-output-is-queued", &args)
                        }
                        _ => tr(cx, "matroska-mux-outputs-are-queued"),
                    };
                    let names = queued.iter().map(|output| match output.has_other_parts {
                        true => {
                            let args = [("file", text::name(&output.file))];
                            tr_args(cx, "matroska-mux-part-and-others", &args)
                        }
                        false => text::name(&output.file).into(),
                    });
                    let names = names.filter(|_| queued.len() > 1 || first.has_other_parts);
                    (question, names.chain(files.iter().map(exists)).collect())
                } else if let [file] = files.as_slice() {
                    (exists(file), Vec::new())
                } else {
                    (tr(cx, "matroska-mux-export-exists"), file_names(&files))
                };
                ("notice-warning", p.raw_warning, question, lines)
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
            (Stage::AskingToEditInPlace(question), _) => {
                let args = [("file", text::name(&question.video))];
                let heading = tr_args(cx, "matroska-mux-edit-in-place-question", &args);
                ("notice-warning", p.raw_warning, heading, question.lines(cx))
            }
            (Stage::EditingInPlace { .. }, _) => {
                let args = [("file", text::name(&self.video.as_ref()?.file))];
                let heading = tr_args(cx, "matroska-mux-editing-in-place", &args);
                ("mux", p.raw_accent, heading, Vec::new())
            }
            (Stage::EditedInPlace(outcome), _) => {
                let args = [("file", text::name(&outcome.final_output))];
                let (role, colour, heading) = match outcome.state() {
                    MuxJobState::Failed => (
                        "notice-error",
                        p.raw_danger,
                        "matroska-mux-edited-in-place-failed",
                    ),
                    MuxJobState::DoneWithWarnings => (
                        "notice-warning",
                        p.raw_warning,
                        "matroska-mux-edited-in-place-with-warnings",
                    ),
                    _ => (
                        "karaoke-check",
                        p.raw_accent,
                        "matroska-mux-edited-in-place",
                    ),
                };
                let heading = tr_args(cx, heading, &args);
                (role, colour, heading, text::notes_of(outcome, cx))
            }
            (Stage::Exported(exported), _) => (
                "karaoke-check",
                p.raw_accent,
                tr(cx, "matroska-mux-exported"),
                exported_lines(exported, cx),
            ),
            (Stage::AskingToReplaceExport { taken, .. }, _) => (
                "notice-warning",
                p.raw_warning,
                tr(cx, "matroska-mux-export-exists"),
                file_names(taken),
            ),
            (Stage::WritingExport { .. }, _) => (
                "mux",
                p.raw_accent,
                tr(cx, "matroska-mux-exporting"),
                Vec::new(),
            ),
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
            (_, Some(problem)) => {
                let lines = match problem {
                    MuxError::ToolMissing | MuxError::ToolTooOld { .. } => {
                        vec![tools_row::install_line(cx)]
                    }
                    _ => Vec::new(),
                };
                (
                    "notice-error",
                    p.raw_danger,
                    text::error(problem, cx),
                    lines,
                )
            }
            _ if self.not_added.is_some() => (
                "notice-error",
                p.raw_danger,
                self.not_added.clone()?,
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
                .when(matches!(self.stage, Stage::Editing), |news| {
                    news.max_h(px(180.0))
                })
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
                let _ = weak.update(cx, |this, cx| {
                    window.focus(&this.focus, cx);
                    act(this, window, cx);
                });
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
                    act(|this, window, cx| this.mux(MayReplace::default(), window, cx)),
                );
                let add = plain_button(
                    "mux-add-to-queue",
                    tr(cx, "matroska-mux-add-to-queue"),
                    can_mux && queue::is_here(cx),
                    cx,
                    act(|this, window, cx| {
                        this.add_to_queue(MayReplace::default(), Vec::new(), window, cx);
                    }),
                );
                return footer(vec![
                    (FooterRole::Accept, start.into_any_element()),
                    (FooterRole::Action, add.into_any_element()),
                    (FooterRole::Reject, close(cx)),
                ]);
            }
            Stage::Queuing | Stage::EditingInPlace { percent: None, .. } => return Vec::new(),
            Stage::AskingToEditInPlace(_) => (
                primary_button(
                    "mux-edit",
                    tr(cx, "matroska-mux-edit-in-place-yes"),
                    true,
                    cx,
                    act(|this, _, cx| this.edit_in_place(cx)),
                ),
                plain_button(
                    "mux-keep-video",
                    tr(cx, "matroska-cancel"),
                    true,
                    cx,
                    act(Self::escape),
                )
                .into_any_element(),
            ),
            Stage::EditedInPlace(_) => (
                primary_button(
                    "mux-edit-back",
                    tr(cx, "matroska-mux-back"),
                    true,
                    cx,
                    act(Self::back_from_edit),
                ),
                close(cx),
            ),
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
            Stage::Exporting(parts) => (
                primary_button(
                    "mux-export",
                    tr(cx, "matroska-mux-export"),
                    can_mux && !parts.is_empty(),
                    cx,
                    act(Self::choose_export),
                ),
                plain_button(
                    "mux-export-cancel",
                    tr(cx, "matroska-cancel"),
                    true,
                    cx,
                    act(Self::escape),
                )
                .into_any_element(),
            ),
            Stage::Exported(exported) => return self.exported_buttons(exported, cx),
            Stage::AskingToReplaceExport { .. } => (
                primary_button(
                    "mux-export-replace",
                    tr(cx, "matroska-mux-replace"),
                    can_mux,
                    cx,
                    act(Self::replace_export),
                ),
                plain_button(
                    "mux-export-keep-old",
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
                    act(Self::replace),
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
            Stage::Running { .. } | Stage::WritingExport { .. } | Stage::EditingInPlace { .. } => {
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
                let is_from_this_mux =
                    outcome.partial_output.is_some() || outcome.state() != MuxJobState::Failed;
                let reveal = primary_button(
                    "mux-show",
                    tr(cx, "matroska-mux-show-in-folder"),
                    is_from_this_mux && file.exists(),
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

    fn leading(&self, can_mux: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let percent = match &self.stage {
            Stage::Running { percent, .. } => percent,
            Stage::EditingInPlace { percent, .. } if percent.is_some() => percent,
            Stage::Editing if self.is_read() => {
                return vec![self.export_button(can_mux, cx), self.template_button(cx)];
            }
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

fn font_note(font: &MuxFont, subset_fonts: bool, cx: &App) -> SharedString {
    let id = match &font.place {
        _ if !font.used => "matroska-mux-font-unused",
        _ if font.restricted => "matroska-mux-font-restricted",
        FontPlace::InVideo(_) => "matroska-mux-font-in-the-video",
        FontPlace::New(_) if !subset_fonts => "matroska-mux-font-for-subtitles",
        FontPlace::New(_) if font.can_be_subset => "matroska-mux-font-subset",
        FontPlace::New(_) => "matroska-mux-font-not-subset",
    };
    tr(cx, id)
}

fn with_its_folder(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    let folder = file.parent().and_then(Path::file_name).unwrap_or_default();
    Path::new(folder).join(name).display().to_string()
}

pub(super) fn dialogs(cx: &App) -> Option<Arc<dyn hikari_shell::FileDialogBackend>> {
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
    let heading = |id: &str| {
        let file = text::name(&outcome.final_output);
        tr_args(cx, id, &[("file", file)])
    };
    let notes = text::notes_of(outcome, cx);
    let state = outcome.state();
    if state == MuxJobState::Failed {
        let heading = heading("matroska-mux-failed");
        return ("notice-error", p.raw_danger, heading, notes);
    }
    let (role, colour) = match state {
        MuxJobState::DoneWithWarnings => ("notice-warning", p.raw_warning),
        _ => ("karaoke-check", p.raw_accent),
    };
    if let Some(heading) = text::parts_made(outcome, cx) {
        let lines = file_names(&outcome.outputs)
            .into_iter()
            .chain(notes)
            .collect();
        return (role, colour, heading, lines);
    }
    let heading = heading(match outcome.has_tool_warnings() {
        true => "matroska-mux-done-with-warnings",
        false => "matroska-mux-done",
    });
    (role, colour, heading, notes)
}

impl Drop for MuxWindow {
    fn drop(&mut self) {
        self.fonts.stop();
        self.importing.store(true, Ordering::SeqCst);
        if let Stage::Running { cancel, .. }
        | Stage::WritingExport { cancel }
        | Stage::EditingInPlace { cancel, .. } = &self.stage
        {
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
        let is_editing = matches!(self.stage, Stage::Editing) && self.tools.is_some();
        let is_advanced = is_editing && self.advanced.view == View::Advanced;
        let advanced = is_advanced.then(|| self.advanced_view(&plan, window, cx));
        let mut steps = div().flex().flex_col().gap(px(8.0));
        if shows_steps && !is_advanced && self.tools.is_some() {
            for (index, (step, heading)) in STEPS.into_iter().enumerate() {
                steps = steps.child(self.card(index + 1, step, heading, &plan, window, cx));
            }
        }
        let (head, notes) = if is_editing {
            let head = row(cx)
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(self.view_switch(cx))
                .child(div().flex_1())
                .child(self.import_button(cx))
                .children(self.preset_row(cx));
            (Some(head), self.notes(window, cx))
        } else {
            (None, Vec::new())
        };
        let form = match &self.stage {
            Stage::SavingTemplate(form) => Some(form.view(&self.presets, cx)),
            Stage::Exporting(parts) => Some(self.export_form(parts, cx)),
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
            .children(head)
            .children(self.news(window, cx))
            .children(notes)
            .children(form)
            .children(advanced)
            .when(!is_advanced, |body| body.child(steps));
        let chrome = DialogChrome {
            body: vec![body.into_any_element()],
            leading: self.leading(can_mux, cx),
            buttons: self.buttons(can_mux, cx),
        };
        let escaping = cx.entity().downgrade();
        dialog_chrome(
            chrome,
            &self.focus,
            window,
            cx,
            move |window, cx| {
                let _ = escaping.update(cx, |this, cx| this.escape(window, cx));
            },
            |_, _| {},
        )
    }
}
