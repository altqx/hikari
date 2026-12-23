use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, BorrowAppContext, Entity, Global, Subscription, Task};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_export::ExportOptions;
use hikari_hss_compile::{CompileJob, Target, generator_sources, live_lines};
use hikari_hss_generate::{AudioPeaks, Generators, Inputs, LuaPermission, Services, Stop};
use hikari_hss_session::{GeneratedView, HssBinding, SourceState};
use hikari_motion_data::FrameTimes;
use hikari_panel_video::VideoFrameSource;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionChanged,
    GeneratedLinesStore, SHOW_GENERATED_LINES, ServiceRegistryGlobal, ToastHandle, ToastLevel,
    WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, active_shell_window, generated_lines,
    media_session_in, shell_window_of, shows_generated_lines,
};
use hikari_workspace::nearest_project_root;
use serde_json::json;

use crate::lifecycle::dialog_window::tr_count;
use crate::video_wiring::live_video;
use crate::window_media::media_window;

const TYPING: Duration = Duration::from_millis(150);
const BEFORE_MAKING_SHOWS: Duration = Duration::from_millis(300);
const BEFORE_TOAST: Duration = Duration::from_millis(700);
const MAX_FRAMES: i64 = 4_000_000;

/// The media that a document was last shown with.
#[derive(Clone, Default)]
struct SeenMedia {
    timeline: Option<u64>,
    size: Option<(u32, u32)>,
    frame_times: Option<FrameTimes>,
    sound: Option<String>,
}

struct Run {
    number: u64,
    stop: Stop,
    toast: Option<u64>,
    _work: Task<()>,
    _progress: Task<()>,
}

#[derive(Default)]
struct Runs {
    last: u64,
    running: HashMap<DocumentId, Run>,
    media: HashMap<DocumentId, SeenMedia>,
    sessions: HashMap<DocumentId, Subscription>,
    _workspace: Option<Subscription>,
}

impl Global for Runs {}

pub(crate) fn install(cx: &mut App) {
    register_switch(cx);
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let changes = cx.subscribe(&workspace, |workspace, _: &WorkspaceChanged, cx| {
        follow_documents(&workspace, cx);
    });
    cx.default_global::<Runs>()._workspace = Some(changes);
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
        runs.media.remove(&id);
        GeneratedLinesStore::global(cx).update(cx, |store, cx| store.close(id, cx));
    }
    for (id, session) in open {
        if cx.default_global::<Runs>().sessions.contains_key(&id) {
            continue;
        }
        let edits = cx.subscribe(&session, move |_, event: &DocumentSessionChanged, cx| {
            if event.diff.document {
                make_again(id, cx);
            }
        });
        cx.default_global::<Runs>().sessions.insert(id, edits);
        make_again(id, cx);
    }
}

/// Whether the Lua of this file, as it is now, may run.
pub(crate) fn lua_permission(_document: DocumentId, _cx: &App) -> LuaPermission {
    LuaPermission::Denied
}

