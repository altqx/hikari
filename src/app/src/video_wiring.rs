use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{App, BorrowAppContext, Entity, Global, Subscription, Window};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_dock::DockWorkspace;
use hikari_document::{
    ACTIVE_LINE_KEY, DocumentId, DocumentSession, Selection, SharedLine, StagedOpen,
    SubtitleDocument, parse_subtitle_file,
};
use hikari_editor::EDITOR_PANEL_NAME;
use hikari_fonts_ui::{FontCatalogsEvent, FontCatalogsHandle, OtherVideoRenderer};
use hikari_hss_session::{HssBinding, ShownScript, with_generated_lines};
use hikari_panel_grid::grid_action_lines;
use hikari_panel_video::{
    AspectChoice, FullscreenLeave, PANEL_VIDEO, VideoFrameSource, VideoFrameSourceHandle,
    VideoMonitors, VideoSourceMeta, install_video_frame_source,
    install_video_fullscreen_leave_handler, playback_gain,
};
use hikari_seams::SubtitleRendererFactory;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_settings_ui::{SubtitleRenderers, subtitle_renderers};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, GeneratedLinesChanged, GeneratedLinesStore, LogNoticeRequest,
    LogSeverity, MediaSessionChanged, SettingsChanged, SettingsHandle, SlowLinesStore, StyleDrafts,
    StyleDraftsChanged, TriedLinesChanged, WindowDocumentChanged, WorkspaceHandle,
    active_shell_window, document_on_video, document_on_video_without_makers, generated_lines,
    log_line, maker_is_on_video, picture_shows_generated_lines, post_notice, shell_window_of,
    show_status_message, tried_lines, typed_document, unseen_generated_sources, window_value,
    with_style_drafts,
};
use hikari_subtitle::{AttachedFontSections, DocumentParts, LineFields, attached_fonts};
use hikari_telemetry::FrameCounter;
use hikari_video::frame::{VideoDecodeError, VideoDecoder, VideoDecoderFactory};
use hikari_video::overlay::FontLease;
use hikari_video::properties::session_video_matrix;
use hikari_video::selection::{LIBASS_PROVIDER, next_provider, resolve_provider};
use hikari_video::timing::line_at_video_time;
use hikari_vsfiltermod::{PROVIDER as VSFILTERMOD_PROVIDER, VsFilterModRendererFactory};
use serde_json::json;

use crate::audio_wiring::main_dock;
use crate::background_open::load_options;
use crate::lifecycle::dialog_window::{tr, tr_args};
use crate::lifecycle::telemetry;
use crate::media_tabs::{media_path, video_asked, video_shown};
use crate::panels::{show_panel, show_panel_without_focus};
use crate::tab_media::tab_videos;
use crate::video_open::VideoAudio;
use crate::video_source::{
    FrameTimes, LiveVideoFrameSource, PlaybackMetricsSnapshot, SubtitleDrawing,
};
use crate::window_media::{
    for_every_window, for_window, media_window, set_window_state, window_session, window_state,
    window_state_mut, window_video_panel,
};
use crate::windows::video_fullscreen;

pub const MAX_SUBTITLE_BYTES: u64 = 64 << 20;
const STYLE_DRAFT_DELAY: Duration = Duration::from_millis(30);

pub struct LiveVideoHandle(pub Arc<LiveVideoFrameSource>);

struct VideoServices {
    decoders: Arc<dyn VideoDecoderFactory>,
    subtitles: Arc<dyn SubtitleRendererFactory>,
    other_subtitles: Vec<(&'static str, Arc<dyn SubtitleRendererFactory>)>,
    frame_times: FrameTimes,
    _subscriptions: Vec<Subscription>,
}

impl Global for VideoServices {}

struct VideoSubtitleSyncGuard {
    dedupe: Arc<Mutex<SyncDedupe>>,
    shown_edits: Option<Subscription>,
    _preview: Option<Subscription>,
}

#[derive(Default)]
struct SyncDedupe {
    last_doc: Option<DocumentId>,
    last_revision: u64,
    fonts: Option<FontsKey>,
}

#[derive(PartialEq)]
struct FontsKey {
    document: Option<DocumentId>,
    attached: Option<AttachedFontSections<SharedLine>>,
    folders: Vec<(String, usize)>,
}

fn sync_fonts(
    dedupe: &Mutex<SyncDedupe>,
    source: &LiveVideoFrameSource,
    document: Option<(DocumentId, &SubtitleDocument)>,
    cx: &App,
) {
    let window = media_window(cx);
    let folders = cx
        .try_global::<FontCatalogsHandle>()
        .map(|catalogs| {
            let document = document.map(|(id, _)| id);
            catalogs.0.read(cx).font_leases(window, document, cx)
        })
        .unwrap_or_default();
    let key = FontsKey {
        document: document.map(|(id, _)| id),
        attached: document.and_then(|(_, document)| AttachedFontSections::of(document.parts())),
        folders: folders
            .iter()
            .map(|font| (font.name.clone(), font.bytes.as_ptr() as usize))
            .collect(),
    };
    let mut dedupe = dedupe.lock().unwrap_or_else(|e| e.into_inner());
    if dedupe.fonts.as_ref() == Some(&key) {
        return;
    }
    let attached = document
        .map(|(_, document)| attached_fonts(document.parts()))
        .unwrap_or_default();
    let fonts = attached
        .into_iter()
        .map(|font| FontLease {
            family: String::from_utf8_lossy(&font.name).into_owned(),
            bytes: font.bytes.into(),
        })
        .chain(folders.iter().map(|font| FontLease {
            family: font.name.clone(),
            bytes: Arc::clone(&font.bytes),
        }))
        .collect();
    source.set_fonts(fonts);
    dedupe.fonts = Some(key);
}

fn read_bounded_regular_file(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("not a regular file: {}", path.display()));
    }
    let cap = meta.len().min(limit) as usize;
    let mut bytes = Vec::with_capacity(cap);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "file {} exceeds {} byte safety limit",
            path.display(),
            limit
        ));
    }
    Ok(bytes)
}

pub(crate) fn setting_on(id: &str, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|settings| settings.0.read(cx).boolean(id, WindowId(0)))
}

pub(crate) fn renderer_script<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    cx: &App,
) -> Vec<u8> {
    encode_ass(document, renderer_options(cx))
}

pub(crate) fn renderer_options(cx: &App) -> SaveOptions {
    SaveOptions {
        hide_original_on_video: setting_on(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, cx),
        renderer: true,
    }
}

pub(crate) fn shown_script(id: DocumentId, session: &DocumentSession, cx: &App) -> Vec<u8> {
    let shows_generated = picture_shows_generated_lines(id, cx);
    let tried = tried_lines(id, cx).filter(|_| shows_generated);
    let is_trying = tried.is_some();
    let view = tried.or_else(|| generated_lines(id, cx).filter(|_| shows_generated));
    let unseen = unseen_generated_sources(id, cx);
    let mut typed = typed_document(session, cx);
    let has_generated = !is_trying && maker_is_on_video(id, cx);
    with_style_drafts(id, &mut typed, cx);
    if let Some(view) = view.as_ref().filter(|_| has_generated) {
        typed = with_generated_lines(&typed, view, &unseen);
    }
    let mut document = match is_trying {
        true => document_on_video_without_makers(id, typed, cx),
        false => document_on_video(id, typed, cx),
    };
    leave_out_what_a_save_writes(&mut document);
    if has_generated || HssBinding::of(&document).is_none() {
        return renderer_script(document.parts(), cx);
    }
    let options = renderer_options(cx);
    let Some(scripts) = cx.try_global::<HssScripts>() else {
        return ShownScript::default().write(&document, view.as_ref(), &unseen, options);
    };
    let mut scripts = scripts.0.borrow_mut();
    let script = scripts.entry(id).or_default();
    script.write(&document, view.as_ref(), &unseen, options)
}

#[derive(Default)]
struct HssScripts(RefCell<HashMap<DocumentId, ShownScript>>);

impl Global for HssScripts {}

pub(crate) fn forget_script(id: DocumentId, cx: &mut App) {
    cx.default_global::<HssScripts>().0.get_mut().remove(&id);
}

fn leave_out_what_a_save_writes(document: &mut SubtitleDocument) {
    document.remove_script_info(ACTIVE_LINE_KEY);
    document.remove_project_garbage(ACTIVE_LINE_KEY);
}

