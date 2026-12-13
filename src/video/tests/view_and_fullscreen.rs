use hikari_video::frame::IndexedFrame;
use hikari_video::fullscreen::{
    FULLSCREEN_LINE_INPUT_BYTES, FULLSCREEN_LINE_LABEL_UNITS, FullscreenBarMode,
    FullscreenBarPosition, FullscreenBarState, FullscreenMode, MonitorRect, fullscreen_bar_mode,
    fullscreen_bar_position, fullscreen_bar_shown, fullscreen_keyframe_ticks,
    fullscreen_line_input, fullscreen_line_text, fullscreen_mode, fullscreen_monitor,
    fullscreen_monitor_entries, fullscreen_one_row, fullscreen_owned_by_main_window,
    fullscreen_pointer_hidden, fullscreen_progress_bar, fullscreen_progress_text,
    fullscreen_strip_reserved, fullscreen_timecode, next_fullscreen_bar_mode,
};
use hikari_video::overlay::{OverlayFrame, OverlayPixels, composite_overlay_plain};
use hikari_video::view_model::{
    EdgeRect, IntRect, ScrollAction, ScrollOutcome, SourceGeometry, VideoView, ZoomModel,
    aspect_from_slider, aspect_label_number, aspect_slider_value, next_snapshot_number,
    next_snapshot_path, snapshot_image, snapshot_path, snapshot_pattern, subtitles_image,
    video_volume_gain, video_volume_key_step, video_volume_wheel_step, wheel_zoom_percent,
};
use hikari_video_panel_fit::{Bounds, Size, SnapAxis, has_no_bars};
use std::sync::Arc;

fn fit_16x9() -> VideoView {
    let mut v = VideoView::new();
    v.set_zoom_model(ZoomModel::Legacy);
    v.set_client(640, 400, 40);
    v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 0,
        sar_den: 1,
    });
    v
}

// parity: VideoZoom.WheelStepsAreTenthsBetweenOneAndTen
#[test]
fn video_zoom_wheel_steps_are_tenths_between_one_and_ten() {
    assert!((wheel_zoom_percent(1.0, 1) - 1.1).abs() < 1e-6);
    assert_eq!(wheel_zoom_percent(1.0, -1), 1.0);
    assert_eq!(wheel_zoom_percent(9.95, 3), 10.0);
    assert_eq!(wheel_zoom_percent(1.0, 15), 2.5);
    assert_eq!(
        wheel_zoom_percent(wheel_zoom_percent(1.0, 1), 1),
        1.0 + 0.1 + 0.1
    );
}

// parity: VideoZoom.WheelAtAPointMatchesTheLegacyCapture
#[test]
fn video_zoom_wheel_at_a_point_matches_legacy() {
    let mut v = fit_16x9();
    v.zoom_at(wheel_zoom_percent(v.zoom_percent(), 15), 200, 120);
    assert_eq!(v.source_rect(), IntRect::new(144, 96, 656, 384));
    assert_eq!(
        v.zoom_rect(),
        EdgeRect {
            x: 72.0,
            y: 48.0,
            width: 328.0,
            height: 192.0,
        }
    );
    assert_eq!(v.zoom_percent(), 2.5);
    assert!(!v.zoom_mode());
}

// parity: VideoZoom.ZoomModeAndResetMatchTheLegacyCaptures
#[test]
fn video_zoom_mode_and_reset_match_legacy() {
    let mut v = fit_16x9();
    v.toggle_zoom(0);
    assert!(v.zoom_mode());
    assert_eq!(v.source_rect(), IntRect::new(320, 180, 960, 540));
    assert_eq!(
        v.zoom_rect(),
        EdgeRect {
            x: 160.0,
            y: 90.0,
            width: 480.0,
            height: 270.0,
        }
    );
    v.reset_zoom();
    assert!(v.zoom_mode());
    assert_eq!(v.source_rect(), IntRect::new(0, 0, 1280, 720));
    assert_eq!(v.zoom_percent(), 1.0);
    v.toggle_zoom(0);
    assert!(!v.zoom_mode());

    let mut odd = fit_16x9();
    odd.toggle_zoom(1200);
    assert_eq!(odd.zoom_percent(), 2.0);
}

