use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use gpui::{AppContext as _, Bounds, Point, Size, TestAppContext, px};
use hikari_settings::{Defaults, SettingValue, WindowId as SettingsWindowId, ids};
use hikari_shell::{
    Desktop, DesktopEnvironment, FrameVisibility, MenuHoverMotionGuard, ScrollTarget,
    SettingsEntity, ShellPreferences, SystemColorScheme, TitleBarDarkModeBackend, TitleBarHit,
    TitleBarLayout, TitleBarRegion, TitleBarThemeCoordinator, TitleBarWindowKind,
    TitleBarWindowSpec, WheelInput, WheelScrollRouter, WindowFrameController, WindowFrameEvent,
    classify_desktop, fit_menu_origin, is_themed_title_bar, system_title_bar_by_default,
    uses_system_title_bar,
};
use hikari_theme::BuiltinTheme;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds {
        origin: Point { x: px(x), y: px(y) },
        size: Size {
            width: px(w),
            height: px(h),
        },
    }
}

fn pt(x: f32, y: f32) -> Point<gpui::Pixels> {
    Point { x: px(x), y: px(y) }
}

fn sz(w: f32, h: f32) -> Size<gpui::Pixels> {
    Size {
        width: px(w),
        height: px(h),
    }
}

// parity: ShellMenuPlacementTest::aMenuThatFitsStaysWhereItWasAsked
#[test]
fn menu_that_fits_stays_where_it_was_asked() {
    let screen = rect(0.0, 0.0, 1280.0, 720.0);
    let menu = sz(200.0, 300.0);
    assert_eq!(
        fit_menu_origin(
            screen,
            rect(100.0, 100.0, 80.0, 20.0),
            pt(100.0, 120.0),
            menu
        ),
        pt(100.0, 120.0)
    );
    let mut hover = MenuHoverMotionGuard::on_menu_shown(pt(100.0, 120.0));
    assert!(!hover.should_accept_hover(pt(100.5, 120.5)));
    assert!(hover.should_accept_hover(pt(103.0, 120.0)));
    assert!(hover.should_accept_hover(pt(100.0, 120.0)));
}

// parity: ShellMenuPlacementTest::aMenuBelowAnAnchorAtTheBottomOpensAboveIt
#[test]
fn menu_below_anchor_at_bottom_opens_above_it() {
    let screen = rect(0.0, 0.0, 1280.0, 720.0);
    let menu = sz(200.0, 300.0);
    assert_eq!(
        fit_menu_origin(
            screen,
            rect(100.0, 640.0, 400.0, 60.0),
            pt(100.0, 700.0),
            menu
        ),
        pt(100.0, 340.0)
    );
}

// parity: ShellMenuPlacementTest::aMenuAtAPointNearTheBottomEndsAtThePoint
#[test]
fn menu_at_point_near_bottom_ends_at_the_point() {
    let screen = rect(0.0, 0.0, 1280.0, 720.0);
    let menu = sz(200.0, 300.0);
    assert_eq!(
        fit_menu_origin(screen, screen, pt(50.0, 600.0), menu),
        pt(50.0, 300.0)
    );
}

// parity: ShellMenuPlacementTest::aMenuThatFitsNeitherWayStaysInsideTheScreen
#[test]
fn menu_that_fits_neither_way_stays_inside_screen() {
    let menu = sz(200.0, 300.0);
    assert_eq!(
        fit_menu_origin(
            rect(0.0, 0.0, 1280.0, 400.0),
            rect(0.0, 100.0, 80.0, 20.0),
            pt(0.0, 120.0),
            menu,
        ),
        pt(0.0, 100.0)
    );
    assert_eq!(
        fit_menu_origin(
            rect(0.0, 0.0, 1280.0, 250.0),
            rect(0.0, 100.0, 80.0, 20.0),
            pt(0.0, 120.0),
            menu,
        ),
        pt(0.0, 0.0)
    );
}

