use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, ClipboardItem, Context, SharedString};
use hikari_automation::{
    AegisubFrameTimes, AutomationPathContext, AutomationServiceRouter, ClipboardPort, EditorPort,
    FilePickerMode, FilePickerPort, FilePickerRequest, MacroMediaPort, ProjectProperties,
    Resolution, RouterMemory, ScriptResolutionPort, ScriptResolutionRequest, ServiceHandler,
    ServiceReply, VideoFrame, VideoSetup, VideoSize, lacks_script_resolution, layout_resolution,
    script_file_name,
};
use hikari_document::SubtitleFormat;
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_seams::{MediaTimeline, Timecodes};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle, LineSpan,
    LineText, MediaSessionHandle, OpenFileRequest, SaveFileRequest, SettingsHandle,
    SharedSessionHandle, StatusAlignment, WorkspaceHandle, active_shell_window,
    document_settings_window, line_selection, select_in_line, status_bar_in, status_bars,
};

use super::{AutomationRuntime, AutomationRuntimeConfig};
use crate::resolution_ui::{ResolutionAnswer, ResolutionQuestion, open_resolution_question};

const STATUS_SEGMENT: &str = "automation";

type PickReply = Box<dyn FnOnce(Option<Vec<String>>)>;
type ResolutionReply = Box<dyn FnOnce(Option<Resolution>)>;

/// Whether a request is answered on the helper's own thread, because it needs nothing of the app's.
pub(super) fn is_measuring(service: HostService) -> bool {
    matches!(
        service,
        HostService::TextExtents | HostService::TextExtentsMany | HostService::TextOutline
    )
}

enum Task {
    ShowStatus(String),
    SelectInEditor(WindowId, LineSpan),
    PickFiles(FilePickerRequest, PickReply),
    AskResolution(ScriptResolutionRequest, ResolutionReply),
}

/// Work a port asks for that needs the whole app, done once the router is finished.
#[derive(Clone, Default)]
struct Later(Rc<RefCell<Vec<Task>>>);

impl Later {
    fn add(&self, task: Task) {
        self.0.borrow_mut().push(task);
    }
}

struct Media<'a>(&'a App);

impl Media<'_> {
    fn timeline<R>(&self, read: impl FnOnce(&MediaTimeline) -> Option<R>) -> Option<R> {
        let media = self.0.try_global::<MediaSessionHandle>()?;
        read(media.0.read(self.0).timeline())
    }
}

fn frame_starts(timecodes: &Timecodes) -> Vec<i64> {
    match timecodes {
        Timecodes::Vfr { pts_ms, .. } => pts_ms.clone(),
        _ => (0..timecodes.frame_count())
            .map_while(|frame| timecodes.ms_at_frame(frame))
            .collect(),
    }
}

fn path_text(path: Option<&Path>) -> String {
    path.map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn greatest_common_divisor(a: i32, b: i32) -> i32 {
    if b == 0 {
        a.max(1)
    } else {
        greatest_common_divisor(b, a % b)
    }
}

fn subtitle_path(cx: &App) -> Option<PathBuf> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    workspace
        .destination(workspace.active_document()?)
        .map(Path::to_path_buf)
}