fn sync_active_subtitles(
    dedupe: &Arc<Mutex<SyncDedupe>>,
    source: &Arc<LiveVideoFrameSource>,
    force: bool,
    cx: &App,
) {
    let Some(ws_handle) = cx.try_global::<WorkspaceHandle>() else {
        return;
    };
    let ws = ws_handle.0.read(cx);
    let Some(doc_id) = ws.active_in(media_window(cx)) else {
        let mut d = dedupe.lock().unwrap_or_else(|e| e.into_inner());
        if force || d.last_doc.is_some() {
            d.last_doc = None;
            d.last_revision = 0;
            let _ = source.set_subtitles(Vec::new());
        }
        drop(d);
        sync_fonts(dedupe, source, None, cx);
        return;
    };
    let Some(session) = ws.session(doc_id, cx) else {
        return;
    };
    let rev = session.revision();
    {
        let mut d = dedupe.lock().unwrap_or_else(|e| e.into_inner());
        if !force && d.last_doc == Some(doc_id) && d.last_revision == rev {
            return;
        }
        d.last_doc = Some(doc_id);
        d.last_revision = rev;
    }
    source.set_document_matrix(&session_video_matrix(session));
    sync_fonts(dedupe, source, Some((doc_id, session.document())), cx);
    let _ = source.set_subtitles(shown_script(doc_id, session, cx));
}

fn window_sync(cx: &App) -> Option<(Arc<Mutex<SyncDedupe>>, Arc<LiveVideoFrameSource>)> {
    let dedupe = Arc::clone(&window_state::<VideoSubtitleSyncGuard>(cx)?.dedupe);
    Some((dedupe, live_video(cx)?))
}

fn sync_document(force: bool, cx: &App) {
    if let Some((dedupe, source)) = window_sync(cx) {
        sync_active_subtitles(&dedupe, &source, force, cx);
    }
}

fn sync_edits(cx: &mut App) {
    if live_video(cx).is_none_or(|source| source.metadata().is_none()) {
        return;
    }
    sync_document(true, cx);
    if let Some(panel) = window_video_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

fn sync_where_shown(document: DocumentId, cx: &mut App) {
    for_every_window(cx, |cx| {
        let shown = cx.try_global::<WorkspaceHandle>();
        let shown = shown.and_then(|ws| ws.0.read(cx).active_in(media_window(cx)));
        if shown == Some(document) {
            sync_edits(cx);
        }
    });
}

#[derive(Default)]
struct StyleDraftsToShow(HashSet<DocumentId>);

impl Global for StyleDraftsToShow {}

fn show_style_drafts(document: DocumentId, cx: &mut App) {
    if !cx.default_global::<StyleDraftsToShow>().0.insert(document) {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(STYLE_DRAFT_DELAY).await;
        cx.update(|cx| {
            cx.default_global::<StyleDraftsToShow>().0.remove(&document);
            sync_where_shown(document, cx);
        });
    })
    .detach();
}

fn follow_edits(
    session: Option<Entity<DocumentSessionEntity>>,
    cx: &mut App,
) -> Option<Subscription> {
    let window = media_window(cx);
    Some(
        cx.subscribe(&session?, move |_, event: &DocumentSessionChanged, cx| {
            let diff = event.diff;
            for_window(window, cx, |cx| {
                if diff.document || diff.draft {
                    sync_edits(cx);
                }
                if diff.document || diff.draft || diff.selection {
                    crate::video_follow::follow_line_change(cx);
                }
            });
        }),
    )
}

fn follow_document(session: Option<Entity<DocumentSessionEntity>>, cx: &mut App) {
    let edits = follow_edits(session, cx);
    let Some(guard) = window_state_mut::<VideoSubtitleSyncGuard>(cx) else {
        return;
    };
    guard.shown_edits = edits;
    crate::generated_lines::follow_media(cx);
    sync_document(false, cx);
    crate::video_follow::follow_line_change(cx);
}

fn share_tab_videos(cx: &mut App) {
    let catalogs = cx.try_global::<FontCatalogsHandle>().map(|h| h.0.clone());
    let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone());
    let (Some(catalogs), Some(workspace)) = (catalogs, workspace) else {
        return;
    };
    let workspace = workspace.read(cx);
    let shown = workspace.active_document();
    let mut of_tabs = tab_videos(cx);
    let mut videos = HashMap::new();
    for id in workspace.documents() {
        let track_of = workspace.track_of(id).map(Path::to_path_buf);
        let mut of_document: Vec<_> = of_tabs.remove(&id).into_iter().chain(track_of).collect();
        of_document.dedup();
        videos.insert(id, of_document);
    }
    catalogs.update(cx, |catalogs, cx| catalogs.set_videos(videos, shown, cx));
}

pub fn install_video_wiring(
    cx: &mut App,
    decoder_factory: Arc<dyn VideoDecoderFactory>,
    subtitle_factory: Arc<dyn SubtitleRendererFactory>,
) {
    if cx.has_global::<VideoServices>() {
        return;
    }
    let mut subscriptions = Vec::new();
    cx.set_global(HssScripts::default());
    let generated = GeneratedLinesStore::global(cx);
    subscriptions.push(
        cx.subscribe(&generated, |_, event: &GeneratedLinesChanged, cx| {
            sync_where_shown(event.document, cx);
        }),
    );
    let tried = SlowLinesStore::global(cx);
    subscriptions.push(cx.subscribe(&tried, |_, event: &TriedLinesChanged, cx| {
        sync_where_shown(event.document, cx);
    }));
    let drafts = StyleDrafts::global(cx);
    subscriptions.push(cx.subscribe(&drafts, |_, event: &StyleDraftsChanged, cx| {
        show_style_drafts(event.document, cx);
    }));
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        subscriptions.push(
            cx.subscribe(&workspace, |_, event: &WindowDocumentChanged, cx| {
                let session = event.session.clone();
                for_window(event.window, cx, |cx| follow_document(session, cx));
            }),
        );
    }
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        subscriptions.push(cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
            let shown_by = [
                ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO,
                ids::VIDEO_DISABLE_LIVE_EDITING,
            ];
            if event.full_reload || shown_by.iter().any(|id| event.changed_ids.contains(id)) {
                for_every_window(cx, sync_edits);
            }
        }));
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        subscriptions.push(cx.observe(&workspace, |_, cx| share_tab_videos(cx)));
    }
    let fonts_changed: Rc<RefCell<Option<Subscription>>> = Rc::default();
    subscriptions.push(cx.observe_global::<FontCatalogsHandle>(move |cx| {
        let catalogs = cx.global::<FontCatalogsHandle>().0.clone();
        let subscription = cx.subscribe(&catalogs, |_, event: &FontCatalogsEvent, cx| {
            if matches!(event, FontCatalogsEvent::FontsChanged(_)) {
                for_every_window(cx, |cx| sync_document(true, cx));
            }
        });
        *fonts_changed.borrow_mut() = Some(subscription);
        share_tab_videos(cx);
    }));
    cx.set_global(VideoServices {
        decoders: decoder_factory,
        subtitles: subtitle_factory,
        other_subtitles: Vec::new(),
        frame_times: FrameTimes::default(),
        _subscriptions: subscriptions,
    });
    add_window_video(cx);
}

pub(crate) fn count_frame_times(counter: FrameCounter, cx: &App) {
    if let Some(services) = cx.try_global::<VideoServices>() {
        let _ = services.frame_times.set(counter);
    }
}

pub(crate) fn add_window_video(cx: &mut App) {
    let Some(services) = cx.try_global::<VideoServices>() else {
        return;
    };
    let live = Arc::new(LiveVideoFrameSource::new(
        Arc::clone(&services.decoders),
        Arc::clone(&services.subtitles),
    ));
    live.report_frame_times(Arc::clone(&services.frame_times));
    live.on_volume_changed(playback_gain(cx));
    for (name, factory) in &services.other_subtitles {
        live.add_subtitle_provider(name, Arc::clone(factory));
    }
    set_window_state(
        VideoFrameSourceHandle(Arc::clone(&live) as Arc<dyn VideoFrameSource>),
        cx,
    );
    set_window_state(LiveVideoHandle(live), cx);
    publish_window_video(cx);
    if let Some(providers) = cx.try_global::<SubtitleProviders>() {
        let searched = providers.follow_setting.is_some();
        apply_subtitle_drawing_settings(cx);
        if searched {
            apply_subtitle_provider_setting(cx);
        }
    }

    let window = media_window(cx);
    let preview = window_session(cx).map(|media| {
        cx.subscribe(&media, move |_, event: &MediaSessionChanged, cx| {
            if event.preview_changed {
                for_window(window, cx, sync_edits);
            }
        })
    });
    set_window_state(
        VideoSubtitleSyncGuard {
            dedupe: Arc::default(),
            shown_edits: None,
            _preview: preview,
        },
        cx,
    );
    let shown = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session_in(window));
    let edits = follow_edits(shown, cx);
    if let Some(guard) = window_state_mut::<VideoSubtitleSyncGuard>(cx) {
        guard.shown_edits = edits;
    }
    sync_document(false, cx);
}

