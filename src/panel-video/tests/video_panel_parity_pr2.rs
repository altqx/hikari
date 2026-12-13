#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Entity, KeyDownEvent, Keystroke, Modifiers, TestAppContext,
    VisualTestContext,
};
use hikari_seams::Point2D;
use hikari_settings::{Defaults, SettingValue, WindowId, ids};
use hikari_shell::{
    CommandRegistry, I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, install_shell_globals,
};
use hikari_video::fullscreen::{
    FULLSCREEN_LINE_INPUT_BYTES, FullscreenBarMode, FullscreenBarPosition, FullscreenMode,
    MonitorRect,
};
use hikari_video::view_model::video_volume_gain;
use serde_json::json;

use hikari_panel_video::{
    DummyVideoFrameSource, FULLSCREEN_STRIP_BELOW_HEIGHT, FullscreenFocusTarget,
    FullscreenHostAction, FullscreenMonitorInfo, FullscreenSubtitleLine, FullscreenToast,
    VIDEO_VOLUME_MIN_STEP, VideoFrameSource, VideoFullscreenView, VideoLinePresentation,
    VideoPanelView, VideoSourceMeta, ZoomPreset, register_video_commands, register_video_panel,
};

struct TempTestDir(PathBuf);

impl TempTestDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("hikari-panel-video-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup_env(cx: &mut App) {
    install_shell_globals(cx);
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    register_video_panel(cx);
    register_video_commands(cx);
}

fn key_down(key: &str, modifiers: Modifiers) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: key.to_owned(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    }
}

fn open_fullscreen_harness(
    cx: &mut TestAppContext,
) -> (
    Entity<VideoPanelView>,
    Entity<VideoFullscreenView>,
    Arc<DummyVideoFrameSource>,
    &mut VisualTestContext,
) {
    cx.update(setup_env);
    let mut meta = VideoSourceMeta::dummy(1280, 720);
    meta.fps = 24.0;
    meta.frame_count = 240;
    meta.path_label = String::from("/tmp/clip.mkv");
    let source = Arc::new(DummyVideoFrameSource::with_meta(meta));
    let panel = cx.update(|cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        cx.new(|cx| {
            let mut v = VideoPanelView::new(i18n, cx);
            v.set_frame_source(Some(Arc::clone(&source) as _), cx);
            v
        })
    });
    let panel_for_fs = panel.clone();
    let (fs, vcx) = cx.add_window_view(|_window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        VideoFullscreenView::new(i18n, panel_for_fs, cx)
    });
    let _ = vcx.refresh();
    (panel, fs, source, vcx)
}

fn sample_lines() -> Vec<FullscreenSubtitleLine> {
    vec![
        FullscreenSubtitleLine {
            id: 101,
            number: 1,
            start_ms: 0,
            end_ms: 1_000,
            style: String::from("Default"),
            actor: String::new(),
            text: String::from("first"),
            translation: None,
        },
        FullscreenSubtitleLine {
            id: 102,
            number: 2,
            start_ms: 1_000,
            end_ms: 2_000,
            style: String::from("Default"),
            actor: String::new(),
            text: String::from("second"),
            translation: None,
        },
        FullscreenSubtitleLine {
            id: 103,
            number: 3,
            start_ms: 2_000,
            end_ms: 3_000,
            style: String::from("Default"),
            actor: String::new(),
            text: String::from("third"),
            translation: None,
        },
        FullscreenSubtitleLine {
            id: 104,
            number: 4,
            start_ms: 3_000,
            end_ms: 4_000,
            style: String::from("Default"),
            actor: String::new(),
            text: String::from("fourth"),
            translation: None,
        },
    ]
}

// parity: ShellTest::videoFullscreenEnterAndLeave
#[gpui::test]
fn video_fullscreen_enter_and_leave(cx: &mut TestAppContext) {
    let (panel, fs, source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));
        fs.update(cx, |f, cx| {
            f.line_presentation_mut()
                .set_line(Some(sample_lines()[0].clone()));
            assert!(!f.is_active());
            assert!(f.toggle(0, cx));
            assert!(f.is_active());
            assert_eq!(f.monitor(), 0);
            assert!(!f.on_another_monitor());
            assert!(f.video_dock_open());
            assert_eq!(f.bar_mode(), FullscreenBarMode::Auto);
            assert!(f.strip_reserved());
            assert!(f.is_bar_shown(cx));
            assert!(f.is_hint_visible());
            assert_eq!(f.hint_text(cx), "Press Esc to exit full screen");
            assert_eq!(f.video_name(cx), "clip.mkv");
            assert!(f.is_progress_bar_visible(cx));

            let (pw, ph) = f.presenter_bounds();
            assert_eq!(pw, 1920.0);
            assert_eq!(ph, 1080.0 - FULLSCREEN_STRIP_BELOW_HEIGHT);

            let buttons = f.strip_buttons(cx);
            assert_eq!(buttons.len(), 7);
            for btn in &buttons {
                assert_eq!(btn.display_mode, 0);
                assert!(!btn.accessible_name.is_empty());
                assert!(!btn.tooltip.is_empty());
            }
            let exit = buttons.iter().find(|b| b.id == "fullscreenExit").unwrap();
            assert_eq!(
                exit.tooltip,
                "Leave full screen (Esc)\nShift+click to set a shortcut"
            );

            assert_eq!(f.line_presentation().strip_display_text(), "first");
            f.line_presentation_mut()
                .set_draft_text("{\\i1}draft\\Nnow");
            assert_eq!(
                f.line_presentation().strip_display_text(),
                "draft \u{21B5} now"
            );
            let markup = "<img src=\"http://127.0.0.1:9/x\"><b>bold</b>";
            f.line_presentation_mut().set_draft_text(markup);
            assert_eq!(f.line_presentation().strip_display_text(), markup);
            f.line_presentation_mut().discard_draft();
            assert_eq!(f.line_presentation().strip_display_text(), "first");
        });

        panel.update(cx, |v, cx| v.step_frame(12, cx));
        assert_eq!(panel.read(cx).current_frame(), 42);
        assert_eq!(source.steps(), vec![12]);

        fs.update(cx, |f, cx| {
            assert!(f.leave(cx));
            assert!(!f.is_active());
        });
        assert!(!panel.read(cx).is_fullscreen());
    });
}

