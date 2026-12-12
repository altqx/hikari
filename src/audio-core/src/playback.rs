use std::sync::Arc;

use crate::display_audio::DisplayAudio;
use crate::view::AudioView;

pub trait AudioPlayerPort {
    fn play(&mut self, start: i64, count: i64);
    fn stop(&mut self);
    fn playing(&self) -> bool;
    fn position(&self) -> i64;
    fn start_position(&self) -> i64;
    fn end_position(&self) -> i64;
    fn set_end_position(&mut self, end: i64);
    fn set_volume(&mut self, volume: f64);
    fn set_speed(&mut self, _speed: f64) {}
    fn play_clip(&mut self, _clip: Arc<DisplayAudio>) -> bool {
        false
    }
    fn close(&mut self) {}
}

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
    let mut start = (i64::from(start_ms) * i64::from(sample_rate) / 1000) as i32;
    let mut end = if end_ms != -1 {
        (i64::from(end_ms) * i64::from(sample_rate) / 1000) as i32
    } else {
        (num_samples - 1) as i32
    };
    if start < 0 {
        start = 0;
    }
    if i64::from(start) >= num_samples {
        start = (num_samples - 1) as i32;
    }
    if i64::from(end) >= num_samples {
        end = (num_samples - 1) as i32;
    }
    if end < start {
        end = start;
    }
    PlayRange {
        start: i64::from(start),
        count: i64::from(end) - i64::from(start),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redraw {
    None,
    Cursor,
    Image,
}

pub struct AudioPlayback<P: AudioPlayerPort> {
    player: P,
    to_end: bool,
    last_position_ms: i32,
    last_end_ms: i32,
    timer: bool,
    paint: bool,
    x: f32,
}

impl<P: AudioPlayerPort> AudioPlayback<P> {
    pub const STOP_AFTER_END: i64 = 8192;
    pub const EDGE: i32 = 50;

    pub fn new(player: P) -> Self {
        Self {
            player,
            to_end: false,
            last_position_ms: 0,
            last_end_ms: 5000,
            timer: false,
            paint: false,
            x: -1.0,
        }
    }

    pub fn player(&self) -> &P {
        &self.player
    }

    pub fn player_mut(&mut self) -> &mut P {
        &mut self.player
    }

    pub fn play(
        &mut self,
        sample_rate: i32,
        sample_count: i64,
        start_ms: i32,
        end_ms: i32,
    ) -> PlayRange {
        self.to_end = end_ms < 0;
        self.last_end_ms = end_ms;
        let range = legacy_play_range(sample_rate, sample_count, start_ms, end_ms);
        self.player.play(range.start, range.count);
        self.timer = true;
        range
    }

    pub fn stop(&mut self, sample_rate: i32, sample_count: i64) -> Option<PlayRange> {
        if !self.player.playing() {
            return Some(self.play(
                sample_rate,
                sample_count,
                self.last_position_ms,
                self.last_end_ms,
            ));
        }
        self.last_position_ms = if sample_rate > 0 {
            (self.player.position() * 1000 / i64::from(sample_rate)) as i32
        } else {
            0
        };
        self.player.stop();
        self.timer = false;
        self.paint = false;
        None
    }

    pub fn playing(&self) -> bool {
        self.player.playing()
    }

    pub fn playing_to_end(&self) -> bool {
        self.to_end
    }

    pub fn last_position_ms(&self) -> i32 {
        self.last_position_ms
    }

    pub fn last_end_ms(&self) -> i32 {
        self.last_end_ms
    }

    pub fn timer_running(&self) -> bool {
        self.timer
    }

    pub fn cursor_painted(&self) -> bool {
        self.paint
    }

    pub fn cursor_x(&self) -> f32 {
        self.x
    }

    pub fn hide_cursor(&mut self) {
        self.paint = false;
    }

    pub fn tick(&mut self, view: &mut AudioView, scrollbar_thickness: i32, follow: bool) -> Redraw {
        if !self.timer {
            return Redraw::None;
        }
        self.x = -1.0;
        if !self.player.playing() {
            self.paint = false;
            return Redraw::None;
        }
        self.paint = true;
        let position = self.player.position();
        if position > self.player.start_position() && position < self.player.end_position() {
            let pos_x = view.x_at_sample(position) as i32;
            if follow && (pos_x < Self::EDGE || pos_x > view.width() - Self::EDGE) {
                let go_to =
                    (position - i64::from(Self::EDGE) * i64::from(view.samples())).max(0) as i32;
                view.update_position(i64::from(go_to), true, scrollbar_thickness);
                return Redraw::Image;
            }
            self.x = view.x_at_sample(position);
            if !(self.x >= 0.0 && self.x < view.width() as f32) {
                self.paint = false;
            }
            return Redraw::Cursor;
        }
        self.paint = false;
        if position > self.player.end_position() + Self::STOP_AFTER_END {
            self.player.stop();
            self.timer = false;
        }
        Redraw::Cursor
    }
}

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
    let edge = AudioPlayback::<DummyPlayer>::EDGE;
    let at = view.x_at_sample(sample);
    if at < edge as f32 || at > (view.width() - edge) as f32 {
        let before = view.position();
        let target = (sample - i64::from(edge) * i64::from(view.samples())).max(0);
        view.update_position(target, true, scrollbar_thickness);
        out.moved = view.position() != before;
    }
    let x = view.x_at_sample(sample);
    if x >= 0.0 && x < view.width() as f32 {
        out.x = Some(x);
    }
    out
}