pub(crate) fn publish_window_video(cx: &mut App) {
    let live = window_value::<LiveVideoHandle>(active_shell_window(cx), cx)
        .map(|live| Arc::clone(&live.0));
    if let Some(live) = live {
        install_video_frame_source(live as Arc<dyn VideoFrameSource>, cx);
    }
}

pub(crate) fn live_video(cx: &App) -> Option<Arc<LiveVideoFrameSource>> {
    window_state::<LiveVideoHandle>(cx).map(|live| Arc::clone(&live.0))
}

const NEXT_SUBTITLE_RENDERER: &str = "GLOBAL_NEXT_SUBTITLE_RENDERER";
const RENDERER_MESSAGE_TIME: Duration = Duration::from_secs(5);

struct SubtitleProviders {
    missing_reported: String,
    follow_setting: Option<Subscription>,
}

impl Global for SubtitleProviders {}

pub fn install_subtitle_providers(cx: &mut App) {
    if cx.has_global::<SubtitleProviders>() {
        return;
    }
    cx.set_global(SubtitleProviders {
        missing_reported: String::new(),
        follow_setting: None,
    });
    for_every_window(cx, apply_subtitle_drawing_settings);
    cx.spawn(async move |cx| {
        let found = cx
            .background_executor()
            .spawn(async { VsFilterModRendererFactory::discover() })
            .await;
        cx.update(|cx| {
            match found {
                Some(Ok(factory)) => offer_subtitle_provider(Arc::new(factory), cx),
                Some(Err(err)) => report_renderer_not_loaded(&err.to_string(), cx),
                None => {}
            }
            for_every_window(cx, apply_subtitle_provider_setting);
            follow_subtitle_settings(cx);
        });
    })
    .detach();
}

fn offer_subtitle_provider(factory: Arc<dyn SubtitleRendererFactory>, cx: &mut App) {
    if cx.has_global::<VideoServices>() {
        let services = cx.global_mut::<VideoServices>();
        let provider = (VSFILTERMOD_PROVIDER, Arc::clone(&factory));
        services.other_subtitles.push(provider);
    }
    for_every_window(cx, |cx| {
        if let Some(live) = live_video(cx) {
            live.add_subtitle_provider(VSFILTERMOD_PROVIDER, Arc::clone(&factory));
        }
    });
    cx.set_global(SubtitleRenderers(vec![VSFILTERMOD_PROVIDER.to_owned()]));
}

fn apply_subtitle_drawing_settings(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
        return;
    };
    let drawing = SubtitleDrawing {
        at_screen_size: settings.integer(ids::VIDEO_PREVIEW_SUBTITLES_AT, WindowId(0)) == 1,
        count_cost: settings.boolean(ids::VIDEO_RENDER_COST, WindowId(0)),
    };
    if let Some(live) = live_video(cx) {
        live.set_subtitle_drawing(drawing);
    }
}

fn follow_subtitle_settings(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let subscription = cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
        if event.full_reload || event.changed_ids.contains(&ids::VIDEO_SUBTITLE_PROVIDER) {
            for_every_window(cx, apply_subtitle_provider_setting);
        }
        let drawn_by = [ids::VIDEO_PREVIEW_SUBTITLES_AT, ids::VIDEO_RENDER_COST];
        if event.full_reload || drawn_by.iter().any(|id| event.changed_ids.contains(id)) {
            for_every_window(cx, apply_subtitle_drawing_settings);
        }
    });
    cx.global_mut::<SubtitleProviders>().follow_setting = Some(subscription);
}

fn requested_subtitle_provider(cx: &App) -> String {
    cx.try_global::<SettingsHandle>()
        .map(|h| h.0.read(cx).text(ids::VIDEO_SUBTITLE_PROVIDER, WindowId(0)))
        .unwrap_or_default()
}

fn apply_subtitle_provider_setting(cx: &mut App) {
    let requested = requested_subtitle_provider(cx);
    let available = subtitle_renderers(cx);
    let chosen = resolve_provider(&requested, &available).to_owned();
    let other = Some(chosen.clone()).filter(|chosen| chosen != LIBASS_PROVIDER);
    cx.set_global(OtherVideoRenderer(other));
    if requested.is_empty() || chosen == requested {
        cx.global_mut::<SubtitleProviders>()
            .missing_reported
            .clear();
    } else {
        report_renderer_missing(requested, cx);
    }
    if live_video(cx).is_some_and(|live| live.select_subtitle_provider(&chosen)) {
        cx.refresh_windows();
    }
}

fn report_renderer_missing(name: String, cx: &mut App) {
    let providers = cx.global_mut::<SubtitleProviders>();
    if providers.missing_reported == name {
        return;
    }
    providers.missing_reported.clone_from(&name);
    let title = tr(cx, "options-subtitle-display-filter").to_string();
    let text = tr_args(
        cx,
        "video-subtitle-renderer-not-installed",
        &[("name", name)],
    )
    .to_string();
    log_line(cx, LogSeverity::Warning, title, text);
}

fn report_renderer_not_loaded(reason: &str, cx: &mut App) {
    let wanted = requested_subtitle_provider(cx) == VSFILTERMOD_PROVIDER;
    let name = VSFILTERMOD_PROVIDER.to_owned();
    let title = tr(cx, "options-subtitle-display-filter").to_string();
    let text = tr_args(cx, "video-subtitle-renderer-not-loaded", &[("name", name)]).to_string();
    if !wanted {
        log_line(cx, LogSeverity::Warning, title, format!("{text} {reason}"));
        return;
    }
    cx.global_mut::<SubtitleProviders>().missing_reported = VSFILTERMOD_PROVIDER.to_owned();
    post_notice(
        cx,
        LogNoticeRequest {
            severity: LogSeverity::Warning,
            title,
            text,
            details: reason.to_owned(),
            window: None,
            action: None,
        },
    );
}

pub fn ensure_video_panel_visible(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    if dock.read(cx).is_panel_shown(PANEL_VIDEO, cx) {
        return;
    }
    show_panel_without_focus(dock, PANEL_VIDEO, window, cx);
}

pub fn install_fullscreen_leave(cx: &mut App) {
    cx.set_global(VideoMonitors {
        count: video_fullscreen::monitor_count,
        index_for: video_fullscreen::monitor_for,
    });
    install_video_fullscreen_leave_handler(
        Rc::new(|leave, panel, window, cx| {
            let time = panel.read(cx).time_and_length_ms(cx);
            let shell = shell_window_of(window.window_handle().window_id(), cx)
                .unwrap_or_else(|| media_window(cx));
            let select_line = |commit_draft, cx: &mut App| {
                for_window(shell, cx, |cx| select_line_at(time, commit_draft, cx));
            };
            match leave {
                FullscreenLeave::DoubleClick => {
                    let wanted = cx.try_global::<SettingsHandle>().is_some_and(|settings| {
                        settings
                            .0
                            .read(cx)
                            .boolean(ids::GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN, WindowId(0))
                    });
                    if wanted {
                        select_line(true, cx);
                    }
                }
                FullscreenLeave::OpenEditor => {
                    select_line(false, cx);
                    let dock = for_window(shell, cx, |cx| main_dock(cx)).flatten();
                    if let Some(dock) = dock {
                        show_panel(&dock, EDITOR_PANEL_NAME, window, cx);
                    }
                }
            }
        }),
        cx,
    );
}

pub(crate) fn select_line_from_video(cx: &mut App) -> bool {
    let time = window_video_panel(cx).and_then(|panel| panel.read(cx).time_and_length_ms(cx));
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session_in(media_window(cx)));
    time.zip(session)
        .is_some_and(|(time, session)| select_line_in(&session, time, false, cx))
}

fn select_line_at(time_and_length_ms: Option<(i64, i64)>, commit_draft: bool, cx: &mut App) {
    let Some(time_and_length_ms) = time_and_length_ms else {
        return;
    };
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let window = media_window(cx);
    let untitled = workspace
        .active_in(window)
        .and_then(|id| workspace.destination(id))
        .is_none_or(|path| path.as_os_str().is_empty());
    let Some(session) = workspace.active_session_in(window).filter(|_| !untitled) else {
        return;
    };
    select_line_in(&session, time_and_length_ms, commit_draft, cx);
}

fn select_line_in(
    session: &Entity<DocumentSessionEntity>,
    (time_ms, length_ms): (i64, i64),
    commit_draft: bool,
    cx: &mut App,
) -> bool {
    let grid_lines = grid_action_lines(cx);
    let to_i32 = |ms: i64| i32::try_from(ms).unwrap_or(i32::MAX);
    session.update(cx, |session, cx| {
        if commit_draft {
            session.commit_draft(cx);
        }
        let shown = |line| {
            grid_lines
                .as_ref()
                .is_none_or(|lines| lines.contains(&line))
        };
        line_at_video_time(
            session.document(),
            shown,
            to_i32(time_ms),
            to_i32(length_ms),
        )
        .is_some_and(|line| session.set_selection(Selection::single(line), cx))
    })
}

