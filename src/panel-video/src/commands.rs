use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui::{App, BorrowAppContext as _, Entity, EntityId, Global, WeakEntity, Window};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, WorkspaceHandle, command_window,
};
use serde_json::{Value, json};

use crate::context_menu::VideoSnapshotMode;
use crate::view::{AspectChoice, VideoPanelView, ZoomPreset};

/// The [`VideoPanelView`] each shell window's commands act on.
#[derive(Default)]
pub struct VideoPanels(BTreeMap<WindowId, WeakEntity<VideoPanelView>>);

impl Global for VideoPanels {}

/// Makes `view` the [`VideoPanelView`] that `shell`'s video commands act on.
pub(crate) fn set_active_video_panel(shell: WindowId, view: &Entity<VideoPanelView>, cx: &mut App) {
    cx.default_global::<VideoPanels>()
        .0
        .insert(shell, view.downgrade());
}

pub(crate) fn clear_active_video_panel(shell: WindowId, panel: EntityId, cx: &mut App) {
    let panels = &mut cx.default_global::<VideoPanels>().0;
    if panels
        .get(&shell)
        .is_some_and(|known| known.entity_id() == panel)
    {
        panels.remove(&shell);
    }
}

/// The [`VideoPanelView`] of `shell`, if that window has one.
pub fn video_panel_in(shell: WindowId, cx: &App) -> Option<Entity<VideoPanelView>> {
    cx.try_global::<VideoPanels>()?.0.get(&shell)?.upgrade()
}

/// The [`VideoPanelView`] of the active shell window, if that window has one.
pub fn active_video_panel(cx: &App) -> Option<Entity<VideoPanelView>> {
    let shell = cx
        .try_global::<WorkspaceHandle>()
        .map_or(WindowId(0), |workspace| {
            workspace.0.read(cx).active_window()
        });
    video_panel_in(shell, cx)
}

fn panel_for(window: Option<&Window>, cx: &mut App) -> Option<Entity<VideoPanelView>> {
    video_panel_in(command_window(window, cx)?, cx)
}