struct DummyPlayer;
impl AudioPlayerPort for DummyPlayer {
    fn play(&mut self, _: i64, _: i64) {}
    fn stop(&mut self) {}
    fn playing(&self) -> bool {
        false
    }
    fn position(&self) -> i64 {
        0
    }
    fn start_position(&self) -> i64 {
        0
    }
    fn end_position(&self) -> i64 {
        0
    }
    fn set_end_position(&mut self, _: i64) {}
    fn set_volume(&mut self, _: f64) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcm::{apply_legacy_volume, playback_volume_from_slider};

    #[derive(Default)]
    struct FakePlayer {
        plays: Vec<PlayRange>,
        on: bool,
        pos: i64,
        start: i64,
        end: i64,
        stops: i32,
        volume: f64,
    }

    impl AudioPlayerPort for FakePlayer {
        fn play(&mut self, s: i64, count: i64) {
            self.plays.push(PlayRange { start: s, count });
            self.on = true;
            self.start = s;
            self.pos = s;
            self.end = s + count;
        }
        fn stop(&mut self) {
            self.on = false;
            self.stops += 1;
        }
        fn playing(&self) -> bool {
            self.on
        }
        fn position(&self) -> i64 {
            if self.on { self.pos } else { 0 }
        }
        fn start_position(&self) -> i64 {
            self.start
        }
        fn end_position(&self) -> i64 {
            self.end
        }
        fn set_end_position(&mut self, e: i64) {
            self.end = e;
        }
        fn set_volume(&mut self, v: f64) {
            self.volume = v;
        }
    }

    const RATE: i32 = 44_100;
    const COUNT: i64 = 441_000;

    fn play_mode(
        mode: PlayMode,
        start: i32,
        end: i32,
        mark: Option<i32>,
        mark_play: i32,
    ) -> PlayRange {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let Some(req) = legacy_play_request(mode, start, end, mark, mark_play) else {
            return PlayRange {
                start: -1,
                count: -1,
            };
        };
        playback.play(RATE, COUNT, req.start_ms, req.end_ms);
        assert_eq!(playback.player().plays.len(), 1);
        playback.player().plays[0]
    }

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    // parity: AudioPlayback.RequestPerMode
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