// parity: ShellMenuPlacementTest::aMenuNearTheRightEdgeMovesLeft
#[test]
fn menu_near_right_edge_moves_left() {
    let screen = rect(0.0, 0.0, 1280.0, 720.0);
    let menu = sz(200.0, 300.0);
    assert_eq!(
        fit_menu_origin(
            screen,
            rect(1200.0, 100.0, 80.0, 20.0),
            pt(1200.0, 120.0),
            menu
        ),
        pt(1080.0, 120.0)
    );
}

// parity: ShellMenuPlacementTest::aSecondMonitorUsesItsOwnGeometry
#[test]
fn second_monitor_uses_its_own_geometry() {
    let second = rect(1280.0, 0.0, 1920.0, 1080.0);
    let menu = sz(200.0, 300.0);
    assert_eq!(
        fit_menu_origin(
            second,
            rect(1300.0, 1040.0, 400.0, 40.0),
            pt(1300.0, 1080.0),
            menu,
        ),
        pt(1300.0, 740.0)
    );
    assert_eq!(
        fit_menu_origin(
            second,
            rect(1290.0, 10.0, 10.0, 10.0),
            pt(1200.0, 20.0),
            menu,
        ),
        pt(1280.0, 20.0)
    );
}

// parity: WindowFrameTests::desktopsAreTold
#[test]
fn desktops_are_classified_from_environment() {
    type DesktopCase = (
        &'static str,
        &'static str,
        &'static str,
        &'static [&'static str],
        &'static [&'static str],
        Desktop,
    );
    let cases: &[DesktopCase] = &[
        ("windows", "", "", &[], &[], Desktop::Windows),
        ("wayland", "KDE", "plasma", &[], &[], Desktop::Kde),
        ("xcb", "KDE", "plasmax11", &[], &[], Desktop::Kde),
        ("wayland", "GNOME", "gnome", &[], &[], Desktop::Gnome),
        (
            "wayland",
            "ubuntu:GNOME",
            "ubuntu",
            &[],
            &[],
            Desktop::Gnome,
        ),
        (
            "xcb",
            "GNOME-Classic:GNOME",
            "gnome-classic",
            &[],
            &[],
            Desktop::Gnome,
        ),
        ("xcb", "XFCE", "xfce", &[], &[], Desktop::Other),
        ("xcb", "", "", &[], &[], Desktop::Other),
        (
            "wayland",
            "sway",
            "sway",
            &["SWAYSOCK"],
            &[],
            Desktop::Tiling,
        ),
        ("wayland", "Hyprland", "hyprland", &[], &[], Desktop::Tiling),
        ("wayland-egl", "niri", "", &[], &[], Desktop::Tiling),
        ("xcb", "i3", "i3", &[], &[], Desktop::Tiling),
        ("xcb", "KDE", "plasma", &["I3SOCK"], &[], Desktop::Tiling),
        (
            "wayland",
            "",
            "",
            &[],
            &["wl_compositor", "hyprland_focus_grab_manager_v1"],
            Desktop::Tiling,
        ),
        (
            "wayland",
            "",
            "",
            &[],
            &["zriver_control_v1"],
            Desktop::Tiling,
        ),
        ("offscreen", "KDE", "plasma", &[], &[], Desktop::Unsupported),
        ("minimal", "", "", &[], &[], Desktop::Unsupported),
    ];

    for (platform, current, session, markers, globals, expected) in cases {
        let env = DesktopEnvironment {
            platform: (*platform).to_owned(),
            current_desktop: (*current).to_owned(),
            session_desktop: (*session).to_owned(),
            markers: markers.iter().map(|s| (*s).to_owned()).collect(),
            wayland_globals: globals.iter().map(|s| (*s).to_owned()).collect(),
        };
        assert_eq!(
            classify_desktop(&env),
            *expected,
            "{platform}/{current}/{session}"
        );
    }
}

