use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, BorrowAppContext as _, Global, Subscription, Task, Window};
use hikari_document::{Command, DocumentId, SubtitleDocument};
use hikari_hss::{HssBlock, HssId};
use hikari_hss_generate::{Stop, quicker_blocks};
use hikari_hss_session::{
    GeneratedView, HssBinding, QuickerWay, SlowSource, SourcesAlone, generator_of, replace_block,
};
use hikari_panel_video::VideoFrameSource;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    BarCommand, CommandError, CommandRegistry, DocumentSessionChanged, GeneratedLinesReady,
    GeneratedLinesStore, IGNORE_SLOW_LINES, InlineBarAction, InlineBarSeverity, InlineBarSpec,
    PushButtonKind, SettingsHandle, SlowLinesStore, TRY_QUICKER_LINES, ToastHandle, ToastLevel,
    WorkspaceHandle, command_window, generated_lines, inline_bar_order, quicker_change_text,
    register_inline_bar_source, slow_line, slow_sources,
};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use crate::generated_lines::{inputs, lines_of_copy};
use crate::lifecycle::dialog_window::{tr, tr_args, tr_count};
use crate::video_source::separate_renderer;
use crate::video_wiring::{live_video, renderer_options};
use crate::window_media::for_document;

mod measure;

use measure::{Busy, Drawing, Remembered, Unfinished};

const USE_TRIED: &str = "hss.slow_lines.use";
const END_TRY: &str = "hss.slow_lines.end_try";

const AFTER_AN_EDIT: Duration = Duration::from_secs(1);
const WHILE_PLAYING: Duration = Duration::from_secs(1);
const MOST_SOURCES_TRIED: usize = 5;
const MOST_WAYS: usize = 3;
/// A change has to take this share of a picture's time off, and a millisecond.
const WORTH_IT: f64 = 0.1;
const MOST_QUIET_FILES: usize = 200;

struct Search {
    stop: Stop,
    _work: Task<()>,
}

struct Try {
    source: LineId,
    way: QuickerWay,
    before_ms: f64,
    _edits: Subscription,
}

#[derive(Default)]
struct SlowLines {
    searches: HashMap<DocumentId, Search>,
    tries: HashMap<DocumentId, Try>,
    remembered: Remembered,
    _subscriptions: Vec<Subscription>,
}

impl Global for SlowLines {}

pub(crate) fn install(cx: &mut App) {
    let generated = GeneratedLinesStore::global(cx);
    let ready = cx.subscribe(&generated, |_, event: &GeneratedLinesReady, cx| {
        search(event.document, cx);
    });
    let changed = cx.observe(&generated, |_, cx| forget_closed(cx));
    cx.default_global::<SlowLines>()._subscriptions = vec![ready, changed];
    cx.default_global::<CommandRegistry>();
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(TRY_QUICKER_LINES, |args, window, cx| {
            let document = active_document(window.as_deref(), cx)?;
            let way = args.get("way").and_then(Value::as_u64).unwrap_or(0);
            try_way(document, line_of(args)?, way as usize, cx)
        });
        registry.register_handler(IGNORE_SLOW_LINES, |args, window, cx| {
            let document = active_document(window.as_deref(), cx)?;
            ignore(document, line_of(args)?, cx);
            Ok(Value::Null)
        });
        registry.register_handler(USE_TRIED, |_, window, cx| {
            let document = active_document(window.as_deref(), cx)?;
            use_tried(document, cx);
            Ok(Value::Null)
        });
        registry.register_handler(END_TRY, |_, window, cx| {
            let document = active_document(window.as_deref(), cx)?;
            end_try(document, cx);
            Ok(Value::Null)
        });
    });
    register_inline_bar_source(inline_bar_order::QUICKER_LINES, try_bar, cx);
}

fn active_document(window: Option<&Window>, cx: &mut App) -> Result<DocumentId, CommandError> {
    let shell = command_window(window, cx);
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    let active = shell
        .zip(workspace)
        .and_then(|(shell, workspace)| workspace.active_in(shell));
    active.ok_or_else(|| CommandError::Execution("no active document".into()))
}

fn line_of(args: &Value) -> Result<LineId, CommandError> {
    let line = args.get("line").and_then(Value::as_u64).map(LineId);
    line.ok_or_else(|| CommandError::Execution("no line".into()))
}