// parity: ShellTest::videoMenuFullScreenOnListsEveryMonitorAndRecentHidesEmptyLists
#[gpui::test]
fn video_menu_fullscreen_on_lists_every_monitor_and_recent_hides_empty_lists(
    cx: &mut TestAppContext,
) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);
    let tmp = TempTestDir::new("recent-monitors");
    let sub_path = tmp.path().join("a.ass");
    let vid_path = tmp.path().join("a.mkv");
    std::fs::write(&sub_path, "[Script Info]\n").expect("write sub");
    std::fs::write(&vid_path, b"video").expect("write vid");
    let sub_str = sub_path.to_string_lossy().into_owned();
    let vid_str = vid_path.to_string_lossy().into_owned();

    vcx.update(|_window, cx| {
        let docked_one = panel.read(cx).context_menu_model(cx);
        assert!(!docked_one.show_fullscreen_on);
        assert!(docked_one.monitor_items.is_empty());

        fs.update(cx, |f, cx| {
            f.set_monitors(
                vec![
                    FullscreenMonitorInfo::new(
                        "DP-1",
                        MonitorRect {
                            x: 0,
                            y: 0,
                            width: 1920,
                            height: 1080,
                        },
                        1.0,
                    ),
                    FullscreenMonitorInfo::new(
                        "HDMI-1",
                        MonitorRect {
                            x: 1920,
                            y: 0,
                            width: 2560,
                            height: 1440,
                        },
                        1.5,
                    ),
                ],
                MonitorRect {
                    x: 100,
                    y: 100,
                    width: 1280,
                    height: 720,
                },
                cx,
            );
        });

        let docked_two = panel.read(cx).context_menu_model(cx);
        assert!(docked_two.show_fullscreen_on);
        assert_eq!(docked_two.monitor_items.len(), 2);
        assert_eq!(docked_two.monitor_items[0].text, "Monitor 1");
        assert_eq!(docked_two.monitor_items[1].text, "Monitor 2");
        assert!(!docked_two.monitor_items[0].checked);
        assert!(!docked_two.monitor_items[1].checked);

        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            assert_eq!(f.monitor(), 0);
            f.open_context_menu(cx);
            let fs_menu = f.context_menu_model(cx);
            assert!(fs_menu.opened);
            assert!(fs_menu.monitor_items[0].checked);
            assert!(!fs_menu.monitor_items[1].checked);

            f.set_recent_files(vec![sub_str.clone()], Vec::new(), cx);
            let m1 = f.context_menu_model(cx);
            assert!(m1.show_recent);
            assert!(m1.show_recent_subtitles_heading);
            assert!(!m1.show_recent_separator);
            assert!(!m1.show_recent_videos_heading);

            f.set_recent_files(Vec::new(), vec![vid_str.clone()], cx);
            let m2 = f.context_menu_model(cx);
            assert!(m2.show_recent);
            assert!(!m2.show_recent_subtitles_heading);
            assert!(!m2.show_recent_separator);
            assert!(m2.show_recent_videos_heading);

            f.set_recent_files(vec![sub_str.clone()], vec![vid_str.clone()], cx);
            let m3 = f.context_menu_model(cx);
            assert!(m3.show_recent);
            assert!(m3.show_recent_subtitles_heading);
            assert!(m3.show_recent_separator);
            assert!(m3.show_recent_videos_heading);

            f.set_recent_files(Vec::new(), Vec::new(), cx);
            let m4 = f.context_menu_model(cx);
            assert!(!m4.show_recent);

            f.close_context_menu(cx);
            assert!(f.leave(cx));
        });
    });
}

// parity: ShellTest::videoFullscreenContextMenuAndOpenEditor
#[gpui::test]
fn video_fullscreen_context_menu_and_open_editor(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);
    let tmp = TempTestDir::new("context-open-editor");
    let sub_path = tmp.path().join("clip.ass");
    std::fs::write(&sub_path, "[Script Info]\n").expect("write");

    vcx.update(|_window, cx| {
        fs.update(cx, |f, cx| {
            f.line_box_mut()
                .load(sample_lines(), vec![String::from("Default")]);
            f.set_recent_files(
                vec![sub_path.to_string_lossy().into_owned()],
                Vec::new(),
                cx,
            );
            assert!(f.toggle(0, cx));
            f.open_context_menu(cx);

            let menu = f.context_menu_model(cx);
            assert!(menu.opened);
            let fs_item = menu.item("videoMenuFullScreen").unwrap();
            assert_eq!(fs_item.text, "Full screen");
            assert!(fs_item.checked);
            assert_eq!(fs_item.keys_text, "Esc");
            let prog = menu.item("videoMenuProgressBar").unwrap();
            assert!(prog.visible && prog.enabled && prog.checked);
            let open_ed = menu.item("videoMenuOpenEditor").unwrap();
            assert!(open_ed.visible && open_ed.enabled);
            assert_eq!(open_ed.text, "Open editor");
            assert!(menu.item("videoMenuOpenVideo").unwrap().visible);
            assert!(menu.show_recent);
            assert!(!menu.item("videoMenuCopyCoords").unwrap().visible);

            assert!(f.is_progress_bar_visible(cx));
            f.set_progress_bar_enabled(false, cx);
            assert!(!f.is_progress_bar_visible(cx));
            assert!(
                !cx.global::<SettingsHandle>()
                    .0
                    .read(cx)
                    .boolean(ids::VIDEO_PROGRESS_BAR, WindowId(0))
            );
        });

        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));

        fs.update(cx, |f, cx| {
            f.trigger_open_editor(cx);
            assert!(!f.is_active());
            assert_eq!(f.line_box().active_line().unwrap().id, 102);
            assert_eq!(
                f.take_host_actions(),
                vec![FullscreenHostAction::OpenEditor {
                    select_visible_line: true
                }]
            );
        });
    });
}