// parity: VideoZoom.ResetGivesTheWholeFrameAtEverySize
#[test]
fn video_zoom_reset_gives_whole_frame_at_every_size() {
    for width in (40..=700).step_by(11) {
        let mut v = VideoView::new();
        v.set_zoom_model(ZoomModel::Legacy);
        v.set_client(width, 1000, 40);
        v.open(SourceGeometry {
            width: 1280,
            height: 720,
            sar_num: 0,
            sar_den: 1,
        });
        v.zoom_at(2.0, width / 2, 10);
        v.reset_zoom();
        assert_eq!(v.source_rect(), IntRect::new(0, 0, 1280, 720));
    }
}

// parity: VideoZoom.ZoomModeDragsMatchTheLegacyCaptures
// parity: VideoZoom.ZoomModeWheelGrowsAndShrinksTheRectangle
// parity: VideoZoom.DisplayScaleIsLogicalPixelsPerVideoPixel
#[test]
fn video_zoom_drags_wheel_and_display_scale() {
    let mut v = fit_16x9();
    v.toggle_zoom(0);
    v.zoom_press(320, 180);
    v.zoom_drag(200, 120);
    v.toggle_zoom(0);
    assert_eq!(v.source_rect(), IntRect::new(80, 60, 720, 420));

    let mut w = fit_16x9();
    w.toggle_zoom(0);
    w.zoom_wheel(2);
    assert_eq!(w.zoom_rect().x, 150.0);

    let mut ds = VideoView::new();
    ds.set_dpr(2.0);
    ds.set_client(1280, 720, 0);
    ds.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 1,
        sar_den: 1,
    });
    assert!((ds.display_scale() - 0.5).abs() < 1e-9);
}

// parity: VideoZoomLevels.PercentIsLogicalPixelsPerVideoPixelUnderAegisub35
// parity: VideoZoomLevels.DevicePixelsFollowTheRatio
// parity: VideoZoomLevels.StepsAreOneWheelNotchAboutTheCentre
// parity: VideoZoomLevels.LegacyLevelsAreTheCropZoom
#[test]
fn video_zoom_levels() {
    let mut v = VideoView::new();
    v.set_dpr(2.0);
    v.set_client(1280, 720, 0);
    v.open(SourceGeometry {
        width: 1280,
        height: 720,
        sar_num: 1,
        sar_den: 1,
    });
    v.zoom_to_percent(100.0);
    assert_eq!(v.readout_percent(), 100);
    v.zoom_to_device_pixels();
    assert!((v.content_zoom() - 1.0).abs() < 1e-6);
    v.zoom_step(1);
    assert!((v.content_zoom() - 1.125).abs() < 1e-6);

    let mut leg = fit_16x9();
    leg.zoom_to_percent(200.0);
    assert_eq!(leg.readout_percent(), 200);
}

// parity: VideoAspect.SliderValuesAndLabels
// parity: VideoVolume.KeysAndWheelStepAsLegacy
#[test]
fn video_aspect_and_volume_controls() {
    let ar = 9.0_f32 / 16.0_f32;
    let slider = aspect_slider_value(ar);
    assert!((aspect_from_slider(slider) - ar).abs() < 1e-5);
    assert_eq!(aspect_label_number(ar).trim(), "1.778");

    assert_eq!(video_volume_key_step(0, true), None);
    assert_eq!(video_volume_key_step(0, false), Some(-2));
    assert_eq!(video_volume_key_step(-88, false), Some(-90));
    assert_eq!(video_volume_key_step(-90, false), None);
    assert_eq!(video_volume_wheel_step(-2, 1), Some(0));
    assert_eq!(video_volume_wheel_step(-84, -1), Some(-86));
    assert!((video_volume_gain(0) - 1.0).abs() < 1e-9);
    assert!(video_volume_gain(-20) < 1.0);
}