// parity: WindowFrameTests::systemTitleBarByDesktopAndSetting
#[gpui::test]
fn system_title_bar_by_desktop_and_setting(cx: &mut TestAppContext) {
    for desktop in [Desktop::Windows, Desktop::Kde, Desktop::Gnome] {
        assert!(!system_title_bar_by_default(desktop));
        assert!(!uses_system_title_bar("auto", desktop));
        assert!(!uses_system_title_bar("", desktop));
        assert!(uses_system_title_bar("system", desktop));
        assert!(!uses_system_title_bar("custom", desktop));
    }
    for desktop in [Desktop::Tiling, Desktop::Other] {
        assert!(system_title_bar_by_default(desktop));
        assert!(uses_system_title_bar("auto", desktop));
        assert!(!uses_system_title_bar("custom", desktop));
    }
    assert!(uses_system_title_bar("custom", Desktop::Unsupported));

    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let mut prefs = ShellPreferences::default();
    cx.read(|cx| {
        prefs.sync_from_settings(settings.read(cx), SettingsWindowId(0));
    });
    assert_eq!(prefs.title_bar, "auto");
    assert!(!prefs.uses_system_title_bar());
    assert!(!prefs.uses_system_title_bar_for(Desktop::Gnome));
    assert!(prefs.uses_system_title_bar_for(Desktop::Tiling));

    let frame = cx.new(|_| WindowFrameController::new_main(Desktop::Other));
    let changes = Arc::new(Mutex::new(Vec::new()));
    let changes_clone = Arc::clone(&changes);
    let _sub = cx.update(|cx| {
        cx.subscribe(&frame, move |_entity, event: &WindowFrameEvent, _cx| {
            if let WindowFrameEvent::DesktopChanged(d) = *event {
                changes_clone.lock().unwrap().push(d);
            }
        })
    });

    frame.update(cx, |f, cx| f.set_desktop(Desktop::Gnome, cx));
    assert_eq!(changes.lock().unwrap().as_slice(), &[Desktop::Gnome]);
    frame.read_with(cx, |f, _| {
        assert!(f.custom_available());
        assert!(!f.system_title_bar_by_default());
        assert!(!f.uses_system_title_bar("auto"));
    });

    frame.update(cx, |f, cx| f.set_desktop(Desktop::Unsupported, cx));
    frame.read_with(cx, |f, _| {
        assert!(!f.custom_available());
        assert!(f.uses_system_title_bar("custom"));
    });
}

// parity: WindowFrameTests::frameIsFramelessWithTheSystemsHints
#[gpui::test]
fn frame_is_frameless_with_systems_hints(cx: &mut TestAppContext) {
    let frame = cx.new(|_| WindowFrameController::new_main(Desktop::Kde));
    frame.read_with(cx, |f, _| {
        assert!(!f.hints().frameless);
    });

    frame.update(cx, |f, cx| f.set_custom(true, cx));
    frame.read_with(cx, |f, _| {
        let hints = f.hints();
        assert!(hints.frameless);
        assert!(hints.title);
        assert!(hints.system_menu);
        assert!(hints.minimize_button);
        assert!(hints.maximize_button);
        assert!(hints.close_button);
    });

    frame.update(cx, |f, cx| f.show(cx));
    frame.update(cx, |f, cx| f.set_custom(false, cx));
    frame.read_with(cx, |f, _| {
        assert!(!f.hints().frameless);
        assert!(f.is_visible());
    });

    frame.update(cx, |f, cx| f.set_custom(true, cx));
    frame.read_with(cx, |f, _| {
        assert!(f.hints().frameless);
        assert!(f.is_visible());
    });

    frame.update(cx, |f, cx| f.toggle_maximized(cx));
    frame.read_with(cx, |f, _| {
        assert_eq!(f.visibility(), FrameVisibility::Maximized)
    });
    frame.update(cx, |f, cx| f.toggle_maximized(cx));
    frame.read_with(cx, |f, _| {
        assert_eq!(f.visibility(), FrameVisibility::Windowed)
    });
}