impl MacroMediaPort for Media<'_> {
    fn frame_from_ms(&self, ms: i64) -> Option<i64> {
        Some(self.frame_times()?.frame_from_ms(ms))
    }

    fn ms_from_frame(&self, frame: i64) -> Option<i64> {
        Some(self.frame_times()?.ms_from_frame(frame))
    }

    fn frame_times(&self) -> Option<AegisubFrameTimes> {
        self.timeline(|timeline| {
            AegisubFrameTimes::from_frame_starts(frame_starts(timeline.timecodes()))
        })
    }

    fn video_size(&self) -> Option<VideoSize> {
        self.timeline(|timeline| {
            let video = timeline.video().filter(|v| v.width > 0 && v.height > 0)?;
            let divisor = greatest_common_divisor(video.width, video.height);
            Some(VideoSize {
                width: video.width,
                height: video.height,
                ar_x: video.width / divisor,
                ar_y: video.height / divisor,
            })
        })
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        self.timeline(|timeline| {
            timeline.video()?;
            Some(
                timeline
                    .keyframes()
                    .iter()
                    .copied()
                    .map(i64::from)
                    .collect(),
            )
        })
    }

    fn frame(&mut self, _: i64, _: bool, reply: Box<dyn FnOnce(Option<VideoFrame>)>) {
        reply(None);
    }

    fn audio_selection(&self) -> Option<(i64, i64)> {
        self.timeline(|timeline| timeline.audio_path().map(|_| ()))?;
        let shared = self.0.try_global::<SharedSessionHandle>()?;
        let session = shared.0.read(self.0).active_session()?;
        let session = session.read(self.0).session();
        let active = session.selection().active?;
        let draft = session.draft_record().filter(|line| line.id == active);
        let line = match &draft {
            Some(line) => line,
            None => session.document().line(active)?,
        };
        Some((
            line.start.value.microseconds() / 1000,
            line.end.value.microseconds() / 1000,
        ))
    }

    fn project(&self) -> Option<ProjectProperties> {
        Some(
            self.timeline(|timeline| {
                // MUST KILL: nobody says yet which keyframes or timecodes file is open, or the zoom
                let nothing_open = timeline.video().is_none()
                    && timeline.keyframes().is_empty()
                    && timeline.timecodes().frame_count() == 0;
                Some(ProjectProperties {
                    video_frame_shown: timeline.current_frame().unwrap_or(0),
                    audio_file: path_text(timeline.audio_path()),
                    video_file: path_text(timeline.video_path()),
                    video_setup: nothing_open.then(VideoSetup::default),
                })
            })
            .unwrap_or_default(),
        )
    }

    fn file_name(&self) -> Option<String> {
        let path = subtitle_path(self.0)?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    }
}

struct Clipboard<'a>(&'a App);

impl ClipboardPort for Clipboard<'_> {
    fn text(&self) -> String {
        self.0
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    }

    fn set_text(&mut self, text: &str) -> bool {
        self.0
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        true
    }
}

struct Editor<'a> {
    cx: &'a App,
    window: WindowId,
    later: Later,
}

impl EditorPort for Editor<'_> {
    fn selection(&self) -> Option<(i64, i64)> {
        let shown = line_selection(self.window, LineText::Edited, self.cx)?.shown_utf16;
        Some((shown.start.try_into().ok()?, shown.end.try_into().ok()?))
    }

    fn set_selection(&mut self, start: i64, end: i64) {
        let at = |offset: i64| usize::try_from(offset).unwrap_or(0);
        let shown = LineSpan::Shown(at(start.min(end))..at(start.max(end)));
        self.later.add(Task::SelectInEditor(self.window, shown));
    }

    fn modified(&self) -> bool {
        self.cx
            .try_global::<SharedSessionHandle>()
            .and_then(|shared| shared.0.read(self.cx).active_session())
            .is_some_and(|session| session.read(self.cx).session().draft_line().is_some())
    }

    fn set_status_text(&mut self, text: &str) {
        self.later.add(Task::ShowStatus(text.to_owned()));
    }
}

impl FilePickerPort for Later {
    fn pick(&mut self, request: FilePickerRequest, reply: PickReply) {
        self.add(Task::PickFiles(request, reply));
    }

    fn withdraw(&mut self) {}
}

impl ScriptResolutionPort for Later {
    fn resolve(&mut self, request: ScriptResolutionRequest, reply: ResolutionReply) {
        self.add(Task::AskResolution(request, reply));
    }

    fn withdraw(&mut self) {}
}