// parity: ShellTest::videoContextMenuPicksTheFullscreenBarMode
#[gpui::test]
fn video_context_menu_picks_the_fullscreen_bar_mode(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        let docked = panel.read(cx).context_menu_model(cx);
        assert_eq!(docked.fullscreen_bar_title, "Full screen bar");
        assert_eq!(docked.fullscreen_bar_icon_role, "show-toolbar");
        assert!(!docked.show_fullscreen_bar);
        assert!(
            docked
                .fullscreen_bar_item(FullscreenBarMode::Auto)
                .unwrap()
                .checked
        );

        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            for (mode, expected_int) in [
                (FullscreenBarMode::Always, 1),
                (FullscreenBarMode::Never, 2),
                (FullscreenBarMode::Auto, 0),
                (FullscreenBarMode::Always, 1),
            ] {
                f.set_bar_mode(mode, cx);
                assert_eq!(f.bar_mode(), mode);
                assert_eq!(
                    cx.global::<SettingsHandle>()
                        .0
                        .read(cx)
                        .integer(ids::VIDEO_FULLSCREEN_BAR, WindowId(0)),
                    expected_int
                );
                let fs_menu = f.context_menu_model(cx);
                assert!(fs_menu.show_fullscreen_bar);
                for check_mode in [
                    FullscreenBarMode::Auto,
                    FullscreenBarMode::Always,
                    FullscreenBarMode::Never,
                ] {
                    assert_eq!(
                        fs_menu.fullscreen_bar_item(check_mode).unwrap().checked,
                        check_mode == mode
                    );
                }
            }
            assert!(f.leave(cx));
        });

        let docked_after = panel.read(cx).context_menu_model(cx);
        assert!(
            docked_after
                .fullscreen_bar_item(FullscreenBarMode::Always)
                .unwrap()
                .checked
        );
    });
}

// parity: ShellTest::videoFullscreenDoubleClickAndVisibleLine
#[gpui::test]
fn video_fullscreen_double_click_and_visible_line(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        fs.update(cx, |f, cx| {
            f.line_box_mut()
                .load(sample_lines(), vec![String::from("Default")]);
            assert!(f.handle_double_click(Modifiers::none(), cx));
            assert!(f.is_active());
        });

        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));

        fs.update(cx, |f, cx| {
            assert!(f.handle_double_click(Modifiers::none(), cx));
            assert!(!f.is_active());
            assert_eq!(f.line_box().active_line().unwrap().id, 101);
        });

        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN,
                SettingValue::Bool(true),
                cx,
            );
        });

        fs.update(cx, |f, cx| {
            f.line_box_mut().set_actor_on_active("Narrator");
            assert!(f.handle_double_click(Modifiers::none(), cx));
            assert!(f.is_active());
            assert!(f.handle_double_click(Modifiers::none(), cx));
            assert!(!f.is_active());
            assert_eq!(f.line_box().active_line().unwrap().id, 102);
            assert_eq!(f.line_box().lines()[0].actor, "Narrator");
            assert_eq!(
                f.take_host_actions(),
                vec![FullscreenHostAction::SelectVisibleLine {
                    commit_editor: true
                }]
            );

            assert!(!f.handle_double_click(Modifiers::shift(), cx));
            assert!(!f.is_active());

            f.line_box_mut().select_by_id(101);
            assert!(f.toggle(0, cx));
            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert!(!f.is_active());
            assert_eq!(f.line_box().active_line().unwrap().id, 101);
        });
    });
}

