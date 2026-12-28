use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, AsyncApp, BorrowAppContext, Entity, Global, Subscription, Task};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_fonts_ui::{FontCatalogsEvent, FontCatalogsHandle};
use hikari_hss::HssId;
use hikari_hss_compile::{CompileJob, LiveLines};
use hikari_hss_generate::{AudioPeaks, Inputs, LuaPermission, Services, Stop};
use hikari_hss_session::{GeneratedView, HssBinding, SourceState};
use hikari_motion_data::FrameTimes;
use hikari_node_effects::NodeEffectCache;
use hikari_panel_video::VideoFrameSource;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionChanged,
    GeneratedLinesStore, HssLua, SHOW_GENERATED_LINES, ServiceRegistryGlobal, SettingsChanged,
    SettingsHandle, TOGGLE_GENERATED_IN_PICTURE, ToastHandle, ToastLevel, WorkspaceChanged,
    WorkspaceEntity, WorkspaceHandle, active_shell_window, generated_lines, hss_lua_permission,
    media_session_in, shell_window_of, shows_generated_lines, shows_typing, take_typed_karaoke,
    typed_document, unseen_generated_sources,
};
use hikari_subtitle::LineId;
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use crate::file_fonts::FileFonts;
use crate::lifecycle::change_generated::tell_left_out_changes;
use crate::lifecycle::dialog_window::tr_count;
use crate::lifecycle::hss_finished::{finished_files, set_found};
use crate::line_generators::LineGenerators;
use crate::named_video::frame_times_of;
use crate::video_wiring::{forget_script, live_video};
use crate::window_media::media_window;

const TYPING: Duration = Duration::from_millis(150);
const BEFORE_MAKING_SHOWS: Duration = Duration::from_millis(300);
const BEFORE_TOAST: Duration = Duration::from_millis(700);
const BETWEEN_PICTURES: Duration = Duration::from_millis(250);

/// The media that a document was last shown with.
#[derive(Clone, Default)]
struct SeenMedia {
    timeline: Option<u64>,
    size: Option<(u32, u32)>,
    frame_times: Option<FrameTimes>,
    sound: Option<String>,
}

/// What a run has made so far.
type SoFar = Arc<Mutex<Option<LiveLines>>>;

struct Run {
    number: u64,
    stop: Stop,
    so_far: SoFar,
    of_draft: bool,
    typed_since: bool,
    toast: Option<u64>,
    _work: Task<()>,
    _progress: Task<()>,
}

#[derive(Default)]
struct Runs {
    graph_caches: HashMap<DocumentId, Arc<NodeEffectCache>>,
    last: u64,
    running: HashMap<DocumentId, Run>,
    made: HashMap<DocumentId, LiveLines>,
    media: HashMap<DocumentId, SeenMedia>,
    looked_for_finished: HashSet<DocumentId>,
    lua: HashMap<DocumentId, LuaPermission>,
    changed_sources: HashMap<DocumentId, HssId>,
    fonts: HashMap<DocumentId, Arc<FileFonts>>,
    shows_draft: HashSet<DocumentId>,
    sessions: HashMap<DocumentId, Subscription>,
    _followed: Vec<Subscription>,
}

impl Global for Runs {}

pub(crate) fn install(cx: &mut App) {
    register_switch(cx);
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let changes = cx.subscribe(&workspace, |workspace, _: &WorkspaceChanged, cx| {
        follow_documents(&workspace, cx);
        follow_lua(cx);
    });
    let font_changes: Rc<RefCell<Option<Subscription>>> = Rc::default();
    let catalogs = cx.observe_global::<FontCatalogsHandle>(move |cx| {
        let catalogs = cx.global::<FontCatalogsHandle>().0.clone();
        let changes = cx.subscribe(&catalogs, |_, event: &FontCatalogsEvent, cx| {
            if matches!(event, FontCatalogsEvent::FontsChanged(_)) {
                follow_fonts(cx);
            }
        });
        *font_changes.borrow_mut() = Some(changes);
    });
    let lua = cx.observe_global::<HssLua>(follow_lua);
    let mut followed = vec![changes, catalogs, lua];
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        followed.push(cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
            if event.full_reload || event.changed_ids.contains(&ids::TRUST_FOLDERS) {
                follow_lua(cx);
            }
        }));
    }
    cx.default_global::<Runs>()._followed = followed;
    follow_documents(&workspace, cx);
}

