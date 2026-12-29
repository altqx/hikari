use crate::view::AudioView;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    Selection,
    Line,
    Before500,
    After500,
    First500,
    Last500,
    BeforeMark,
    AfterMark,
    ToEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlayRequest {
    pub start_ms: i32,
    pub end_ms: i32,
}

pub fn legacy_play_request(
    mode: PlayMode,
    start: i32,
    end: i32,
    mark: Option<i32>,
    mark_play_time: i32,
) -> Option<PlayRequest> {
    match mode {
        PlayMode::Selection | PlayMode::Line => Some(PlayRequest {
            start_ms: start,
            end_ms: end,
        }),
        PlayMode::Before500 => Some(PlayRequest {
            start_ms: start - 500,
            end_ms: start,
        }),
        PlayMode::After500 => Some(PlayRequest {
            start_ms: end,
            end_ms: end + 500,
        }),
        PlayMode::First500 => Some(PlayRequest {
            start_ms: start,
            end_ms: (start + 500).min(end),
        }),
        PlayMode::Last500 => Some(PlayRequest {
            start_ms: (end - 500).max(start),
            end_ms: end,
        }),
        PlayMode::BeforeMark => mark.map(|m| PlayRequest {
            start_ms: m - mark_play_time,
            end_ms: m,
        }),
        PlayMode::AfterMark => mark.map(|m| PlayRequest {
            start_ms: m,
            end_ms: m + mark_play_time,
        }),
        PlayMode::ToEnd => Some(PlayRequest {
            start_ms: start,
            end_ms: -1,
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlayRange {
    pub start: i64,
    pub count: i64,
}

pub fn legacy_play_range(
    sample_rate: i32,
    num_samples: i64,
    start_ms: i32,
    end_ms: i32,
) -> PlayRange {
    let mut start = i64::from(start_ms) * i64::from(sample_rate) / 1000;
    let mut end = if end_ms != -1 {
        i64::from(end_ms) * i64::from(sample_rate) / 1000
    } else {
        num_samples - 1
    };
    if start < 0 {
        start = 0;
    }
    if start >= num_samples {
        start = num_samples - 1;
    }
    if end >= num_samples {
        end = num_samples - 1;
    }
    if end < start {
        end = start;
    }
    PlayRange {
        start,
        count: end - start,
    }
}

pub const STOP_AFTER_END_SAMPLES: i64 = 8192;
const EDGE: i32 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FollowedCursor {
    pub moved: bool,
    pub x: Option<f32>,
}

pub fn follow_cursor(
    view: &mut AudioView,
    sample: i64,
    scrollbar_thickness: i32,
) -> FollowedCursor {
    let mut out = FollowedCursor::default();
    if !view.has_source() || view.samples() <= 0 {
        return out;
    }
    let at = view.x_at_sample(sample);
    if at < EDGE as f32 || at > (view.width() - EDGE) as f32 {
        let before = view.position();
        let target = (sample - i64::from(EDGE) * i64::from(view.samples())).max(0);
        view.update_position(target, true, scrollbar_thickness);
        out.moved = view.position() != before;
    }
    let x = view.x_at_sample(sample);
    if x >= 0.0 && x < view.width() as f32 {
        out.x = Some(x);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_audio::DisplayAudio;
    use crate::pcm::{apply_legacy_volume, playback_volume_from_slider};

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    #[test]
    fn request_per_mode() {
        assert_eq!(
            legacy_play_request(PlayMode::Selection, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: 3000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::Line, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: 3000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::Before500, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 500,
                end_ms: 1000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::After500, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 3000,
                end_ms: 3500
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::First500, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: 1500
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::Last500, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 2500,
                end_ms: 3000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::First500, 1000, 1200, None, 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: 1200
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::Last500, 1000, 1200, None, 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: 1200
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::First500, 3000, 1000, None, 1000),
            Some(PlayRequest {
                start_ms: 3000,
                end_ms: 1000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::Last500, 3000, 1000, None, 1000),
            Some(PlayRequest {
                start_ms: 3000,
                end_ms: 1000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::BeforeMark, 1000, 3000, Some(2000), 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: 2000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::AfterMark, 1000, 3000, Some(2000), 1000),
            Some(PlayRequest {
                start_ms: 2000,
                end_ms: 3000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::BeforeMark, 1000, 3000, Some(2000), 250),
            Some(PlayRequest {
                start_ms: 1750,
                end_ms: 2000
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::AfterMark, 1000, 3000, Some(2000), 250),
            Some(PlayRequest {
                start_ms: 2000,
                end_ms: 2250
            })
        );
        assert_eq!(
            legacy_play_request(PlayMode::BeforeMark, 1000, 3000, None, 1000),
            None
        );
        assert_eq!(
            legacy_play_request(PlayMode::AfterMark, 1000, 3000, None, 1000),
            None
        );
        assert_eq!(
            legacy_play_request(PlayMode::ToEnd, 1000, 3000, None, 1000),
            Some(PlayRequest {
                start_ms: 1000,
                end_ms: -1
            })
        );
    }

    #[test]
    fn play_range_clamps() {
        assert_eq!(
            legacy_play_range(48_000, 480_000, 1000, 3000),
            PlayRange {
                start: 48_000,
                count: 96_000
            }
        );
        assert_eq!(
            legacy_play_range(44_100, 441_000, 1, 1001),
            PlayRange {
                start: 44,
                count: 44_144 - 44
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, -300, 200),
            PlayRange {
                start: 0,
                count: 9600
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, -500, 0),
            PlayRange { start: 0, count: 0 }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, 20_000, 21_000),
            PlayRange {
                start: 479_999,
                count: 0
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, 9000, 21_000),
            PlayRange {
                start: 432_000,
                count: 479_999 - 432_000
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, 3000, 1000),
            PlayRange {
                start: 144_000,
                count: 0
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, 1000, -1),
            PlayRange {
                start: 48_000,
                count: 479_999 - 48_000
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 480_000, 1000, -2),
            PlayRange {
                start: 48_000,
                count: 0
            }
        );
        assert_eq!(
            legacy_play_range(48_000, 3_456_000_000, 46_800_000, 46_801_000),
            PlayRange {
                start: 2_246_400_000,
                count: 48_000
            }
        );
    }

    #[test]
    fn volume() {
        assert_eq!(playback_volume_from_slider(0), 0.0);
        assert_eq!(playback_volume_from_slider(25), 0.125);
        assert_eq!(playback_volume_from_slider(50), 1.0);
        assert_eq!(playback_volume_from_slider(75), 1.25);
        assert_eq!(playback_volume_from_slider(100), 1.5);

        let s = vec![1000i16, -1001, -1000, 30_000, -30_000, 3];
        let mut one = s.clone();
        apply_legacy_volume(&mut one, 1.0);
        assert_eq!(one, s);
        let mut loud = s.clone();
        apply_legacy_volume(&mut loud, 1.5);
        assert_eq!(loud, vec![1500, -1501, -1499, 32_767, -32_768, 5]);
        let mut soft = s.clone();
        apply_legacy_volume(&mut soft, 0.3);
        assert_eq!(soft, vec![300, -299, -299, 9000, -8999, 1]);
    }

    #[test]
    fn cached_frames_for_playback() {
        let audio = DisplayAudio::new(48_000, 6, None);
        let frames = [1i16, -1, 2, -2, 3, -3, 4, -4];
        assert!(audio.append_frames(&frames, 4, 2));
        assert_eq!(audio.channels(), 2);
        let mut out = vec![99i16; 12];
        audio.read_frames(2, 6, &mut out);
        assert_eq!(out, vec![3, -3, 4, -4, 0, 0, 0, 0, 0, 0, 0, 0]);
        out = vec![99; 4];
        audio.read_frames(-1, 2, &mut out);
        assert_eq!(out, vec![0, 0, 1, -1]);
        assert!(audio.append_frames(&frames, 4, 2));
        out = vec![99; 6];
        audio.read_frames(5, 3, &mut out);
        assert_eq!(out, vec![2, -2, 0, 0, 0, 0]);
        let blank = DisplayAudio::silence(44_100, 1000);
        assert_eq!(blank.channels(), 1);
        out = vec![99; 3];
        blank.read_frames(0, 3, &mut out);
        assert_eq!(out, vec![0, 0, 0]);
    }

    #[test]
    fn followed_cursor_keeps_the_video_position_in_sight() {
        let mut view = minute_view();
        assert_eq!(
            follow_cursor(&mut view, 144_000, 16),
            FollowedCursor {
                moved: false,
                x: Some(100.0)
            }
        );
        assert_eq!(view.position(), 0);
        let near = follow_cursor(&mut view, 1_400_000, 16);
        assert!(near.moved);
        assert_eq!(view.position(), 1_328_000 / 1440);
        assert!((near.x.unwrap() - (1_400_000.0 / 1440.0 - 922.0)).abs() < 1e-3);
        let back = follow_cursor(&mut view, 48_000 * 5, 16);
        assert!(back.moved);
        assert_eq!(view.position(), (48_000 * 5 - 50 * 1440) / 1440);
        assert!((back.x.unwrap() - 50.0).abs() <= 1.0);
    }

    #[test]
    fn followed_cursor_at_the_start_does_not_redraw_each_time() {
        let mut view = minute_view();
        assert_eq!(
            follow_cursor(&mut view, 48_000, 16),
            FollowedCursor {
                moved: false,
                x: Some(48_000.0 / 1440.0)
            }
        );
        assert_eq!(
            follow_cursor(&mut view, 0, 16),
            FollowedCursor {
                moved: false,
                x: Some(0.0)
            }
        );
        assert_eq!(view.position(), 0);
        let mut empty = AudioView::new();
        assert_eq!(
            follow_cursor(&mut empty, 48_000, 16),
            FollowedCursor::default()
        );
    }
}