// parity: ShellTest::videoFullscreenBarModesAndAutoHide
#[gpui::test]
fn video_fullscreen_bar_modes_and_auto_hide(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        let t0 = Instant::now();
        fs.update(cx, |f, cx| {
            f.set_idle_interval(Duration::from_millis(300));
            assert!(f.toggle(0, cx));
            assert_eq!(f.bar_position(), FullscreenBarPosition::Below);
            assert_eq!(f.bar_mode(), FullscreenBarMode::Auto);
            assert!(f.strip_reserved());
            assert_eq!(f.strip_height(), FULLSCREEN_STRIP_BELOW_HEIGHT);

            assert!(f.on_pointer_move(Point2D::new(400.0, 200.0), false, t0, cx));
            assert!(!f.poll_idle(t0 + Duration::from_millis(600), cx));
            assert!(f.is_bar_shown(cx));
            assert!(!f.is_pointer_hidden(cx));
        });

        panel.update(cx, |v, cx| v.set_playing(true, None, cx));

        fs.update(cx, |f, cx| {
            assert!(f.poll_idle(t0 + Duration::from_millis(700), cx));
            assert!(!f.is_bar_shown(cx));
            assert!(f.is_pointer_hidden(cx));
            assert!(f.strip_reserved());

            assert!(!f.on_pointer_move(
                Point2D::new(400.0, 200.0),
                false,
                t0 + Duration::from_millis(800),
                cx,
            ));
            assert!(!f.is_bar_shown(cx));

            assert!(f.on_pointer_move(
                Point2D::new(420.0, 210.0),
                false,
                t0 + Duration::from_millis(900),
                cx,
            ));
            assert!(f.is_bar_shown(cx));
            assert!(!f.is_pointer_hidden(cx));

            f.open_context_menu(cx);
            assert!(!f.poll_idle(t0 + Duration::from_millis(1600), cx));
            assert!(f.is_bar_shown(cx));
            f.close_context_menu(cx);
            assert!(f.poll_idle(t0 + Duration::from_millis(1700), cx));
            assert!(!f.is_bar_shown(cx));
        });

        panel.update(cx, |v, cx| v.set_playing(false, None, cx));

        fs.update(cx, |f, cx| {
            f.note_playback_changed(false, t0 + Duration::from_millis(1800), cx);
            assert!(f.is_bar_shown(cx));

            assert!(f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Always);
            assert!(f.strip_reserved());
        });

        panel.update(cx, |v, cx| v.set_playing(true, None, cx));

        fs.update(cx, |f, cx| {
            assert!(f.poll_idle(Instant::now() + Duration::from_secs(5), cx));
            assert!(f.is_bar_shown(cx));
            assert!(f.is_pointer_hidden(cx));
        });

        panel.update(cx, |v, cx| v.set_playing(false, None, cx));

        fs.update(cx, |f, cx| {
            assert!(f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Never);
            assert!(!f.strip_reserved());
            assert!(!f.is_bar_shown(cx));
            assert_eq!(f.presenter_bounds().1, 1080.0);

            assert!(f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Auto);

            f.open_strip_menu(cx);
            let strip = f.strip_menu_model(cx);
            assert!(strip.opened);
            assert_eq!(strip.position_title, "Bar position");
            assert_eq!(strip.show_title, "Show bar");
            assert_eq!(strip.settings_text, "Full-screen settings\u{2026}");
            assert!(strip.position_below_checked);
            assert!(strip.mode_auto_checked);
            assert_eq!(strip.mode_auto_text, "Auto-hide");
            assert_eq!(strip.mode_never_text, "Never");

            f.set_bar_position(FullscreenBarPosition::Over, cx);
            assert_eq!(f.bar_position(), FullscreenBarPosition::Over);
            assert!(!f.strip_reserved());
            assert!(f.strip_height() < FULLSCREEN_STRIP_BELOW_HEIGHT);
            assert_eq!(f.presenter_bounds().1, 1080.0);

            f.set_bar_mode(FullscreenBarMode::Always, cx);
            f.set_bar_position(FullscreenBarPosition::Below, cx);
            f.close_strip_menu(cx);

            let before_vol = f.volume_steps(cx);
            assert!(f.wheel_volume(-1, cx));
            assert_eq!(f.volume_steps(cx), before_vol - 3);

            assert!(f.leave(cx));
            assert!(!f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Always);
        });
    });
}

// parity: ShellTest::videoFullscreenOpensInTheChosenModeAndTypesetSwitchesInPlace
#[gpui::test]
fn video_fullscreen_opens_in_the_chosen_mode_and_typeset_switches_in_place(
    cx: &mut TestAppContext,
) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));

        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            assert_eq!(f.mode(), FullscreenMode::Simple);
            assert_eq!(f.typeset_button_label(cx), "Typeset");
            assert_eq!(
                f.typeset_button_tooltip(cx),
                "Typeset: switch to full-screen typesetting \u{00B7} the frame keeps its place"
            );

            f.set_mode(FullscreenMode::Typesetting, cx);
            assert!(f.is_active());
            assert_eq!(f.mode(), FullscreenMode::Typesetting);
            assert!(!f.is_bar_shown(cx));
            assert_eq!(panel.read(cx).current_frame(), 30);

            f.set_mode(FullscreenMode::Simple, cx);
            assert_eq!(f.mode(), FullscreenMode::Simple);
            assert!(f.leave(cx));
        });

        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(ids::VIDEO_FULLSCREEN_OPENS_IN, SettingValue::Int(1), cx);
        });

        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            assert_eq!(f.mode(), FullscreenMode::Typesetting);
            assert!(f.leave(cx));
        });

        settings.update(cx, |s, cx| {
            let _ = s.set(ids::VIDEO_FULLSCREEN_OPENS_IN, SettingValue::Int(0), cx);
        });

        fs.update(cx, |f, cx| {
            assert!(f.toggle_typesetting(cx));
            assert!(f.is_active());
            assert_eq!(f.mode(), FullscreenMode::Typesetting);
            assert!(f.toggle_typesetting(cx));
            assert!(!f.is_active());
        });

        let res = CommandRegistry::dispatch_global(
            "GLOBAL_FULL_SCREEN_TYPESETTING",
            &json!({}),
            None,
            cx,
        );
        assert!(res.is_ok());
        assert!(fs.read(cx).is_active());
        assert_eq!(fs.read(cx).mode(), FullscreenMode::Typesetting);
        fs.update(cx, |f, cx| assert!(f.toggle(0, cx)));
        assert!(!fs.read(cx).is_active());
    });
}