fn register_switch(cx: &mut App) {
    let of_window = |window: WindowId, cx: &App| {
        let document = cx
            .try_global::<WorkspaceHandle>()?
            .0
            .read(cx)
            .active_in(window)?;
        generated_lines(document, cx).map(|_| document)
    };
    cx.default_global::<CommandRegistry>();
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(SHOW_GENERATED_LINES, move |_, window, cx| {
            let window = window
                .and_then(|window| shell_window_of(window.window_handle().window_id(), cx))
                .unwrap_or_else(|| active_shell_window(cx));
            let document = of_window(window, cx).ok_or_else(|| {
                CommandError::Execution("no block of this file makes lines".to_owned())
            })?;
            let shown = !shows_generated_lines(document, cx);
            GeneratedLinesStore::global(cx)
                .update(cx, |store, cx| store.set_shown(document, shown, cx));
            Ok(json!({ "shown": shown }))
        });
        registry.register_handler(TOGGLE_GENERATED_IN_PICTURE, move |args, window, cx| {
            let refused = |why: &str| CommandError::Execution(why.to_owned());
            let window = window
                .and_then(|window| shell_window_of(window.window_handle().window_id(), cx))
                .unwrap_or_else(|| active_shell_window(cx));
            let document = of_window(window, cx)
                .ok_or_else(|| refused("no block of this file makes lines"))?;
            let source = source_of_line(document, &args["line"], cx)
                .ok_or_else(|| refused("no such source line"))?;
            let only = args["only"].as_bool().unwrap_or(false);
            GeneratedLinesStore::global(cx).update(cx, |store, cx| match only {
                true => store.toggle_only_in_picture(document, &source, cx),
                false => store.toggle_in_picture(document, &source, cx),
            });
            Ok(json!({ "hidden": unseen_generated_sources(document, cx).contains(&source) }))
        });
        registry.set_checked(SHOW_GENERATED_LINES, move |cx| {
            of_window(active_shell_window(cx), cx)
                .is_some_and(|document| shows_generated_lines(document, cx))
        });
        registry.set_availability(SHOW_GENERATED_LINES, move |cx| {
            match of_window(active_shell_window(cx), cx) {
                Some(_) => CommandAvailability::Enabled,
                None => CommandAvailability::Disabled(None),
            }
        });
    });
}

fn source_of_line(document: DocumentId, line: &Value, cx: &App) -> Option<HssId> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let binding = HssBinding::of(workspace.session(document, cx)?.document())?;
    binding.hss_id(LineId(line.as_u64()?))
}

fn follow_documents(workspace: &Entity<WorkspaceEntity>, cx: &mut App) {
    let open: Vec<_> = {
        let workspace = workspace.read(cx);
        let ids = workspace.open_documents().iter();
        ids.filter_map(|&id| Some((id, workspace.session_entity(id)?)))
            .collect()
    };
    let closed: Vec<DocumentId> = {
        let known = cx.default_global::<Runs>().sessions.keys();
        known
            .filter(|id| !open.iter().any(|(open, _)| open == *id))
            .copied()
            .collect()
    };
    for id in closed {
        end_run(id, cx);
        let runs = cx.default_global::<Runs>();
        runs.sessions.remove(&id);
        runs.made.remove(&id);
        runs.media.remove(&id);
        runs.graph_caches.remove(&id);
        runs.looked_for_finished.remove(&id);
        runs.lua.remove(&id);
        runs.changed_sources.remove(&id);
        runs.fonts.remove(&id);
        runs.shows_draft.remove(&id);
        forget_script(id, cx);
        GeneratedLinesStore::global(cx).update(cx, |store, cx| store.close(id, cx));
    }
    for (id, session) in open {
        if cx.default_global::<Runs>().sessions.contains_key(&id) {
            continue;
        }
        let edits = cx.subscribe(&session, move |_, event: &DocumentSessionChanged, cx| {
            if event.diff.document {
                tell_left_out_changes(id, cx);
                make_again(id, cx);
            } else if event.diff.draft {
                follow_draft(id, cx);
            }
        });
        let runs = cx.default_global::<Runs>();
        runs.sessions.insert(id, edits);
        runs.graph_caches.insert(id, Arc::default());
        make_again(id, cx);
    }
}

/// Runs the blocks again that measured text with other fonts.
fn follow_fonts(cx: &mut App) {
    let runs = cx.default_global::<Runs>();
    let made: Vec<DocumentId> = runs.fonts.keys().copied().collect();
    for id in made {
        if take_new_fonts(id, cx) {
            make_again(id, cx);
        }
    }
}

