use gpui::{App, AppContext as _, BorrowAppContext as _, Entity, Global, Task, WeakEntity, Window};
use hikari_settings::WindowId;
use hikari_shell::{CommandAvailability, CommandError, CommandRegistry, panel_in};
use serde_json::{Value, json};

use crate::snapshot::{UnsavedSnapshot, VideoSnapshotMode};
use crate::view::{AspectChoice, VideoPanelView};

/// Global weak pointer to the currently active [`VideoPanelView`] for shell command dispatch.
#[derive(Default)]
pub struct ActiveVideoPanelHandle(pub Option<WeakEntity<VideoPanelView>>);

impl Global for ActiveVideoPanelHandle {}

/// Marks `view` as the active [`VideoPanelView`] targeted by video shell commands.
pub fn set_active_video_panel(view: &Entity<VideoPanelView>, cx: &mut App) {
    cx.set_global(ActiveVideoPanelHandle(Some(view.downgrade())));
}

/// Clears [`ActiveVideoPanelHandle`] if it still points to `entity_id`.
pub(crate) fn clear_active_video_panel(entity_id: gpui::EntityId, cx: &mut App) {
    if cx.has_global::<ActiveVideoPanelHandle>() {
        cx.update_global::<ActiveVideoPanelHandle, _>(|handle, _| {
            if handle
                .0
                .as_ref()
                .is_some_and(|weak| weak.entity_id() == entity_id)
            {
                handle.0 = None;
            }
        });
    }
}

/// Returns the active [`VideoPanelView`] if one is mounted and alive.
pub fn active_video_panel(cx: &App) -> Option<Entity<VideoPanelView>> {
    cx.try_global::<ActiveVideoPanelHandle>()
        .and_then(|h| h.0.as_ref())
        .and_then(WeakEntity::upgrade)
}

/// The Video panel of the shell window `window`, shown or not.
pub fn video_panel_in(window: WindowId, cx: &App) -> Option<Entity<VideoPanelView>> {
    panel_in(window, cx)
}

fn with_active_video(
    id: &str,
    cx: &mut App,
    f: impl FnOnce(&Entity<VideoPanelView>, &mut App) -> Result<Value, CommandError>,
) -> Result<Value, CommandError> {
    let Some(view) = active_video_panel(cx) else {
        return Err(CommandError::Execution(format!(
            "command `{id}` requires an active video panel"
        )));
    };
    f(&view, cx)
}

#[derive(Default)]
struct RunningSaves(Vec<Task<()>>);

impl Global for RunningSaves {}

fn save_in_background(file: UnsavedSnapshot, cx: &mut App) {
    let save = cx.background_spawn(async move {
        if let Err(err) = file.save() {
            eprintln!("saving a snapshot failed: {err}");
        }
    });
    let saves = &mut cx.default_global::<RunningSaves>().0;
    saves.retain(|save| !save.is_ready());
    saves.push(save);
}

fn finish_running_saves(cx: &mut App) {
    for save in std::mem::take(&mut cx.default_global::<RunningSaves>().0) {
        cx.foreground_executor().block_on(save);
    }
}

/// A command from no window came from a program, which reads the file or the clipboard next.
fn waits_for_the_picture(window: Option<&Window>) -> bool {
    window.is_none()
}

fn parse_aspect_arg(args: &Value) -> Option<AspectChoice> {
    if let Some(ratio) = args.get("ratio").and_then(Value::as_f64)
        && ratio.is_finite()
        && ratio > 0.0
    {
        return Some(AspectChoice::Custom(ratio));
    }
    match args.get("aspect").and_then(Value::as_str)? {
        "auto" | "1:1" => Some(AspectChoice::Auto),
        "4:3" => Some(AspectChoice::Standard4x3),
        "16:9" => Some(AspectChoice::Wide16x9),
        "2.35:1" | "2.35" => Some(AspectChoice::Scope235),
        _ => None,
    }
}