// parity: ShellTest::videoFullscreenStripStatesAndKeyboard
#[gpui::test]
fn video_fullscreen_strip_states_and_keyboard(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));

        fs.update(cx, |f, cx| {
            f.line_presentation_mut()
                .set_line(Some(sample_lines()[0].clone()));
            assert!(f.toggle(0, cx));
            assert!(f.position_text(cx).starts_with("0:00:0"));
            assert!(f.length_text(cx).starts_with("0:00:"));
            assert!(!f.is_seeking());
            assert_eq!(f.failed_frame(), None);
            assert!(f.is_progress_bar_visible(cx));
            assert_eq!(f.leading_line_accessible_name(cx), "Line 1: first");

            f.line_presentation_mut().set_line(None);
            assert_eq!(f.leading_line_accessible_name(cx), "No line at this time");
        });

        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(
                ids::VIDEO_FULLSCREEN_OVERLAYS,
                SettingValue::Bool(false),
                cx,
            );
        });
        assert!(!fs.read(cx).is_progress_bar_visible(cx));

        fs.update(cx, |f, cx| {
            assert!(f.handle_key_down(&key_down("right", Modifiers::none()), None, cx));
            assert_eq!(panel.read(cx).current_frame(), 31);
            assert!(f.handle_key_down(&key_down("left", Modifiers::none()), None, cx));
            assert_eq!(panel.read(cx).current_frame(), 30);

            assert_eq!(f.focus_target(), FullscreenFocusTarget::Keys);
            assert!(f.handle_key_down(&key_down("f6", Modifiers::none()), None, cx));
            assert_eq!(f.focus_target(), FullscreenFocusTarget::LeadingLine);
            assert!(f.handle_key_down(&key_down("f6", Modifiers::none()), None, cx));
            assert_eq!(f.focus_target(), FullscreenFocusTarget::PreviousFrame);
            assert!(f.handle_key_down(&key_down("f6", Modifiers::none()), None, cx));
            assert_eq!(f.focus_target(), FullscreenFocusTarget::Typeset);
            assert!(f.handle_key_down(&key_down("f6", Modifiers::none()), None, cx));
            assert_eq!(f.focus_target(), FullscreenFocusTarget::Keys);
            assert!(f.handle_key_down(&key_down("f6", Modifiers::shift()), None, cx));
            assert_eq!(f.focus_target(), FullscreenFocusTarget::Typeset);

            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert!(f.is_active());
            assert_eq!(f.focus_target(), FullscreenFocusTarget::Keys);

            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert!(!f.is_active());
        });
    });
}

// parity: ShellTest::fullScreenStripJumpsToAndShowsTheZoom
#[gpui::test]
fn fullscreen_strip_jumps_to_and_shows_the_zoom(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));
        fs.update(cx, |f, cx| assert!(f.toggle(0, cx)));

        assert_eq!(panel.read(cx).zoom_readout_text(cx), "Fit");
        let res = CommandRegistry::dispatch_global("GLOBAL_JUMP_TO", &json!({}), None, cx);
        assert!(res.is_ok());
        assert!(panel.read(cx).jump_to_state().is_visible());
        assert!(panel.read(cx).jump_to_state().has_focus());
        assert!(fs.read(cx).is_bar_shown(cx));

        panel.update(cx, |v, cx| v.type_jump_to("+2f", cx));
        fs.update(cx, |f, cx| {
            assert!(f.handle_key_down(&key_down("enter", Modifiers::none()), None, cx));
        });
        assert_eq!(panel.read(cx).current_frame(), 32);
        assert!(!panel.read(cx).jump_to_state().is_visible());

        panel.update(cx, |v, cx| v.set_zoom_preset(ZoomPreset::Percent200, cx));
        assert_eq!(panel.read(cx).zoom_readout_text(cx), "200 %");

        fs.update(cx, |f, cx| assert!(f.leave(cx)));
    });
}

// parity: ShellTest::videoTextIsWhatTheVideoShows
#[gpui::test]
fn video_text_is_what_the_video_shows(_cx: &mut TestAppContext) {
    let mut pres = VideoLinePresentation::default();
    pres.translation_mode = true;
    pres.disable_live_editing = false;
    let line0 = FullscreenSubtitleLine {
        id: 1,
        number: 1,
        start_ms: 1_000,
        end_ms: 2_000,
        style: String::from("Default"),
        actor: String::new(),
        text: String::from("orig one"),
        translation: Some(String::from("tl two")),
    };
    let line1 = FullscreenSubtitleLine {
        id: 2,
        number: 2,
        start_ms: 3_000,
        end_ms: 4_000,
        style: String::from("Default"),
        actor: String::new(),
        text: String::from("untranslated three"),
        translation: None,
    };

    pres.set_line(Some(line0));
    assert_eq!(pres.video_text(), "tl two");
    pres.set_draft_text("tl draft");
    assert_eq!(pres.video_text(), "tl draft");

    pres.disable_live_editing = true;
    assert_eq!(pres.video_text(), "tl two");
    let committed_times = pres.video_times();
    assert_eq!(committed_times, "0:00:01.00 \u{2013} 0:00:02.00");
    pres.set_draft_start_ms(1_500);
    assert_eq!(pres.video_times(), committed_times);

    pres.disable_live_editing = false;
    assert_eq!(pres.video_text(), "tl draft");
    assert_eq!(pres.video_times(), "0:00:01.50 \u{2013} 0:00:02.00");

    let huge = "a".repeat(3 * FULLSCREEN_LINE_INPUT_BYTES);
    pres.set_draft_text(huge);
    assert_eq!(pres.video_text().len(), FULLSCREEN_LINE_INPUT_BYTES);

    pres.discard_draft();
    pres.set_line(Some(line1));
    assert_eq!(pres.video_text(), "untranslated three");
}