/// Whether text is measured with other fonts than before, so that every block has to run again.
fn take_new_fonts(id: DocumentId, cx: &mut App) -> bool {
    let before = fonts(id, cx);
    let now = FileFonts::of(id, before.as_ref(), cx);
    let (Some(now), runs) = (now, cx.default_global::<Runs>()) else {
        return false;
    };
    if before.is_some_and(|before| Arc::ptr_eq(&before, &now)) {
        return false;
    }
    let is_first = runs.fonts.insert(id, now).is_none();
    if is_first {
        return false;
    }
    runs.graph_caches.insert(id, Arc::default());
    end_run(id, cx);
    if let Some(made) = cx.default_global::<Runs>().made.get_mut(&id) {
        *made = made.to_make_again();
    }
    true
}

/// The fonts that the blocks of the document measure text with.
pub(crate) fn fonts(document: DocumentId, cx: &App) -> Option<Arc<FileFonts>> {
    cx.try_global::<Runs>()?.fonts.get(&document).cloned()
}

/// Runs the blocks again whose Lua may run now.
fn follow_lua(cx: &mut App) {
    let open: Vec<DocumentId> = cx
        .default_global::<Runs>()
        .sessions
        .keys()
        .copied()
        .collect();
    for id in open {
        let now = hss_lua_permission(id, cx);
        let before = cx.default_global::<Runs>().lua.insert(id, now.clone());
        if before.is_none_or(|before| before == now) {
            continue;
        }
        end_run(id, cx);
        if let Some(made) = cx.default_global::<Runs>().made.get_mut(&id) {
            *made = made.with_other_permission();
        }
        make_again(id, cx);
    }
}

/// What the document's blocks need besides the document.
pub(crate) fn inputs(document: DocumentId, cx: &App) -> Inputs {
    let media = cx
        .try_global::<Runs>()
        .and_then(|runs| runs.media.get(&document))
        .cloned()
        .unwrap_or_default();
    let graph_cache = cx
        .try_global::<Runs>()
        .and_then(|runs| runs.graph_caches.get(&document))
        .cloned();
    let audio = cx
        .try_global::<ServiceRegistryGlobal>()
        .zip(media.sound)
        .map(|(services, identity)| AudioPeaks {
            port: Arc::clone(services.0.audio_peaks()),
            identity,
        });
    Inputs {
        frame_times: media.frame_times,
        video_size: media.size,
        lua: hss_lua_permission(document, cx),
        lua_timeout: None,
        services: Services {
            audio,
            graph_cache,
            ..services(cx)
        },
        stop: Stop::default(),
    }
}

/// What the app gives every file's blocks.
pub(crate) fn services(cx: &App) -> Services {
    let Some(ServiceRegistryGlobal(services)) = cx.try_global() else {
        return Services::default();
    };
    Services {
        text: Some(Arc::clone(services.text_measure())),
        glyphs: Some(Arc::clone(services.glyph_outlines())),
        lua_nodes: Some(Arc::clone(services.lua_node_executor())),
        templater: Some(crate::template_helper()),
        ..Services::default()
    }
}

/// Runs the blocks again when the media of the working window gives them something else.
pub(crate) fn follow_media(cx: &mut App) {
    let window = media_window(cx);
    let document = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_in(window));
    let (Some(document), Some(media)) = (document, media_session_in(window, cx)) else {
        return;
    };
    let size = live_video(cx)
        .and_then(|video| video.metadata())
        .and_then(|meta| Some((meta.width.try_into().ok()?, meta.height.try_into().ok()?)));
    let before = cx.default_global::<Runs>().media.get(&document).cloned();
    let before = before.unwrap_or_default();
    let timeline = media.read(cx).timeline();
    if before.timeline == Some(timeline.generation()) && before.size == size {
        return;
    }
    let seen = SeenMedia {
        timeline: Some(timeline.generation()),
        size,
        frame_times: (timeline.video()).and_then(|_| frame_times_of(timeline.timecodes())),
        sound: timeline
            .audio()
            .map(|audio| format!("{:?} {audio:?}", timeline.audio_path())),
    };
    let same = before.size == seen.size
        && before.frame_times == seen.frame_times
        && before.sound == seen.sound;
    let may_match_finished = before.frame_times != seen.frame_times || before.size != seen.size;
    let runs = cx.default_global::<Runs>();
    runs.media.insert(document, seen);
    if may_match_finished {
        runs.looked_for_finished.remove(&document);
    }
    if !same {
        make_all_again(document, cx);
    }
}

