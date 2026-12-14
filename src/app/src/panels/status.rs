use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Entity, Subscription};
use hikari_document::SubtitleFormat;
use hikari_panel_video::{ActiveVideoPanelHandle, VideoPanelView};
use hikari_seams::Timecodes;
use hikari_shell::{
    CommandDescriptor, CommandRegistry, HotkeyWindow, MediaSessionChanged, MediaSessionHandle,
    STATUS_BAR_TOGGLE_ITEM, SettingsHandle, SharedSessionHandle, SourceGeometry, StatusBarHandle,
    StatusBarInputs, WorkspaceHandle, source_aspect, toggle_status_bar_item_visibility,
};
use hikari_visual_tools::script_resolution;

fn status_inputs(video_panel: Option<&Entity<VideoPanelView>>, cx: &App) -> StatusBarInputs {
    let mut input = StatusBarInputs::default();
    if let Some(media) = cx.try_global::<MediaSessionHandle>() {
        let timeline = media.0.read(cx).timeline();
        if let Some(video) = timeline.video() {
            input.video = true;
            input.frame_width = video.width;
            input.frame_height = video.height;
            input.zoom_percent = 1.0;
            if let Some(panel) = video_panel {
                let panel = panel.read(cx);
                input.zoom_percent = panel.zoom() as f32;
                input.client_width = panel.viewport().image_rect.width.round() as i32;
            }
            let timecodes = timeline.timecodes();
            input.fps = legacy_fps(timecodes);
            input.duration_ms = match timecodes.frame_count() {
                count if count > 0 => timecodes.ms_at_frame(count - 1).unwrap_or(0),
                _ => video.duration_ms,
            };
            input.aspect = source_aspect(SourceGeometry {
                width: video.width,
                height: video.height,
                sar_num: video.sar_num,
                sar_den: video.sar_den,
            });
            input.video_path = timeline
                .video_path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
    }
    if let Some(shared) = cx.try_global::<SharedSessionHandle>()
        && let Some(session) = shared.0.read(cx).active_session()
    {
        let session = session.read(cx);
        input.document = true;
        input.document_key = session.session() as *const _ as usize;
        input.ass = session.parts().format == SubtitleFormat::Ass;
        let resolution = script_resolution(session.document());
        input.script_width = resolution.width;
        input.script_height = resolution.height;
    }
    input
}

fn legacy_fps(timecodes: &Timecodes) -> f32 {
    match timecodes {
        Timecodes::None => 0.0,
        Timecodes::Cfr {
            fps_num, fps_den, ..
        } => *fps_num as f32 / *fps_den as f32,
        Timecodes::Vfr { pts_ms, .. } => match (pts_ms.first(), pts_ms.last()) {
            (Some(first), Some(last)) if last > first => {
                ((pts_ms.len() - 1) as f64 * 1000.0 / (last - first) as f64) as f32
            }
            _ => 0.0,
        },
    }
}

struct Feed {
    last: Option<StatusBarInputs>,
    video_panel: Option<Entity<VideoPanelView>>,
    video_sub: Option<Subscription>,
}

fn refresh(feed: &Rc<RefCell<Feed>>, cx: &mut App) {
    let Some(status_bar) = cx.try_global::<StatusBarHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let input = status_inputs(feed.borrow().video_panel.as_ref(), cx);
    if feed.borrow().last.as_ref() == Some(&input) {
        return;
    }
    feed.borrow_mut().last = Some(input.clone());
    status_bar.update(cx, |bar, cx| {
        bar.set_document_and_video_status(&input, "", cx)
    });
}

fn sync_selection(cx: &mut App) {
    let Some(status_bar) = cx.try_global::<StatusBarHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let selected = cx
        .try_global::<SharedSessionHandle>()
        .and_then(|shared| shared.0.read(cx).active_session())
        .map_or(0, |session| session.read(cx).selection().selected.len());
    status_bar.update(cx, |bar, cx| bar.set_selection_counts(selected, 0, cx));
}

fn register_toggle_item(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        if reg.descriptor(STATUS_BAR_TOGGLE_ITEM).is_none() {
            reg.register(CommandDescriptor::custom(
                STATUS_BAR_TOGGLE_ITEM.to_owned(),
                HotkeyWindow::Global,
            ));
        }
        reg.register_handler(STATUS_BAR_TOGGLE_ITEM, |args, _, cx| {
            let key = args.get("key").and_then(|v| v.as_str()).unwrap_or_default();
            if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                toggle_status_bar_item_visibility(&settings, key, cx);
            }
            Ok(serde_json::Value::Null)
        });
    });
}

fn follow_video_panel(feed: &Rc<RefCell<Feed>>, cx: &mut App) {
    let panel = cx
        .try_global::<ActiveVideoPanelHandle>()
        .and_then(|h| h.0.as_ref())
        .and_then(|weak| weak.upgrade());
    if panel.as_ref().map(Entity::entity_id)
        == feed.borrow().video_panel.as_ref().map(Entity::entity_id)
    {
        return;
    }
    let sub = panel.as_ref().map(|panel| {
        let feed = feed.clone();
        cx.observe(panel, move |_, cx| refresh(&feed, cx))
    });
    let mut state = feed.borrow_mut();
    state.video_panel = panel;
    state.video_sub = sub;
}

pub(crate) fn install(cx: &mut App) {
    let feed = Rc::new(RefCell::new(Feed {
        last: None,
        video_panel: None,
        video_sub: None,
    }));
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        let feed = feed.clone();
        cx.subscribe(&media, move |_, event: &MediaSessionChanged, cx| {
            if event.timeline_changed {
                follow_video_panel(&feed, cx);
                refresh(&feed, cx);
            }
        })
        .detach();
    }
    if let Some(shared) = cx.try_global::<SharedSessionHandle>().map(|h| h.0.clone()) {
        let feed = feed.clone();
        cx.subscribe(&shared, move |_, diff, cx| {
            if diff.document || diff.load {
                refresh(&feed, cx);
            }
            if diff.selection || diff.document || diff.load {
                sync_selection(cx);
            }
        })
        .detach();
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        let feed = feed.clone();
        cx.subscribe(
            &workspace,
            move |_, _: &hikari_shell::ActiveDocumentChanged, cx| {
                refresh(&feed, cx);
                sync_selection(cx);
            },
        )
        .detach();
    }
    {
        let feed = feed.clone();
        cx.observe_global::<ActiveVideoPanelHandle>(move |cx| {
            follow_video_panel(&feed, cx);
            refresh(&feed, cx);
        })
        .detach();
    }
    follow_video_panel(&feed, cx);
    refresh(&feed, cx);
    sync_selection(cx);
    register_toggle_item(cx);
}