fn sync_media_timeline(source: &LiveVideoFrameSource, cx: &mut App) {
    let Some(media_entity) = window_session(cx) else {
        return;
    };
    if let Some((path, meta, timecodes, keyframes)) = source.timeline_snapshot() {
        media_entity.update(cx, |media, cx| {
            media.update_timeline(
                |timeline| {
                    timeline.set_video(path, meta, timecodes, keyframes);
                    timeline.set_video_index(source.media_index());
                    timeline.set_current_frame(Some(0));
                },
                cx,
            );
        });
    }
}

pub fn open_subtitle_file(path: &Path, cx: &mut App) -> Result<usize, String> {
    let bytes = read_bounded_regular_file(path, MAX_SUBTITLE_BYTES)?;
    let loaded = parse_subtitle_file(&bytes, path, &load_options())
        .map_err(|_| format!("unrecognized subtitle format: {}", path.display()))?;
    let line_count = loaded.document.lines().count();
    let encoded = renderer_script(&loaded.document, cx);

    if let Some(ws_entity) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        let staged = StagedOpen {
            path: path.to_path_buf(),
            loaded,
            file_bytes: bytes,
            replaces: None,
        };
        ws_entity
            .update(cx, |ws, cx| ws.activate_staged(staged, cx))
            .map_err(|err| format!("cannot open {}: {err:?}", path.display()))?;
    }
    if let Some(live) = live_video(cx) {
        let _ = live.set_subtitles(encoded);
    }
    Ok(line_count)
}

fn open_video_and_wait(path: &Path, cx: &mut App) -> Result<VideoSourceMeta, String> {
    let live = live_video(cx).ok_or_else(|| "LiveVideoHandle is not installed".to_owned())?;
    let path = &media_path(path.to_path_buf());
    crate::video_open::cancel_video_open(cx);
    video_asked(path, cx);
    crate::video_open::forget_video_answers(cx);
    crate::media_commands::close_timecodes(cx);
    let started = Instant::now();
    let opened = live.decoder_factory().open(path);
    let took = started.elapsed();
    let shown =
        opened.and_then(|decoder| show_opened_video(&live, path, decoder, VideoAudio::Own, cx));
    telemetry::video_opened(path, took, shown.is_ok(), cx);
    shown.map_err(|e| format!("failed to open video {}: {e}", path.display()))
}

pub fn follow_hardware_setting(switch: Arc<AtomicBool>, cx: &mut App) {
    switch.store(
        setting_on(ids::VIDEO_HARDWARE_DECODING, cx),
        Ordering::Relaxed,
    );
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe(&settings, move |_, event: &SettingsChanged, cx| {
        if event.full_reload || event.changed_ids.contains(&ids::VIDEO_HARDWARE_DECODING) {
            switch.store(
                setting_on(ids::VIDEO_HARDWARE_DECODING, cx),
                Ordering::Relaxed,
            );
        }
    })
    .detach();
}

pub(crate) fn show_opened_video(
    live: &Arc<LiveVideoFrameSource>,
    path: &Path,
    decoder: Box<dyn VideoDecoder>,
    audio: VideoAudio,
    cx: &mut App,
) -> Result<VideoSourceMeta, VideoDecodeError> {
    live.show_opened(path, decoder, Instant::now())?;
    sync_media_timeline(live, cx);
    sync_edits(cx);
    if let Some(view) = window_video_panel(cx) {
        let keyframes = live
            .timeline_snapshot()
            .map(|(_, _, _, keyframes)| keyframes.into_iter().map(i64::from).collect())
            .unwrap_or_default();
        view.update(cx, |view, cx| {
            view.set_playing(false, None, cx);
            view.set_keyframes(keyframes, cx);
            view.set_aspect_choice(AspectChoice::Auto, cx);
            view.seek_to_frame(0, cx);
        });
    }
    crate::media_commands::remember_recent(ids::RECENT_VIDEO, &path.to_string_lossy(), cx);
    if audio == VideoAudio::Own {
        crate::audio_wiring::open_audio_of_video(path, cx);
    }
    let meta = live.metadata().ok_or(VideoDecodeError::NotOpen)?;
    video_shown(meta.frame_count, cx);
    let window = media_window(cx);
    cx.defer(move |cx| {
        for_window(window, cx, |cx| {
            crate::lifecycle::hss_video::note_opened_video(cx);
            crate::video_questions::check_opened_video(cx);
        });
    });
    Ok(meta)
}

pub fn register_app_video_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("VIDEO_OPEN", |args, _window, cx| {
            let file = args
                .get("file")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CommandError::Execution("VIDEO_OPEN requires non-empty string `file`".into())
                })?;
            let meta = open_video_and_wait(Path::new(file), cx).map_err(CommandError::Execution)?;
            Ok(json!({
                "width": meta.width,
                "height": meta.height,
                "frame_count": meta.frame_count,
                "fps": meta.fps,
            }))
        });

        reg.register_handler(NEXT_SUBTITLE_RENDERER, |_args, _window, cx| {
            let name = use_next_subtitle_renderer(cx).map_err(CommandError::Execution)?;
            Ok(json!({ "renderer": name }))
        });
        reg.set_availability(NEXT_SUBTITLE_RENDERER, |cx| {
            if subtitle_renderers(cx).len() < 2 {
                CommandAvailability::Disabled(Some("video-only-libass-is-installed"))
            } else {
                CommandAvailability::Enabled
            }
        });

        reg.register_handler("VIDEO_PLAYBACK_STATS", |_args, _window, cx| {
            let stats = window_state::<LiveVideoHandle>(cx)
                .map(|h| h.0.metrics_snapshot())
                .unwrap_or_default();
            Ok(metrics_to_json(&stats))
        });
    });
}

fn use_next_subtitle_renderer(cx: &mut App) -> Result<String, String> {
    let available = subtitle_renderers(cx);
    let next = next_provider(&requested_subtitle_provider(cx), &available)
        .ok_or("libass is the only subtitle renderer installed")?
        .to_owned();
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|handle| handle.0.clone())
        .ok_or("the settings are not open")?;
    settings
        .update(cx, |settings, cx| {
            settings.set(
                ids::VIDEO_SUBTITLE_PROVIDER,
                SettingValue::Text(next.clone()),
                cx,
            )
        })
        .map_err(|err| format!("{err:?}"))?;
    let text = tr_args(cx, "video-subtitles-drawn-by", &[("name", next.clone())]);
    show_status_message(text, RENDERER_MESSAGE_TIME, cx);
    Ok(next)
}

fn metrics_to_json(stats: &PlaybackMetricsSnapshot) -> serde_json::Value {
    json!({
        "presented_frames": stats.presented_frames,
        "dropped_frames": stats.dropped_frames,
        "sample_count": stats.sample_count,
        "p50_ms": stats.p50_ms,
        "p95_ms": stats.p95_ms,
        "p99_ms": stats.p99_ms,
        "playing": stats.playing,
        "current_frame": stats.current_frame,
    })
}