fn makes_lines(document: &SubtitleDocument) -> bool {
    HssBinding::of(document).is_some_and(|hss| hss.makes_lines() && hss.read_only().is_empty())
}

fn shown_document(id: DocumentId, cx: &App) -> Option<SubtitleDocument> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let document = workspace.session(id, cx)?.document();
    makes_lines(document).then(|| document.clone())
}

fn show(id: DocumentId, view: Option<GeneratedView>, cx: &mut App) {
    GeneratedLinesStore::global(cx).update(cx, |store, cx| store.set(id, view, cx));
}

fn end_run(id: DocumentId, cx: &mut App) {
    let Some(run) = cx.default_global::<Runs>().running.remove(&id) else {
        return;
    };
    run.stop.stop();
    let so_far = run.so_far.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(so_far) = so_far.clone() {
        cx.default_global::<Runs>().made.insert(id, so_far);
    }
    drop(so_far);
    if let Some(toast) = run.toast
        && let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone())
    {
        toasts.update(cx, |toasts, cx| toasts.dismiss(toast, cx));
    }
}

struct Work {
    revision: u64,
    document: SubtitleDocument,
    file: PathBuf,
    generators: LineGenerators,
    made: LiveLines,
    looked_at: Vec<HssId>,
}

impl Work {
    fn of(id: DocumentId, stop: Stop, cx: &App) -> Option<Self> {
        let document = shown_document(id, cx)?;
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let revision = workspace.session(id, cx)?.revision();
        let file = workspace.destination(id).map_or_else(
            || std::env::temp_dir().join("untitled.hss"),
            std::path::Path::to_path_buf,
        );
        let runs = cx.try_global::<Runs>();
        let mut generators = LineGenerators::of(id, cx);
        generators.inputs.stop = stop;
        Some(Self {
            revision,
            looked_at: looked_at(id, &document, cx),
            document,
            file,
            generators,
            made: runs
                .and_then(|runs| runs.made.get(&id).cloned())
                .unwrap_or_default(),
        })
    }

    fn run(&self, so_far: &SoFar) -> Option<LiveLines> {
        self.with_job(|document, job| {
            let mut tell = |made: &LiveLines| {
                *so_far.lock().unwrap_or_else(PoisonError::into_inner) = Some(made.clone());
            };
            let made = self.made.next(document, job, &self.looked_at, &mut tell);
            made.ok().flatten()
        })
    }