fn with_video(
    id: &str,
    panel: Option<Entity<VideoPanelView>>,
    cx: &mut App,
    f: impl FnOnce(&Entity<VideoPanelView>, &mut App) -> Result<Value, CommandError>,
) -> Result<Value, CommandError> {
    let Some(view) = panel else {
        return Err(CommandError::Execution(format!(
            "command `{id}` requires a video panel"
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
            let panel = panel_for(window.as_deref(), cx);
            with_video("VIDEO_PLAY_PAUSE", panel, cx, |view, cx| {
                let playing = view.update(cx, |v, cx| {
                    v.toggle_play_pause_opt(window, cx);
                    v.is_playing()
                });
                Ok(json!({ "playing": playing }))
            })
        });

        reg.register_handler("GLOBAL_PLAY_ACTUAL_LINE", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_PLAY_ACTUAL_LINE", panel, cx, |view, cx| {
                let played = view.update(cx, |v, cx| v.play_active_line(window, cx));
                Ok(json!({ "playing": played }))
            })
        });

        reg.register_handler("VIDEO_STOP", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("VIDEO_STOP", panel, cx, |view, cx| {
                view.update(cx, |v, cx| v.stop_playback(cx));
                Ok(json!({ "playing": false }))
            })
        });

        reg.register_handler("GLOBAL_NEXT_FRAME", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_NEXT_FRAME", panel, cx, |view, cx| {
                let frame = view.update(cx, |v, cx| {
                    v.step_frame(1, cx);
                    v.current_frame()
                });
                Ok(json!({ "frame": frame }))
            })
        });

        reg.register_handler("GLOBAL_PREVIOUS_FRAME", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_PREVIOUS_FRAME", panel, cx, |view, cx| {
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
            reg.register_handler(id, move |_args, window, cx| {
                let panel = panel_for(window.as_deref(), cx);
                with_video(id, panel, cx, |view, cx| {
                    let frame = view.update(cx, |v, cx| {
                        v.seek_delta_ms(delta_ms, cx);
                        v.current_frame()
                    });
                    Ok(json!({ "frame": frame }))
                })
            });
        }

        reg.register_handler("VIDEO_FULL_SCREEN", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("VIDEO_FULL_SCREEN", panel, cx, |view, cx| {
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

        reg.register_handler("VIDEO_FULLSCREEN_BAR", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("VIDEO_FULLSCREEN_BAR", panel, cx, |view, cx| {
                let mode = view.update(cx, |v, cx| v.cycle_fullscreen_bar_mode(cx));
                Ok(json!({ "mode": mode as i64 }))
            })
        });

        reg.register_handler("VIDEO_HIDE_PROGRESS_BAR", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("VIDEO_HIDE_PROGRESS_BAR", panel, cx, |view, cx| {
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

        reg.register_handler("GLOBAL_VIDEO_ZOOM", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_VIDEO_ZOOM", panel, cx, |view, cx| {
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
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_PLAY_PAUSE", panel, cx, |view, cx| {
                let playing = view.update(cx, |v, cx| {
                    v.toggle_play_pause_opt(window, cx);
                    v.is_playing()
                });
                Ok(json!({ "playing": playing }))
            })
        });

        reg.register_handler("VIDEO_ASPECT_RATIO", |args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            let Some(choice) = parse_aspect_arg(args) else {
                return CommandRegistry::dispatch_global(
                    "video.aspect_ratio_dialog",
                    &Value::Null,
                    window,
                    cx,
                );
            };
            with_video("VIDEO_ASPECT_RATIO", panel, cx, |view, cx| {
                view.update(cx, |v, cx| v.set_aspect_choice(choice, cx));
                Ok(json!({ "aspect": choice.code() }))
            })
        });

        reg.register_handler("GLOBAL_RESET_VIDEO_ZOOM", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_RESET_VIDEO_ZOOM", panel, cx, |view, cx| {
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

        reg.register_handler("GLOBAL_JUMP_TO", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_JUMP_TO", panel, cx, |view, cx| {
                let timecode = view.update(cx, |v, cx| {
                    let _ = v.open_jump_to(cx);
                    v.timecode_text()
                });
                Ok(json!({ "timecode": timecode }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_RENDER_COST", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_VIDEO_RENDER_COST", panel, cx, |view, cx| {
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
            reg.register_handler(id, move |_args, window, cx| {
                let panel = panel_for(window.as_deref(), cx);
                with_video(id, panel, cx, |view, cx| {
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
            reg.register_handler(id, move |args, window, cx| {
                let panel = panel_for(window.as_deref(), cx);
                let Some(path) = args.get("path").and_then(Value::as_str) else {
                    return Err(CommandError::InvalidArgs("missing `path`".to_owned()));
                };
                let target = PathBuf::from(path);
                with_video(id, panel, cx, |view, cx| {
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
            reg.register_handler(id, move |_args, window, cx| {
                let panel = panel_for(window.as_deref(), cx);
                with_video(id, panel, cx, |view, cx| {
                    let zoom = view.update(cx, |v, cx| {
                        v.set_zoom_preset(preset, cx);
                        v.zoom()
                    });
                    Ok(json!({ "zoom": zoom }))
                })
            });
        }

        reg.register_handler("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS", panel, cx, |view, cx| {
                let scale = window.map_or(1.0, |w| w.scale_factor());
                let zoom = view.update(cx, |v, cx| {
                    v.set_zoom_device_pixels(scale, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM_IN", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_VIDEO_ZOOM_IN", panel, cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_by_step(1.0, cx);
                    v.zoom()
                });
                Ok(json!({ "zoom": zoom }))
            })
        });

        reg.register_handler("GLOBAL_VIDEO_ZOOM_OUT", |_args, window, cx| {
            let panel = panel_for(window.as_deref(), cx);
            with_video("GLOBAL_VIDEO_ZOOM_OUT", panel, cx, |view, cx| {
                let zoom = view.update(cx, |v, cx| {
                    v.zoom_by_step(-1.0, cx);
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