// parity: WindowFrameTests::windowsRestoreLeavesAWindowAsBigAsItsScreenWindowed
#[gpui::test]
fn windows_restore_leaves_screen_sized_window_windowed(cx: &mut TestAppContext) {
    let screen = rect(0.0, 0.0, 1920.0, 1080.0);
    let frame = cx.new(|_| WindowFrameController::new_main(Desktop::Windows));
    frame.update(cx, |f, cx| {
        f.set_custom(true, cx);
        f.set_geometry(screen, screen);
        f.show(cx);
    });
    frame.read_with(cx, |f, _| {
        assert_eq!(f.visibility(), FrameVisibility::Windowed)
    });

    for _ in 0..2 {
        frame.update(cx, |f, cx| f.toggle_maximized(cx));
        frame.read_with(cx, |f, _| {
            assert_eq!(f.visibility(), FrameVisibility::Maximized)
        });

        frame.update(cx, |f, cx| {
            f.apply_windows_restore(FrameVisibility::FullScreen, false, false, true, cx);
        });
        frame.read_with(cx, |f, _| {
            assert_eq!(f.visibility(), FrameVisibility::Windowed);
            assert_eq!(f.geometry(), screen);
        });
    }
}

// parity: WindowFrameTests::titleBarPartsAsTheWindowSystemIsTold
#[gpui::test]
fn title_bar_parts_report_expected_hit_regions(cx: &mut TestAppContext) {
    let layout = TitleBarLayout {
        bar: Some(TitleBarRegion::interactive(rect(0.0, 0.0, 400.0, 32.0))),
        window_menu_button: Some(TitleBarRegion::interactive(rect(0.0, 0.0, 32.0, 32.0))),
        maximize_button: Some(TitleBarRegion::interactive(rect(308.0, 0.0, 46.0, 32.0))),
        controls: vec![
            TitleBarRegion::interactive(rect(32.0, 4.0, 40.0, 24.0)),
            TitleBarRegion::hidden(rect(92.0, 4.0, 40.0, 24.0)),
            TitleBarRegion::interactive(rect(354.0, 0.0, 46.0, 32.0)),
        ],
    };

    let frame = cx.new(|_| WindowFrameController::new_main(Desktop::Windows));
    let requested = Arc::new(Mutex::new(Vec::new()));
    let requested_clone = Arc::clone(&requested);
    let _sub = cx.update(|cx| {
        cx.subscribe(&frame, move |_entity, event: &WindowFrameEvent, _cx| {
            if let WindowFrameEvent::WindowMenuRequested(point) = *event {
                requested_clone.lock().unwrap().push(point);
            }
        })
    });

    frame.update(cx, |f, _| f.set_layout(layout));
    frame.read_with(cx, |f, _| {
        assert_eq!(f.hit_at(pt(200.0, 16.0)), TitleBarHit::Client);
    });

    frame.update(cx, |f, cx| f.set_custom(true, cx));
    frame.read_with(cx, |f, _| {
        assert_eq!(f.hit_at(pt(200.0, 16.0)), TitleBarHit::Caption);
        assert_eq!(f.hit_at(pt(52.0, 16.0)), TitleBarHit::Client);
        assert_eq!(f.hit_at(pt(112.0, 16.0)), TitleBarHit::Caption);
        assert_eq!(f.hit_at(pt(330.0, 16.0)), TitleBarHit::MaximizeButton);
        assert_eq!(f.hit_at(pt(16.0, 16.0)), TitleBarHit::WindowMenuButton);
        assert_eq!(f.hit_at(pt(380.0, 16.0)), TitleBarHit::Client);
        assert_eq!(f.hit_at(pt(200.0, 100.0)), TitleBarHit::Client);
    });

    frame.update(cx, |f, cx| f.show_window_menu(pt(16.0, 32.0), cx));
    assert_eq!(requested.lock().unwrap().as_slice(), &[pt(16.0, 32.0)]);
}