pub fn emit_video_playback_trace(
    trace_path: &Option<PathBuf>,
    rss_bytes: u64,
    peak_bytes: u64,
    pss_bytes: u64,
    cx: &App,
) {
    let Some(live) = window_state::<LiveVideoHandle>(cx) else {
        return;
    };
    let stats = live.0.metrics_snapshot();
    if stats.presented_frames == 0 {
        return;
    }
    let line = format!(
        "video.playback presented={} dropped={} samples={} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} rss={} peak={} pss={}",
        stats.presented_frames,
        stats.dropped_frames,
        stats.sample_count,
        stats.p50_ms,
        stats.p95_ms,
        stats.p99_ms,
        rss_bytes,
        peak_bytes,
        pss_bytes,
    );
    println!("{line}");
    if let Some(path) = trace_path
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
    {
        use std::io::Write as _;
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::video_open::{cancel_video_open, open_video_then};
    use crate::window_media;
    use gpui::AppContext as _;
    use hikari_ass::load_subtitle;
    use hikari_audio_core::{AudioTrack, MediaProbe};
    use hikari_fonts_ui::{FallbackFontService, FontCatalogsEntity};
    use hikari_panel_video::{VideoPanelRegistration, video_panel_in};
    use hikari_seams::{
        ServiceError, SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus,
        SubtitleRenderer, SubtitleSurface,
    };
    use hikari_settings::Defaults;
    use hikari_shell::{
        LineLoop, MediaSessionHandle, PanelRegistration as _, PreviewSource, VideoChange,
        hide_from_video, register_shell_window, show_on_video,
    };
    use hikari_video::frame::{ProbedVideo, VideoProber};
    use hikari_video::sources::DummyVideoDecoder;

    struct UnusedDecoderFactory;
    impl VideoDecoderFactory for UnusedDecoderFactory {
        fn open(&self, _path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            Err(VideoDecodeError::NotOpen)
        }
    }

    struct RecordingSubtitleRenderer {
        scripts: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SubtitleRenderer for RecordingSubtitleRenderer {
        fn configure(&mut self, _cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
            Ok(())
        }
        fn add_memory_font(&mut self, _name: &str, _bytes: &Arc<[u8]>) {}
        fn clear_memory_fonts(&mut self) {}
        fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
            self.scripts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(ass_bytes.to_vec());
            Ok(())
        }
        fn render_into(
            &mut self,
            _pts_ms: i64,
            _prev_dirty: Option<SubtitleDirtyRect>,
            _surface: &mut SubtitleSurface<'_>,
        ) -> Result<SubtitleRenderStatus, ServiceError> {
            Ok(SubtitleRenderStatus::Empty { cleared_rect: None })
        }
    }

    struct RecordingSubtitleFactory {
        scripts: Arc<Mutex<Vec<Vec<u8>>>>,
        created: Arc<AtomicUsize>,
    }

    impl SubtitleRendererFactory for RecordingSubtitleFactory {
        fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
            self.created.fetch_add(1, Ordering::Relaxed);
            Ok(Box::new(RecordingSubtitleRenderer {
                scripts: Arc::clone(&self.scripts),
            }))
        }
    }

    #[gpui::test]
    fn next_subtitle_renderer_goes_round_the_installed_ones(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            hikari_shell::install_shell_globals(cx);
            let settings = cx.new(|_| hikari_shell::SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            register_app_video_commands(cx);
            let next = |cx: &mut App| {
                let null = serde_json::Value::Null;
                CommandRegistry::dispatch_global(NEXT_SUBTITLE_RENDERER, &null, None, cx)
                    .map(|_| requested_subtitle_provider(cx))
            };

            assert!(matches!(next(cx), Err(CommandError::Disabled { .. })));
            assert_eq!(requested_subtitle_provider(cx), "");

            let installed = [VSFILTERMOD_PROVIDER, "other_textsub"].map(str::to_owned);
            cx.set_global(SubtitleRenderers(installed.to_vec()));
            let chosen = [(); 4].map(|()| next(cx).expect("the next renderer"));
            let expected = [
                "other_textsub",
                VSFILTERMOD_PROVIDER,
                LIBASS_PROVIDER,
                "other_textsub",
            ];
            assert_eq!(chosen, expected);
        });
    }

    #[test]
    fn bounded_regular_file_read_rejects_directories_and_oversized_files() {
        let dir =
            std::env::temp_dir().join(format!("hikari-video-wiring-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");

        assert!(read_bounded_regular_file(&dir, 64).is_err());

        let small = dir.join("small.ass");
        fs::write(&small, b"hello").expect("write small");
        assert_eq!(read_bounded_regular_file(&small, 16).unwrap(), b"hello");

        let big = dir.join("big.ass");
        fs::write(&big, vec![b'a'; 32]).expect("write big");
        assert!(read_bounded_regular_file(&big, 16).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn subtitle_sync_and_cli_open_and_playback_stats_work_headless() {
        let scripts: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
        let created = Arc::new(AtomicUsize::new(0));
        let scripts_check = Arc::clone(&scripts);
        let dir = std::env::temp_dir().join(format!(
            "hikari-video-wiring-headless-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let ass_path = dir.join("sample.ass");
        fs::write(
            &ass_path,
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hello\n",
        )
        .expect("write ass");

        let ass_for_test = ass_path.clone();
        let result = hikari_test_support::run_headless(|session| async move {
            session.update(|cx| {
                hikari_shell::install_shell_globals(cx);
                let ws = cx.new(|_| hikari_shell::WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(ws.clone()));
                let shared = cx.new(|cx| {
                    let mut s = hikari_shell::SharedSessionEntity::new();
                    s.bind_workspace(&ws, cx);
                    s
                });
                cx.set_global(hikari_shell::SharedSessionHandle(shared));
                let media = cx.new(|_| hikari_shell::MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));

                install_video_wiring(
                    cx,
                    Arc::new(UnusedDecoderFactory),
                    Arc::new(RecordingSubtitleFactory {
                        scripts: Arc::clone(&scripts),
                        created: Arc::clone(&created),
                    }),
                );
                register_app_video_commands(cx);

                let lines = open_subtitle_file(&ass_for_test, cx).expect("open subtitle file");
                assert_eq!(lines, 1);

                let stats =
                    CommandRegistry::dispatch_global("VIDEO_PLAYBACK_STATS", &json!({}), None, cx)
                        .expect("dispatch VIDEO_PLAYBACK_STATS");
                assert_eq!(stats["presented_frames"], 0);
                assert!(stats["p95_ms"].as_f64().is_some_and(f64::is_finite));
            });
            Ok(())
        });
        result.expect("headless video wiring test");

        let pushed = scripts_check.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            pushed
                .iter()
                .any(|s| String::from_utf8_lossy(s).contains("Hello")),
            "expected serialized ASS bytes pushed to subtitle renderer"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    struct NamedDummyFactory;
    impl VideoDecoderFactory for NamedDummyFactory {
        fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            if path.ends_with("broken.mkv") {
                return Err(VideoDecodeError::NotOpen);
            }
            DummyVideoDecoder::from_spec("?dummy:25.000000:50:320:240:47:163:254:")
                .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>)
        }
    }

    fn install_shell_and_media(cx: &mut App) {
        hikari_shell::install_shell_globals(cx);
        let media = cx.new(|_| hikari_shell::MediaSessionEntity::new());
        cx.set_global(MediaSessionHandle(media));
    }

    fn install_video(decoders: impl VideoDecoderFactory, cx: &mut App) {
        install_video_wiring(
            cx,
            Arc::new(decoders),
            Arc::new(RecordingSubtitleFactory {
                scripts: Arc::default(),
                created: Arc::default(),
            }),
        );
    }

    fn install_tabs_with_video(
        decoders: impl VideoDecoderFactory,
        cx: &mut App,
    ) -> Entity<hikari_shell::WorkspaceEntity> {
        install_shell_and_media(cx);
        let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
        cx.set_global(WorkspaceHandle(workspace.clone()));
        crate::tab_media::install(cx);
        install_video(decoders, cx);
        crate::media_tabs::install_media_tabs(cx);
        workspace
    }

    #[gpui::test]
    fn only_the_last_video_asked_for_is_shown(cx: &mut gpui::TestAppContext) {
        let live = cx.update(|cx| {
            install_shell_and_media(cx);
            install_video(NamedDummyFactory, cx);
            live_video(cx).expect("a video source")
        });
        let shown: Rc<RefCell<Vec<&str>>> = Rc::default();
        let open = |name: &'static str, cx: &mut App| {
            let shown = Rc::clone(&shown);
            open_video_then(
                PathBuf::from(name),
                VideoAudio::KeepLoaded,
                move |_, _| shown.borrow_mut().push(name),
                cx,
            );
        };

        cx.update(|cx| {
            open("first.mkv", cx);
            open("second.mkv", cx);
        });
        cx.run_until_parked();
        assert_eq!(live.path(), Some(media_path(PathBuf::from("second.mkv"))));

        cx.update(|cx| {
            open("third.mkv", cx);
            assert_eq!(live.path(), None, "the old video closes at once");
            cancel_video_open(cx);
        });
        cx.run_until_parked();
        assert_eq!(live.path(), None, "a cancelled video isn't shown");

        cx.update(|cx| open("broken.mkv", cx));
        cx.run_until_parked();
        assert_eq!(live.path(), None);
        assert_eq!(*shown.borrow(), ["second.mkv"]);
    }

    #[gpui::test]
    fn each_tab_shows_its_own_video_where_it_was_left(cx: &mut gpui::TestAppContext) {
        let (live, workspace) = cx.update(|cx| {
            let workspace = install_tabs_with_video(NamedDummyFactory, cx);
            (live_video(cx).expect("a video source"), workspace)
        });
        let open = |path: &'static str, cx: &mut App| {
            open_video_then(PathBuf::from(path), VideoAudio::KeepLoaded, |_, _| {}, cx);
        };
        let shown = || {
            let frame = live.timing_snapshot().map(|(_, _, frame)| frame);
            live.path().zip(frame)
        };
        let show = |document, cx: &mut gpui::TestAppContext| {
            workspace.update(cx, |workspace, cx| workspace.set_active(document, cx));
            cx.run_until_parked();
        };

        cx.update(|cx| open("/v/first.mkv", cx));
        cx.run_until_parked();
        let first = workspace
            .read_with(cx, |workspace, _| workspace.active_document())
            .expect("media opened at Home gets a document");
        cx.update(|cx| crate::media_tabs::seek_shown_video(10, cx));

        let second = workspace.update(cx, |workspace, cx| workspace.create_new(cx));
        cx.run_until_parked();
        assert_eq!(shown(), None, "a new tab has no video");

        cx.update(|cx| open("/v/second.mkv", cx));
        show(first, cx);
        assert_eq!(
            shown(),
            Some((media_path(PathBuf::from("/v/first.mkv")), 10))
        );

        show(second, cx);
        assert_eq!(
            shown(),
            Some((media_path(PathBuf::from("/v/second.mkv")), 0)),
            "a tab left while its video was opening opens it again"
        );

        workspace.update(cx, |workspace, cx| workspace.close(second, cx));
        cx.run_until_parked();
        assert_eq!(
            shown(),
            Some((media_path(PathBuf::from("/v/first.mkv")), 10))
        );

        let [third, fourth] = cx.update(|cx| {
            ["/v/3.mkv", "/v/4.mkv"].map(|video| {
                let tab = workspace.update(cx, |workspace, cx| workspace.create_new(cx));
                crate::media_tabs::give_tab_video(tab, PathBuf::from(video), cx);
                tab
            })
        });
        cx.run_until_parked();
        assert_eq!(live.path(), Some(media_path(PathBuf::from("/v/4.mkv"))));
        show(third, cx);
        assert_eq!(live.path(), Some(media_path(PathBuf::from("/v/3.mkv"))));
        show(fourth, cx);
        assert_eq!(live.path(), Some(media_path(PathBuf::from("/v/4.mkv"))));
    }

    #[gpui::test]
    fn a_track_imported_into_a_tab_is_drawn_with_the_fonts_of_its_video(
        cx: &mut gpui::TestAppContext,
    ) {
        let (live, workspace) = cx.update(|cx| {
            let workspace = install_tabs_with_video(NamedDummyFactory, cx);
            let catalogs = cx.new(|cx| {
                let service = Arc::new(FallbackFontService);
                let name = format!("hikari-import-fonts-{}", std::process::id());
                let folder = std::env::temp_dir().join(name);
                FontCatalogsEntity::new(folder, service, None, None, None, cx)
            });
            cx.set_global(FontCatalogsHandle(catalogs));
            (live_video(cx).expect("a video source"), workspace)
        });
        let fonts = || {
            let fonts = live.subtitle_fonts().into_iter();
            fonts.map(|font| font.family).collect::<Vec<_>>()
        };
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let video = fixtures.join("matroska-muxed/multi.mkv");
        let tab = workspace.update(cx, |workspace, cx| workspace.create_new(cx));
        cx.update(|cx| crate::media_tabs::give_tab_video(tab, video.clone(), cx));
        cx.run_until_parked();
        let of_the_video = fonts();
        assert!(of_the_video.contains(&"a.ttf".to_owned()));

        let track = b"[Events]\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hello\n";
        let track = load_subtitle(track, "ass").expect("ASS").document;
        workspace.update(cx, |workspace, cx| {
            workspace.replace_with_unsaved(tab, SubtitleDocument::new(track), cx)
        });
        cx.run_until_parked();
        assert_eq!(fonts(), of_the_video);

        workspace.update(cx, |workspace, cx| {
            let tab = workspace.create_new(cx);
            workspace.set_track_of(tab, video, cx);
        });
        cx.run_until_parked();
        assert_eq!(fonts(), of_the_video, "a track whose video isn't open");
    }

    struct AskingFactory;
    impl VideoDecoderFactory for AskingFactory {
        fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            NamedDummyFactory.open(path)
        }
        fn prober(&self) -> Option<Arc<dyn VideoProber>> {
            Some(Arc::new(Self))
        }
    }
    impl VideoProber for AskingFactory {
        fn probe(
            &self,
            path: &Path,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<Box<dyn ProbedVideo>, VideoDecodeError> {
            let tracks = if path.ends_with("two-tracks.mkv") {
                2
            } else {
                1
            };
            Ok(Box::new(NamedTracks(MediaProbe {
                has_video: true,
                audio: vec![AudioTrack::default(); tracks],
            })))
        }
    }
    struct NamedTracks(MediaProbe);
    impl ProbedVideo for NamedTracks {
        fn tracks(&self) -> &MediaProbe {
            &self.0
        }
        fn open(
            self: Box<Self>,
            _: Option<i32>,
            _: &mut dyn FnMut(i64, i64) -> bool,
        ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            NamedDummyFactory.open(Path::new("any.mkv"))
        }
    }

    #[gpui::test]
    fn the_old_video_stays_when_the_track_question_of_a_new_one_is_dismissed(
        cx: &mut gpui::TestAppContext,
    ) {
        let live = cx.update(|cx| {
            install_tabs_with_video(AskingFactory, cx);
            live_video(cx).expect("a video source")
        });
        let old = media_path(PathBuf::from("/v/one-track.mkv"));
        for video in ["/v/one-track.mkv", "/v/two-tracks.mkv"] {
            cx.update(|cx| {
                open_video_then(PathBuf::from(video), VideoAudio::KeepLoaded, |_, _| {}, cx);
            });
            cx.run_until_parked();
            assert_eq!(live.path().as_ref(), Some(&old));
        }

        cx.update(|cx| {
            cancel_video_open(cx);
            let recorded = crate::media_tabs::shown_media(cx).map(|media| media.video.clone());
            assert_eq!(recorded, Some(old.to_string_lossy().into_owned()));
        });
        assert_eq!(live.path(), Some(old));
    }

    struct RecordingTrackFactory {
        tracks: Vec<i32>,
        opened_tracks: Arc<Mutex<Vec<Option<i32>>>>,
    }
    impl VideoDecoderFactory for RecordingTrackFactory {
        fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            NamedDummyFactory.open(path)
        }
        fn prober(&self) -> Option<Arc<dyn VideoProber>> {
            Some(Arc::new(Self {
                tracks: self.tracks.clone(),
                opened_tracks: Arc::clone(&self.opened_tracks),
            }))
        }
    }
    impl VideoProber for RecordingTrackFactory {
        fn probe(
            &self,
            _: &Path,
            _: &mut dyn FnMut() -> bool,
        ) -> Result<Box<dyn ProbedVideo>, VideoDecodeError> {
            let audio = self
                .tracks
                .iter()
                .map(|&index| AudioTrack {
                    index,
                    ..AudioTrack::default()
                })
                .collect();
            Ok(Box::new(RecordingProbed {
                probe: MediaProbe {
                    has_video: true,
                    audio,
                },
                opened_tracks: Arc::clone(&self.opened_tracks),
            }))
        }
    }
    struct RecordingProbed {
        probe: MediaProbe,
        opened_tracks: Arc<Mutex<Vec<Option<i32>>>>,
    }
    impl ProbedVideo for RecordingProbed {
        fn tracks(&self) -> &MediaProbe {
            &self.probe
        }
        fn open(
            self: Box<Self>,
            track: Option<i32>,
            _: &mut dyn FnMut(i64, i64) -> bool,
        ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            self.opened_tracks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(track);
            NamedDummyFactory.open(Path::new("any.mkv"))
        }
    }

    #[gpui::test]
    fn switching_tabs_restores_each_tabs_audio_track_without_reprompting(
        cx: &mut gpui::TestAppContext,
    ) {
        let opened_tracks: Arc<Mutex<Vec<Option<i32>>>> = Arc::default();
        let decoders = RecordingTrackFactory {
            tracks: vec![1, 2],
            opened_tracks: Arc::clone(&opened_tracks),
        };
        let workspace = cx.update(|cx| install_tabs_with_video(decoders, cx));
        let tab_a = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let tab_b = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let tab_c = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let same_video = media_path(PathBuf::from("/v/dual.mkv"));
        let same_str = same_video.to_string_lossy().into_owned();
        cx.update(|cx| {
            crate::tab_media::update_tab_media(tab_a, cx, |media| {
                media.set_video(same_str.clone());
                media.audio_track = Some(1);
                media.set_audio(same_str.clone());
            });
            crate::tab_media::update_tab_media(tab_b, cx, |media| {
                media.set_video(same_str.clone());
                media.audio_track = Some(2);
                media.set_audio(same_str.clone());
            });
        });

        let show = |doc, cx: &mut gpui::TestAppContext| {
            workspace.update(cx, |ws, cx| ws.set_active(doc, cx));
            cx.run_until_parked();
        };
        show(tab_a, cx);
        show(tab_b, cx);
        show(tab_c, cx);
        show(tab_a, cx);

        assert_eq!(
            *opened_tracks.lock().unwrap_or_else(|e| e.into_inner()),
            vec![Some(1), Some(2), Some(1)]
        );
        cx.update(|cx| {
            assert_eq!(
                crate::tab_media::tab_media(tab_a, cx).and_then(|m| m.audio_track),
                Some(1)
            );
            assert_eq!(
                crate::tab_media::tab_media(tab_b, cx).and_then(|m| m.audio_track),
                Some(2)
            );
        });

        cx.update(|cx| {
            crate::video_open::open_video_with_track_then(
                PathBuf::from("/v/dual.mkv"),
                VideoAudio::Own,
                Some(9),
                |_, _| {},
                cx,
            );
        });
        cx.run_until_parked();
        assert_eq!(
            opened_tracks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            3,
            "missing remembered track falls back to track prompt"
        );
        cx.update(|cx| {
            cancel_video_open(cx);
        });
    }

    #[gpui::test]
    fn accepting_saved_ass_association_opens_saved_audio_track_without_prompting(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir =
            std::env::temp_dir().join(format!("hikari-ass-audio-track-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let video = dir.join("ep01.mkv");
        fs::write(&video, b"video").expect("write video");
        let ass = dir.join("ep01.ass");
        fs::write(
            &ass,
            "[Script Info]\nScriptType: v4.00+\n\n[Aegisub Project Garbage]\nVideo File: ep01.mkv\nAudio File: ep01.mkv\nAudio Track: 2\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hello\n",
        )
        .expect("write ass");

        let opened_tracks: Arc<Mutex<Vec<Option<i32>>>> = Arc::default();
        let decoders = RecordingTrackFactory {
            tracks: vec![1, 2],
            opened_tracks: Arc::clone(&opened_tracks),
        };
        cx.update(|cx| {
            let workspace = install_tabs_with_video(decoders, cx);
            crate::media_association::install_media_association(cx);

            open_subtitle_file(&ass, cx).expect("open ass");
            let id = workspace.read(cx).active_document().expect("active doc");
            crate::media_tabs::follow_current_tab(cx);
            crate::media_association::offer_associations(id, cx);
            let answer = CommandRegistry::dispatch_global(
                hikari_panel_video::ANSWER_ASSOCIATION_COMMAND,
                &json!({ "answer": 0 }),
                None,
                cx,
            )
            .expect("answer association");
            assert_eq!(answer["loaded"], true);
        });
        cx.run_until_parked();

        assert_eq!(
            *opened_tracks.lock().unwrap_or_else(|e| e.into_inner()),
            vec![Some(2)]
        );
        cx.update(|cx| {
            assert_eq!(
                crate::media_tabs::shown_media(cx).and_then(|m| m.audio_track),
                Some(2)
            );
        });
        let _ = fs::remove_dir_all(&dir);
    }

    struct CountingFactory(Arc<AtomicUsize>);
    impl VideoDecoderFactory for CountingFactory {
        fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            NamedDummyFactory.open(path)
        }
    }

    #[gpui::test]
    fn a_video_is_checked_once_when_its_window_is_active_and_never_opens_again(
        cx: &mut gpui::TestAppContext,
    ) {
        let opened = Arc::new(AtomicUsize::new(0));
        let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_and_media(cx);
            let settings = cx.new(|_| hikari_shell::SettingsEntity::in_memory(Defaults::default()));
            settings.update(cx, |settings, cx| {
                for (id, value) in [
                    (ids::VIDEO_MISSING_MATRIX, SettingValue::Int(2)),
                    (ids::VIDEO_MISSING_LAYOUT_RES, SettingValue::Int(0)),
                    (
                        ids::VIDEO_UNTAGGED_MATRIX_WARNING,
                        SettingValue::Bool(false),
                    ),
                ] {
                    settings.set(id, value, cx).expect("a setting");
                }
            });
            cx.set_global(SettingsHandle(settings));
            cx.set_global(WorkspaceHandle(workspace.clone()));
            crate::window_media::install(cx);
            install_video(CountingFactory(Arc::clone(&opened)), cx);
            crate::media_tabs::install_media_tabs(cx);
        });
        let [first, second] = [0, 1].map(|_| {
            cx.add_window(|_, _| gpui::Empty)
                .update(cx, |_, window, cx| {
                    let shell = hikari_shell::register_shell_window(window, cx);
                    crate::window_media::open_window_media(shell, cx);
                    shell
                })
                .expect("open")
        });
        let activate = |window, cx: &mut gpui::TestAppContext| {
            workspace.update(cx, |workspace, cx| workspace.activate_window(window, cx));
            cx.run_until_parked();
        };
        activate(first, cx);
        let text = b"[Script Info]\nPlayResX: 320\nPlayResY: 240\n\n[Events]\n\
            Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hello\n";
        let subtitles = SubtitleDocument::new(load_subtitle(text, "ass").expect("ASS").document);
        let document = workspace.update(cx, |workspace, cx| {
            workspace.create_unsaved_in(first, subtitles, cx)
        });
        let session = workspace
            .read_with(cx, |workspace, _| workspace.session_entity(document))
            .expect("session");
        let is_set = |cx: &mut gpui::TestAppContext| {
            session.read_with(cx, |session, _| {
                session.document().script_info(b"YCbCr Matrix").is_some()
            })
        };

        cx.update(|cx| {
            open_video_then(
                PathBuf::from("/v/a.mkv"),
                VideoAudio::KeepLoaded,
                |_, _| {},
                cx,
            );
        });
        activate(second, cx);
        assert_eq!((opened.load(Ordering::Relaxed), is_set(cx)), (1, false));
        activate(first, cx);
        assert!(is_set(cx));

        session.update(cx, |session, cx| session.undo(cx));
        assert!(!is_set(cx));
        activate(second, cx);
        activate(first, cx);
        assert_eq!((opened.load(Ordering::Relaxed), is_set(cx)), (1, false));
    }

    #[gpui::test]
    fn a_resolution_answer_changes_only_the_document_and_video_it_named(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("hikari-video-bar-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        let ass = dir.join("ep01.ass");
        let text = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 480\n\n\
            [Events]\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hello\n";
        fs::write(&ass, text).expect("write ass");
        let workspace = cx.update(|cx| {
            let workspace = install_tabs_with_video(NamedDummyFactory, cx);
            window_media::install(cx);
            open_subtitle_file(&ass, cx).expect("open ass");
            workspace
        });
        let named = workspace
            .read_with(cx, |workspace, _| workspace.active_document())
            .expect("a document");
        let session = workspace
            .read_with(cx, |workspace, _| workspace.session_entity(named))
            .expect("a session");
        let width = |cx: &mut gpui::TestAppContext| {
            session.read_with(cx, |session, _| {
                let value = session.document().script_info(b"PlayResX");
                String::from_utf8_lossy(value.expect("PlayResX")).into_owned()
            })
        };
        let open = |path: &'static str, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                open_video_then(PathBuf::from(path), VideoAudio::KeepLoaded, |_, _| {}, cx);
            });
            cx.run_until_parked();
        };
        let question = |cx: &mut gpui::TestAppContext| {
            let bars = cx.update(|cx| hikari_shell::inline_bars(WindowId(0), cx));
            let bar = bars.into_iter().next()?;
            Some((bar.key, bar.actions[0].command.clone()))
        };
        let press = |command: &hikari_shell::BarCommand, cx: &mut gpui::TestAppContext| {
            let answer = cx.update(|cx| {
                CommandRegistry::dispatch_global(&command.id, &command.args, None, cx)
            });
            cx.run_until_parked();
            answer.expect("an answer")["answered"] == true
        };
        let show = |document, cx: &mut gpui::TestAppContext| {
            workspace.update(cx, |workspace, cx| workspace.set_active(document, cx));
            cx.run_until_parked();
        };

        open("/v/first.mkv", cx);
        let (_, resample_to_first) = question(cx).expect("a question");
        assert_eq!(width(cx), "640");
        open("/v/second.mkv", cx);
        assert!(!press(&resample_to_first, cx));

        let (size, resample) = question(cx).expect("a question");
        let other = workspace.update(cx, |workspace, cx| workspace.create_new(cx));
        cx.run_until_parked();
        assert_eq!(question(cx), None);
        assert!(!press(&resample, cx));
        show(named, cx);
        assert_eq!(question(cx), Some((size.clone(), resample.clone())));
        assert_eq!(width(cx), "640");

        assert!(press(&resample, cx));
        assert_eq!(width(cx), "320");
        let (next, _) = question(cx).expect("the matrix question");
        assert_ne!(next, size);
        session.update(cx, |session, cx| session.undo(cx));
        assert_eq!(width(cx), "640");
        show(other, cx);
        show(named, cx);
        assert_eq!(question(cx).expect("still the matrix question").0, next);
        let _ = fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn each_window_has_its_own_video_and_one_plays_at_a_time(cx: &mut gpui::TestAppContext) {
        let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_and_media(cx);
            cx.set_global(WorkspaceHandle(workspace.clone()));
            window_media::install(cx);
            install_video(NamedDummyFactory, cx);
        });
        let windows = [0, 1, 2].map(|_| cx.add_window(|_, _| gpui::Empty));
        let [first, second, third] = windows.map(|window| {
            let built = window.update(cx, |_, window, cx| {
                let shell = register_shell_window(window, cx);
                window_media::open_window_media(shell, cx);
                let i18n = cx.new(|_| hikari_shell::I18nEntity::bundled());
                VideoPanelRegistration.build_entry(&i18n, window, cx);
                (shell, video_panel_in(shell, cx).expect("a Video panel"))
            });
            built.expect("open")
        });
        let opened: Rc<RefCell<Vec<&str>>> = Rc::default();
        let open = |window, path: &'static str, cx: &mut gpui::TestAppContext| {
            let opened = Rc::clone(&opened);
            cx.update(|cx| {
                workspace.update(cx, |workspace, cx| workspace.activate_window(window, cx));
                let then = move |_: VideoSourceMeta, _: &mut App| opened.borrow_mut().push(path);
                open_video_then(PathBuf::from(path), VideoAudio::KeepLoaded, then, cx);
            });
        };
        let shown = |window, cx: &mut gpui::TestAppContext| {
            cx.update(|cx| for_window(window, cx, |cx| live_video(cx)?.path()).flatten())
        };

        open(first.0, "/v/first.mkv", cx);
        open(second.0, "/v/second.mkv", cx);
        cx.run_until_parked();
        open(third.0, "/v/late.mkv", cx);
        windows[2]
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert_eq!(*opened.borrow(), ["/v/first.mkv", "/v/second.mkv"]);
        for (window, path) in [(first.0, "/v/first.mkv"), (second.0, "/v/second.mkv")] {
            assert_eq!(shown(window, cx), Some(media_path(PathBuf::from(path))));
        }

        let is_playing = |cx: &mut gpui::TestAppContext| {
            [&first, &second].map(|(_, panel)| panel.read_with(cx, |panel, _| panel.is_playing()))
        };
        for (played, playing) in [(&first, [true, false]), (&second, [false, true])] {
            played
                .1
                .update(cx, |panel, cx| panel.toggle_play_pause_opt(None, cx));
            cx.run_until_parked();
            assert_eq!(is_playing(cx), playing);
        }

        let mut loops = [first.0, second.0].map(LineLoop::new);
        for (looped, looping) in [(1, [false, true]), (0, [true, false])] {
            cx.update(|cx| loops[looped].start((0, 1_000), cx));
            cx.run_until_parked();
            assert_eq!(is_playing(cx), looping);
            cx.update(|cx| assert_eq!(loops.each_ref().map(|line| line.is_looping(cx)), looping));
        }
        cx.update(|cx| loops[1].follow(None, cx));
        cx.run_until_parked();
        assert_eq!(is_playing(cx), [true, false]);

        windows[1]
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert_eq!(shown(second.0, cx), None);
        assert_eq!(
            shown(first.0, cx),
            Some(media_path(PathBuf::from("/v/first.mkv")))
        );
    }

    #[gpui::test]
    fn the_video_shows_a_line_as_it_is_typed_and_after_undo(cx: &mut gpui::TestAppContext) {
        let scripts: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
        let shown = || {
            let scripts = scripts.lock().unwrap_or_else(|e| e.into_inner());
            String::from_utf8(scripts.last().expect("script").clone()).expect("UTF-8")
        };
        let line = "Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hello";
        let document = load_subtitle(format!("[Events]\n{line}\n").as_bytes(), "ass");
        let session = cx.update(|cx| {
            hikari_shell::install_shell_globals(cx);
            let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            install_video_wiring(
                cx,
                Arc::new(UnusedDecoderFactory),
                Arc::new(RecordingSubtitleFactory {
                    scripts: Arc::clone(&scripts),
                    created: Arc::default(),
                }),
            );
            let video = DummyVideoDecoder::from_spec("?dummy:25.000000:50:320:240:47:163:254:");
            let live = live_video(cx).expect("a video source");
            live.open_decoder(Box::new(video.expect("video")), "video", Instant::now())
                .expect("open");
            let document = SubtitleDocument::new(document.expect("subtitles").document);
            workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx));
            workspace.read(cx).active_session_entity().expect("session")
        });
        cx.run_until_parked();
        assert!(shown().contains("Hello"));

        session.update(cx, |session, cx| {
            let line = session.document().lines().next().expect("line").id;
            session.edit_draft_text(line, b"Typed".to_vec(), cx)
        });
        cx.run_until_parked();
        assert!(shown().contains("Typed") && !shown().contains("Hello"));

        session.update(cx, |session, cx| {
            session.commit_draft(cx);
            session.undo(cx);
        });
        cx.run_until_parked();
        assert!(shown().contains("Hello") && !shown().contains("Typed"));
    }

    #[gpui::test]
    fn a_style_being_edited_shows_on_its_own_video_while_live_editing_is_on(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_shell::install_shell_globals(cx);
            let settings = cx.new(|_| {
                hikari_shell::SettingsEntity::in_memory(hikari_settings::Defaults::default())
            });
            cx.set_global(SettingsHandle(settings.clone()));
            let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let open = |cx: &mut App| {
                let document = DocumentSession::new_empty_ass().document().clone();
                workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx))
            };
            let (edited, other) = (open(cx), open(cx));
            let shows_draft = |id, cx: &App| {
                let session = workspace.read(cx).session(id, cx).expect("session");
                let saved = encode_ass(session.document().parts(), SaveOptions::default());
                assert!(!String::from_utf8_lossy(&saved).contains("Draft Font"));
                String::from_utf8_lossy(&shown_script(id, session, cx)).contains("Draft Font")
            };
            let session = workspace.read(cx).session(edited, cx).expect("session");
            let mut style = hikari_subtitle::decode_styles(session.document()).remove(0);
            style.fontname = b"Draft Font".to_vec();
            let editor = workspace.entity_id();
            let drafts = vec![hikari_shell::StyleDraft { row: 0, style }];
            StyleDrafts::global(cx).update(cx, |all, cx| {
                all.publish(editor, Some((edited, drafts)), cx);
            });

            assert!(shows_draft(edited, cx) && !shows_draft(other, cx));
            settings.update(cx, |settings, cx| {
                settings
                    .set(ids::VIDEO_DISABLE_LIVE_EDITING, true, cx)
                    .expect("set");
            });
            assert!(!shows_draft(edited, cx));
        });
    }

    #[gpui::test]
    fn previews_show_on_their_own_document_with_the_tool_on_top(cx: &mut gpui::TestAppContext) {
        let session = cx.update(|cx| {
            hikari_shell::install_shell_globals(cx);
            let workspace = cx.new(|_| hikari_shell::WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let media = cx.new(|_| hikari_shell::MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
            let open = |text: &str, cx: &mut App| {
                let line = format!("[Events]\nDialogue: 0,0:00:00.00,0:00:02.00,,,0,0,0,,{text}\n");
                let document = load_subtitle(line.as_bytes(), "ass")
                    .expect("subtitles")
                    .document;
                workspace.update(cx, |workspace, cx| {
                    workspace.create_unsaved(SubtitleDocument::new(document), cx)
                })
            };
            let (first, second) = (open("saved", cx), open("other", cx));
            let session = workspace.read(cx).session_entity(first).expect("session");
            (first, second, workspace, session)
        });
        let (first, second, workspace, session) = session;
        let append = |suffix: &'static str| -> VideoChange {
            Rc::new(move |document, _| {
                let mut changed = document.clone();
                let mut line = (**document.lines().next().expect("line")).clone();
                line.text.extend_from_slice(suffix.as_bytes());
                changed.replace_line(SharedLine::new(line));
                changed
            })
        };
        let shown = |id, cx: &mut gpui::TestAppContext| {
            cx.read(|cx| {
                let session = workspace.read(cx).session(id, cx).expect("session");
                let script = String::from_utf8(shown_script(id, session, cx)).expect("UTF-8");
                let line = script.lines().last().expect("line");
                line.rsplit(',').next().expect("text").to_owned()
            })
        };

        session.update(cx, |session, cx| {
            let line = session.document().lines().next().expect("line").id;
            session.edit_draft_text(line, b"typed".to_vec(), cx)
        });
        cx.update(|cx| {
            for (source, suffix) in [
                (PreviewSource::VisualTool(WindowId(0)), "+tool"),
                (PreviewSource::TrackColour(WindowId(1)), "+other window"),
                (PreviewSource::Interpolate(WindowId(0)), "+interpolate"),
                (PreviewSource::NodeEffects(WindowId(0)), "+nodes"),
            ] {
                show_on_video(source, &session, append(suffix), cx);
            }
        });
        assert_eq!(shown(first, cx), "typed+nodes+tool");
        assert_eq!(shown(second, cx), "other");

        cx.update(|cx| hide_from_video(PreviewSource::NodeEffects(WindowId(0)), cx));
        assert_eq!(shown(first, cx), "typed+interpolate+tool");
    }
}
