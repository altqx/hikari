use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Entity, EntityId, Subscription};
use hikari_document::SubtitleFormat;
use hikari_panel_video::{VideoPanelView, active_video_panel};
use hikari_seams::Timecodes;
use hikari_shell::{
    CommandDescriptor, CommandRegistry, DocumentSessionChanged, HotkeyWindow, MediaSessionChanged,
    MediaSessionHandle, STATUS_BAR_TOGGLE_ITEM, SettingsHandle, SharedSessionHandle,
    SourceGeometry, StatusBarHandle, StatusBarInputs, WorkspaceHandle, source_aspect,
    toggle_status_bar_item_visibility,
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
        Timecodes::Vfr {
            default_frame_ms, ..
        } if *default_frame_ms > 0.0 => (1000.0 / default_frame_ms) as f32,
        Timecodes::Vfr { .. } => 0.0,
    }
}

struct Feed {
    last: Option<StatusBarInputs>,
    video_panel: Option<Entity<VideoPanelView>>,
    video_sub: Option<Subscription>,
    document_sub: Option<Subscription>,
    media: Option<(EntityId, Subscription)>,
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

fn show_save_status(cx: &mut App) {
    let Some(status_bar) = cx.try_global::<StatusBarHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let status = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
        let workspace = workspace.0.read(cx);
        workspace.save_status_ftl(workspace.active_document()?, cx)
    });
    status_bar.update(cx, |bar, cx| bar.set_save_status(status, cx));
}

fn follow_document(feed: &Rc<RefCell<Feed>>, cx: &mut App) {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session_entity());
    feed.borrow_mut().document_sub = session.map(|session| {
        cx.subscribe(&session, |_, event: &DocumentSessionChanged, cx| {
            if event.diff.document || event.diff.draft {
                show_save_status(cx);
            }
        })
    });
    show_save_status(cx);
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
    let panel = active_video_panel(cx);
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

fn follow_active_media(feed: &Rc<RefCell<Feed>>, cx: &mut App) {
    let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let followed = feed.borrow().media.as_ref().map(|(id, _)| *id);
    if followed == Some(media.entity_id()) {
        return;
    }
    let weak = Rc::downgrade(feed);
    let subscription = cx.subscribe(&media, move |_, event: &MediaSessionChanged, cx| {
        if event.timeline_changed
            && let Some(feed) = weak.upgrade()
        {
            follow_video_panel(&feed, cx);
            refresh(&feed, cx);
        }
    });
    feed.borrow_mut().media = Some((media.entity_id(), subscription));
}