/// What the document's blocks need besides the document.
pub(crate) fn inputs(document: DocumentId, cx: &App) -> Inputs {
    let media = cx
        .try_global::<Runs>()
        .and_then(|runs| runs.media.get(&document))
        .cloned()
        .unwrap_or_default();
    let services = cx.try_global::<ServiceRegistryGlobal>();
    Inputs {
        frame_times: media.frame_times,
        video_size: media.size,
        lua: lua_permission(document, cx),
        services: services
            .map(|services| Services {
                audio: media.sound.map(|identity| AudioPeaks {
                    port: Arc::clone(services.0.audio_peaks()),
                    identity,
                }),
                text: Some(Arc::clone(services.0.text_measure())),
                glyphs: Some(Arc::clone(services.0.glyph_outlines())),
                lua_nodes: Some(Arc::clone(services.0.lua_node_executor())),
            })
            .unwrap_or_default(),
        stop: Stop::default(),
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
        frame_times: timeline.video().and_then(|_| {
            let codes = timeline.timecodes();
            let frames = 0..codes.frame_count().min(MAX_FRAMES);
            let starts: Option<Vec<i64>> = frames.map(|frame| codes.ms_at_frame(frame)).collect();
            FrameTimes::from_frame_starts(starts?)
        }),
        sound: timeline
            .audio()
            .map(|audio| format!("{:?} {audio:?}", timeline.audio_path())),
    };
    let same = before.size == seen.size
        && before.frame_times == seen.frame_times
        && before.sound == seen.sound;
    cx.default_global::<Runs>().media.insert(document, seen);
    if !same {
        make_again(document, cx);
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
    generators: Generators,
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
        Some(Self {
            revision,
            document,
            file,
            generators: Generators {
                inputs: Inputs {
                    stop,
                    ..inputs(id, cx)
                },
            },
        })
    }

    fn with_job<R>(&self, run: impl FnOnce(&SubtitleDocument, &CompileJob<'_>) -> R) -> R {
        let job = CompileJob {
            file: &self.file,
            project: nearest_project_root(&self.file).as_deref(),
            output: &self.file,
            target: Target::Ass {
                include_sources: false,
                embed_fonts: false,
            },
            forced_only: false,
            no_sdh: false,
            app_version: "",
            export: ExportOptions::default(),
            generators: &self.generators,
        };
        run(&self.document, &job)
    }
}

/// Makes the document's Lines from its blocks as they are now. The Lines made before stay until
/// the new ones are there.
pub(crate) fn make_again(id: DocumentId, cx: &mut App) {
    end_run(id, cx);
    if shown_document(id, cx).is_none() {
        show(id, None, cx);
        return;
    }
    let stop = Stop::default();
    let number = {
        let runs = cx.default_global::<Runs>();
        runs.last += 1;
        runs.last
    };
    let run = Run {
        number,
        stop: stop.clone(),
        toast: None,
        _work: work(id, number, stop.clone(), cx),
        _progress: progress(id, number, stop, cx),
    };
    cx.default_global::<Runs>().running.insert(id, run);
}

fn is_running(id: DocumentId, number: u64, cx: &App) -> bool {
    cx.try_global::<Runs>()
        .and_then(|runs| runs.running.get(&id))
        .is_some_and(|run| run.number == number)
}

fn work(id: DocumentId, number: u64, stop: Stop, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(TYPING).await;
        let Some(work) = cx.update(|cx| Work::of(id, stop, cx)) else {
            return;
        };
        let revision = work.revision;
        let made = cx
            .background_spawn(async move { work.with_job(live_lines) })
            .await;
        cx.update(|cx| {
            if !is_running(id, number, cx) {
                return;
            }
            match made {
                Ok(Some(view)) => {
                    GeneratedLinesStore::global(cx)
                        .update(cx, |store, _| store.set_made_from(id, revision));
                    show(id, Some(view), cx);
                }
                Ok(None) | Err(_) => show_as_stopped(id, cx),
            }
            end_run(id, cx);
        });
    })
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

fn progress(id: DocumentId, number: u64, stop: Stop, cx: &mut App) -> Task<()> {
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(TYPING + BEFORE_MAKING_SHOWS)
            .await;
        let Some(work) = cx.update(|cx| Work::of(id, stop, cx)) else {
            return;
        };
        let sources = cx
            .background_spawn(async move { work.with_job(generator_sources) })
            .await;
        let Ok(sources) = sources else {
            return;
        };
        let lines = cx.update(|cx| {
            if !is_running(id, number, cx) {
                return None;
            }
            let mut view = generated_lines(id, cx).unwrap_or_default();
            let mut lines = 0;
            let making = sources.into_iter().map(|(source, expected)| {
                let before = view.lines.get(&source).map(Vec::len).filter(|n| *n > 0);
                let expected = expected.or(before);
                lines += expected.unwrap_or(1);
                (source, SourceState::Making { expected })
            });
            view.sources = Arc::new(making.collect());
            show(id, Some(view), cx);
            Some(lines)
        });
        let Some(lines) = lines else {
            return;
        };
        cx.background_executor().timer(BEFORE_TOAST).await;
        cx.update(|cx| {
            if is_running(id, number, cx) {
                tell_making(id, lines, cx);
            }
        });
    })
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
mod tests {
    use super::*;
    use crate::background_save::tests::Desk;
    use gpui::TestAppContext;
    use hikari_hss::HssId;
    use hikari_shell::ready_generated_lines;
    use std::fs;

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
}