fn forget_closed(cx: &mut App) {
    let lines = cx.default_global::<SlowLines>();
    let known: Vec<DocumentId> = lines.searches.keys().copied().collect();
    for document in known {
        if generated_lines(document, cx).is_none() {
            end_search(document, cx);
            end_try(document, cx);
            show(document, Vec::new(), cx);
        }
    }
}

fn end_search(document: DocumentId, cx: &mut App) {
    if let Some(search) = cx.default_global::<SlowLines>().searches.remove(&document) {
        search.stop.stop();
    }
}

fn show(document: DocumentId, slow: Vec<(HssId, SlowSource)>, cx: &mut App) {
    let quiet = quiet_sources(document, cx);
    let slow: BTreeMap<HssId, SlowSource> = slow
        .into_iter()
        .filter(|(source, _)| !quiet.contains(&source.to_string()))
        .collect();
    SlowLinesStore::global(cx).update(cx, |store, cx| store.set(document, slow, cx));
}

/// What one search needs of the document and its video, as they are now.
struct Job {
    document: SubtitleDocument,
    alone: SourcesAlone,
    view: GeneratedView,
    drawing: Drawing,
}

enum Next {
    Nothing,
    AfterPlaying,
    Now(Box<Job>),
}

fn next(document: DocumentId, stop: &Stop, cx: &mut App) -> Next {
    let video = for_document(document, cx, |cx| live_video(cx)).flatten();
    let job = || {
        let video = video.as_ref()?;
        let view = generated_lines(document, cx).filter(|view| !view.lines.is_empty())?;
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        workspace
            .window_of(document)
            .filter(|&window| workspace.active_in(window) == Some(document))?;
        let shown = workspace.session(document, cx)?.document().clone();
        let factory = video.active_subtitle_factory();
        let playing = Arc::clone(video);
        let stop = stop.clone();
        Some(Job {
            alone: SourcesAlone::of(&shown)?,
            document: shown,
            view,
            drawing: Drawing {
                renderer: separate_renderer(&*factory)?,
                renderer_name: video.subtitle_provider(),
                fonts: video.subtitle_fonts(),
                size: video.overlay_size()?,
                options: renderer_options(cx),
                times: inputs(document, cx).frame_times?,
                remembered: cx.try_global::<SlowLines>()?.remembered.clone(),
                is_stopped: Box::new(move || stop.is_stopped() || playing.is_playing()),
            },
        })
    };
    if video.as_ref().is_some_and(|video| video.is_playing()) {
        return Next::AfterPlaying;
    }
    job().map_or(Next::Nothing, |job| Next::Now(Box::new(job)))
}

/// Measures the document's sources, once its Lines are made and while the video stands still.
fn search(document: DocumentId, cx: &mut App) {
    end_search(document, cx);
    let stop = Stop::default();
    let work = {
        let stop = stop.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(AFTER_AN_EDIT).await;
            while !stop.is_stopped() {
                let job = match cx.update(|cx| next(document, &stop, cx)) {
                    Next::Now(job) => job,
                    Next::AfterPlaying => {
                        cx.background_executor().timer(WHILE_PLAYING).await;
                        continue;
                    }
                    Next::Nothing => {
                        cx.update(|cx| show(document, Vec::new(), cx));
                        return;
                    }
                };
                if look_at(document, *job, &stop, cx).await.is_ok() {
                    return;
                }
                cx.background_executor().timer(WHILE_PLAYING).await;
            }
        })
    };
    let search = Search { stop, _work: work };
    let lines = cx.default_global::<SlowLines>();
    lines.searches.insert(document, search);
}

type Found = Vec<(HssId, SlowSource, Busy)>;

fn without_frames(found: &Found) -> Vec<(HssId, SlowSource)> {
    let found = found.iter();
    found
        .map(|(source, slow, _)| (source.clone(), slow.clone()))
        .collect()
}