    fn with_job<R>(&self, run: impl FnOnce(&SubtitleDocument, &CompileJob<'_>) -> R) -> R {
        let project = nearest_project_root(&self.file);
        let run = |job: &CompileJob<'_>| run(&self.document, job);
        self.generators.run_job(&self.file, project.as_deref(), run)
    }
}

/// What makes the Lines of `document`, a changed copy of the open one. It is slow.
pub(crate) fn lines_of_copy(
    id: DocumentId,
    document: SubtitleDocument,
    stop: Stop,
    cx: &App,
) -> Option<impl FnOnce() -> Option<GeneratedView> + Send + use<>> {
    let work = Work {
        document,
        ..Work::of(id, stop, cx)?
    };
    Some(move || Some(work.run(&SoFar::default())?.view))
}

/// The sources the user has before them: the active Line, then those at the playhead.
fn looked_at(id: DocumentId, document: &SubtitleDocument, cx: &App) -> Vec<HssId> {
    let Some(binding) = HssBinding::of(document) else {
        return Vec::new();
    };
    let workspace = cx.try_global::<WorkspaceHandle>();
    let session = workspace.and_then(|workspace| workspace.0.read(cx).session(id, cx));
    let active = session.and_then(|session| session.selection().active);
    let window = media_window(cx);
    let is_on_video =
        workspace.is_some_and(|workspace| workspace.0.read(cx).active_in(window) == Some(id));
    let media = is_on_video.then(|| media_session_in(window, cx)).flatten();
    let now = media.map(|media| media.read(cx).position_us(Instant::now()));
    let at_playhead = document.lines().filter(|line| {
        now.is_some_and(|now| {
            (line.start.value.microseconds()..line.end.value.microseconds()).contains(&now)
        })
    });
    let lines = active.into_iter().chain(at_playhead.map(|line| line.id));
    lines.filter_map(|line| binding.hss_id(line)).collect()
}

/// As [`make_again`], also for the sources whose blocks are the same: what they need from outside
/// the file has changed.
pub(crate) fn make_all_again(id: DocumentId, cx: &mut App) {
    end_run(id, cx);
    if let Some(made) = cx.default_global::<Runs>().made.get_mut(&id) {
        *made = made.to_make_again();
    }
    make_again(id, cx);
}

pub(crate) fn changed_source(id: DocumentId, cx: &App) -> Option<HssId> {
    let runs = cx.try_global::<Runs>()?;
    runs.changed_sources.get(&id).cloned()
}

/// Makes the Lines of `source` again when only the finished `.ass` has them, which doesn't say what each one is made
/// for. `false` when that was done before.
pub(crate) fn make_to_change(id: DocumentId, source: HssId, cx: &mut App) -> bool {
    if changed_source(id, cx).as_ref() == Some(&source) {
        return false;
    }
    end_run(id, cx);
    let runs = cx.default_global::<Runs>();
    if let Some(made) = runs.made.get_mut(&id) {
        *made = made.to_make_source_again(&source);
    }
    runs.changed_sources.insert(id, source);
    make_again(id, cx);
    true
}

/// The source that is being typed in, when the picture follows the typing.
pub(crate) fn typed_source(id: DocumentId, cx: &App) -> Option<HssId> {
    let session = cx
        .try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .session(id, cx)?;
    let line = session.draft_line().filter(|_| shows_typing(cx))?;
    let source = HssBinding::of(session.document())?.hss_id(line)?;
    let view = generated_lines(id, cx)?;
    view.sources.contains_key(&source).then_some(source)
}

/// Makes the Lines of the source that is being typed in, one run after the other, so that the
/// picture doesn't wait for a pause in the typing.
fn follow_draft(id: DocumentId, cx: &mut App) {
    let is_typed = typed_source(id, cx).is_some();
    let runs = cx.default_global::<Runs>();
    if !is_typed && !runs.shows_draft.contains(&id) {
        return;
    }
    if is_typed && let Some(run) = runs.running.get_mut(&id).filter(|run| run.of_draft) {
        run.typed_since = true;
        return;
    }
    start_run(id, Duration::ZERO, cx);
}

/// Makes the Lines of the blocks that changed. The Lines made before stay until the new ones are
/// there.
pub(crate) fn make_again(id: DocumentId, cx: &mut App) {
    start_run(id, TYPING, cx);
}

fn start_run(id: DocumentId, wait: Duration, cx: &mut App) {
    end_run(id, cx);
    if shown_document(id, cx).is_none() {
        cx.default_global::<Runs>().made.remove(&id);
        show(id, None, cx);
        return;
    }
    take_new_fonts(id, cx);
    let of_draft = typed_source(id, cx).is_some();
    if of_draft {
        GeneratedLinesStore::global(cx).update(cx, |store, _| store.set_from_draft(id));
    }
    let stop = Stop::default();
    let number = {
        let runs = cx.default_global::<Runs>();
        match of_draft {
            true => runs.shows_draft.insert(id),
            false => runs.shows_draft.remove(&id),
        };
        runs.last += 1;
        runs.last
    };
    let so_far = SoFar::default();
    let run = Run {
        number,
        stop: stop.clone(),
        so_far: Arc::clone(&so_far),
        of_draft,
        typed_since: false,
        toast: None,
        _work: work(id, number, wait, stop, Arc::clone(&so_far), cx),
        _progress: progress(id, number, wait, so_far, cx),
    };
    cx.default_global::<Runs>().running.insert(id, run);
}

/// Whether the Lines of the document are being made, so [`GeneratedLinesReady`](hikari_shell::GeneratedLinesReady) is
/// to come.
pub(crate) fn is_being_made(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<Runs>()
        .is_some_and(|runs| runs.running.contains_key(&id))
}

fn is_running(id: DocumentId, number: u64, cx: &App) -> bool {
    cx.try_global::<Runs>()
        .and_then(|runs| runs.running.get(&id))
        .is_some_and(|run| run.number == number)
}

fn is_of_draft(id: DocumentId, number: u64, cx: &App) -> bool {
    cx.try_global::<Runs>()
        .and_then(|runs| runs.running.get(&id))
        .is_some_and(|run| run.number == number && run.of_draft)
}

fn work(
    id: DocumentId,
    number: u64,
    wait: Duration,
    stop: Stop,
    so_far: SoFar,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait).await;
        look_for_finished_lines(id, cx).await;
        let work = cx.update(|cx| {
            let mut work = Work::of(id, stop, cx)?;
            let of_draft = is_of_draft(id, number, cx);
            if of_draft {
                let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
                work.document = typed_document(workspace.session(id, cx)?, cx);
            }
            Some((work, of_draft))
        });
        let Some((mut work, of_draft)) = work else {
            return;
        };
        let revision = work.revision;
        let made = cx
            .background_spawn(async move {
                if of_draft {
                    take_typed_karaoke(&mut work.document);
                }
                work.run(&so_far)
            })
            .await;
        cx.update(|cx| {
            if !is_running(id, number, cx) {
                return;
            }
            let of_draft = is_of_draft(id, number, cx);
            let runs = cx.default_global::<Runs>();
            let typed_since = runs.running.get(&id).is_some_and(|run| run.typed_since);
            end_run(id, cx);
            match made {
                Some(made) => {
                    let view = made.view.clone();
                    cx.default_global::<Runs>().made.insert(id, made);
                    if of_draft {
                        show(id, Some(view), cx);
                    } else {
                        GeneratedLinesStore::global(cx)
                            .update(cx, |store, cx| store.finish(id, view, revision, cx));
                    }
                }
                None => show_as_stopped(id, cx),
            }
            if typed_since || (!of_draft && typed_source(id, cx).is_some()) {
                start_run(id, Duration::ZERO, cx);
            }
        });
    })
}

