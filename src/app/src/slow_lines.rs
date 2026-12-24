use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Subscription, Task, Window};
use hikari_document::{Command, DocumentId, SubtitleDocument};
use hikari_hss::{HssBlock, HssId};
use hikari_hss_generate::{Stop, quicker_blocks};
use hikari_hss_session::{
    GeneratedView, HssBinding, QuickerChange, QuickerWay, SlowSource, SourcesAlone, generator_of,
    replace_block,
};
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

use measure::{Busy, Drawing, Remembered, Stopped};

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
    quiet: BTreeSet<(DocumentId, HssId)>,
    remembered: Remembered,
    _subscriptions: Vec<Subscription>,
}

impl Global for SlowLines {}

pub(crate) fn install(cx: &mut App) {
    let generated = GeneratedLinesStore::global(cx);
    let ready = cx.subscribe(&generated, |_, event: &GeneratedLinesReady, cx| {
        search(event.document, event.revision, cx);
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
    let lines = cx.default_global::<SlowLines>();
    let slow: BTreeMap<HssId, SlowSource> = slow
        .into_iter()
        .filter(|(source, _)| !lines.quiet.contains(&(document, source.clone())))
        .filter(|(source, _)| !quiet.contains(&source.to_string()))
        .collect();
    SlowLinesStore::global(cx).update(cx, |store, cx| store.set(document, slow, cx));
}

/// What one search needs of the document and its video, as they are now.
struct Job {
    document: SubtitleDocument,
    revision: u64,
    view: GeneratedView,
    drawing: Drawing,
}

enum Next {
    Nothing,
    /// The document changed. Its new Lines start a search of their own.
    Outdated,
    AfterPlaying,
    Now(Box<Job>),
}

fn next(document: DocumentId, revision: u64, stop: &Stop, cx: &mut App) -> Next {
    let workspace = cx.try_global::<WorkspaceHandle>();
    let session = workspace.and_then(|ws| ws.0.read(cx).session(document, cx));
    if session.is_some_and(|session| session.revision() != revision) {
        return Next::Outdated;
    }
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
            document: shown,
            revision,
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
fn search(document: DocumentId, revision: u64, cx: &mut App) {
    end_search(document, cx);
    let stop = Stop::default();
    let work = {
        let stop = stop.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(AFTER_AN_EDIT).await;
            while !stop.is_stopped() {
                let job = match cx.update(|cx| next(document, revision, &stop, cx)) {
                    Next::Now(job) => job,
                    Next::AfterPlaying => {
                        cx.background_executor().timer(WHILE_PLAYING).await;
                        continue;
                    }
                    Next::Outdated => return,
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
) -> Result<(), Stopped> {
    let measured = cx.background_spawn(async move {
        let mut job = job;
        let Some(alone) = SourcesAlone::of(&job.document) else {
            return Ok(None);
        };
        let found = job.drawing.slow_sources(&alone, &job.view)?;
        Ok(Some((job, alone, found)))
    });
    let Some((mut job, mut alone, mut found)) = measured.await? else {
        cx.update(|cx| show(document, Vec::new(), cx));
        return Ok(());
    };
    cx.update(|cx| show(document, without_frames(&found), cx));
    for at in 0..found.len() {
        let (source, slow, busy) = found[at].clone();
        let mut ways = Vec::new();
        let candidates = if at < MOST_SOURCES_TRIED {
            let (shown, source) = (job.document.clone(), source.clone());
            cx.background_spawn(async move { quicker_changes(&shown, &source) })
                .await
        } else {
            Vec::new()
        };
        for (change, block) in candidates {
            if stop.is_stopped() {
                return Err(Stopped);
            }
            let (shown, changed) = (job.document.clone(), block.clone());
            let copy = cx.background_spawn(async move { with_block(shown, &changed) });
            let Some(copy) = copy.await else {
                continue;
            };
            let make = cx.update(|cx| lines_of_copy(document, copy, stop.clone(), cx));
            let Some(make) = make else {
                continue;
            };
            let (source, busy) = (source.clone(), busy.clone());
            let tried = cx.background_spawn(async move {
                let Some(view) = make() else {
                    return Ok((job, alone, None));
                };
                let frame_ms = job.drawing.frame_ms(&alone, &view, &source, &busy)?;
                let way = frame_ms.map(|frame_ms| {
                    let others = view.lines.iter().filter(|(id, lines)| {
                        **id != source && job.view.lines.get(*id) != Some(*lines)
                    });
                    QuickerWay {
                        change,
                        made_from: job.revision,
                        block,
                        frame_ms,
                        lines: view.lines.get(&source).map_or(0, Vec::len),
                        other_sources: others.count(),
                        view,
                    }
                });
                Ok((job, alone, way))
            });
            let way;
            (job, alone, way) = tried.await?;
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

/// The changes to each block that can make Lines of `source`.
fn quicker_changes(document: &SubtitleDocument, source: &HssId) -> Vec<(QuickerChange, HssBlock)> {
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
    blocks.into_iter().flat_map(quicker_blocks).collect()
}

fn with_block(mut document: SubtitleDocument, block: &HssBlock) -> Option<SubtitleDocument> {
    replace_block(&mut document, block).ok()?;
    Some(document)
}

fn tell_outdated(cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let (name, text) = (tr(cx, "hss-quicker-step"), tr(cx, "hss-quicker-stale"));
        toasts.update(cx, |toasts, cx| {
            toasts.push_notice(ToastLevel::Warning, name, text, cx);
        });
    }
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
        tell_outdated(cx);
        return Ok(json!({ "tried": false }));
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
            let touches = [tried.source].into();
            let QuickerWay {
                block, made_from, ..
            } = tried.way;
            let change = |doc: &mut SubtitleDocument| replace_block(doc, &block).is_ok();
            let step = Command::new(name.as_bytes().to_vec(), made_from, touches, true, change);
            session.run(step, cx).is_ok()
        })
    });
    if !used {
        tell_outdated(cx);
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
    let lines = cx.default_global::<SlowLines>();
    lines.quiet.insert((document, source.clone()));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background_save::tests::Desk;
    use gpui::TestAppContext;
    use hikari_hss::GeneratedAssLine;
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, tried_lines};
    use std::fs;

    const FILE: &str = "HikariSub Source 1

[style Sign]
font: 50 Arial

@aaaaaaaa 0:01.000 0:02.000
style: Sign
> Sign

[effect eeeeeeee] layers
source: aaaaaaaa
glow: 4 3 - &H80
glow: 12 6 - &HA0
";

    #[gpui::test]
    fn trying_a_quicker_way_changes_nothing_and_using_it_is_one_undo_step(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let desk = Desk::new("slow-lines", cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings.clone()));
            install(cx);
            let file = desk.folder.join("ep.hss");
            fs::write(&file, FILE).unwrap();
            let run = |command: &str, args: Value, cx: &mut App| {
                CommandRegistry::dispatch_global(command, &args, None, cx).unwrap();
            };
            run("document.open_sync", json!({ "file": file }), cx);
            let id = desk.workspace.read(cx).active_document().unwrap();
            let session = desk.workspace.read(cx).session_entity(id).unwrap();
            let shown = session.read(cx).document().clone();
            let line = shown.lines().next().unwrap().id;
            let source = HssId::parse("aaaaaaaa").unwrap();
            let glows = |cx: &App| {
                let binding = HssBinding::of(session.read(cx).document()).unwrap();
                match generator_of(binding.hss(), &source) {
                    Some(HssBlock::Effect(effect)) => effect.items.len(),
                    _ => 0,
                }
            };

            let changes = quicker_changes(&shown, &source);
            let (change, block) = changes.into_iter().next().unwrap();
            assert_eq!(change, QuickerChange::Glows { from: 2, to: 1 });
            let view = GeneratedView {
                lines: Arc::new([(source.clone(), Vec::<GeneratedAssLine>::new())].into()),
                ..GeneratedView::default()
            };
            let slow_now = |cx: &App| {
                let way = QuickerWay {
                    change: change.clone(),
                    made_from: session.read(cx).session().revision(),
                    block: block.clone(),
                    frame_ms: 20.0,
                    lines: 1,
                    other_sources: 0,
                    view: view.clone(),
                };
                SlowSource {
                    lines: 3,
                    frame_ms: 60.0,
                    budget_ms: 40.0,
                    ways: vec![way],
                    is_trying: false,
                }
            };
            show(id, vec![(source.clone(), slow_now(cx))], cx);

            let try_it = json!({ "line": line.0, "way": 0 });
            run(TRY_QUICKER_LINES, try_it.clone(), cx);
            assert_eq!(tried_lines(id, cx), Some(view.clone()));
            assert_eq!(
                (glows(cx), session.read(cx).session().can_undo()),
                (2, false)
            );
            run(END_TRY, Value::Null, cx);
            assert_eq!((tried_lines(id, cx), glows(cx)), (None, 2));

            run(TRY_QUICKER_LINES, try_it.clone(), cx);
            run(USE_TRIED, Value::Null, cx);
            assert_eq!((tried_lines(id, cx), glows(cx)), (None, 1));
            session.update(cx, |session, cx| session.undo(cx));
            assert_eq!(
                (glows(cx), session.read(cx).session().can_undo()),
                (2, false)
            );

            show(id, vec![(source.clone(), slow_now(cx))], cx);
            run(TRY_QUICKER_LINES, try_it.clone(), cx);
            let effect_now = |cx: &App| {
                let binding = HssBinding::of(session.read(cx).document()).unwrap();
                match generator_of(binding.hss(), &source) {
                    Some(HssBlock::Effect(effect)) => effect.clone(),
                    other => panic!("no effect: {other:?}"),
                }
            };
            let mut edited = effect_now(cx);
            edited.seed = HssId::parse("bbbbbbbb").ok();
            let new_seed = edited.seed.clone();
            let edited = HssBlock::Effect(edited);
            session.update(cx, |session, cx| {
                let revision = session.session().revision();
                let change = |doc: &mut SubtitleDocument| replace_block(doc, &edited).is_ok();
                let step = Command::new(b"Edit".to_vec(), revision, [line].into(), true, change);
                session.run(step, cx).unwrap();
            });
            run(USE_TRIED, Value::Null, cx);
            assert_eq!(
                (effect_now(cx).seed, glows(cx)),
                (new_seed, 2),
                "a newer edit stays"
            );
            let slow = slow_line(id, line, cx).unwrap();
            assert_eq!((slow.ways, slow.is_trying), (Vec::new(), true));
            run(TRY_QUICKER_LINES, try_it, cx);
            assert_eq!(tried_lines(id, cx), None);

            run(IGNORE_SLOW_LINES, json!({ "line": line.0 }), cx);
            assert_eq!(slow_line(id, line, cx), None);
            let slow = slow_now(cx);
            let after_a_search = |cx: &mut App| {
                show(id, vec![(source.clone(), slow.clone())], cx);
                slow_line(id, line, cx)
            };
            cx.default_global::<SlowLines>().quiet.clear();
            assert_eq!(after_a_search(cx), None, "stays quiet after a restart");
            run(IGNORE_SLOW_LINES, json!({ "line": line.0 }), cx);
            settings.update(cx, |settings, cx| {
                let rows = SettingValue::List(Vec::new());
                let _ = settings.set(ids::WORKSPACE_QUIET_SLOW_LINES, rows, cx);
            });
            assert_eq!(
                after_a_search(cx),
                None,
                "stays quiet in a file not saved yet"
            );
        });
    }
}