// parity: WindowFrameTests::altAloneIsATap
#[gpui::test]
fn alt_alone_is_a_tap(cx: &mut TestAppContext) {
    let frame = cx.new(|_| WindowFrameController::new_main(Desktop::Windows));
    let tap_count = Arc::new(Mutex::new(0usize));
    let tap_count_clone = Arc::clone(&tap_count);
    let _sub = cx.update(|cx| {
        cx.subscribe(&frame, move |_entity, event: &WindowFrameEvent, _cx| {
            if matches!(event, WindowFrameEvent::AltTapped) {
                *tap_count_clone.lock().unwrap() += 1;
            }
        })
    });

    frame.update(cx, |f, cx| {
        f.handle_key_press(true, false, false, cx);
        assert!(f.alt_held());
        assert!(f.handle_key_release(true, false, false, cx));
        assert!(!f.alt_held());
    });
    assert_eq!(*tap_count.lock().unwrap(), 1);

    frame.update(cx, |f, cx| {
        f.handle_key_press(true, false, false, cx);
        f.handle_key_press(false, false, false, cx);
        assert!(!f.handle_key_release(true, false, false, cx));
    });
    assert_eq!(*tap_count.lock().unwrap(), 1);

    frame.update(cx, |f, cx| {
        f.handle_key_press(true, false, false, cx);
        f.handle_pointer_event();
        assert!(!f.handle_key_release(true, false, false, cx));
    });
    assert_eq!(*tap_count.lock().unwrap(), 1);

    frame.update(cx, |f, cx| {
        f.handle_key_press(true, false, false, cx);
        f.handle_shortcut_override(false);
        assert!(!f.handle_key_release(true, false, false, cx));
    });
    assert_eq!(*tap_count.lock().unwrap(), 1);

    frame.update(cx, |f, cx| {
        f.handle_key_press(false, false, false, cx);
        f.handle_key_press(true, true, false, cx);
        assert!(!f.handle_key_release(true, true, false, cx));
    });
    assert_eq!(*tap_count.lock().unwrap(), 1);

    frame.update(cx, |f, cx| {
        f.handle_key_press(true, false, false, cx);
        assert!(f.handle_key_release(true, false, false, cx));
    });
    assert_eq!(*tap_count.lock().unwrap(), 2);
}

#[derive(Default)]
struct RecordingDarkModeBackend {
    dark: Mutex<BTreeMap<u64, bool>>,
    calls: Mutex<BTreeMap<u64, usize>>,
}

impl RecordingDarkModeBackend {
    fn calls(&self, id: u64) -> usize {
        *self.calls.lock().unwrap().get(&id).unwrap_or(&0)
    }
}

impl TitleBarDarkModeBackend for RecordingDarkModeBackend {
    fn set_dark(&self, window_id: u64, dark: bool) {
        self.dark.lock().unwrap().insert(window_id, dark);
        *self.calls.lock().unwrap().entry(window_id).or_insert(0) += 1;
    }

    fn is_dark(&self, window_id: u64) -> Option<bool> {
        self.dark.lock().unwrap().get(&window_id).copied()
    }
}

// parity: TitleBarTests::framedWindowsAreThemed
#[test]
fn framed_windows_are_themed() {
    assert!(is_themed_title_bar(&TitleBarWindowSpec::new(
        1,
        TitleBarWindowKind::Normal,
        true,
        false,
    )));
    assert!(is_themed_title_bar(&TitleBarWindowSpec::new(
        2,
        TitleBarWindowKind::Dialog,
        true,
        false,
    )));
    assert!(is_themed_title_bar(&TitleBarWindowSpec::new(
        3,
        TitleBarWindowKind::Tool,
        true,
        false,
    )));
    assert!(!is_themed_title_bar(&TitleBarWindowSpec::new(
        4,
        TitleBarWindowKind::Tool,
        true,
        true,
    )));
    assert!(!is_themed_title_bar(&TitleBarWindowSpec::new(
        5,
        TitleBarWindowKind::Popup,
        true,
        false,
    )));
    assert!(!is_themed_title_bar(&TitleBarWindowSpec::new(
        6,
        TitleBarWindowKind::ToolTip,
        true,
        false,
    )));
    assert!(!is_themed_title_bar(&TitleBarWindowSpec::new(
        7,
        TitleBarWindowKind::Normal,
        false,
        false,
    )));
}

