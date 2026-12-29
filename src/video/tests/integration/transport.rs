#![forbid(unsafe_code)]

fn virtual_clock_origin() -> std::time::Instant {
    std::time::Instant::now()
}

fn synthetic_video_decoder(spec: &str) -> Box<dyn hikari_video::frame::VideoDecoder> {
    Box::new(hikari_video::sources::DummyVideoDecoder::from_spec(spec).expect("valid video spec"))
}

#[test]
fn a_line_first_shows_on_the_first_frame_at_or_after_its_start() {
    let t0 = virtual_clock_origin();
    let mut video = hikari_video::playback::VideoSession::new(t0);
    let decoder = synthetic_video_decoder("?dummy:24/1:48:64:48:0:0:0:");
    video.open_decoder(decoder, t0).expect("open");
    for (start_ms, frame) in [
        (0, Some(0)),
        (1_000, Some(24)),
        (1_020, Some(25)),
        (1_041, Some(25)),
        (1_042, Some(26)),
        (5_000, None),
    ] {
        assert_eq!(video.frame_at_or_after_ms(start_ms), frame, "{start_ms}");
    }
}

#[test]
fn seek_then_play_starts_at_sought_frame_across_direct_grid_and_audio_sources() {
    use hikari_ass::load_ass;
    use hikari_document::DocumentSession;
    use hikari_video::playback::{SessionState, VideoSession};
    use hikari_video::timing::{
        FollowedLine, GridPress, PlayAfter, SeekAfter, VideoState, follow_grid_press,
    };
    use std::time::Duration;

    const TARGET_US: i64 = 10_000_000;

    let script = concat!(
        "[Script Info]\r\nScriptType: v4.00+\r\nPlayResX: 64\r\nPlayResY: 48\r\n\r\n",
        "[Events]\r\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
        "Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,first\r\n",
        "Dialogue: 0,0:00:10.00,0:00:12.00,Default,,0,0,0,,sign\r\n",
    );
    let doc_session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
    let sign_line = doc_session.document().lines().nth(1).expect("sign line");
    let sign_start_ms = (sign_line.start.value.microseconds() / 1_000) as i32;
    let sign_end_ms = (sign_line.end.value.microseconds() / 1_000) as i32;
    assert_eq!((sign_start_ms, sign_end_ms), (10_000, 12_000));

    #[derive(Clone, Copy)]
    enum SeekSource {
        Direct,
        Grid,
        AudioView,
    }

    let rounds: &[(SeekSource, bool)] = &[
        (SeekSource::Direct, false),
        (SeekSource::Grid, false),
        (SeekSource::Direct, true),
        (SeekSource::Grid, true),
        (SeekSource::AudioView, true),
    ];

    let t0 = virtual_clock_origin();
    let mut video = VideoSession::new(t0);

    for &(source, with_audio) in rounds {
        for repeat in 0..2 {
            let round_t0 = t0 + Duration::from_secs(u64::try_from(repeat * 20).unwrap_or(0));
            let decoder = synthetic_video_decoder("?dummy:24/1:300:64:48:0:0:0:");
            video.open_decoder(decoder, round_t0).expect("reopen");
            assert_eq!(video.state(), SessionState::Ready);
            assert_eq!(video.current_frame(), 0);

            let seek_us = match source {
                SeekSource::Direct => TARGET_US,
                SeekSource::Grid => {
                    let follow = follow_grid_press(
                        SeekAfter::DoubleClick,
                        PlayAfter::Nothing,
                        VideoState::Paused,
                        GridPress {
                            double_click: true,
                            row_changed: true,
                            change_active: true,
                            ctrl: false,
                            end_column: false,
                            tm_player: false,
                            audio_box: with_audio,
                        },
                        FollowedLine {
                            start_ms: sign_start_ms,
                            end_ms: sign_end_ms,
                            next_start_ms: sign_end_ms,
                        },
                    );
                    i64::from(follow.seek_ms.expect("grid double-click seeks")) * 1_000
                }
                SeekSource::AudioView => {
                    let audio_px = 400.0_f64;
                    let ms_per_px = 25.0_f64;
                    ((audio_px * ms_per_px).round() as i64) * 1_000
                }
            };

            video.seek_us(seek_us, round_t0).expect("seek to target");
            let target = video.current_presented().expect("target").frame.index;
            assert!((target - 240).abs() <= 1, "expected ~240, got {target}");
            assert_eq!(video.current_frame(), target);
            assert!(!video.is_playing());

            assert!(video.play(round_t0));
            let mut playing = Vec::new();
            for step in 0..8u64 {
                let now = round_t0 + Duration::from_micros(step * 42_000);
                let _ = video.on_vsync(now).expect("vsync");
                let f = video.current_frame();
                if playing.last().copied() != Some(f) {
                    playing.push(f);
                }
                if playing.len() >= 5 {
                    break;
                }
            }
            video.pause(round_t0 + Duration::from_millis(500));
            assert!(playing.len() >= 5, "expected >=5 frames, got {playing:?}");
            assert!(
                (playing[0] - target).abs() <= 1,
                "first playing frame {} drifted from sought {}",
                playing[0],
                target
            );
            assert!(
                playing.windows(2).all(|w| w[1] > w[0]),
                "playing frames must advance monotonically: {playing:?}"
            );
        }
    }
}