pub(crate) fn install(cx: &mut App) {
    let feed = Rc::new(RefCell::new(Feed {
        last: None,
        video_panel: None,
        video_sub: None,
        document_sub: None,
        media: None,
    }));
    follow_active_media(&feed, cx);
    {
        let feed = feed.clone();
        cx.observe_global::<MediaSessionHandle>(move |cx| {
            follow_active_media(&feed, cx);
            follow_video_panel(&feed, cx);
            refresh(&feed, cx);
        })
        .detach();
    }
    if let Some(shared) = cx.try_global::<SharedSessionHandle>().map(|h| h.0.clone()) {
        let feed = feed.clone();
        cx.subscribe(&shared, move |_, diff, cx| {
            if diff.document || diff.load {
                refresh(&feed, cx);
            }
        })
        .detach();
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.observe(&workspace, |_, cx| show_save_status(cx))
            .detach();
        let feed = feed.clone();
        cx.subscribe(
            &workspace,
            move |_, _: &hikari_shell::ActiveDocumentChanged, cx| {
                follow_video_panel(&feed, cx);
                refresh(&feed, cx);
                follow_document(&feed, cx);
            },
        )
        .detach();
    }
    {
        let feed = feed.clone();
        cx.observe_new::<VideoPanelView>(move |_, _, cx| {
            let feed = feed.clone();
            cx.defer(move |cx| {
                follow_video_panel(&feed, cx);
                refresh(&feed, cx);
            });
        })
        .detach();
    }
    follow_video_panel(&feed, cx);
    refresh(&feed, cx);
    follow_document(&feed, cx);
    register_toggle_item(cx);
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, SubtitleDocument};
    use hikari_seams::VideoMetadata;
    use hikari_shell::{
        I18nEntity, I18nHandle, MediaSessionEntity, StatusBarHost, WorkspaceEntity,
        install_shell_globals,
    };

    use super::*;
    use crate::document_commands::save_document;

    #[gpui::test]
    fn the_save_text_goes_with_the_first_typed_letter_and_says_when_a_save_failed(
        cx: &mut TestAppContext,
    ) {
        let folder =
            std::env::temp_dir().join(format!("hikari-save-text-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let (workspace, bar) = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let bar = cx.new(|_| StatusBarHost::new(i18n));
            cx.set_global(StatusBarHandle(bar.clone()));
            install(cx);
            (workspace, bar)
        });
        let text = |cx: &TestAppContext| {
            bar.read_with(cx, |bar, _| {
                let segments = bar.visible_segments();
                let save = segments.iter().find(|segment| segment.id == "save");
                save.map(|segment| segment.text.to_string())
            })
        };
        let open = |cx: &mut TestAppContext| -> DocumentId {
            let script = b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
                MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n";
            let document = SubtitleDocument::new(load_ass(script).document);
            workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx))
        };
        let document = open(cx);
        assert_eq!(text(cx), None);

        let saved = cx.update(|cx| save_document(document, Some(folder.join("a.ass")), cx));
        saved.expect("saved");
        assert_eq!(text(cx).as_deref(), Some("Saved"));

        workspace.update(cx, |workspace, cx| {
            let session = workspace.active_session_entity().expect("a document");
            session.update(cx, |session, cx| {
                let line = session
                    .session()
                    .document()
                    .lines()
                    .next()
                    .expect("a line")
                    .id;
                session.edit_draft_text(line, b"One more".to_vec(), cx);
            });
        });
        assert_eq!(text(cx), None);

        let unwritable = folder.join(format!("{}.ass", "a".repeat(300)));
        let failed = cx.update(|cx| save_document(document, Some(unwritable), cx));
        assert!(failed.is_err());
        assert_eq!(
            text(cx).as_deref(),
            Some("Save failed; the file on disk is unchanged")
        );

        open(cx);
        assert_eq!(text(cx), None);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn the_video_named_in_the_status_bar_is_the_active_windows(cx: &mut TestAppContext) {
        let videos = [0, 1].map(|_| cx.new(|_| MediaSessionEntity::new()));
        let bar = cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            let bar = cx.new(|_| StatusBarHost::new(i18n));
            cx.set_global(StatusBarHandle(bar.clone()));
            cx.set_global(MediaSessionHandle(videos[0].clone()));
            install(cx);
            bar
        });
        let name = |cx: &TestAppContext| {
            bar.read_with(cx, |bar, _| {
                let segments = bar.visible_segments();
                let name = segments.iter().find(|segment| segment.id == "video_name");
                name.map(|segment| segment.text.to_string())
            })
        };
        let open = |window: usize, file: &str, cx: &mut TestAppContext| {
            videos[window].update(cx, |media, cx| {
                let video = VideoMetadata {
                    width: 1920,
                    height: 1080,
                    ..VideoMetadata::default()
                };
                let timecodes = Timecodes::cfr(24, 1, 48);
                media.update_timeline(
                    |timeline| {
                        timeline.set_video(Some(file.into()), video, timecodes, Vec::new());
                    },
                    cx,
                );
            });
            cx.run_until_parked();
        };
        let activate = |window: usize, cx: &mut TestAppContext| {
            cx.set_global(MediaSessionHandle(videos[window].clone()));
            cx.run_until_parked();
        };

        activate(1, cx);
        open(1, "second.mkv", cx);
        assert_eq!(name(cx).as_deref(), Some("second.mkv"));
        open(0, "first.mkv", cx);
        assert_eq!(name(cx).as_deref(), Some("second.mkv"));
        activate(0, cx);
        assert_eq!(name(cx).as_deref(), Some("first.mkv"));
    }
}