// parity: ShellTest::videoFullscreenStripAndBarTakeTheirClicks
#[gpui::test]
fn video_fullscreen_strip_and_bar_take_their_clicks(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            let _ = s.set(ids::VIDEO_PAUSE_ON_CLICK, SettingValue::Bool(true), cx);
        });

        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            assert!(!panel.read(cx).is_playing());

            assert!(f.handle_left_click(true, None, cx));
            assert!(!panel.read(cx).is_playing());

            assert!(f.handle_left_click(false, None, cx));
            assert!(panel.read(cx).is_playing());

            assert!(f.handle_left_click(false, None, cx));
            assert!(!panel.read(cx).is_playing());
            assert!(f.leave(cx));
        });
    });
}

// parity: ShellTest::videoFullscreenToastDetailsLeaveForTheLog
#[gpui::test]
fn video_fullscreen_toast_details_leave_for_the_log(cx: &mut TestAppContext) {
    let (_panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            f.push_toast(
                FullscreenToast {
                    level: String::from("Error"),
                    title: String::from("Save"),
                    message: String::from("nt1 fullscreen notice"),
                    details: String::from("disk full"),
                },
                cx,
            );
            assert_eq!(f.toasts().len(), 1);
            assert_eq!(f.toasts()[0].message, "nt1 fullscreen notice");

            assert!(f.activate_toast_details(0, cx));
            assert!(!f.is_active());
            assert_eq!(f.take_host_actions(), vec![FullscreenHostAction::OpenLog]);
        });
    });
}

// parity: ShellTest::videoFullscreenVolumeSlider
#[gpui::test]
fn video_fullscreen_volume_slider(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            assert_eq!(f.volume_steps(cx), 0);
            assert_eq!(f.slider_volume_value(cx), 0);

            f.set_volume_steps(-40, cx);
            assert_eq!(f.volume_steps(cx), -40);
            assert_eq!(panel.read(cx).volume_steps(), -40);
            assert!((f.effective_gain(cx) - video_volume_gain(-40)).abs() < 1e-9);

            f.set_volume_steps(-10, cx);
            assert_eq!(f.slider_volume_value(cx), -10);
            assert_eq!(f.speaker_icon_role(), "volume");
            assert_eq!(
                f.speaker_tooltip(cx),
                "Mute \u{00B7} Wheel: volume \u{00B7} Right-click: output device"
            );

            f.toggle_mute(cx);
            assert!(f.is_muted());
            assert_eq!(f.effective_gain(cx), 0.0);
            assert_eq!(f.volume_steps(cx), -10);
            assert_eq!(f.slider_volume_value(cx), VIDEO_VOLUME_MIN_STEP);
            assert_eq!(f.speaker_icon_role(), "volume-muted");
            assert_eq!(f.speaker_accessible_name(cx), "Unmute");

            f.toggle_mute(cx);
            assert!(!f.is_muted());
            assert!((f.effective_gain(cx) - video_volume_gain(-10)).abs() < 1e-9);
            assert_eq!(f.slider_volume_value(cx), -10);

            f.toggle_mute(cx);
            assert!(f.is_muted());
            assert!(f.wheel_volume(1, cx));
            assert!(!f.is_muted());
            assert_eq!(f.volume_steps(cx), -7);

            f.set_volume_steps(0, cx);
            f.toggle_mute(cx);
            assert!(f.is_muted());
            f.clear_recorded_gains();
            f.set_volume_steps(-60, cx);
            assert!(!f.is_muted());
            let target_gain = video_volume_gain(-60);
            assert!(!f.recorded_gains().is_empty());
            for &g in f.recorded_gains() {
                assert!(g <= target_gain + 1e-12);
            }
            assert!((*f.recorded_gains().last().unwrap() - target_gain).abs() < 1e-12);

            f.set_volume_steps(-7, cx);
            panel.update(cx, |v, cx| v.set_zoom_preset(ZoomPreset::Percent200, cx));
            let zoom_before = panel.read(cx).zoom();
            assert!(f.wheel_volume(1, cx));
            assert_eq!(f.volume_steps(cx), -4);
            assert_eq!(panel.read(cx).zoom(), zoom_before);

            f.open_audio_menu(cx);
            let audio = f.audio_menu_model();
            assert!(audio.opened);
            assert!(f.menu_open());
            assert!(!audio.has_volume_slider);
            assert!(!audio.has_linked_volume_toggle);

            f.trigger_audio_settings(cx);
            assert!(!f.is_active());
            assert_eq!(
                f.take_host_actions(),
                vec![FullscreenHostAction::OpenSettings]
            );
        });
    });
}

// parity: ShellTest::videoFullscreenFollowsTheVideo
#[gpui::test]
fn video_fullscreen_follows_the_video(cx: &mut TestAppContext) {
    let (_panel, fs, source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        fs.update(cx, |f, cx| {
            assert!(f.toggle(0, cx));
            assert!(f.is_active());

            source.clear_video();
            f.on_video_unloaded(cx);
            assert!(!f.is_active());

            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 64, 128, 128);
            assert!(!f.on_start_guard_mut().begin_open(false, false));
            assert!(!f.on_video_opened(cx));
            assert!(!f.is_active());

            source.clear_video();
            f.on_video_unloaded(cx);
            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 64, 128, 128);
            assert!(!f.on_start_guard_mut().begin_open(true, false));
            assert!(f.on_video_opened(cx));
            assert!(f.is_active());

            assert!(!f.handle_window_close_request(cx));
            assert!(!f.is_active());
        });
    });
}