/// Once for each open file, before its first run.
async fn look_for_finished_lines(id: DocumentId, cx: &mut AsyncApp) {
    let to_look_in = cx.update(|cx| {
        let is_known = cx
            .default_global::<Runs>()
            .looked_for_finished
            .contains(&id);
        let document = shown_document(id, cx).filter(|_| !is_known)?;
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let file = workspace.destination(id)?.to_path_buf();
        let files = finished_files(id, &file, cx)?;
        Some((document, file, files, LineGenerators::of(id, cx)))
    });
    let Some((document, file, files, generators)) = to_look_in else {
        return;
    };
    let read = async move { generators.with_setup(&file, |setup| files.read(&document, setup)) };
    let found = cx.background_spawn(read).await;
    cx.update(|cx| {
        set_found(id, found, cx);
        cx.default_global::<Runs>().looked_for_finished.insert(id);
    });
}

fn show_as_stopped(id: DocumentId, cx: &mut App) {
    let Some(mut view) = generated_lines(id, cx) else {
        return;
    };
    for state in Arc::make_mut(&mut view.sources).values_mut() {
        if matches!(state, SourceState::Making { .. }) {
            *state = SourceState::Stopped;
        }
    }
    show(id, Some(view), cx);
}

fn progress(id: DocumentId, number: u64, wait: Duration, so_far: SoFar, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(wait + BEFORE_MAKING_SHOWS)
            .await;
        let mut waited = Duration::ZERO;
        let mut is_told = false;
        loop {
            let view = view_so_far(&so_far);
            let goes_on = cx.update(|cx| {
                if !is_running(id, number, cx) {
                    return false;
                }
                let Some(view) = view else {
                    return true;
                };
                if waited >= BEFORE_TOAST && !is_told && !is_of_draft(id, number, cx) {
                    is_told = true;
                    tell_making(id, lines_to_come(&view), cx);
                }
                show(id, Some(view), cx);
                true
            });
            if !goes_on {
                return;
            }
            cx.background_executor().timer(BETWEEN_PICTURES).await;
            waited += BETWEEN_PICTURES;
        }
    })
}

fn view_so_far(so_far: &SoFar) -> Option<GeneratedView> {
    let made = so_far.lock().unwrap_or_else(PoisonError::into_inner);
    made.as_ref().map(|made| made.view.clone())
}

fn lines_to_come(view: &GeneratedView) -> usize {
    let expected = view.sources.values().filter_map(|state| match state {
        SourceState::Making { expected } => Some(expected.unwrap_or(1)),
        _ => None,
    });
    expected.sum()
}

fn tell_making(id: DocumentId, lines: usize, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let text = tr_count(cx, "hss-making-lines", lines as i64, &[]);
    let toast = toasts.update(cx, |toasts, cx| {
        toasts.push_progress(
            ToastLevel::Info,
            text,
            None,
            Some("hss-stop-making-lines".into()),
            Some(Arc::new(move |cx: &mut App| cancel(id, cx))),
            cx,
        )
    });
    if let Some(run) = cx.default_global::<Runs>().running.get_mut(&id) {
        run.toast = Some(toast);
    }
}

