use std::path::PathBuf;

use gpui::{App, BorrowAppContext as _, Entity, Global, WeakEntity};
use hikari_shell::{CommandAvailability, CommandError, CommandRegistry};
use serde_json::{Value, json};

use crate::context_menu::VideoSnapshotMode;
use crate::view::{AspectChoice, VideoPanelView, ZoomPreset};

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

        reg.register_handler("GLOBAL_FULL_SCREEN_TYPESETTING", |_args, window, cx| {
            with_active_video("GLOBAL_FULL_SCREEN_TYPESETTING", cx, |view, cx| {
                let fullscreen = view.update(cx, |v, cx| {
                    v.toggle_typesetting_fullscreen(window, cx);
                    v.is_typesetting_fullscreen()
                });
                Ok(json!({ "fullscreen": fullscreen }))
            })
        });
        reg.set_checked("GLOBAL_FULL_SCREEN_TYPESETTING", |cx| {
            active_video_panel(cx).is_some_and(|v| v.read(cx).is_typesetting_fullscreen())
        });

        reg.register_handler("VIDEO_ASPECT_RATIO", |args, _window, cx| {
            with_active_video("VIDEO_ASPECT_RATIO", cx, |view, cx| {
                let choice = view.update(cx, |v, cx| {
                    let next =
                        parse_aspect_arg(args).unwrap_or_else(|| v.aspect_choice().cycle_next());
                    v.set_aspect_choice(next, cx);
                    next
                });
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
            active_video_panel(cx).is_some_and(|v| v.read(cx).render_cost_overlay().is_visible())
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
            reg.register_handler(id, move |_args, _window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let dims = view
                        .update(cx, |v, cx| v.copy_snapshot(mode, cx))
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
            reg.register_handler(id, move |args, _window, cx| {
                let Some(path) = args.get("path").and_then(Value::as_str) else {
                    return Err(CommandError::InvalidArgs("missing `path`".to_owned()));
                };
                let target = PathBuf::from(path);
                with_active_video(id, cx, |view, cx| {
                    let dims = view
                        .update(cx, |v, cx| v.save_snapshot_png(mode, &target, cx))
                        .map_err(CommandError::Execution)?;
                    Ok(json!({ "width": dims.0, "height": dims.1, "path": path }))
                })
            });
        }

        for (id, preset) in [
            ("GLOBAL_VIDEO_ZOOM_FIT", ZoomPreset::Fit),
            ("GLOBAL_VIDEO_ZOOM_50", ZoomPreset::Percent50),
            ("GLOBAL_VIDEO_ZOOM_100", ZoomPreset::Percent100),
            ("GLOBAL_VIDEO_ZOOM_200", ZoomPreset::Percent200),
        ] {
            reg.register_handler(id, move |_args, _window, cx| {
                with_active_video(id, cx, |view, cx| {
                    let zoom = view.update(cx, |v, cx| {
                        v.set_zoom_preset(preset, cx);
                        v.zoom()
                    });
                    Ok(json!({ "zoom": zoom }))
                })
            });
        }

        reg.register_handler("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS", |_args, window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS", cx, |view, cx| {
                let scale = window.map_or(1.0, |w| w.scale_factor());
                let zoom = view.update(cx, |v, cx| {
                    v.set_zoom_device_pixels(scale, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM_IN", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_IN", cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_by_step(1.0, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM_OUT", |_args, _window, cx| {
            with_active_video("GLOBAL_VIDEO_ZOOM_OUT", cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_by_step(-1.0, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });
        for id in NEEDS_VIDEO {
            let reason = (id == "GLOBAL_FULL_SCREEN_TYPESETTING")
                .then_some("main-window-open-a-video-first");
            reg.set_availability(id, move |cx| {
                if video_loaded(cx) {
                    CommandAvailability::Enabled
                } else {
                    CommandAvailability::Disabled(reason)
                }
            });
        }
    });
}

const NEEDS_VIDEO: [&str; 17] = [
    "GLOBAL_PLAY_PAUSE",
    "GLOBAL_PREVIOUS_FRAME",
    "GLOBAL_NEXT_FRAME",
    "GLOBAL_JUMP_TO",
    "VIDEO_FULL_SCREEN",
    "VIDEO_HIDE_PROGRESS_BAR",
    "VIDEO_ASPECT_RATIO",
    "GLOBAL_FULL_SCREEN_TYPESETTING",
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