async fn look_at(
    document: DocumentId,
    job: Job,
    stop: &Stop,
    cx: &mut gpui::AsyncApp,
) -> Result<(), Unfinished> {
    let measured = cx.background_spawn(async move {
        let mut job = job;
        let found = job.drawing.slow_sources(&job.alone, &job.view);
        found.map(|found| (job, found))
    });
    let (mut job, mut found) = measured.await?;
    let known = cx.update(|cx| slow_sources(document, cx));
    for (source, slow, _) in &mut found {
        if let Some(before) = known
            .get(source)
            .filter(|before| before.lines == slow.lines)
        {
            slow.ways.clone_from(&before.ways);
        }
    }
    cx.update(|cx| show(document, without_frames(&found), cx));
    for at in 0..found.len() {
        let (source, slow, busy) = found[at].clone();
        let mut ways = Vec::new();
        let candidates = if at < MOST_SOURCES_TRIED {
            quicker_copies(&job.document, &source)
        } else {
            Vec::new()
        };
        for (change, block, copy) in candidates {
            let make = cx.update(|cx| lines_of_copy(document, copy, stop.clone(), cx));
            let Some(make) = make else {
                continue;
            };
            let (source, busy) = (source.clone(), busy.clone());
            let tried = cx.background_spawn(async move {
                let Some(view) = make() else {
                    return Ok((job, None));
                };
                let frame_ms = job.drawing.frame_ms(&job.alone, &view, &source, &busy)?;
                let others = view.lines.iter().filter(|(id, lines)| {
                    **id != source && job.view.lines.get(*id) != Some(*lines)
                });
                let way = QuickerWay {
                    change,
                    block,
                    frame_ms,
                    lines: view.lines.get(&source).map_or(0, Vec::len),
                    other_sources: others.count(),
                    view,
                };
                Ok((job, Some(way)))
            });
            let (back, way) = tried.await?;
            job = back;
            let is_worth_it = |way: &QuickerWay| {
                let saved = slow.frame_ms - way.frame_ms;
                saved >= 1.0 && saved >= slow.frame_ms * WORTH_IT
            };
            ways.extend(way.filter(is_worth_it));
        }
        ways.sort_by(|a, b| a.frame_ms.total_cmp(&b.frame_ms));
        ways.truncate(MOST_WAYS);
        found[at].1.ways = ways;
        found[at].1.is_trying = false;
        cx.update(|cx| show(document, without_frames(&found), cx));
    }
    Ok(())
}

type QuickerCopy = (
    hikari_hss_session::QuickerChange,
    HssBlock,
    SubtitleDocument,
);

/// The document with each change to a block that can make Lines of `source`.
fn quicker_copies(document: &SubtitleDocument, source: &HssId) -> Vec<QuickerCopy> {
    let Some(binding) = HssBinding::of(document) else {
        return Vec::new();
    };
    let hss = binding.hss();
    let blocks: Vec<&HssBlock> = match generator_of(hss, source) {
        Some(block) => vec![block],
        None => {
            let shared =
                |block: &&HssBlock| matches!(block, HssBlock::Template(_) | HssBlock::Graph(_));
            hss.blocks.iter().filter(shared).collect()
        }
    };
    let quicker = blocks.into_iter().flat_map(quicker_blocks);
    quicker
        .filter_map(|(change, block)| {
            let mut copy = document.clone();
            replace_block(&mut copy, &block).ok()?;
            Some((change, block, copy))
        })
        .collect()
}

fn try_way(
    document: DocumentId,
    source: LineId,
    way: usize,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let slow = slow_line(document, source, cx);
    let found = slow.and_then(|slow| Some((slow.ways.get(way)?.clone(), slow.frame_ms)));
    let workspace = cx.try_global::<WorkspaceHandle>();
    let session = workspace.and_then(|ws| ws.0.read(cx).session_entity(document));
    let (Some((way, before_ms)), Some(session)) = (found, session) else {
        return Err(CommandError::Execution("nothing to try".into()));
    };
    let edits = cx.subscribe(&session, move |_, event: &DocumentSessionChanged, cx| {
        if event.diff.document {
            end_try(document, cx);
        }
    });
    let view = way.view.clone();
    let tried = Try {
        source,
        way,
        before_ms,
        _edits: edits,
    };
    cx.default_global::<SlowLines>()
        .tries
        .insert(document, tried);
    SlowLinesStore::global(cx).update(cx, |store, cx| store.try_lines(document, Some(view), cx));
    cx.refresh_windows();
    Ok(json!({ "tried": true }))
}

fn end_try(document: DocumentId, cx: &mut App) -> Option<Try> {
    let tried = cx.default_global::<SlowLines>().tries.remove(&document)?;
    SlowLinesStore::global(cx).update(cx, |store, cx| store.try_lines(document, None, cx));
    cx.refresh_windows();
    Some(tried)
}

