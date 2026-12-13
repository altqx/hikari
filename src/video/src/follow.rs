/// Setting `video.moveToActiveLine` controlling when line selection seeks the video.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MoveToActiveLine {
    #[default]
    DoubleClickOnly = 0,
    EveryLineChange = 1,
    ClickOrEditWhenPaused = 2,
    ClickOrEdit = 3,
    EditWhenPaused = 4,
    Edit = 5,
}

impl MoveToActiveLine {
    pub const fn from_setting(value: i64) -> Self {
        match value {
            1 => Self::EveryLineChange,
            2 => Self::ClickOrEditWhenPaused,
            3 => Self::ClickOrEdit,
            4 => Self::EditWhenPaused,
            5 => Self::Edit,
            _ => Self::DoubleClickOnly,
        }
    }

    pub const fn should_seek(self, trigger: LineSelectionTrigger, is_playing: bool) -> bool {
        match trigger {
            LineSelectionTrigger::DoubleClick => true,
            LineSelectionTrigger::Keyboard => matches!(self, Self::EveryLineChange),
            LineSelectionTrigger::Click => match self {
                Self::EveryLineChange | Self::ClickOrEdit => true,
                Self::ClickOrEditWhenPaused => !is_playing,
                Self::DoubleClickOnly | Self::EditWhenPaused | Self::Edit => false,
            },
            LineSelectionTrigger::Edit => match self {
                Self::EveryLineChange | Self::ClickOrEdit | Self::Edit => true,
                Self::ClickOrEditWhenPaused | Self::EditWhenPaused => !is_playing,
                Self::DoubleClickOnly => false,
            },
        }
    }
}

/// Setting `video.playAfterSelection` controlling automatic playback after the video follows a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayAfterSelection {
    #[default]
    Nothing = 0,
    AudioToLineEnd = 1,
    VideoAndAudioToLineEnd = 2,
    VideoAndAudioToNextLineStart = 3,
}

impl PlayAfterSelection {
    pub const fn from_setting(value: i64) -> Self {
        match value {
            1 => Self::AudioToLineEnd,
            2 => Self::VideoAndAudioToLineEnd,
            3 => Self::VideoAndAudioToNextLineStart,
            _ => Self::Nothing,
        }
    }
}

/// User gesture that changed or updated the active subtitle line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSelectionTrigger {
    DoubleClick,
    Click,
    Keyboard,
    Edit,
}

/// Playback span requested after following a line selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoFollowPlaySpan {
    AudioOnly { start_ms: i64, end_ms: i64 },
    VideoAndAudio { start_ms: i64, end_ms: i64 },
}

/// Result of evaluating [`VideoFollowPolicy`] for an active-line transition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoFollowDecision {
    pub seek_ms: Option<i64>,
    pub play_span: Option<VideoFollowPlaySpan>,
}

/// Live policy pairing `video.moveToActiveLine` and `video.playAfterSelection`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoFollowPolicy {
    pub move_to_active_line: MoveToActiveLine,
    pub play_after_selection: PlayAfterSelection,
}

impl VideoFollowPolicy {
    pub const fn from_settings(move_to_active_line: i64, play_after_selection: i64) -> Self {
        Self {
            move_to_active_line: MoveToActiveLine::from_setting(move_to_active_line),
            play_after_selection: PlayAfterSelection::from_setting(play_after_selection),
        }
    }