// parity: TitleBarTests::everyFramedWindowFollowsTheTheme
#[gpui::test]
fn every_framed_window_follows_the_theme(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let backend = Arc::new(RecordingDarkModeBackend::default());
    let coordinator =
        cx.new(|cx| TitleBarThemeCoordinator::new(settings.clone(), backend.clone(), cx));

    let main_id = 1;
    let dialog_id = 2;
    let floating_id = 3;
    let popup_id = 4;

    coordinator.update(cx, |c, cx| {
        assert_eq!(c.resolved_theme_id(cx), BuiltinTheme::Dark.id());
        c.register_window(
            TitleBarWindowSpec::new(main_id, TitleBarWindowKind::Normal, true, false),
            cx,
        );
        c.register_window(
            TitleBarWindowSpec::new(dialog_id, TitleBarWindowKind::Dialog, true, false),
            cx,
        );
        c.register_window(
            TitleBarWindowSpec::new(floating_id, TitleBarWindowKind::Tool, true, true),
            cx,
        );
        c.register_window(
            TitleBarWindowSpec::new(popup_id, TitleBarWindowKind::Popup, true, false),
            cx,
        );
    });

    let expect_framed = |dark: bool| {
        assert_eq!(backend.is_dark(main_id), Some(dark));
        assert_eq!(backend.is_dark(dialog_id), Some(dark));
        assert_eq!(backend.calls(floating_id), 0);
        assert_eq!(backend.calls(popup_id), 0);
    };
    expect_framed(true);

    settings.update(cx, |s, cx| {
        s.set(ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(false), cx)
            .unwrap();
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("light".to_owned()),
            cx,
        )
        .unwrap();
    });
    expect_framed(false);

    settings.update(cx, |s, cx| {
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("highContrastBlack".to_owned()),
            cx,
        )
        .unwrap();
    });
    expect_framed(true);

    settings.update(cx, |s, cx| {
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("highContrastWhite".to_owned()),
            cx,
        )
        .unwrap();
    });
    expect_framed(false);

    coordinator.update(cx, |c, cx| c.begin_preview("dark", false, cx));
    expect_framed(true);

    coordinator.update(cx, |c, cx| c.end_preview(cx));
    expect_framed(false);

    settings.update(cx, |s, cx| {
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("dark".to_owned()),
            cx,
        )
        .unwrap();
        s.set(ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(true), cx)
            .unwrap();
    });
    coordinator.update(cx, |c, cx| {
        c.set_system_scheme(SystemColorScheme::Light, cx)
    });
    expect_framed(false);
    coordinator.update(cx, |c, cx| c.set_system_scheme(SystemColorScheme::Dark, cx));
    expect_framed(true);

    let later_id = 5;
    coordinator.update(cx, |c, cx| {
        c.register_window(
            TitleBarWindowSpec::new(later_id, TitleBarWindowKind::Normal, true, false),
            cx,
        );
    });
    assert_eq!(backend.is_dark(later_id), Some(true));

    let calls_before = backend.calls(main_id);
    coordinator.update(cx, |c, cx| c.on_palette_changed(cx));
    assert!(backend.calls(main_id) > calls_before);
    assert_eq!(backend.is_dark(main_id), Some(true));
}