fn use_tried(document: DocumentId, cx: &mut App) {
    let Some(tried) = end_try(document, cx) else {
        return;
    };
    let name = tr(cx, "hss-quicker-step");
    let workspace = cx.try_global::<WorkspaceHandle>();
    let session = workspace.and_then(|ws| ws.0.read(cx).session_entity(document));
    let used = session.is_some_and(|session| {
        session.update(cx, |session, cx| {
            let revision = session.session().revision();
            let touches = [tried.source].into();
            let block = tried.way.block;
            let change = |doc: &mut SubtitleDocument| replace_block(doc, &block).is_ok();
            let step = Command::new(name.as_bytes().to_vec(), revision, touches, true, change);
            session.run(step, cx).is_ok()
        })
    });
    if !used && let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let text = tr(cx, "hss-quicker-stale");
        toasts.update(cx, |toasts, cx| {
            toasts.push_notice(ToastLevel::Warning, name, text, cx);
        });
    }
}

fn try_bar(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let tried = || {
        let document = cx
            .try_global::<WorkspaceHandle>()?
            .0
            .read(cx)
            .active_in(window)?;
        cx.try_global::<SlowLines>()?.tries.get(&document)
    };
    let Some(Try { way, before_ms, .. }) = tried() else {
        return Vec::new();
    };
    let args = [
        ("change", quicker_change_text(&way.change, cx)),
        ("ms", way.frame_ms.round().to_string()),
        ("before", before_ms.round().to_string()),
    ];
    let mut text = tr_args(cx, "hss-quicker-bar", &args).to_string();
    if way.other_sources > 0 {
        let others = i64::try_from(way.other_sources).unwrap_or(i64::MAX);
        text.push(' ');
        text.push_str(&tr_count(cx, "hss-quicker-bar-others", others, &[]));
    }
    vec![InlineBarSpec {
        key: "hss-quicker-bar".into(),
        severity: InlineBarSeverity::Info,
        icon_role: None,
        text,
        progress: None,
        actions: vec![InlineBarAction {
            icon_role: None,
            label: tr(cx, "hss-quicker-use").to_string(),
            kind: PushButtonKind::Primary,
            enabled: true,
            command: BarCommand::new(USE_TRIED),
        }],
        close: Some(BarCommand::new(END_TRY)),
    }]
}

fn quiet_rows(cx: &App) -> Vec<String> {
    cx.try_global::<SettingsHandle>()
        .map(|settings| {
            let settings = settings.0.read(cx);
            settings.list(ids::WORKSPACE_QUIET_SLOW_LINES, WindowId(0))
        })
        .unwrap_or_default()
}

fn file_of(document: DocumentId, cx: &App) -> Option<String> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let file = workspace.destination(document)?;
    Some(file.to_string_lossy().into_owned())
}

/// The sources the user wants no warning about, as `<file>\t<id> <id>…` in the setting.
fn quiet_sources(document: DocumentId, cx: &App) -> Vec<String> {
    let quiet = || {
        let file = file_of(document, cx)?;
        let rows = quiet_rows(cx);
        let ids = rows.iter().find_map(|row| {
            let (known, ids) = row.split_once('\t')?;
            (known == file).then_some(ids)
        })?;
        Some(ids.split(' ').map(str::to_owned).collect())
    };
    quiet().unwrap_or_default()
}

fn ignore(document: DocumentId, line: LineId, cx: &mut App) {
    let source = || {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        HssBinding::of(workspace.session(document, cx)?.document())?.hss_id(line)
    };
    let Some(source) = source() else {
        return;
    };
    let mut slow = (*slow_sources(document, cx)).clone();
    slow.remove(&source);
    SlowLinesStore::global(cx).update(cx, |store, cx| store.set(document, slow, cx));
    let Some(file) = file_of(document, cx) else {
        return;
    };
    let mut ids = quiet_sources(document, cx);
    ids.push(source.to_string());
    let mut rows = quiet_rows(cx);
    rows.retain(|row| row.split_once('\t').is_none_or(|(known, _)| known != file));
    rows.insert(0, format!("{file}\t{}", ids.join(" ")));
    rows.truncate(MOST_QUIET_FILES);
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        let _ = settings.update(cx, |settings, cx| {
            settings.set(
                ids::WORKSPACE_QUIET_SLOW_LINES,
                SettingValue::List(rows),
                cx,
            )
        });
    }
}