    // parity: AudioPlayback.RangeHandedToThePlayerPerMode
    #[test]
    fn range_handed_to_the_player_per_mode() {
        assert_eq!(
            play_mode(PlayMode::Selection, 1234, 5678, None, 1000),
            PlayRange {
                start: 54_419,
                count: 250_399 - 54_419
            }
        );
        assert_eq!(
            play_mode(PlayMode::Line, 1234, 5678, None, 1000),
            PlayRange {
                start: 54_419,
                count: 250_399 - 54_419
            }
        );
        assert_eq!(
            play_mode(PlayMode::Before500, 1234, 5678, None, 1000),
            PlayRange {
                start: 32_369,
                count: 54_419 - 32_369
            }
        );
        assert_eq!(
            play_mode(PlayMode::After500, 1234, 5678, None, 1000),
            PlayRange {
                start: 250_399,
                count: 272_449 - 250_399
            }
        );
        assert_eq!(
            play_mode(PlayMode::First500, 1234, 5678, None, 1000),
            PlayRange {
                start: 54_419,
                count: 76_469 - 54_419
            }
        );
        assert_eq!(
            play_mode(PlayMode::Last500, 1234, 5678, None, 1000),
            PlayRange {
                start: 228_349,
                count: 250_399 - 228_349
            }
        );
        assert_eq!(
            play_mode(PlayMode::BeforeMark, 1234, 5678, Some(3000), 1000),
            PlayRange {
                start: 88_200,
                count: 44_100
            }
        );
        assert_eq!(
            play_mode(PlayMode::AfterMark, 1234, 5678, Some(3000), 1000),
            PlayRange {
                start: 132_300,
                count: 44_100
            }
        );
        assert_eq!(
            play_mode(PlayMode::ToEnd, 1234, 5678, None, 1000),
            PlayRange {
                start: 54_419,
                count: COUNT - 1 - 54_419
            }
        );
    }