// parity: ShellTest::videoFullscreenPresentsTheFramePendingAtTheMove
#[gpui::test]
fn video_fullscreen_presents_the_frame_pending_at_the_move(cx: &mut TestAppContext) {
    let (panel, fs, source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        panel.update(cx, |v, cx| v.seek_to_frame(30, cx));
        let frame_gen = source.current_video_frame().unwrap().generation;

        fs.update(cx, |f, cx| {
            f.mark_pending_frame(30, frame_gen);
            assert!(f.toggle(0, cx));
            assert!(f.is_active());
            assert_eq!(f.rendered_frame(), Some((30, frame_gen)));
        });
    });

    let _ = vcx.refresh();

    vcx.update(|_window, cx| {
        let stats = fs.read(cx).paint_stats();
        assert!(stats.video_paints > 0);
        assert_eq!(fs.read(cx).rendered_frame().map(|(idx, _)| idx), Some(30));
        fs.update(cx, |f, cx| assert!(f.leave(cx)));
    });
}

// parity: ShellTest::videoFullscreenLineBoxEditsStepsAndChoosesStyles
#[gpui::test]
fn video_fullscreen_line_box_edits_steps_and_chooses_styles(cx: &mut TestAppContext) {
    let (_panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        let mut lines = sample_lines();
        lines[0].text = String::from("{\\b1}first");
        let styles = vec![
            String::from("Default"),
            String::from("Sign"),
            String::from("Note"),
        ];

        fs.update(cx, |f, cx| {
            f.line_box_mut().load(lines, styles);
            assert!(f.toggle(0, cx));
            f.set_mode(FullscreenMode::Typesetting, cx);

            assert_eq!(f.line_box().field_text(), "{\\b1}first");
            assert_eq!(f.line_box_accessible_name(cx), "Line 1 text");
            assert_eq!(f.line_box().active_line().unwrap().number, 1);
            assert_eq!(f.line_box().active_line().unwrap().style, "Default");
            assert_eq!(
                f.line_box_keys_hint(cx),
                "Enter applies \u{00B7} Esc reverts"
            );

            f.focus_line_box(cx);
            f.line_box_mut().append_text("!");
            assert!(f.line_box().has_draft());
            assert!(f.handle_key_down(&key_down("enter", Modifiers::none()), None, cx));
            assert_eq!(f.line_box().lines()[0].text, "{\\b1}first!");
            assert!(!f.line_box().has_draft());

            f.line_box_mut().append_text("x");
            assert!(f.line_box().has_draft());
            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert_eq!(f.line_box().field_text(), "{\\b1}first!");
            assert!(!f.line_box().has_draft());
            assert_eq!(f.focus_target(), FullscreenFocusTarget::LineBoxText);

            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert_eq!(f.focus_target(), FullscreenFocusTarget::Keys);
            assert!(f.is_active());

            f.focus_line_box(cx);
            assert!(f.handle_key_down(&key_down("down", Modifiers::control()), None, cx));
            assert_eq!(f.line_box().active_line().unwrap().number, 2);
            assert!(f.handle_key_down(&key_down("up", Modifiers::control()), None, cx));
            assert_eq!(f.line_box().active_line().unwrap().number, 1);

            assert!(f.line_box_mut().undo());
            assert_eq!(f.line_box().lines()[0].text, "{\\b1}first");
            assert!(f.line_box_mut().redo());
            assert_eq!(f.line_box().lines()[0].text, "{\\b1}first!");

            f.line_box_mut().open_style_picker();
            f.line_box_mut().set_style_filter("si");
            assert_eq!(f.line_box().filtered_styles(), vec!["Sign"]);
            assert_eq!(
                f.line_box_mut().apply_selected_style().as_deref(),
                Some("Sign")
            );
            assert_eq!(f.line_box().lines()[0].style, "Sign");

            f.line_box_mut().set_batch(vec![0, 2]);
            assert_eq!(f.line_box().batch_count(), 2);
            f.line_box_mut().select_by_id(101);
            assert_eq!(f.line_box().style_step(1), Some((1, 103, 3)));
            f.line_box_mut().select_by_id(103);
            assert_eq!(f.line_box().style_step(1), None);
            assert_eq!(f.line_box().style_step(-1), Some((3, 101, 1)));
            f.line_box_mut().clear_batch();
            assert_eq!(f.line_box().style_step(1), Some((3, 104, 4)));
            assert_eq!(f.line_box().style_step(-1), Some((3, 102, 2)));

            f.line_box_mut().select_by_id(102);
            f.line_box_mut().set_step_mode(true);
            assert_eq!(
                f.line_box().step_foot_text("Sign").as_deref(),
                Some("Enter applies \u{201C}Sign\u{201D} to line 2 and goes to 3.")
            );
            assert!(f.line_box_mut().apply_style("Sign"));
            assert_eq!(f.line_box().lines()[1].style, "Sign");
            assert_eq!(f.line_box().active_line().unwrap().number, 3);

            f.line_box_mut().set_step_mode(false);
            assert!(f.line_box().step_foot_text("Sign").is_none());
            assert!(f.line_box_mut().apply_style("Sign"));
            assert_eq!(f.line_box().lines()[2].style, "Sign");
            assert_eq!(f.line_box().active_line().unwrap().number, 3);

            assert!(f.leave(cx));
        });
    });
}

