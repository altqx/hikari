use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, ClipboardItem, Context, SharedString};
use hikari_automation::{
    AutomationPathContext, AutomationServiceRouter, ClipboardPort, EditorPort, FilePickerMode,
    FilePickerPort, FilePickerRequest, MacroMediaPort as _, Resolution, RouterMemory,
    ScriptResolutionPort, ScriptResolutionRequest, ServiceHandler, ServiceReply,
    lacks_script_resolution, layout_resolution, script_file_name,
};
use hikari_document::{LineId, SubtitleFormat};
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nHandle, LineSpan,
    LineText, OpenFileRequest, SaveFileRequest, SettingsHandle, StatusAlignment,
    active_shell_window, line_selection, select_in_line, status_bar_in, status_bars,
};

use super::media::{HeldMedia, Media, MediaPlace, path_text};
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
    SelectInEditor(WindowId, (i64, i64)),
    PickFiles(FilePickerRequest, PickReply),
    AskResolution(ScriptResolutionRequest, ResolutionReply),
}

#[derive(Clone, Default)]
struct Later(Rc<RefCell<Vec<Task>>>);

impl Later {
    fn add(&self, task: Task) {
        self.0.borrow_mut().push(task);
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

/// What a run's script is told of the app from its first dialog on, however the user looks around.
pub(super) struct HeldAnswers {
    media: HeldMedia,
    active: Option<LineId>,
    /// `None` while the script's own newest selection shows in the line editor.
    in_editor: Option<Option<(i64, i64)>>,
}

fn editor_selection(window: WindowId, cx: &App) -> Option<(i64, i64)> {
    let shown = line_selection(window, LineText::Edited, cx)?.shown_utf16;
    Some((shown.start.try_into().ok()?, shown.end.try_into().ok()?))
}

struct Editor<'a> {
    cx: &'a App,
    place: MediaPlace,
    held: Option<&'a HeldAnswers>,
    later: Later,
}

impl EditorPort for Editor<'_> {
    fn selection(&self) -> Option<(i64, i64)> {
        self.held
            .and_then(|held| held.in_editor)
            .unwrap_or_else(|| editor_selection(self.place.window, self.cx))
    }

    fn set_selection(&mut self, start: i64, end: i64) {
        let [from, to] = [start.min(end), start.max(end)].map(|at| at.max(0));
        self.later
            .add(Task::SelectInEditor(self.place.window, (from, to)));
    }

    fn modified(&self) -> bool {
        self.place
            .session(self.cx)
            .is_some_and(|session| session.draft_line().is_some())
    }

    fn set_status_text(&mut self, text: &str) {
        self.later.add(Task::ShowStatus(text.to_owned()));
    }
}

impl FilePickerPort for Later {
    fn pick(&mut self, request: FilePickerRequest, reply: PickReply) {
        self.add(Task::PickFiles(request, reply));
    }
}

impl ScriptResolutionPort for Later {
    fn resolve(&mut self, request: ScriptResolutionRequest, reply: ResolutionReply) {
        self.add(Task::AskResolution(request, reply));
    }
}

fn path_context(
    config: &AutomationRuntimeConfig,
    place: MediaPlace,
    cx: &App,
) -> AutomationPathContext {
    let shipped = &config.shipped_dir;
    let dictionaries = [shipped.parent().unwrap_or(shipped), shipped]
        .map(|dir| dir.join("Dictionary"))
        .into_iter()
        .find(|dir| dir.is_dir());
    AutomationPathContext {
        subtitle_path: path_text(place.subtitle_path(cx).as_deref()),
        video_path: Media::new(place, cx)
            .timeline(|timeline| Some(path_text(timeline.video_path())))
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
    pub fn of_window(window: WindowId, cx: &App) -> Self {
        let place = MediaPlace::of_window(window, cx);
        let media = Media::new(place, cx);
        Self {
            timeline: media.timeline(|timeline| Some(timeline.generation())),
            audio_selection: media.audio_selection(),
            subtitles: place.subtitle_path(cx),
        }
    }
}

fn translated(source: &str, cx: &App) -> String {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => i18n.0.read(cx).gettext(source).into_owned(),
        None => source.to_owned(),
    }
}