// parity: TitleBarTests::windowsTitleBarFollowsTheTheme
#[gpui::test]
fn windows_title_bar_follows_the_theme(cx: &mut TestAppContext) {
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    let backend = Arc::new(RecordingDarkModeBackend::default());
    let coordinator =
        cx.new(|cx| TitleBarThemeCoordinator::new(settings.clone(), backend.clone(), cx));

    settings.update(cx, |s, cx| {
        s.set(ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(false), cx)
            .unwrap();
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("dark".to_owned()),
            cx,
        )
        .unwrap();
    });

    let main_id = 10;
    let dialog_id = 11;
    coordinator.update(cx, |c, cx| {
        c.register_window(
            TitleBarWindowSpec::new(main_id, TitleBarWindowKind::Normal, true, false),
            cx,
        );
        c.register_window(
            TitleBarWindowSpec::new(dialog_id, TitleBarWindowKind::Dialog, true, false),
            cx,
        );
    });
    assert_eq!(backend.is_dark(main_id), Some(true));
    assert_eq!(backend.is_dark(dialog_id), Some(true));

    settings.update(cx, |s, cx| {
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("light".to_owned()),
            cx,
        )
        .unwrap();
    });
    assert_eq!(backend.is_dark(main_id), Some(false));
    assert_eq!(backend.is_dark(dialog_id), Some(false));

    settings.update(cx, |s, cx| {
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("highContrastBlack".to_owned()),
            cx,
        )
        .unwrap();
    });
    assert_eq!(backend.is_dark(main_id), Some(true));
    assert_eq!(backend.is_dark(dialog_id), Some(true));

    coordinator.update(cx, |c, cx| c.begin_preview("light", false, cx));
    assert_eq!(backend.is_dark(main_id), Some(false));
    assert_eq!(backend.is_dark(dialog_id), Some(false));
    coordinator.update(cx, |c, cx| c.end_preview(cx));
    assert_eq!(backend.is_dark(main_id), Some(true));
    assert_eq!(backend.is_dark(dialog_id), Some(true));

    coordinator.update(cx, |c, cx| c.on_palette_changed(cx));
    assert_eq!(backend.is_dark(main_id), Some(true));
    assert_eq!(backend.is_dark(dialog_id), Some(true));

    coordinator.update(cx, |c, cx| {
        c.set_system_scheme(SystemColorScheme::Light, cx)
    });
    settings.update(cx, |s, cx| {
        s.set(ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(true), cx)
            .unwrap();
    });
    let expected_dark = coordinator.read_with(cx, |c, cx| c.is_current_dark(cx));
    assert_eq!(backend.is_dark(main_id), Some(expected_dark));
    assert_eq!(backend.is_dark(dialog_id), Some(expected_dark));

    settings.update(cx, |s, cx| {
        s.set(ids::APPEARANCE_FOLLOW_SYSTEM, SettingValue::Bool(false), cx)
            .unwrap();
        s.set(
            ids::APPEARANCE_THEME,
            SettingValue::Text("dark".to_owned()),
            cx,
        )
        .unwrap();
    });
    let later_dialog_id = 12;
    coordinator.update(cx, |c, cx| {
        c.register_window(
            TitleBarWindowSpec::new(later_dialog_id, TitleBarWindowKind::Dialog, true, false),
            cx,
        );
    });
    assert_eq!(backend.is_dark(later_dialog_id), Some(true));
}

const LINE_HEIGHT: f64 = 18.4;
const WHEEL_LINES: f64 = 3.0;
const NOTCH: f64 = LINE_HEIGHT * WHEEL_LINES;

fn make_wheel_scene() -> (ScrollTarget, ScrollTarget, ScrollTarget) {
    let outer = ScrollTarget::vertical(1, 300.0, 3_600.0, true);
    let inner = ScrollTarget::vertical(2, 100.0, 400.0, false);
    let mut still = ScrollTarget::vertical(3, 100.0, 1_000.0, true);
    still.interactive = false;
    (outer, inner, still)
}