fn cancel(id: DocumentId, cx: &mut App) {
    end_run(id, cx);
    show_as_stopped(id, cx);
}

#[cfg(test)]
pub(crate) fn see_video(document: DocumentId, frame_times: FrameTimes, cx: &mut App) {
    let seen = SeenMedia {
        size: Some((1920, 1080)),
        frame_times: Some(frame_times),
        ..SeenMedia::default()
    };
    let runs = cx.default_global::<Runs>();
    runs.media.insert(document, seen);
    runs.looked_for_finished.remove(&document);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_save::tests::Desk;
    use gpui::TestAppContext;
    use hikari_hss::GeneratorFailure;
    use hikari_shell::{allow_hss_lua, ready_generated_lines};
    use std::fs;

    const SONG: &str = "HikariSub Source 1

[style Song]
font: 40 Arial

[karaoke kkkkkkkk] 0:01 0:03
style: Song
~ 0 hi

[template tttttttt]
templater: aegisub
class: syl
style: Song
body:
  {\\frz!syl.i!}
";

    #[gpui::test]
    fn a_yes_to_the_files_lua_runs_the_templates_that_waited(cx: &mut TestAppContext) {
        let (_desk, id) = cx.update(|cx| {
            let desk = Desk::new("generated-lua", cx);
            install(cx);
            let file = desk.folder.join("song.hss");
            fs::write(&file, SONG).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            (desk, id)
        });
        let source = HssId::parse("kkkkkkkk").unwrap();
        let waits_for_a_yes = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(TYPING);
            cx.run_until_parked();
            cx.update(
                |cx| match &generated_lines(id, cx).unwrap().sources[&source] {
                    SourceState::Failed(failures) => failures
                        .iter()
                        .any(|failed| failed.failure == GeneratorFailure::LuaNotAllowed),
                    _ => false,
                },
            )
        };
        assert!(waits_for_a_yes(cx));
        cx.update(|cx| allow_hss_lua(id, cx));
        assert!(!waits_for_a_yes(cx));
    }

    const FILE: &str = "HikariSub Source 1

[style Sign]
font: 50 Arial

@aaaaaaaa 0:01.000 0:02.000
style: Sign
> Sign

[effect eeeeeeee] sparks
source: aaaaaaaa
";

    #[gpui::test]
    fn an_open_file_tells_how_its_blocks_went_and_an_edit_runs_them_again(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("generated", cx);
            install(cx);
            let file = desk.folder.join("ep.hss");
            fs::write(&file, FILE).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            (desk, id)
        });
        let source = HssId::parse("aaaaaaaa").unwrap();
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            let view = generated_lines(id, cx).expect("a block makes lines");
            assert!(matches!(view.sources[&source], SourceState::Failed(_)));
            let mut made = view.clone();
            made.sources = Arc::new([(source.clone(), SourceState::Ready)].into());
            made.lines = Arc::new([(source.clone(), Vec::new())].into());
            show(id, Some(made), cx);
            assert_eq!(ready_generated_lines(id, cx).len(), 1);

            desk.type_text(id, "Changed", cx);
            assert_eq!(
                ready_generated_lines(id, cx).len(),
                0,
                "made before the edit"
            );
            assert!(generated_lines(id, cx).unwrap().lines.contains_key(&source));
        });
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            let view = generated_lines(id, cx).unwrap();
            assert!(matches!(view.sources[&source], SourceState::Failed(_)));
            desk.workspace.update(cx, |ws, cx| ws.close(id, cx));
        });
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(generated_lines(id, cx), None));
    }

    const FADED: &str = "HikariSub Source 1

[style Sign]
font: 50 Arial

@aaaaaaaa 0:01.000 0:02.000
style: Sign
> Sign