    pub const fn decide(
        self,
        trigger: LineSelectionTrigger,
        is_playing: bool,
        line_start_ms: i64,
        line_end_ms: i64,
        next_line_start_ms: Option<i64>,
    ) -> VideoFollowDecision {
        if !self.move_to_active_line.should_seek(trigger, is_playing) {
            return VideoFollowDecision {
                seek_ms: None,
                play_span: None,
            };
        }
        let start_ms = if line_start_ms > 0 { line_start_ms } else { 0 };
        let play_span = match self.play_after_selection {
            PlayAfterSelection::Nothing => None,
            PlayAfterSelection::AudioToLineEnd => {
                if line_end_ms > start_ms {
                    Some(VideoFollowPlaySpan::AudioOnly {
                        start_ms,
                        end_ms: line_end_ms,
                    })
                } else {
                    None
                }
            }
            PlayAfterSelection::VideoAndAudioToLineEnd => {
                if line_end_ms > start_ms {
                    Some(VideoFollowPlaySpan::VideoAndAudio {
                        start_ms,
                        end_ms: line_end_ms,
                    })
                } else {
                    None
                }
            }
            PlayAfterSelection::VideoAndAudioToNextLineStart => {
                let end_ms = match next_line_start_ms {
                    Some(next) if next > start_ms => next,
                    _ => line_end_ms,
                };
                if end_ms > start_ms {
                    Some(VideoFollowPlaySpan::VideoAndAudio { start_ms, end_ms })
                } else {
                    None
                }
            }
        };
        VideoFollowDecision {
            seek_ms: Some(start_ms),
            play_span,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_to_active_line_matrix_handles_all_modes_and_playback_states() {
        let triggers = [
            LineSelectionTrigger::DoubleClick,
            LineSelectionTrigger::Click,
            LineSelectionTrigger::Keyboard,
            LineSelectionTrigger::Edit,
        ];
        let cases: &[(i64, bool, [bool; 4])] = &[
            (0, false, [true, false, false, false]),
            (0, true, [true, false, false, false]),
            (1, false, [true, true, true, true]),
            (1, true, [true, true, true, true]),
            (2, false, [true, true, false, true]),
            (2, true, [true, false, false, false]),
            (3, false, [true, true, false, true]),
            (3, true, [true, true, false, true]),
            (4, false, [true, false, false, true]),
            (4, true, [true, false, false, false]),
            (5, false, [true, false, false, true]),
            (5, true, [true, false, false, true]),
            (99, false, [true, false, false, false]),
        ];

        for &(setting, playing, expected) in cases {
            let mode = MoveToActiveLine::from_setting(setting);
            for (trigger, expect_seek) in triggers.into_iter().zip(expected) {
                assert_eq!(
                    mode.should_seek(trigger, playing),
                    expect_seek,
                    "setting={setting} playing={playing} trigger={trigger:?}"
                );
            }
        }
    }

    #[test]
    fn play_after_selection_computes_spans_and_gates_on_seek() {
        let skipped = VideoFollowPolicy::from_settings(0, 2).decide(
            LineSelectionTrigger::Click,
            false,
            1_000,
            2_500,
            Some(3_000),
        );
        assert_eq!(
            skipped,
            VideoFollowDecision {
                seek_ms: None,
                play_span: None
            }
        );

        let audio = VideoFollowPolicy::from_settings(1, 1).decide(
            LineSelectionTrigger::Click,
            false,
            1_000,
            2_500,
            Some(3_000),
        );
        assert_eq!(
            audio,
            VideoFollowDecision {
                seek_ms: Some(1_000),
                play_span: Some(VideoFollowPlaySpan::AudioOnly {
                    start_ms: 1_000,
                    end_ms: 2_500,
                }),
            }
        );

        let video_line = VideoFollowPolicy::from_settings(1, 2).decide(
            LineSelectionTrigger::Keyboard,
            false,
            1_000,
            2_500,
            Some(3_000),
        );
        assert_eq!(
            video_line,
            VideoFollowDecision {
                seek_ms: Some(1_000),
                play_span: Some(VideoFollowPlaySpan::VideoAndAudio {
                    start_ms: 1_000,
                    end_ms: 2_500,
                }),
            }
        );

        let to_next = VideoFollowPolicy::from_settings(1, 3).decide(
            LineSelectionTrigger::Click,
            false,
            1_000,
            2_500,
            Some(4_200),
        );
        assert_eq!(
            to_next.play_span,
            Some(VideoFollowPlaySpan::VideoAndAudio {
                start_ms: 1_000,
                end_ms: 4_200,
            })
        );

        let to_next_fallback = VideoFollowPolicy::from_settings(1, 3).decide(
            LineSelectionTrigger::Click,
            false,
            1_000,
            2_500,
            None,
        );
        assert_eq!(
            to_next_fallback.play_span,
            Some(VideoFollowPlaySpan::VideoAndAudio {
                start_ms: 1_000,
                end_ms: 2_500,
            })
        );

        let zero_len = VideoFollowPolicy::from_settings(1, 2).decide(
            LineSelectionTrigger::Click,
            false,
            1_500,
            1_500,
            None,
        );
        assert_eq!(zero_len.seek_ms, Some(1_500));
        assert_eq!(zero_len.play_span, None);
    }
}