// parity: WheelScrollTests::aNotchScrollsTheSystemLinesOfText
#[test]
fn notch_scrolls_system_lines_of_text() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();
    assert!(router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(0.0, -120.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, NOTCH.round());
    assert!(router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(0.0, 120.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, 0.0);
}

// parity: WheelScrollTests::highResolutionWheelsAddUpToTheNotch
#[test]
fn high_resolution_wheels_add_up_to_the_notch() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();
    for _ in 0..8 {
        assert!(router.scroll_target(
            &mut outer,
            WheelInput::mouse_notch(0.0, -15.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ));
    }
    assert_eq!(outer.vertical.position, NOTCH.round());
}

// parity: WheelScrollTests::touchpadsScrollTheirOwnDistance
#[test]
fn touchpads_scroll_their_own_distance() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();
    assert!(router.scroll_target(
        &mut outer,
        WheelInput::touchpad(0.0, -7.0, 0.0, -56.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, 7.0);
}

// parity: WheelScrollTests::waylandWheelsScrollANotchDespiteTheirPixelDelta
#[test]
fn wayland_wheels_scroll_a_notch_despite_pixel_delta() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();
    assert!(router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(0.0, -120.0).with_pixel_delta(0.0, -15.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, NOTCH.round());
}

// parity: WheelScrollTests::shiftTurnsASidewaysDeltaVertical
#[test]
fn shift_turns_sideways_delta_vertical() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();
    assert!(router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(-120.0, 0.0).with_shift(true),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, NOTCH.round());
    assert!(!router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(-120.0, 0.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, NOTCH.round());
}

// parity: WheelScrollTests::theInnerListScrollsUntilItsEndThenTheView
#[test]
fn inner_list_scrolls_until_end_then_outer_view() {
    let (outer, inner, _) = make_wheel_scene();
    let mut chain = [inner, outer];
    let mut router = WheelScrollRouter::new();

    assert_eq!(
        router.dispatch_chain(
            &mut chain,
            WheelInput::mouse_notch(0.0, -120.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ),
        Some(2)
    );
    assert!((chain[0].vertical.position - NOTCH).abs() < 1e-6);
    assert_eq!(chain[1].vertical.position, 0.0);
    assert_eq!(chain[0].movement_ended_count, 1);

    assert_eq!(
        router.dispatch_chain(
            &mut chain,
            WheelInput::mouse_notch(0.0, -120.0 * 1000.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ),
        Some(2)
    );
    assert!(chain[0].vertical.at_end());
    assert_eq!(chain[1].vertical.position, 0.0);

    assert_eq!(
        router.dispatch_chain(
            &mut chain,
            WheelInput::mouse_notch(0.0, -120.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ),
        Some(1)
    );
    assert_eq!(chain[1].vertical.position, NOTCH.round());
    assert_eq!(chain[0].movement_ended_count, 2);
}

// parity: WheelScrollTests::theViewStopsAtItsEnds
#[test]
fn view_stops_at_its_ends() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();

    assert!(!router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(0.0, 120.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, 0.0);

    assert!(router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(0.0, -120.0 * 1000.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    let end = (outer.vertical.content_size - outer.vertical.viewport_size).round();
    assert_eq!(outer.vertical.position, end);

    assert!(!router.scroll_target(
        &mut outer,
        WheelInput::mouse_notch(0.0, -120.0),
        LINE_HEIGHT,
        WHEEL_LINES,
    ));
    assert_eq!(outer.vertical.position, end);
}

// parity: WheelScrollTests::partsOfAPixelAddUp
#[test]
fn parts_of_a_pixel_add_up() {
    let (mut outer, _, _) = make_wheel_scene();
    let mut router = WheelScrollRouter::new();
    for _ in 0..40 {
        assert!(router.scroll_target(
            &mut outer,
            WheelInput::mouse_notch(0.0, -1.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ));
    }
    assert_eq!(outer.vertical.position, (NOTCH / 3.0).round());
}

// parity: WheelScrollTests::partsOfAPixelAddUpPastAnInnerListAtItsEnd
#[test]
fn parts_of_a_pixel_add_up_past_inner_list_at_end() {
    let (outer, inner, _) = make_wheel_scene();
    let mut chain = [inner, outer];
    let mut router = WheelScrollRouter::new();
    assert_eq!(
        router.dispatch_chain(
            &mut chain,
            WheelInput::mouse_notch(0.0, -120.0 * 1000.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ),
        Some(2)
    );
    for _ in 0..40 {
        assert_eq!(
            router.dispatch_chain(
                &mut chain,
                WheelInput::mouse_notch(0.0, -1.0),
                LINE_HEIGHT,
                WHEEL_LINES,
            ),
            Some(1)
        );
    }
    assert_eq!(chain[1].vertical.position, (NOTCH / 3.0).round());
}

// parity: WheelScrollTests::aFlickableThatIsNotInteractiveLetsTheListBelowScroll
#[test]
fn non_interactive_flickable_lets_list_below_scroll() {
    let (outer, inner, still) = make_wheel_scene();
    let mut chain = [still, inner, outer];
    let mut router = WheelScrollRouter::new();
    assert_eq!(
        router.dispatch_chain(
            &mut chain,
            WheelInput::mouse_notch(0.0, -120.0),
            LINE_HEIGHT,
            WHEEL_LINES,
        ),
        Some(2)
    );
    assert_eq!(chain[0].vertical.position, 0.0);
    assert!((chain[1].vertical.position - NOTCH).abs() < 1e-6);
}
