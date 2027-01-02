use hikari_seams::MediaTimeline;

/// The start of the frame at `ms`, `None` after the video.
pub fn frame_start(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let frame = timeline.frame_at_ms(ms)?;
    let (start, end) = timeline.frame_bounds_ms(frame)?;
    let is_last = frame + 1 >= timeline.timecodes().frame_count();
    let after_the_video = is_last && ms >= end;
    (!after_the_video).then_some(start)
}

/// The start of the first frame that a start at `ms` shows on.
pub fn first_shown(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let start = frame_start(timeline, ms)?;
    if start >= ms {
        return Some(start);
    }
    let next = timeline.ms_at_frame(timeline.frame_at_ms(ms)? + 1);
    next.filter(|&next| next >= ms).or(Some(start))
}

pub fn nearest_start(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let start = frame_start(timeline, ms)?;
    if ms - start <= 1 {
        return Some(ms);
    }
    let next = first_shown(timeline, ms).filter(|next| (ms..=ms + 1).contains(next));
    next.or(Some(start))
}

pub fn nearest_end(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let (_, end) = timeline.frame_bounds_ms(timeline.frame_at_ms(ms)?)?;
    if (ms..=ms + 1).contains(&end) {
        return Some(end);
    }
    nearest_start(timeline, ms)
}

#[cfg(test)]
mod tests {
    use hikari_seams::Timecodes;

    use super::*;

    #[test]
    fn a_marked_line_gets_its_first_frame_and_a_file_its_own() {
        let mut timeline = MediaTimeline::new();
        timeline.set_timecodes(Timecodes::cfr(25, 1, 100));
        let starts = |ms| {
            [first_shown, nearest_start, frame_start].map(|start| start(&timeline, ms).unwrap())
        };
        assert_eq!(starts(60), [80, 40, 40]);
        assert_eq!(starts(80), [80, 80, 80]);
        assert_eq!(starts(79), [80, 80, 40]);
        assert_eq!(starts(81), [120, 81, 80]);
        assert_eq!(starts(3_990), [3_960, 3_960, 3_960]);
        assert_eq!(nearest_end(&timeline, 3_999), Some(4_000));
        assert_eq!(nearest_end(&timeline, 3_998), Some(3_960));
        assert_eq!(nearest_end(&timeline, 60), Some(40));
        for start in [first_shown, nearest_start, frame_start] {
            assert_eq!(start(&timeline, 4_000), None);
            assert_eq!(start(&timeline, 720_000), None);
        }

        timeline.set_timecodes(Timecodes::cfr(24_000, 1_001, 100));
        for start in [42, 83, 125, 167] {
            assert_eq!(nearest_start(&timeline, start), Some(start));
        }
    }
}