fn path_context(config: &AutomationRuntimeConfig, cx: &App) -> AutomationPathContext {
    let shipped = &config.shipped_dir;
    let dictionaries = [shipped.parent().unwrap_or(shipped), shipped]
        .map(|dir| dir.join("Dictionary"))
        .into_iter()
        .find(|dir| dir.is_dir());
    AutomationPathContext {
        subtitle_path: path_text(subtitle_path(cx).as_deref()),
        video_path: Media(cx)
            .project()
            .map(|project| project.video_file)
            .unwrap_or_default(),
        automation_dir: path_text(Some(&config.shipped_dir)),
        dictionary_dir: path_text(dictionaries.as_deref()),
        user_automation_dir: path_text(config.user_dir.as_deref()),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    }
}

/// What a script's answers about the open media depend on; equal values mean equal answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaAnswers {
    timeline: Option<u64>,
    audio_selection: Option<(i64, i64)>,
    subtitles: Option<PathBuf>,
}

impl MediaAnswers {
    pub fn now(cx: &App) -> Self {
        let media = Media(cx);
        Self {
            timeline: media.timeline(|timeline| Some(timeline.generation())),
            audio_selection: media.audio_selection(),
            subtitles: subtitle_path(cx),
        }
    }
}

/// A script's own English text in the app's language, from the catalogue kept for scripts.
fn translated(source: &str, cx: &App) -> String {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => i18n.0.read(cx).gettext(source).into_owned(),
        None => source.to_owned(),
    }
}

fn answer_templater(
    config: &AutomationRuntimeConfig,
    request: &HostServiceRequest,
    reply: ServiceReply,
    cx: &App,
) {
    let mut media = Media(cx);
    let mut router = AutomationServiceRouter::new();
    router.set_media(Some(&mut media));
    router.set_path_context(|| path_context(config, cx));
    router.set_translation(|source| translated(source, cx));
    router.handle(request, reply);
}

/// The name filters of an Aegisub wildcard, `"Text files (*.txt)|*.txt|All|*.*"`.
fn filters_of(wildcard: &str) -> Vec<FileFilter> {
    let parts: Vec<&str> = wildcard.split('|').collect();
    parts
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[label, patterns]| {
            let label = label.trim();
            let label = match label.rfind('(') {
                Some(at) if label.ends_with(')') => label[..at].trim(),
                _ => label,
            };
            let extensions = patterns.split(';').filter_map(|pattern| {
                let extension = pattern.trim().rsplit('.').next()?;
                (!extension.is_empty()).then(|| extension.to_owned())
            });
            FileFilter::new(label.to_owned(), extensions.collect::<Vec<_>>())
        })
        .collect()
}

fn pick_files(request: FilePickerRequest, reply: PickReply, cx: &mut App) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|service| Arc::clone(service.backend()))
    else {
        return reply(None);
    };
    let folder = PathBuf::from(&request.dir);
    let title = SharedString::from(request.title.clone());
    let filters = filters_of(&request.wildcard);
    let done = Box::new(move |outcome: FileDialogOutcome, _: &mut App| {
        reply(match outcome {
            FileDialogOutcome::Selected(paths) => {
                Some(paths.iter().map(|path| path_text(Some(path))).collect())
            }
            _ => None,
        });
    });
    let role = FileDialogRole::Custom("automation");
    if request.mode == FilePickerMode::Save {
        let request = SaveFileRequest {
            role,
            prompt_ftl: request.title.into(),
            filters,
            suggested_name: Some(request.file).filter(|name| !name.is_empty()),
            default_extension: None,
            initial_dir: Some(folder.clone()),
        };
        backend.save_file(request, folder, title, cx, done);
    } else {
        let request = OpenFileRequest {
            role,
            prompt_ftl: request.title.into(),
            filters,
            multiple: request.mode == FilePickerMode::OpenMultiple,
            initial_dir: Some(folder.clone()),
        };
        backend.open_files(request, folder, title, cx, done);
    }
}