[effect eeeeeeee] gradient
source: aaaaaaaa
mode: by-char
tag: 1c &H000000FF &H00FF0000
";

    #[gpui::test]
    fn the_generated_lines_follow_the_typing_and_go_back_with_it(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("generated-typed", cx);
            install(cx);
            let file = desk.folder.join("ep.hss");
            fs::write(&file, FADED).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            (desk, id)
        });
        let source = HssId::parse("aaaaaaaa").unwrap();
        let ends_with = |text: &str, cx: &App| {
            let view = generated_lines(id, cx).unwrap();
            view.lines[&source]
                .iter()
                .all(|line| line.text.ends_with(text))
        };
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        let session = cx.update(|cx| {
            assert!(ends_with("n", cx));
            desk.workspace.read(cx).session_entity(id).unwrap()
        });
        let line = session.read_with(cx, |s, _| s.document().lines().next().unwrap().id);
        for text in ["Signs", "Signal"] {
            session.update(cx, |session, cx| {
                session.edit_draft_text(line, text.into(), cx);
            });
        }
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(ends_with("l", cx));
            assert!(ready_generated_lines(id, cx).is_empty(), "only typed");
        });
        session.update(cx, |session, cx| session.discard_draft(cx));
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(ends_with("n", cx));
            assert_eq!(ready_generated_lines(id, cx).len(), 1);
        });
    }

    #[gpui::test]
    fn the_generated_lines_follow_the_typing_in_karaoke(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("generated-typed-karaoke", cx);
            install(cx);
            let file = desk.folder.join("song.hss");
            fs::write(&file, SONG).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            allow_hss_lua(id, cx);
            (desk, id)
        });
        let source = HssId::parse("kkkkkkkk").unwrap();
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        let session = cx.update(|cx| desk.workspace.read(cx).session_entity(id).unwrap());
        let (line, text) = session.read_with(cx, |s, _| {
            let line = s.document().lines().next().unwrap();
            (line.id, line.text.to_vec())
        });
        session.update(cx, |session, cx| {
            session.edit_draft_text(line, [&text[..], b"gh"].concat(), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let view = generated_lines(id, cx).unwrap();
            let made = &view.lines[&source];
            assert!(made.iter().any(|line| line.text.ends_with("high")));
        });
    }

    const FRAMES: &str = "HikariSub Source 1
playres: 1920 1080

[style Default]
font: 40 Arial

@aaaaaaaa 0 1
style: Default
> {\\fad(200,0)}Split

[effect eeeeeeee] frames
source: aaaaaaaa
animations: bake
";

    #[gpui::test]
    fn a_hand_edited_ass_for_frames_is_noticed_once_frame_times_arrive(cx: &mut TestAppContext) {
        use crate::lifecycle::hss_finished;
        use std::collections::BTreeSet;

        let times = FrameTimes::from_frame_starts(vec![0, 250, 500, 750, 1000]).unwrap();
        let (_desk, id) = cx.update(|cx| {
            let desk = Desk::new("finished-frames", cx);
            install(cx);
            let hss = desk.folder.join("ep.hss");
            let ass = desk.folder.join("ep.ass");
            fs::write(&hss, FRAMES).unwrap();
            let mut generators = LineGenerators::default();
            generators.inputs = Inputs {
                frame_times: Some(times.clone()),
                video_size: Some((1920, 1080)),
                ..Inputs::default()
            };
            let made = generators.run(&hss, |generators| {
                hikari_hss_compile::compile_file(&CompileJob {
                    file: &hss,
                    project: None,
                    output: &ass,
                    target: hikari_hss_compile::Target::Ass {
                        include_sources: false,
                        embed_fonts: false,
                    },
                    forced_only: false,
                    no_sdh: false,
                    app_version: &crate::app_version(),
                    export: hikari_export::ExportOptions::default(),
                    generators,
                })
                .unwrap()
                .bytes
            });
            let by_hand = String::from_utf8(made).unwrap().replace("Split", "Hand");
            fs::write(&ass, &by_hand).unwrap();
            let args = json!({ "file": hss });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            (desk, id)
        });
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(hss_finished::bar(id, cx).is_none());
            see_video(id, times.clone(), cx);
            make_all_again(id, cx);
        });
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                hss_finished::bar(id, cx).map(|bar| bar.actions.len()),
                Some(2)
            );
            assert!(hss_finished::lines_of(id, cx).is_some());
            CommandRegistry::dispatch_global(
                "app.hss.close_edited_ass_bar",
                &Value::Null,
                None,
                cx,
            )
            .unwrap();
            see_video(id, times.clone(), cx);
            make_all_again(id, cx);
        });
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(hss_finished::bar(id, cx).is_none());
            hss_finished::settle(id, BTreeSet::new(), cx);
            see_video(id, times, cx);
            make_all_again(id, cx);
        });
        cx.executor().advance_clock(TYPING);
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(hss_finished::bar(id, cx).is_none());
            assert!(hss_finished::lines_of(id, cx).is_none());
        });
    }
}