/// Registers built-in Video transport, seek, zoom, aspect, and fullscreen commands in
/// [`CommandRegistry`].
pub fn register_video_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    crate::panel_menu::register(cx);
    cx.on_app_quit(|cx| {
        finish_running_saves(cx);
        async {}
    })
    .detach();
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("VIDEO_PLAY_PAUSE", |_args, window, cx| {
            with_active_video("VIDEO_PLAY_PAUSE", cx, |view, cx| {
                let playing = view.update(cx, |v, cx| {
                    v.toggle_play_pause_opt(window, cx);
                    v.is_playing()
                });
                Ok(json!({ "playing": playing }))
            })
        });

        reg.register_handler("GLOBAL_PLAY_ACTUAL_LINE", |_args, window, cx| {
            with_active_video("GLOBAL_PLAY_ACTUAL_LINE", cx, |view, cx| {
                let played = view.update(cx, |v, cx| v.play_active_line(window, cx));
                Ok(json!({ "playing": played }))
            })
        });

        reg.register_handler("VIDEO_STOP", |_args, _window, cx| {
            with_active_video("VIDEO_STOP", cx, |view, cx| {
                view.update(cx, |v, cx| v.stop_playback(cx));
                Ok(json!({ "playing": false }))
            })
        });

        reg.register_handler("GLOBAL_NEXT_FRAME", |_args, _window, cx| {
            with_active_video("GLOBAL_NEXT_FRAME", cx, |view, cx| {
                let frame = view.update(cx, |v, cx| {
                    v.step_frame(1, cx);
                    v.current_frame()
                });
                Ok(json!({ "frame": frame }))
            })
        });

        reg.register_handler("GLOBAL_PREVIOUS_FRAME", |_args, _window, cx| {
            with_active_video("GLOBAL_PREVIOUS_FRAME", cx, |view, cx| {
                let frame = view.update(cx, |v, cx| {
                    v.step_frame(-1, cx);
                    v.current_frame()
                });
                Ok(json!({ "frame": frame }))
            })
        });

        for (id, delta_ms) in [
            ("VIDEO_5_SECONDS_FORWARD", 5_000i64),
            ("VIDEO_5_SECONDS_BACKWARD", -5_000i64),
            ("VIDEO_MINUTE_FORWARD", 60_000i64),
            ("VIDEO_MINUTE_BACKWARD", -60_000i64),
        ] {
            reg.register_handler(id, move |_args, _window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let frame = view.update(cx, |v, cx| {
                        v.seek_delta_ms(delta_ms, cx);
                        v.current_frame()
                    });
                    Ok(json!({ "frame": frame }))
                })
            });
        }

        for (id, up) in [("VIDEO_VOLUME_PLUS", true), ("VIDEO_VOLUME_MINUS", false)] {
            reg.register_handler(id, move |_args, _window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let volume = view.update(cx, |v, cx| {
                        v.step_volume_key(up, cx);
                        v.volume_steps()
                    });
                    Ok(json!({ "volume": volume }))
                })
            });
        }

        reg.register_handler("VIDEO_FULL_SCREEN", |_args, window, cx| {
            with_active_video("VIDEO_FULL_SCREEN", cx, |view, cx| {
                let fullscreen = view.update(cx, |v, cx| {
                    v.toggle_fullscreen_in_window(window, cx);
                    v.is_fullscreen()
                });
                Ok(json!({ "fullscreen": fullscreen }))
            })
        });
        reg.set_checked("VIDEO_FULL_SCREEN", |cx| {
            active_video_panel(cx).is_some_and(|v| v.read(cx).is_fullscreen())
        });

        reg.register_handler("VIDEO_FULLSCREEN_BAR", |_args, _window, cx| {
            with_active_video("VIDEO_FULLSCREEN_BAR", cx, |view, cx| {
                let mode = view.update(cx, |v, cx| v.cycle_fullscreen_bar_mode(cx));
                Ok(json!({ "mode": mode as i64 }))
            })
        });

        reg.register_handler("VIDEO_HIDE_PROGRESS_BAR", |_args, _window, cx| {
            with_active_video("VIDEO_HIDE_PROGRESS_BAR", cx, |view, cx| {
                let visible = view.update(cx, |v, cx| {
                    v.set_progress_bar_visible(!v.progress_bar_visible(), cx);
                    v.progress_bar_visible()
                });
                Ok(json!({ "visible": visible }))
            })
        });
        reg.set_checked("VIDEO_HIDE_PROGRESS_BAR", |cx| {
            active_video_panel(cx).is_some_and(|v| v.read(cx).progress_bar_visible())
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM", cx, |view, cx| {
                let on = view.update(cx, |v, cx| {
                    v.toggle_zoom_mode(cx);
                    v.is_zoom_mode(cx)
                });
                Ok(json!({ "zoomMode": on }))
            })
        });
        reg.set_checked("GLOBAL_VIDEO_ZOOM", |cx| {
            active_video_panel(cx).is_some_and(|v| v.read(cx).is_zoom_mode(cx))
        });

        reg.register_handler("GLOBAL_PLAY_PAUSE", |_args, window, cx| {
            with_active_video("GLOBAL_PLAY_PAUSE", cx, |view, cx| {
                let playing = view.update(cx, |v, cx| {
                    v.toggle_play_pause_opt(window, cx);
                    v.is_playing()
                });
                Ok(json!({ "playing": playing }))
            })
        });

        reg.register_handler("VIDEO_ASPECT_RATIO", |args, window, cx| {
            let Some(choice) = parse_aspect_arg(args) else {
                return CommandRegistry::dispatch_global(
                    "video.aspect_ratio_dialog",
                    &Value::Null,
                    window,
                    cx,
                );
            };
            with_active_video("VIDEO_ASPECT_RATIO", cx, |view, cx| {
                view.update(cx, |v, cx| v.set_aspect_choice(choice, cx));
                Ok(json!({ "aspect": choice.code() }))
            })
        });

        reg.register_handler("GLOBAL_RESET_VIDEO_ZOOM", |_args, _window, cx| {
            with_active_video("GLOBAL_RESET_VIDEO_ZOOM", cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.reset_zoom_and_pan(cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });
        reg.set_availability("GLOBAL_RESET_VIDEO_ZOOM", |cx| {
            if active_video_panel(cx).is_some_and(|v| v.read(cx).is_zoomed_or_panned()) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });

        reg.register_handler("GLOBAL_JUMP_TO", |_args, _window, cx| {
            with_active_video("GLOBAL_JUMP_TO", cx, |view, cx| {
                let timecode = view.update(cx, |v, cx| {
                    let _ = v.open_jump_to(cx);
                    v.timecode_text()
                });
                Ok(json!({ "timecode": timecode }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_RENDER_COST", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_RENDER_COST", cx, |view, cx| {
                let visible = view.update(cx, |v, cx| v.toggle_render_cost(cx));
                Ok(json!({ "visible": visible }))
            })
        });
        reg.set_checked("GLOBAL_VIDEO_RENDER_COST", |cx| {
            active_video_panel(cx).is_some_and(|v| v.read(cx).render_cost_shown())
        });

        for (id, mode) in [
            ("VIDEO_COPY_FRAME_TO_CLIPBOARD", VideoSnapshotMode::RawVideo),
            (
                "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD",
                VideoSnapshotMode::SubbedVideo,
            ),
            (
                "VIDEO_COPY_SUBTITLES_TO_CLIPBOARD",
                VideoSnapshotMode::SubtitlesOnly,
            ),
        ] {
            reg.register_handler(id, move |_args, window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let dims = if waits_for_the_picture(window.as_deref()) {
                        view.read(cx).copy_snapshot(mode, cx)
                    } else {
                        view.update(cx, |v, cx| v.copy_snapshot_in_background(mode, cx))
                    }
                    .map_err(CommandError::Execution)?;
                    Ok(json!({ "width": dims.0, "height": dims.1 }))
                })
            });
        }

        for (id, mode) in [
            ("VIDEO_SAVE_FRAME_TO_PNG", VideoSnapshotMode::RawVideo),
            (
                "VIDEO_SAVE_SUBBED_FRAME_TO_PNG",
                VideoSnapshotMode::SubbedVideo,
            ),
            (
                "VIDEO_SAVE_SUBTITLES_TO_PNG",
                VideoSnapshotMode::SubtitlesOnly,
            ),
        ] {
            reg.register_handler(id, move |_args, window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let file = view
                        .read(cx)
                        .new_snapshot_file(mode, cx)
                        .map_err(CommandError::Execution)?;
                    let path = json!({ "path": file.path().to_string_lossy() });
                    if waits_for_the_picture(window.as_deref()) {
                        file.save().map_err(CommandError::Execution)?;
                    } else {
                        save_in_background(file, cx);
                    }
                    Ok(path)
                })
            });
        }

        reg.register_handler("GLOBAL_VIDEO_ZOOM_FIT", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_FIT", cx, |view, cx| {
                view.update(cx, |v, cx| v.reset_zoom_and_pan(cx));
                Ok(json!({ "zoom": 1.0 }))
            })
        });
        reg.set_checked("GLOBAL_VIDEO_ZOOM_FIT", |cx| {
            active_video_panel(cx).is_none_or(|v| !v.read(cx).is_zoomed_or_panned())
        });
        for (id, percent) in [
            ("GLOBAL_VIDEO_ZOOM_50", 50),
            ("GLOBAL_VIDEO_ZOOM_100", 100),
            ("GLOBAL_VIDEO_ZOOM_200", 200),
        ] {
            reg.register_handler(id, move |_args, _window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let zoom = view.update(cx, |v, cx| {
                        v.zoom_to_percent(f64::from(percent), cx);
                        v.zoom()
                    });
                    Ok(json!({ "zoom": zoom }))
                })
            });
            reg.set_checked(id, move |cx| {
                active_video_panel(cx).is_some_and(|v| v.read(cx).is_at_zoom_level(percent))
            });
        }

        reg.register_handler("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS", cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_to_device_pixels(cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM_IN", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_IN", cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_step(1, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM_OUT", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_OUT", cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_step(-1, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });
        for id in NEEDS_VIDEO {
            reg.set_availability(id, |cx| {
                if video_loaded(cx) {
                    CommandAvailability::Enabled
                } else {
                    CommandAvailability::Disabled(None)
                }
            });
        }
    });
}

const NEEDS_VIDEO: [&str; 16] = [
    "GLOBAL_PLAY_PAUSE",
    "GLOBAL_PREVIOUS_FRAME",
    "GLOBAL_NEXT_FRAME",
    "GLOBAL_JUMP_TO",
    "VIDEO_FULL_SCREEN",
    "VIDEO_HIDE_PROGRESS_BAR",
    "VIDEO_ASPECT_RATIO",
    "GLOBAL_VIDEO_ZOOM",
    "GLOBAL_VIDEO_ZOOM_FIT",
    "GLOBAL_VIDEO_ZOOM_50",
    "GLOBAL_VIDEO_ZOOM_100",
    "GLOBAL_VIDEO_ZOOM_200",
    "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
    "GLOBAL_VIDEO_ZOOM_IN",
    "GLOBAL_VIDEO_ZOOM_OUT",
    "GLOBAL_VIDEO_RENDER_COST",
];

/// Whether the active Video panel shows an open video.
pub fn video_loaded(cx: &App) -> bool {
    active_video_panel(cx).is_some_and(|v| v.read(cx).has_video(cx))
}
