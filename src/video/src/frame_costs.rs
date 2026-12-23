use crate::overlay::{OverlaySize, RenderError};
use crate::subtitle_render::{SubtitleRendererPort, render_overlay};
use std::ops::Range;
use std::time::{Duration, Instant};

/// Up to `most` frames in a row with the most Lines on screen. `lines` are the start and end of
/// each Line and `starts` the start of each frame, in milliseconds.
pub fn busiest_frames(lines: &[(i64, i64)], starts: &[i64], most: usize) -> Range<usize> {
    let mut changes = vec![0i64; starts.len() + 1];
    for &(start, end) in lines {
        let first = starts.partition_point(|&frame| frame < start);
        let after = starts.partition_point(|&frame| frame < end);
        if first < after {
            changes[first] += 1;
            changes[after] -= 1;
        }
    }
    let mut shown = 0;
    let shown: Vec<i64> = changes[..starts.len()]
        .iter()
        .map(|change| {
            shown += change;
            shown
        })
        .collect();
    let length = most.min(shown.len());
    let mut sum: i64 = shown[..length].iter().sum();
    let mut best = (sum, 0);
    for at in length..shown.len() {
        sum += shown[at] - shown[at - length];
        if sum > best.0 {
            best = (sum, at + 1 - length);
        }
    }
    let mut frames = best.1..best.1 + length;
    while !frames.is_empty() && shown[frames.end - 1] == 0 {
        frames.end -= 1;
    }
    while !frames.is_empty() && shown[frames.start] == 0 {
        frames.start += 1;
    }
    frames
}

/// How many frames playback leaves out when the picture of each takes this long. It draws one
/// after the other, and always goes on with the newest that is due.
pub fn missed_frames(costs_ms: &[f64], frame_ms: f64) -> usize {
    let mut done = 0.0f64;
    let mut missed = 0;
    let mut frame = 0;
    while let Some(cost) = costs_ms.get(frame) {
        let begins = done.max(frame as f64 * frame_ms);
        let newest = (begins / frame_ms) as usize;
        if newest > frame {
            missed += newest.min(costs_ms.len()) - frame;
            frame = newest;
            continue;
        }
        done = begins + cost;
        frame += 1;
    }
    missed
}

/// How long each frame's subtitles take to draw, in milliseconds. It ends early after `most`, or
/// when `stopped` says so.
pub fn frame_costs(
    renderer: &mut dyn SubtitleRendererPort,
    times_us: &[i64],
    size: OverlaySize,
    most: Duration,
    stopped: &dyn Fn() -> bool,
) -> Result<Vec<f64>, RenderError> {
    let Some(&first) = times_us.first() else {
        return Ok(Vec::new());
    };
    render_overlay(renderer, first, size)?;
    let started = Instant::now();
    let mut costs = Vec::with_capacity(times_us.len());
    for &time in times_us {
        if stopped() || (started.elapsed() > most && !costs.is_empty()) {
            break;
        }
        let drawing = Instant::now();
        render_overlay(renderer, time, size)?;
        costs.push(drawing.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(costs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_misses_frames_only_when_drawing_falls_behind() {
        assert_eq!(missed_frames(&[], 40.0), 0);
        assert_eq!(missed_frames(&[40.0; 10], 40.0), 0);
        assert_eq!(
            missed_frames(&[70.0, 5.0, 5.0], 40.0),
            0,
            "caught up in time"
        );
        assert_eq!(missed_frames(&[90.0, 5.0, 5.0], 40.0), 1);
        assert_eq!(missed_frames(&[60.0; 9], 40.0), 3);
        assert_eq!(missed_frames(&[1000.0; 4], 40.0), 3);
    }

    #[test]
    fn the_busiest_frames_have_the_most_lines_and_no_empty_ones() {
        let starts: Vec<i64> = (0..100).map(|frame| frame * 40).collect();
        assert_eq!(busiest_frames(&[], &starts, 10), 0..0);
        assert_eq!(busiest_frames(&[(0, 100)], &[], 10), 0..0);
        assert_eq!(busiest_frames(&[(400, 520)], &starts, 10), 10..13);
        let lines = [(0, 4000), (2000, 2400), (2000, 2400), (2200, 2400)];
        assert_eq!(busiest_frames(&lines, &starts, 5), 55..60);
        assert_eq!(busiest_frames(&[(0, 9000)], &starts, 500), 0..100);
    }
}