pub(super) fn show_status(text: &str, cx: &mut App) {
    for bar in status_bars(cx) {
        bar.update(cx, |bar, cx| bar.remove_segment(STATUS_SEGMENT, cx));
    }
    let Some(bar) = status_bar_in(active_shell_window(cx), cx).filter(|_| !text.is_empty()) else {
        return;
    };
    let text = SharedString::from(text.to_owned());
    bar.update(cx, |bar, cx| {
        bar.set_segment(STATUS_SEGMENT, text, None, StatusAlignment::Left, cx);
    });
}

pub(super) fn status_shown(cx: &App) -> Option<SharedString> {
    status_bars(cx).iter().find_map(|bar| {
        let segments = bar.read(cx).segments();
        let shown = segments.iter().find(|s| s.id == STATUS_SEGMENT)?;
        Some(shown.text.clone())
    })
}

impl AutomationRuntime {
    /// Answers a templater that runs outside this runtime: text sizes through `measure`, the video,
    /// the audio selection and file names from the app. It changes nothing in the app.
    pub fn templater_services(&self, measure: ServiceHandler, cx: &App) -> ServiceHandler {
        let config = self.config.clone();
        let (asked, mut requests) = mpsc::unbounded::<(HostServiceRequest, ServiceReply)>();
        cx.spawn(async move |cx| {
            while let Some((request, reply)) = requests.next().await {
                cx.update(|cx| answer_templater(&config, &request, reply, cx));
            }
        })
        .detach();
        Arc::new(move |request, reply| {
            if is_measuring(request.service) {
                return measure(request, reply);
            }
            if let Err(unheard) = asked.unbounded_send((request, reply)) {
                let (_, reply) = unheard.into_inner();
                reply(HostServiceReply::unavailable());
            }
        })
    }

    /// Answers what a script asks the app for: video times, files, the clipboard, the editor.
    pub(super) fn serve(
        &mut self,
        request: &HostServiceRequest,
        reply: ServiceReply,
        cx: &mut Context<Self>,
    ) {
        let later = Later::default();
        {
            let app: &App = cx;
            let mut media = Media(app);
            let mut clipboard = Clipboard(app);
            let mut editor = Editor {
                cx: app,
                window: self.run_window(app),
                later: later.clone(),
            };
            let (mut picker, mut resolution) = (later.clone(), later.clone());
            let mut router = AutomationServiceRouter::with_memory(&self.services);
            router.set_media(Some(&mut media));
            router.set_clipboard(Some(&mut clipboard));
            router.set_editor(Some(&mut editor));
            router.set_file_picker(Some(&mut picker));
            router.set_script_resolution(Some(&mut resolution));
            router.set_path_context(|| path_context(&self.config, app));
            router.set_translation(|source| translated(source, app));
            router.handle(request, reply);
        }
        for task in later.0.take() {
            match task {
                Task::ShowStatus(text) => show_status(&text, cx),
                Task::SelectInEditor(window, span) => {
                    select_in_line(window, LineText::Edited, span, cx);
                }
                Task::PickFiles(request, reply) => {
                    let reply = self.pausing_the_clock(reply, cx);
                    pick_files(request, reply, cx);
                }
                Task::AskResolution(request, reply) => self.resolve_resolution(request, reply, cx),
            }
        }
    }

    fn run_window(&self, cx: &App) -> WindowId {
        match self.run.as_ref().and_then(|run| run.document) {
            Some(document) => document_settings_window(document, cx),
            None => cx
                .try_global::<WorkspaceHandle>()
                .map_or(WindowId(0), |workspace| {
                    workspace.0.read(cx).active_window()
                }),
        }
    }

