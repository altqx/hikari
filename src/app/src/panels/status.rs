use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Entity, Subscription};
use hikari_document::SubtitleFormat;
use hikari_panel_video::{VideoPanelView, video_panel_in};
use hikari_seams::Timecodes;
use hikari_settings::WindowId;
use hikari_shell::{
    AspectPair, CommandDescriptor, CommandRegistry, DocumentSessionChanged, HotkeyWindow,
    MediaSessionChanged, STATUS_BAR_TOGGLE_ITEM, SettingsHandle, SharedSessionEntity,
    StatusBarInputs, WindowDocumentChanged, WorkspaceHandle, media_session_in, shared_session,
    status_bar_in, toggle_status_bar_item_visibility,
};
use hikari_visual_tools::{SourceGeometry, script_resolution, source_aspect};

use super::keep_while_open;
use crate::tab_media::tab_media;

fn status_inputs(
    window: WindowId,
    session: Option<&Entity<SharedSessionEntity>>,
    video_panel: Option<&Entity<VideoPanelView>>,
    cx: &App,
) -> StatusBarInputs {
    let mut input = StatusBarInputs::default();
    if let Some(media) = media_session_in(window, cx) {
        let timeline = media.read(cx).timeline();
        if let Some(video) = timeline.video() {
            input.video = true;
            input.frame_width = video.width;
            input.frame_height = video.height;
            input.zoom_percent = 1.0;
            input.zoom_fit = true;
            if let Some(panel) = video_panel {
                let panel = panel.read(cx);
                let fitted = !panel.is_zoomed_or_panned();
                input.zoom_fit = fitted;
                input.zoom_percent = if fitted {
                    1.0
                } else {
                    panel.zoom_readout_percent() as f32 / 100.0
                };
                input.client_width = panel.viewport().image_rect.width.round() as i32;
            }
            let timecodes = timeline.timecodes();
            input.fps = legacy_fps(timecodes);
            input.duration_ms = match timecodes.frame_count() {
                count if count > 0 => timecodes
                    .ms_at_frame_for(count - 1, true)
                    .unwrap_or(video.duration_ms),
                _ => video.duration_ms,
            };
            let aspect = source_aspect(SourceGeometry::new(
                video.width,
                video.height,
                video.sar_num,
                video.sar_den,
            ));
            input.aspect = AspectPair {
                width: aspect.width,
                height: aspect.height,
            };
            input.video_path = timeline
                .video_path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
    }
    if let Some(session) = session.and_then(|shared| shared.read(cx).active_session()) {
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

fn timecodes_file(window: WindowId, cx: &App) -> String {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_in(window))
        .and_then(|document| tab_media(document, cx))
        .map(|media| media.timecodes.clone())
        .unwrap_or_default()
}

struct Feed {
    window: WindowId,
    session: Option<Entity<SharedSessionEntity>>,
    last: Option<(StatusBarInputs, String)>,
    video_panel: Option<Entity<VideoPanelView>>,
    video_sub: Option<Subscription>,
    document_sub: Option<Subscription>,
}

fn refresh(feed: &Rc<RefCell<Feed>>, cx: &mut App) {
    let Some(status_bar) = status_bar_in(feed.borrow().window, cx) else {
        return;
    };
    let shown = {
        let feed = feed.borrow();
        let (session, panel) = (feed.session.as_ref(), feed.video_panel.as_ref());
        let input = status_inputs(feed.window, session, panel, cx);
        (input, timecodes_file(feed.window, cx))
    };
    if feed.borrow().last.as_ref() == Some(&shown) {
        return;
    }
    feed.borrow_mut().last = Some(shown.clone());
    let (input, timecodes_file) = shown;
    status_bar.update(cx, |bar, cx| {
        bar.set_document_and_video_status(&input, &timecodes_file, cx)
    });
}

fn show_save_status(window: WindowId, cx: &mut App) {
    let Some(status_bar) = status_bar_in(window, cx) else {
        return;
    };
    let status = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
        let workspace = workspace.0.read(cx);
        workspace.save_status_ftl(workspace.active_in(window)?, cx)
    });
    status_bar.update(cx, |bar, cx| bar.set_save_status(status, cx));
}

