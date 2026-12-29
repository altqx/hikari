use hikari_video::fullscreen::{
    FULLSCREEN_LINE_INPUT_BYTES, FULLSCREEN_LINE_LABEL_UNITS, FullscreenBarMode,
    FullscreenBarPosition, FullscreenBarState, FullscreenMode, MonitorRect, fullscreen_bar_mode,
    fullscreen_bar_position, fullscreen_bar_shown, fullscreen_keyframe_ticks,
    fullscreen_line_input, fullscreen_line_text, fullscreen_mode, fullscreen_monitor,
    fullscreen_pointer_hidden, fullscreen_progress_bar, fullscreen_progress_text,
    fullscreen_strip_reserved, fullscreen_timecode, next_fullscreen_bar_mode,
};
use hikari_video::view_model::{
    aspect_from_slider, aspect_label_number, aspect_slider_value, video_volume_gain,
    video_volume_key_step, video_volume_wheel_step,
};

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
}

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

fn virtual_clock_origin() -> std::time::Instant {
    std::time::Instant::now()
}

fn synthetic_video_decoder(spec: &str) -> Box<dyn hikari_video::frame::VideoDecoder> {
    Box::new(hikari_video::sources::DummyVideoDecoder::from_spec(spec).expect("valid video spec"))
}

#[test]
fn video_fullscreen_workflow_cycles_bar_steps_frames_hides_idle_and_switches_monitors() {
    use hikari_video::playback::VideoSession;
    use std::time::Duration;

    let monitors = [
        MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        MonitorRect {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
        },
    ];
    let main_window = MonitorRect {
        x: 100,
        y: 80,
        width: 1280,
        height: 720,
    };
    assert_eq!(fullscreen_monitor(0, &monitors, main_window), 0);
    assert_eq!(fullscreen_monitor(1, &monitors, main_window), 1);

    let primary_second = [monitors[1], monitors[0]];
    let main_on_second = MonitorRect {
        x: 2020,
        y: 80,
        width: 1280,
        height: 720,
    };
    assert_eq!(fullscreen_monitor(0, &primary_second, main_on_second), 0);
    assert_eq!(fullscreen_monitor(1, &primary_second, main_on_second), 1);

    let t0 = virtual_clock_origin();
    let mut video = VideoSession::new(t0);
    let decoder = synthetic_video_decoder("?dummy:24000/1001:48:320:240:32:64:96:");
    video.open_decoder(decoder, t0).expect("open");
    assert_eq!(video.frame_count(), 48);

    let mut bar_mode = fullscreen_bar_mode(0);
    assert_eq!(bar_mode, FullscreenBarMode::Auto);
    let paused_bar = FullscreenBarState {
        awake: true,
        playing: false,
        menu_open: false,
        pointer_over_bar: false,
    };
    assert!(fullscreen_bar_shown(bar_mode, paused_bar));

    assert!(video.play(t0));
    let _ = video
        .on_vsync(t0 + Duration::from_millis(250))
        .expect("vsync playing");
    assert!(video.current_frame() > 0);
    video.pause(t0 + Duration::from_millis(300));
    assert!(!video.is_playing());

    let before_ms = video.frame_start_us(video.current_frame()).expect("before") / 1_000;
    let before_tc = fullscreen_timecode(before_ms);
    video
        .step_frames(1, t0 + Duration::from_millis(500))
        .expect("step right");
    let after_ms = video.frame_start_us(video.current_frame()).expect("after") / 1_000;
    assert_ne!(fullscreen_timecode(after_ms), before_tc);

    bar_mode = next_fullscreen_bar_mode(bar_mode);
    assert_eq!(bar_mode, FullscreenBarMode::Always);
    let playing_idle = FullscreenBarState {
        awake: false,
        playing: true,
        menu_open: false,
        pointer_over_bar: false,
    };
    assert!(fullscreen_bar_shown(bar_mode, playing_idle));

    bar_mode = next_fullscreen_bar_mode(bar_mode);
    assert_eq!(bar_mode, FullscreenBarMode::Never);
    assert!(!fullscreen_bar_shown(bar_mode, paused_bar));
    assert!(!fullscreen_strip_reserved(
        FullscreenBarPosition::Below,
        bar_mode
    ));

    bar_mode = next_fullscreen_bar_mode(bar_mode);
    assert_eq!(bar_mode, FullscreenBarMode::Auto);
    assert!(!fullscreen_bar_shown(bar_mode, playing_idle));
    assert!(fullscreen_pointer_hidden(true, playing_idle));

    let paused_idle = FullscreenBarState {
        awake: false,
        playing: false,
        menu_open: false,
        pointer_over_bar: false,
    };
    assert!(fullscreen_bar_shown(bar_mode, paused_idle));
    assert!(!fullscreen_pointer_hidden(true, paused_idle));
}