    /// The run's own time stands still until the user has answered.
    fn pausing_the_clock<T: 'static>(
        &mut self,
        reply: Box<dyn FnOnce(T)>,
        cx: &mut Context<Self>,
    ) -> Box<dyn FnOnce(T)> {
        self.progress.enter_dialog();
        let this = cx.entity().downgrade();
        let app = cx.to_async();
        Box::new(move |answer| {
            app.spawn(async move |cx| {
                let _ = this.update(cx, |rt, _| rt.progress.leave_dialog());
            })
            .detach();
            reply(answer);
        })
    }

    fn resolve_resolution(
        &mut self,
        request: ScriptResolutionRequest,
        reply: ResolutionReply,
        cx: &mut Context<Self>,
    ) {
        let session = self.run.as_ref().and_then(|run| run.session.upgrade());
        let layout = session.and_then(|session| {
            let document = session.read(cx).session().document();
            let video = Media(cx).video_size().map(|video| Resolution {
                width: video.width,
                height: video.height,
            });
            (document.parts().format == SubtitleFormat::Ass
                && lacks_script_resolution(request.written))
            .then(|| (layout_resolution(document, video), video))
        });
        let (Some((suggested, video)), Some(run)) = (layout, self.run.as_mut()) else {
            return reply(None);
        };
        let settings = cx.try_global::<SettingsHandle>().map(|s| s.0.clone());
        let from_video = settings.as_ref().is_some_and(|settings| {
            settings.read(cx).boolean(
                ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO,
                hikari_settings::WindowId(0),
            )
        });
        if let Some(video) = video.filter(|_| from_video) {
            run.resolution = Some(video);
            return reply(Some(video));
        }
        let script = if request.script.is_empty() {
            run.path.as_str()
        } else {
            request.script.as_str()
        };
        let question = ResolutionQuestion {
            script: script_file_name(script).to_owned(),
            suggested,
            video,
        };
        self.progress.enter_dialog();
        let this = cx.entity().downgrade();
        let answered = move |answer: Option<ResolutionAnswer>, cx: &mut App| {
            let _ = this.update(cx, |rt, cx| {
                rt.progress.leave_dialog();
                rt.resolution_dialog = None;
                let Some(run) = rt.run.as_mut() else {
                    return;
                };
                let Some(answer) = answer else {
                    run.declined = true;
                    rt.manager.cancel();
                    return;
                };
                run.resolution = Some(answer.resolution);
                if answer.always_from_video
                    && let Some(settings) = settings
                {
                    settings.update(cx, |settings, cx| {
                        let _ =
                            settings.set(ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO, true, cx);
                    });
                }
                reply(Some(answer.resolution));
            });
        };
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let opened = open_resolution_question(question, Box::new(answered), cx);
            let _ = this.update(cx, |rt, _| rt.resolution_dialog = opened);
        });
    }

    pub(super) fn withdraw_services(&mut self, cx: &mut Context<Self>) {
        self.services.withdraw();
        if let Some(dialog) = self.resolution_dialog.take() {
            cx.defer(move |cx| dialog.withdraw(cx));
        }
    }
}