// parity: VideoSnapshot.NamesNumberTheFilesFromTheirNames
// parity: VideoSnapshot.NeverOverwritesAFile
// parity: VideoSnapshot.ImageIsTheFrameWithTheOverlayComposited
// parity: VideoSnapshot.SubtitlesAloneAreStraightAlphaOnTransparency
// parity: VideoSnapshot.CompositeOverlayLaysItAsTheSnapshotDoes
// parity: VideoSnapshot.CompositeOverlaySaturatesAndSkipsClearRunsAsTheSnapshotDoes
#[test]
fn video_snapshot_naming_and_compositing() {
    assert_eq!(snapshot_pattern("/dir/ep01.mkv"), "ep01_*_*.png");
    assert_eq!(
        snapshot_path("/dir/ep01.mkv", 2, 3_723_045),
        "/dir/ep01_2_01;02;03,045.png"
    );
    let existing = vec![
        "/dir/ep01_1_00;00;01,000.png".to_owned(),
        "/dir/ep01_3_00;00;03,000.png".to_owned(),
    ];
    assert_eq!(next_snapshot_number("/dir/ep01.mkv", &existing), 2);
    let picked = next_snapshot_path("/dir/ep01.mkv", &existing, 1000, |p| p.contains("_2_"));
    assert!(picked.contains("_3_"));

    let frame = IndexedFrame {
        width: 2,
        height: 1,
        stride: 8,
        bgra: Arc::new(vec![100, 50, 200, 255, 10, 20, 30, 255]),
        ..IndexedFrame::default()
    };
    let overlay = OverlayFrame {
        width: 2,
        height: 1,
        stride: 8,
        pixels: OverlayPixels::from_vec(vec![0, 0, 0, 0, 250, 100, 50, 128]),
        empty: false,
        ..OverlayFrame::default()
    };
    let snap = snapshot_image(&frame, Some(&overlay));
    assert_eq!(&snap.rgb[0..3], &[200, 50, 100]);

    let mut comp = (*frame.bgra).clone();
    composite_overlay_plain(&overlay, &mut comp, 2, 1, 8);
    for x in 0..2 {
        assert_eq!(snap.rgb[x * 3], comp[x * 4 + 2]);
        assert_eq!(snap.rgb[x * 3 + 1], comp[x * 4 + 1]);
        assert_eq!(snap.rgb[x * 3 + 2], comp[x * 4]);
    }

    let subs_only = subtitles_image(&overlay);
    assert_eq!(&subs_only.rgba[0..4], &[0, 0, 0, 0]);
    assert_eq!(subs_only.rgba[7], 128);
}

// parity: VideoPanelFit.WheelStepAndSnapMatchGoldensAndVideoViewHasNoBars
#[test]
fn video_panel_fit_wheel_step_and_snap_have_no_bars() {
    let mut v = VideoView::new();
    v.open(SourceGeometry {
        width: 1920,
        height: 1080,
        sar_num: 1,
        sar_den: 1,
    });
    let bounds = Bounds {
        min_width: 200,
        min_height: 120,
        max_width: 1600,
        max_height: 1000,
    };
    let snapped = v
        .snap_panel_stage(
            Size {
                width: 800,
                height: 600,
            },
            bounds,
            SnapAxis::Both,
        )
        .expect("snap");
    assert!(has_no_bars(snapped, f64::from(v.aspect_ratio())));

    let outcome = v.scroll_with_panel_fit(
        ScrollAction::ResizePanel,
        0.0,
        1.0,
        0.0,
        0.0,
        snapped,
        bounds,
        SnapAxis::Both,
    );
    match outcome {
        ScrollOutcome::ResizePanel { target_stage } => {
            assert!(target_stage.width > snapped.width);
            assert!(has_no_bars(target_stage, f64::from(v.aspect_ratio())));
        }
        other => panic!("expected ResizePanel, got {other:?}"),
    }
}

// parity: VideoFullscreenMonitor.ZeroTakesTheMonitorHoldingTheProgramsCentre
// parity: VideoFullscreenMonitor.AnIndexTakesThatMonitor
// parity: VideoFullscreenMonitor.OneMenuEntryPerMonitorTheFirstIncluded
// parity: VideoFullscreenWindow.OwnedByTheMainWindowExceptOnWayland
#[test]
fn fullscreen_monitor_and_window_rules() {
    let mons = [
        MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        MonitorRect {
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
        },
    ];
    let prog = MonitorRect {
        x: 2000,
        y: 100,
        width: 800,
        height: 600,
    };
    assert_eq!(fullscreen_monitor(0, &mons, prog), 1);
    assert_eq!(fullscreen_monitor(1, &mons, prog), 1);
    assert_eq!(fullscreen_monitor(-1, &mons, prog), 0);
    assert_eq!(fullscreen_monitor_entries(1), 0);
    assert_eq!(fullscreen_monitor_entries(2), 2);
    assert!(fullscreen_owned_by_main_window("xcb"));
    assert!(!fullscreen_owned_by_main_window("wayland-egl"));
}