    // parity: AudioPlayback.PlayRangeClamps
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
    }

    // parity: AudioPlayback.PlayingToEndFollowsANegativeEnd
    #[test]
    fn playing_to_end_follows_a_negative_end() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        playback.play(RATE, COUNT, 1000, -1);
        assert!(playback.playing_to_end());
        playback.play(RATE, COUNT, 1000, 2000);
        assert!(!playback.playing_to_end());
        playback.play(RATE, COUNT, 1000, -2);
        assert!(playback.playing_to_end());
        assert_eq!(
            *playback.player().plays.last().unwrap(),
            PlayRange {
                start: 44_100,
                count: 0
            }
        );
        assert!(playback.timer_running());
    }

    // parity: AudioPlayback.StopRemembersAndReplays
    #[test]
    fn stop_remembers_and_replays() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let replay = playback.stop(RATE, COUNT);
        assert_eq!(
            replay,
            Some(PlayRange {
                start: 0,
                count: 220_500
            })
        );
        assert_eq!(playback.player().stops, 0);

        playback.play(RATE, COUNT, 1234, 5678);
        playback.player_mut().pos = 66_150;
        assert_eq!(playback.stop(RATE, COUNT), None);
        assert_eq!(playback.player().stops, 1);
        assert!(!playback.player().on);
        assert_eq!(playback.last_position_ms(), 1500);
        assert!(!playback.timer_running());
        let replay = playback.stop(RATE, COUNT);
        assert_eq!(
            replay,
            Some(PlayRange {
                start: 66_150,
                count: 250_399 - 66_150
            })
        );
        assert!(playback.player().on);

        playback.player_mut().pos = 260_000;
        playback.stop(RATE, COUNT);
        assert_eq!(playback.last_position_ms(), 5895);
        let replay = playback.stop(RATE, COUNT);
        assert_eq!(
            replay,
            Some(PlayRange {
                start: 259_969,
                count: 0
            })
        );

        playback.play(RATE, COUNT, 2000, -1);
        playback.player_mut().pos = 132_300;
        playback.stop(RATE, COUNT);
        let replay = playback.stop(RATE, COUNT);
        assert_eq!(
            replay,
            Some(PlayRange {
                start: 132_300,
                count: COUNT - 1 - 132_300
            })
        );
        assert!(playback.playing_to_end());

        playback.player_mut().on = false;
        let stops = playback.player().stops;
        assert!(playback.stop(RATE, COUNT).is_some());
        assert_eq!(playback.player().stops, stops);
    }

    // parity: AudioPlayback.CursorFollowsThePosition
    #[test]
    fn cursor_follows_the_position() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let mut view = minute_view();
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::None);
        playback.play(48_000, 48_000 * 60, 1000, 40_000);

        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Cursor);
        assert!(!playback.cursor_painted());

        playback.player_mut().pos = 144_000;
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Cursor);
        assert!(playback.cursor_painted());
        assert_eq!(playback.cursor_x(), 100.0);

        playback.player_mut().pos = 1_400_000;
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Image);
        assert_eq!(view.position(), 1_328_000 / 1440);
        assert_eq!(playback.cursor_x(), -1.0);

        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Cursor);
        assert!(playback.cursor_painted());
        assert!((playback.cursor_x() - (1_400_000.0 / 1440.0 - 922.0)).abs() < 1e-3);
    }

    // parity: AudioPlayback.NotFollowingKeepsTheViewWhileTheCursorPlaysOn
    #[test]
    fn not_following_keeps_the_view_while_the_cursor_plays_on() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let mut view = minute_view();
        playback.play(48_000, 48_000 * 60, 1000, 40_000);
        playback.player_mut().pos = 1_500_000;
        assert_eq!(playback.tick(&mut view, 16, false), Redraw::Cursor);
        assert_eq!(view.position(), 0);
        assert!(!playback.cursor_painted());

        playback.player_mut().pos = 60_000;
        assert_eq!(playback.tick(&mut view, 16, false), Redraw::Cursor);
        assert_eq!(view.position(), 0);
        assert!(playback.cursor_painted());
        assert_eq!(playback.cursor_x(), 60_000.0 / 1440.0);
    }

    // parity: AudioPlayback.CursorNotDrawnInTheFirstFiftyColumns
    #[test]
    fn cursor_not_drawn_in_the_first_fifty_columns() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let mut view = minute_view();
        playback.play(48_000, 48_000 * 60, 0, 10_000);
        playback.player_mut().pos = 48_000;
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Image);
        assert_eq!(view.position(), 0);
        assert_eq!(playback.cursor_x(), -1.0);
        playback.player_mut().pos = 72_000 + 1440;
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Cursor);
        assert_eq!(playback.cursor_x(), 51.0);
    }

    // parity: AudioPlayback.StopsPastTheEnd
    #[test]
    fn stops_past_the_end() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let mut view = minute_view();
        playback.play(48_000, 48_000 * 60, 1000, 3000);
        playback.player_mut().pos = 100_000;
        playback.tick(&mut view, 16, true);
        assert!(playback.cursor_painted());
        playback.player_mut().pos = 144_000;
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::Cursor);
        assert!(!playback.cursor_painted());
        assert!(playback.player().on);
        playback.player_mut().pos = 144_000 + 8192;
        playback.tick(&mut view, 16, true);
        assert!(playback.player().on);
        assert!(playback.timer_running());
        playback.player_mut().pos = 144_000 + 8193;
        playback.tick(&mut view, 16, true);
        assert!(!playback.player().on);
        assert!(!playback.timer_running());
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::None);
        assert_eq!(playback.last_position_ms(), 0);
    }

    // parity: AudioPlayback.StoppedPlayerClearsTheCursorWithoutARedraw
    #[test]
    fn stopped_player_clears_the_cursor_without_a_redraw() {
        let mut playback = AudioPlayback::new(FakePlayer::default());
        let mut view = minute_view();
        playback.play(48_000, 48_000 * 60, 1000, 1050);
        playback.player_mut().pos = 49_000;
        playback.tick(&mut view, 16, true);
        assert!(playback.cursor_painted());
        playback.player_mut().on = false;
        assert_eq!(playback.tick(&mut view, 16, true), Redraw::None);
        assert!(!playback.cursor_painted());
        assert!(playback.timer_running());
    }

    // parity: AudioPlayback.Volume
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

    // parity: AudioPlayback.CachedFramesForPlayback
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

    // parity: AudioPlayback.FollowedCursorKeepsTheVideoPositionInSight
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

    // parity: AudioPlayback.FollowedCursorAtTheStartDoesNotRedrawEachTime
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