fn answer_templater(
    config: &AutomationRuntimeConfig,
    window: WindowId,
    request: &HostServiceRequest,
    reply: ServiceReply,
    cx: &mut App,
) {
    let place = MediaPlace::of_window(window, cx);
    let app: &App = cx;
    let mut media = Media::new(place, app);
    let mut router = AutomationServiceRouter::new();
    router.set_media(Some(&mut media));
    router.set_path_context(|| path_context(config, place, app));
    router.set_translation(|source| translated(source, app));
    router.handle(request, reply);
    drop(router);
    if let Some(slow) = media.slow {
        slow.begin(cx);
    }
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
        };
        backend.save_file(request, folder, title, cx, done);
    } else {
        let request = OpenFileRequest {
            role,
            prompt_ftl: request.title.into(),
            filters,
            multiple: request.mode == FilePickerMode::OpenMultiple,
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
    /// the audio selection and file names from `window`. It changes nothing in the app.
    pub fn templater_services(
        &self,
        measure: ServiceHandler,
        window: WindowId,
        cx: &App,
    ) -> ServiceHandler {
        let config = self.config.clone();
        let (asked, mut requests) = mpsc::unbounded::<(HostServiceRequest, ServiceReply)>();
        cx.spawn(async move |cx| {
            while let Some((request, reply)) = requests.next().await {
                cx.update(|cx| answer_templater(&config, window, &request, reply, cx));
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

    pub(super) fn serve(
        &mut self,
        request: &HostServiceRequest,
        reply: ServiceReply,
        cx: &mut Context<Self>,
    ) {
        let later = Later::default();
        let place = self.run_place(cx);
        let held = self.run.as_ref().and_then(|run| run.held.as_ref());
        let slow = {
            let app: &App = cx;
            let mut media = Media::new(place, app).holding(held.map(|held| &held.media));
            let mut clipboard = Clipboard(app);
            let mut editor = Editor {
                cx: app,
                place,
                held,
                later: later.clone(),
            };
            let (mut picker, mut resolution) = (later.clone(), later.clone());
            let mut router = AutomationServiceRouter::with_memory(&self.services);
            router.set_media(Some(&mut media));
            router.set_clipboard(Some(&mut clipboard));
            router.set_editor(Some(&mut editor));
            router.set_file_picker(Some(&mut picker));
            router.set_script_resolution(Some(&mut resolution));
            router.set_path_context(|| path_context(&self.config, place, app));
            router.set_translation(|source| translated(source, app));
            router.handle(request, reply);
            drop(router);
            media.slow
        };
        if let Some(slow) = slow {
            slow.begin(cx);
        }
        for task in later.0.take() {
            match task {
                Task::ShowStatus(text) => show_status(&text, cx),
                Task::SelectInEditor(window, span) => self.select_in_editor(window, span, cx),
                Task::PickFiles(request, reply) => {
                    let reply = self.pausing_the_clock(reply, cx);
                    pick_files(request, reply, cx);
                }
                Task::AskResolution(request, reply) => self.resolve_resolution(request, reply, cx),
            }
        }
    }

    /// Keeps what the script reads of the app as it is now, before the user may look around.
    pub(super) fn hold_answers(&mut self, cx: &App) {
        let place = self.run_place(cx);
        let Some(run) = self.run.as_mut() else {
            return;
        };
        let held = run.held.get_or_insert_with(|| HeldAnswers {
            media: HeldMedia::read(place, cx),
            active: place
                .session(cx)
                .and_then(|session| session.selection().active),
            in_editor: None,
        });
        held.in_editor
            .get_or_insert_with(|| editor_selection(place.window, cx));
    }

    fn select_in_editor(
        &mut self,
        window: WindowId,
        (from, to): (i64, i64),
        cx: &mut Context<Self>,
    ) {
        let place = self.run_place(cx);
        let active = place
            .session(cx)
            .and_then(|session| session.selection().active);
        let is_shown = MediaPlace::of_window(window, cx).document == place.document;
        if let Some(held) = self.run.as_mut().and_then(|run| run.held.as_mut()) {
            if !is_shown || active != held.active {
                held.in_editor = Some(Some((from, to)));
                return;
            }
            held.in_editor = None;
        }
        let at = |offset: i64| usize::try_from(offset).unwrap_or(0);
        let shown = LineSpan::Shown(at(from)..at(to));
        select_in_line(window, LineText::Edited, shown, cx);
    }

    fn run_place(&self, cx: &App) -> MediaPlace {
        match self.run.as_ref().and_then(|run| run.document) {
            Some(document) => MediaPlace::of_document(document, cx),
            None => MediaPlace::active(cx),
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
        let held = self.run.as_ref().and_then(|run| run.held.as_ref());
        let media = Media::new(self.run_place(cx), cx).holding(held.map(|held| &held.media));
        let session = self.run.as_ref().and_then(|run| run.session.upgrade());
        let layout = session.and_then(|session| {
            let document = session.read(cx).session().document();
            let video = media.video_size().map(|video| Resolution {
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
            settings
                .read(cx)
                .boolean(ids::AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO, WindowId(0))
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
    use hikari_automation::{PeakAudio, VideoFrame, VideoSetup};
    use hikari_lua_protocol::{HostServiceReply, HostServiceStatus};
    use hikari_seams::{Timecodes, VideoMetadata};
    use hikari_shell::{MediaSessionEntity, MediaSessionHandle};

    use super::super::media::{FrameReply, MacroMediaHandle, MacroMediaSource};
    use super::*;

    struct OpenMedia;

    impl MacroMediaSource for OpenMedia {
        fn video_setup(&self, _: MediaPlace, _: &App) -> VideoSetup {
            VideoSetup {
                keyframes_file: "/v/keys.txt".to_owned(),
                timecodes_file: "/v/times.txt".to_owned(),
                zoom: 0.5,
            }
        }

        fn sound(&self, _: MediaPlace, _: &App) -> PeakAudio {
            PeakAudio::Opening
        }

        fn frame(
            &self,
            _: MediaPlace,
            number: i64,
            with_subtitles: bool,
            reply: FrameReply,
            _: &mut App,
        ) {
            reply(Some(VideoFrame {
                width: 1,
                height: 1,
                bgra: vec![number as u8, u8::from(with_subtitles), 0, 255],
            }));
        }
    }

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
            runtime
                .read(cx)
                .templater_services(measure, WindowId(0), cx)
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
        assert_eq!(properties.strings, ["", "/v/ep1.mkv", "", ""]);
        assert_eq!(properties.numbers, [1.0]);

        assert!(ask(&runtime, HostService::Frame, "", &[3, 1], cx).is_none());
        assert!(ask(&runtime, HostService::FrequencyPeaks, "", &[], cx).is_none());
        cx.update(|cx| cx.set_global(MacroMediaHandle(Rc::new(OpenMedia))));
        let properties = ask(&runtime, HostService::ProjectProperties, "", &[], cx);
        let properties = properties.expect("answered");
        assert_eq!(properties.strings[2..], ["/v/keys.txt", "/v/times.txt"]);
        assert_eq!(properties.numbers, [0.5]);
        let frame = ask(&runtime, HostService::Frame, "", &[3, 1], cx).expect("answered");
        assert_eq!(
            (frame.integers, frame.pixels),
            (vec![1, 1], vec![3, 1, 0, 255])
        );
        let peaks = ask(&runtime, HostService::FrequencyPeaks, "", &[], cx);
        assert_eq!(integers(peaks), [1]);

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

    #[gpui::test]
    fn looking_around_during_a_dialog_leaves_the_scripts_answers_alone(cx: &mut TestAppContext) {
        let place = MediaPlace {
            window: WindowId(0),
            document: None,
        };
        let open = |path: &'static str, fps: i64, cx: &mut App| {
            let media = cx.global::<MediaSessionHandle>().0.clone();
            media.update(cx, |media, cx| {
                let video = VideoMetadata {
                    width: 1920,
                    height: 1080,
                    frame_count: 250,
                    ..VideoMetadata::default()
                };
                let timecodes = Timecodes::cfr(fps, 1, 250);
                media.set_video(Some(path.into()), video, timecodes, vec![0], cx);
            });
        };
        cx.update(|cx| {
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media.clone()));
            cx.set_global(MacroMediaHandle(Rc::new(OpenMedia)));
            open("/v/ep1.mkv", 25, cx);
            media.update(cx, |media, cx| media.set_current_frame(Some(10), cx));
            let held = HeldMedia::read(place, cx);
            media.update(cx, |media, cx| media.set_current_frame(Some(99), cx));

            let shown = |held, cx: &App| {
                let project = Media::new(place, cx).holding(held).project();
                project.expect("a video is open").video_frame_shown
            };
            assert_eq!((shown(None, cx), shown(Some(&held), cx)), (99, 10));

            let before = Media::new(place, cx).frame_times();
            let reads_a_frame = |cx: &App| {
                let mut media = Media::new(place, cx).holding(Some(&held));
                media.frame(3, false, Box::new(|_| {}));
                media.slow.is_some()
            };
            assert!(reads_a_frame(cx));
            open("/v/ep2.mkv", 50, cx);
            assert!(!reads_a_frame(cx), "another tab's video");
            let times = Media::new(place, cx).holding(Some(&held)).frame_times();
            assert_eq!(times, before);
        });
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