pub(super) type ServiceMemory = RouterMemory;

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_lua_protocol::{HostServiceReply, HostServiceStatus};
    use hikari_seams::VideoMetadata;
    use hikari_shell::MediaSessionEntity;

    use super::*;

    fn ask(
        runtime: &Entity<AutomationRuntime>,
        service: HostService,
        text: &str,
        numbers: &[i64],
        cx: &mut TestAppContext,
    ) -> Option<HostServiceReply> {
        let (sender, answer) = std::sync::mpsc::channel();
        let request = HostServiceRequest {
            service,
            strings: vec![text.to_owned()],
            integers: numbers.to_vec(),
            ..HostServiceRequest::default()
        };
        runtime.update(cx, |rt, cx| {
            let reply = Box::new(move |reply| drop(sender.send(reply)));
            rt.serve(&request, reply, cx);
        });
        let reply = answer.try_recv().ok()?;
        (reply.status == HostServiceStatus::Ok).then_some(reply)
    }

    #[gpui::test]
    fn a_script_reaches_the_video_the_files_and_the_clipboard(cx: &mut TestAppContext) {
        let user = std::env::temp_dir().join(format!("hikari-services-{}", std::process::id()));
        let runtime = cx.update(|cx| {
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
            let config = AutomationRuntimeConfig {
                helper_path: "/nowhere/helper".into(),
                shipped_dir: "/app".into(),
                user_dir: Some(user.clone()),
                behind_drive: None,
            };
            cx.new(|cx| AutomationRuntime::new(config, None, cx))
        });
        assert!(ask(&runtime, HostService::FrameFromMs, "", &[1000], cx).is_none());

        cx.update(|cx| {
            let media = cx.global::<MediaSessionHandle>().0.clone();
            media.update(cx, |media, cx| {
                let video = VideoMetadata {
                    width: 1920,
                    height: 1080,
                    frame_count: 250,
                    ..VideoMetadata::default()
                };
                let timecodes = Timecodes::cfr(25, 1, 250);
                media.set_video(Some("/v/ep1.mkv".into()), video, timecodes, vec![0, 48], cx);
            });
        });
        let integers = |reply: Option<HostServiceReply>| reply.expect("answered").integers;
        for (service, asked, expected) in [
            (HostService::FrameFromMs, vec![1000], vec![25]),
            (HostService::VideoSize, vec![], vec![1920, 1080, 16, 9]),
            (HostService::Keyframes, vec![], vec![0, 48]),
        ] {
            assert_eq!(integers(ask(&runtime, service, "", &asked, cx)), expected);
        }

        let templater = cx.update(|cx| {
            let measure =
                Arc::new(
                    |_: HostServiceRequest, reply: ServiceReply| reply(HostServiceReply::ok()),
                );
            runtime.read(cx).templater_services(measure, cx)
        });
        let ask_templater = |service, cx: &mut TestAppContext| {
            let (sender, answer) = std::sync::mpsc::channel();
            let request = HostServiceRequest {
                service,
                integers: vec![1000],
                ..HostServiceRequest::default()
            };
            templater(request, Box::new(move |reply| drop(sender.send(reply))));
            cx.run_until_parked();
            answer.try_recv().expect("answered")
        };
        let frame = ask_templater(HostService::FrameFromMs, cx);
        assert_eq!(frame.integers, [25]);
        let copied = ask_templater(HostService::ClipboardGet, cx);
        assert_eq!(copied.status, HostServiceStatus::Unavailable);

        let properties = ask(&runtime, HostService::ProjectProperties, "", &[], cx);
        let properties = properties.expect("answered");
        assert_eq!(properties.strings, ["", "/v/ep1.mkv"]);
        assert!(properties.numbers.is_empty());

        let separator = std::path::MAIN_SEPARATOR;
        for (asked, folder) in [
            ("?video/logo.png", "/v"),
            ("?user/logo.png", &user.to_string_lossy()),
            ("?data/logo.png", "/app"),
        ] {
            let path = ask(&runtime, HostService::DecodePath, asked, &[], cx);
            let expected = format!("{folder}{separator}logo.png");
            assert_eq!(path.expect("decoded").strings, [expected]);
        }
        assert!(user.join("automation").join("autoload").is_dir());
        std::fs::remove_dir_all(&user).unwrap();

        ask(&runtime, HostService::ClipboardSet, "copied", &[], cx).expect("set");
        let held = ask(&runtime, HostService::ClipboardGet, "", &[], cx);
        assert_eq!(held.expect("read").strings, ["copied"]);
    }

    #[test]
    fn script_wildcards_become_name_filters() {
        let filters = filters_of("Text files (*.txt)|*.txt;*.srt|All Files|*.*|odd");
        assert_eq!(
            filters,
            [
                FileFilter::new("Text files", ["txt", "srt"]),
                FileFilter::new("All Files", ["*"]),
            ]
        );
    }
}