// parity: ShellTest::videoFullscreenOnStartLastsOneOpen
#[gpui::test]
fn video_fullscreen_on_start_lasts_one_open(cx: &mut TestAppContext) {
    let (_panel, fs, source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        fs.update(cx, |f, cx| {
            source.clear_video();
            f.on_video_unloaded(cx);

            assert!(f.on_start_guard_mut().begin_open(true, true));
            assert!(f.on_start_guard().is_review_pending());
            f.on_start_guard_mut().cancel_review();
            assert!(!f.on_start_guard().is_review_pending());

            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 64, 128, 128);
            assert!(!f.on_video_opened(cx));
            assert!(!f.is_active());

            source.clear_video();
            assert!(f.on_start_guard_mut().begin_open(true, true));
            f.on_start_guard_mut().discard_review();
            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 64, 128, 128);
            assert!(f.on_video_opened(cx));
            assert!(f.is_active());
            assert!(f.leave(cx));

            source.clear_video();
            assert!(!f.on_start_guard_mut().begin_open(true, false));
            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 64, 128, 128);
            assert!(f.on_video_opened(cx));
            assert!(f.is_active());
            assert!(f.leave(cx));

            source.clear_video();
            assert!(!f.on_start_guard_mut().begin_open(false, false));
            source.set_solid_video(VideoSourceMeta::dummy(640, 360), 64, 128, 128);
            assert!(!f.on_video_opened(cx));
            assert!(!f.is_active());
        });
    });
}

// parity: video_fullscreen_workflow
#[gpui::test]
fn video_fullscreen_workflow_end_to_end(cx: &mut TestAppContext) {
    let (panel, fs, _source, vcx) = open_fullscreen_harness(cx);

    vcx.update(|_window, cx| {
        let main_rect = MonitorRect {
            x: 100,
            y: 80,
            width: 1280,
            height: 720,
        };
        let mon0 = FullscreenMonitorInfo::new(
            "DP-1",
            MonitorRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            1.0,
        );
        let mon1 = FullscreenMonitorInfo::new(
            "HDMI-1",
            MonitorRect {
                x: 1920,
                y: 0,
                width: 2560,
                height: 1440,
            },
            1.5,
        );

        assert!(panel.read(cx).frame_status_text(cx).starts_with("frame "));

        fs.update(cx, |f, cx| {
            f.set_platform_name("xcb");
            assert!(f.owned_by_main_window());
            f.set_platform_name("wayland");
            assert!(!f.owned_by_main_window());
            f.set_platform_name("xcb");

            f.set_monitors(vec![mon0.clone(), mon1.clone()], main_rect, cx);
            f.set_idle_interval(Duration::from_millis(200));

            assert!(f.toggle(0, cx));
            assert!(f.is_active());
            assert!(f.is_bar_shown(cx));

            assert!(f.handle_key_down(&key_down("space", Modifiers::none()), None, cx));
            assert!(panel.read(cx).is_playing());
            assert_eq!(
                f.strip_buttons(cx)
                    .iter()
                    .find(|b| b.id == "fullscreenPlayPause")
                    .unwrap()
                    .accessible_name,
                "Pause"
            );

            assert!(f.handle_key_down(&key_down("space", Modifiers::none()), None, cx));
            assert!(!panel.read(cx).is_playing());
            assert_eq!(
                f.strip_buttons(cx)
                    .iter()
                    .find(|b| b.id == "fullscreenPlayPause")
                    .unwrap()
                    .accessible_name,
                "Play"
            );

            let before_time = f.position_text(cx);
            assert!(f.handle_key_down(&key_down("right", Modifiers::none()), None, cx));
            assert_ne!(f.position_text(cx), before_time);

            assert!(f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Always);
            assert!(f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Never);
            assert!(!f.is_bar_shown(cx));
            assert!(f.handle_key_down(&key_down("tab", Modifiers::none()), None, cx));
            assert_eq!(f.bar_mode(), FullscreenBarMode::Auto);

            assert!(f.handle_key_down(&key_down("space", Modifiers::none()), None, cx));
            assert!(f.poll_idle(Instant::now() + Duration::from_secs(1), cx));
            assert!(!f.is_bar_shown(cx));
            assert!(f.is_pointer_hidden(cx));

            assert!(f.handle_key_down(&key_down("space", Modifiers::none()), None, cx));
            assert!(f.is_bar_shown(cx));

            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert!(!f.is_active());

            let docked = panel.read(cx).context_menu_model(cx);
            assert_eq!(
                docked
                    .monitor_items
                    .iter()
                    .map(|m| m.text.as_str())
                    .collect::<Vec<_>>(),
                vec!["Monitor 1", "Monitor 2"]
            );

            assert!(f.toggle(1, cx));
            assert_eq!(f.monitor(), 1);
            assert!(f.on_another_monitor());
            assert!(!f.video_dock_open());

            let fs_menu = f.context_menu_model(cx);
            assert!(!fs_menu.monitor_items[0].checked);
            assert!(fs_menu.monitor_items[1].checked);

            assert!(f.handle_key_down(&key_down("escape", Modifiers::none()), None, cx));
            assert!(!f.is_active());
            assert!(f.video_dock_open());

            let changes = f.transitions();
            assert_eq!(changes.len(), 4);
            assert!(changes[0].active && changes[0].monitor == 0);
            assert_eq!(changes[0].screen_name, "DP-1");
            assert_eq!(changes[0].fullscreen_geometry, mon0.rect);
            assert_eq!(changes[0].main_geometry, main_rect);
            assert!(changes[0].video_dock_open);
            assert!(!changes[1].active && changes[1].focus_item == "videoPanel");

            assert!(changes[2].active && changes[2].monitor == 1);
            assert_eq!(changes[2].screen_name, "HDMI-1");
            assert_eq!(changes[2].fullscreen_geometry, mon1.rect);
            assert_eq!(changes[2].scale_factor, 1.5);
            assert!(!changes[2].video_dock_open);
            assert!(!changes[3].active && changes[3].video_dock_open);
            assert_eq!(changes[3].focus_item, "videoPanel");
        });
    });
}