// parity: VideoFullscreenBar.ModesFromTheSettingAndTheirCycle
// parity: VideoFullscreenBar.PositionsAndModesFromTheirSettings
// parity: VideoFullscreenBar.BelowThePictureKeepsTheStripsRoomUnlessNever
// parity: VideoFullscreenBar.ThePointerHidesWithTheBarOnlyWhenAsked
// parity: VideoFullscreenBar.AutoHidesOnlyWhenNothingHoldsIt
// parity: VideoFullscreenBar.TheCurrentLinesTextOnOneLine
// parity: VideoFullscreenBar.UnicodeSeparatorsAreSpaces
// parity: VideoFullscreenBar.TheLabelsInputIsCutBeforeAnyCopy
// parity: VideoFullscreenBar.TheFileNameOnOneRow
// parity: VideoFullscreenBar.TheLineLabelIsBounded
// parity: VideoFullscreenProgress.TheTimesInTmpFormat
// parity: VideoFullscreenProgress.TheBarInTheTopRightCorner
// parity: VideoFullscreenStrip.TimecodesInHoursMinutesSecondsAndCentiseconds
// parity: VideoFullscreenStrip.KeyframeTicksSpreadOverTheSeekBarOncePerPixel
#[test]
fn fullscreen_bar_progress_and_strip() {
    assert_eq!(fullscreen_bar_mode(0), FullscreenBarMode::Auto);
    assert_eq!(
        next_fullscreen_bar_mode(FullscreenBarMode::Auto),
        FullscreenBarMode::Always
    );
    assert_eq!(
        next_fullscreen_bar_mode(FullscreenBarMode::Always),
        FullscreenBarMode::Never
    );
    assert_eq!(
        next_fullscreen_bar_mode(FullscreenBarMode::Never),
        FullscreenBarMode::Auto
    );
    assert_eq!(fullscreen_bar_position(0), FullscreenBarPosition::Below);
    assert_eq!(fullscreen_bar_position(1), FullscreenBarPosition::Over);
    assert_eq!(fullscreen_mode(0), FullscreenMode::Simple);
    assert_eq!(fullscreen_mode(1), FullscreenMode::Typesetting);
    assert!(fullscreen_strip_reserved(
        FullscreenBarPosition::Below,
        FullscreenBarMode::Auto
    ));
    assert!(!fullscreen_strip_reserved(
        FullscreenBarPosition::Below,
        FullscreenBarMode::Never
    ));

    let idle = FullscreenBarState {
        awake: false,
        playing: true,
        menu_open: false,
        pointer_over_bar: false,
    };
    assert!(!fullscreen_bar_shown(FullscreenBarMode::Auto, idle));
    assert!(fullscreen_bar_shown(FullscreenBarMode::Always, idle));
    assert!(fullscreen_pointer_hidden(true, idle));
    assert!(!fullscreen_pointer_hidden(false, idle));

    assert_eq!(
        fullscreen_line_text("{\\an8}Hello\\Nworld\\hhere"),
        "Hello \u{21B5} world here"
    );
    assert_eq!(fullscreen_line_text("a\u{2028}b\u{0085}c"), "a b c");
    assert_eq!(fullscreen_one_row("ep1\nline2\u{2029}end"), "ep1 line2 end");

    let huge = "x".repeat(FULLSCREEN_LINE_INPUT_BYTES + 100);
    assert_eq!(
        fullscreen_line_input(&huge).len(),
        FULLSCREEN_LINE_INPUT_BYTES
    );
    assert_eq!(
        fullscreen_line_text(&huge).encode_utf16().count(),
        FULLSCREEN_LINE_LABEL_UNITS
    );

    assert_eq!(
        fullscreen_progress_text(65_000, 3_661_000),
        "00:01:05 / 01:01:01"
    );
    assert_eq!(fullscreen_timecode(-50), "0:00:00.00");
    assert_eq!(fullscreen_timecode(3_723_450), "1:02:03.45");
    assert_eq!(
        fullscreen_keyframe_ticks(&[0, 5, 5, 10], 11, 11),
        vec![0, 5, 10]
    );

    let bar = fullscreen_progress_bar(1920, 200, 20, 500, 1000);
    assert_eq!(bar.frame_right, 1920 - 5);
    assert!(bar.bar_right > bar.bar_left);
}