fn follow_document(feed: &Rc<RefCell<Feed>>, cx: &mut App) {
    let window = feed.borrow().window;
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session_in(window));
    feed.borrow_mut().document_sub = session.map(|session| {
        cx.subscribe(&session, move |_, event: &DocumentSessionChanged, cx| {
            if event.diff.document || event.diff.draft {
                show_save_status(window, cx);
            }
        })
    });
    show_save_status(window, cx);
}

pub(super) fn register_toggle_item(cx: &mut App) {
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
    let panel = video_panel_in(feed.borrow().window, cx);
    if panel.as_ref().map(Entity::entity_id)
        == feed.borrow().video_panel.as_ref().map(Entity::entity_id)
    {
        return;
    }
    let sub = panel.as_ref().map(|panel| {
        let feed = Rc::downgrade(feed);
        cx.observe(panel, move |_, cx| {
            if let Some(feed) = feed.upgrade() {
                refresh(&feed, cx);
            }
        })
    });
    let mut state = feed.borrow_mut();
    state.video_panel = panel;
    state.video_sub = sub;
}

pub(super) fn follow(window: WindowId, cx: &mut App) {
    let subs = subscriptions(window, cx);
    keep_while_open(window, subs, cx);
}

fn subscriptions(window: WindowId, cx: &mut App) -> Vec<Subscription> {
    let session = shared_session(window, cx);
    let feed = Rc::new(RefCell::new(Feed {
        window,
        session: session.clone(),
        last: None,
        video_panel: None,
        video_sub: None,
        document_sub: None,
    }));
    let mut subs = Vec::new();
    if let Some(media) = media_session_in(window, cx) {
        let feed = feed.clone();
        subs.push(
            cx.subscribe(&media, move |_, event: &MediaSessionChanged, cx| {
                if event.timeline_changed {
                    follow_video_panel(&feed, cx);
                    refresh(&feed, cx);
                }
            }),
        );
    }
    if let Some(session) = session {
        let feed = feed.clone();
        subs.push(cx.subscribe(&session, move |_, diff, cx| {
            if diff.document {
                refresh(&feed, cx);
            }
        }));
    }
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        subs.push(cx.observe(&workspace, move |_, cx| show_save_status(window, cx)));
        let feed = feed.clone();
        subs.push(
            cx.subscribe(&workspace, move |_, _: &WindowDocumentChanged, cx| {
                follow_video_panel(&feed, cx);
                refresh(&feed, cx);
                follow_document(&feed, cx);
            }),
        );
    }
    {
        let feed = feed.clone();
        subs.push(cx.observe_new::<VideoPanelView>(move |_, _, cx| {
            let feed = feed.clone();
            cx.defer(move |cx| {
                follow_video_panel(&feed, cx);
                refresh(&feed, cx);
            });
        }));
    }
    follow_video_panel(&feed, cx);
    refresh(&feed, cx);
    follow_document(&feed, cx);
    subs
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Empty, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, SubtitleDocument};
    use hikari_seams::VideoMetadata;
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, I18nHandle, MediaSessionEntity, MediaSessionHandle, SettingsEntity,
        SettingsHandle, StatusBarHost, WorkspaceEntity, install_shell_globals, install_status_bar,
        note_window_panel, register_shell_window,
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
        let (workspace, bar, _subscriptions) = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let bar = cx.new(|_| StatusBarHost::new(i18n));
            install_status_bar(WindowId(0), bar.clone(), cx);
            (workspace, bar, subscriptions(WindowId(0), cx))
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
    fn each_windows_status_bar_names_its_own_video(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let session = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(session));
        });
        let windows = [0, 1].map(|_| {
            let shell = cx.add_window(|_, _| Empty).update(cx, |_, window, cx| {
                let shell = register_shell_window(window, cx);
                let i18n = cx.global::<I18nHandle>().0.clone();
                let bar = cx.new(|_| StatusBarHost::new(i18n));
                install_status_bar(shell, bar, cx);
                (shell, subscriptions(shell, cx))
            });
            shell.expect("an open window")
        });
        let names = |cx: &mut TestAppContext| {
            cx.run_until_parked();
            windows.each_ref().map(|(shell, _)| {
                cx.read(|cx| {
                    let segments = status_bar_in(*shell, cx)?.read(cx).visible_segments();
                    let name = segments.iter().find(|segment| segment.id == "video_name")?;
                    Some(name.text.to_string())
                })
            })
        };
        let open = |window: usize, file: &str, cx: &mut TestAppContext| {
            let media = cx.read(|cx| media_session_in(windows[window].0, cx));
            media.expect("its own video").update(cx, |media, cx| {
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
        };

        open(1, "second.mkv", cx);
        assert_eq!(names(cx), [None, Some("second.mkv".to_owned())]);
        open(0, "first.mkv", cx);
        assert_eq!(
            names(cx),
            ["first.mkv", "second.mkv"].map(|name| Some(name.to_owned()))
        );
    }

    #[gpui::test]
    fn status_bar_reports_true_video_duration_and_syncs_fit_and_zoom_with_video_panel(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let session = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(session));
        });
        let shell_slot = Rc::new(std::cell::Cell::new(WindowId(0)));
        let shell_out = Rc::clone(&shell_slot);
        let (panel, vcx) = cx.add_window_view(move |window, cx| {
            let shell = register_shell_window(window, cx);
            shell_out.set(shell);
            note_window_panel(&cx.entity(), window, cx);
            let i18n = cx.global::<I18nHandle>().0.clone();
            let bar = cx.new(|_| StatusBarHost::new(i18n.clone()));
            install_status_bar(shell, bar, cx);
            let mut panel = VideoPanelView::new(shell, i18n, cx);
            panel.set_dummy_video(1920, 1080, cx);
            panel
        });
        vcx.simulate_resize(gpui::size(gpui::px(672.0), gpui::px(480.0)));
        let shell = shell_slot.get();
        let _subs = vcx.update(|_, cx| subscriptions(shell, cx));

        let draw = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        let set_timeline =
            |timecodes: Timecodes, duration_ms: i64, vcx: &mut gpui::VisualTestContext| {
                vcx.update(|_, cx| {
                    let media = media_session_in(shell, cx).expect("media session");
                    media.update(cx, |media, cx| {
                        let video = VideoMetadata {
                            width: 1920,
                            height: 1080,
                            duration_ms,
                            frame_count: timecodes.frame_count(),
                            ..VideoMetadata::default()
                        };
                        media.update_timeline(
                            |timeline| {
                                timeline.set_video(
                                    Some("episode.mkv".into()),
                                    video,
                                    timecodes,
                                    Vec::new(),
                                );
                            },
                            cx,
                        );
                    });
                });
                draw(vcx);
            };
        let segment = |id: &str, vcx: &mut gpui::VisualTestContext| {
            vcx.read(|cx| {
                status_bar_in(shell, cx)
                    .and_then(|bar| bar.read(cx).segment(id).map(|seg| seg.text.to_string()))
            })
        };

        set_timeline(Timecodes::cfr(24_000, 1_001, 2_160), 90_090, vcx);
        assert_eq!(
            segment("video_duration", vcx).as_deref(),
            Some("Length 00:01:30.090")
        );
        assert_eq!(panel.read_with(vcx, |p, cx| p.zoom_readout_text(cx)), "Fit");
        assert_eq!(segment("video_zoom", vcx).as_deref(), Some("Zoom Fit"));

        panel.update(vcx, |panel, cx| panel.zoom_to_percent(50.0, cx));
        draw(vcx);
        assert_eq!(
            panel.read_with(vcx, |p, cx| p.zoom_readout_text(cx)),
            "50 %"
        );
        assert_eq!(segment("video_zoom", vcx).as_deref(), Some("Zoom 50 %"));

        panel.update(vcx, |panel, cx| panel.zoom_to_percent(100.0, cx));
        draw(vcx);
        assert_eq!(
            panel.read_with(vcx, |p, cx| p.zoom_readout_text(cx)),
            "100 %"
        );
        assert_eq!(segment("video_zoom", vcx).as_deref(), Some("Zoom 100 %"));

        panel.update(vcx, |panel, cx| panel.reset_zoom_and_pan(cx));
        draw(vcx);
        assert_eq!(panel.read_with(vcx, |p, cx| p.zoom_readout_text(cx)), "Fit");
        assert_eq!(segment("video_zoom", vcx).as_deref(), Some("Zoom Fit"));

        set_timeline(
            Timecodes::vfr(vec![0, 42, 83], 1000.0 / (24_000.0 / 1_001.0)),
            0,
            vcx,
        );
        assert_eq!(
            segment("video_duration", vcx).as_deref(),
            Some("Length 00:00:00.125")
        );

        set_timeline(Timecodes::None, 5_432, vcx);
        assert_eq!(
            segment("video_duration", vcx).as_deref(),
            Some("Length 00:00:05.432")
        );
    }
}
