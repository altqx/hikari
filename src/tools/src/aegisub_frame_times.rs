// Ported from libaegisub/common/vfr.cpp (Aegisub 3.5.1):
// Copyright (c) 2010, Thomas Goyne <plorkyeran@aegisub.org>
//
// Permission to use, copy, modify, and distribute this software for any
// purpose with or without fee is hereby granted, provided that the above
// copyright notice and this permission notice appear in all copies.
//
// THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
// WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
// MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
// ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
// WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
// ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
// OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

use crate::timecodes_file::{TIMECODES_DENOMINATOR, Timecodes, TimecodesFormat};

const DENOMINATOR: i64 = TIMECODES_DENOMINATOR;
const MAX_FPS: f64 = 1000.0;

/// A video's frame times as Aegisub's Lua API rounds them (`aegisub.frame_from_ms` and
/// `aegisub.ms_from_frame`), extrapolating past the last frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AegisubFrameTimes {
    starts: Vec<i64>,
    numerator: i64,
    last: i64,
}

impl AegisubFrameTimes {
    /// Returns `None` for fewer than two frames, unsorted starts, or non-increasing bounds.
    pub fn from_frame_starts(mut starts_ms: Vec<i64>) -> Option<Self> {
        if starts_ms.len() < 2
            || !starts_ms.windows(2).all(|w| w[0] <= w[1])
            || starts_ms.last()? <= starts_ms.first()?
        {
            return None;
        }
        let first = starts_ms[0];
        for start in &mut starts_ms {
            *start -= first;
        }
        let frames = starts_ms.len() as i64 - 1;
        let back = *starts_ms.last()?;
        let last = frames.checked_mul(DENOMINATOR * 1000)?;
        let numerator = last / back;
        (numerator > 0).then_some(Self {
            starts: starts_ms,
            numerator,
            last,
        })
    }

    pub fn from_fps(fps: f64) -> Option<Self> {
        let numerator = (fps * DENOMINATOR as f64).round();
        (numerator >= 1.0 && fps <= MAX_FPS).then(|| Self {
            starts: vec![0],
            numerator: numerator as i64,
            last: 0,
        })
    }

    pub fn from_timecodes(timecodes: &Timecodes) -> Self {
        Self {
            starts: timecodes.starts_ms.clone(),
            numerator: timecodes.numerator,
            last: timecodes.last,
        }
    }

    pub fn as_numbers(&self) -> impl Iterator<Item = i64> + '_ {
        [self.numerator, self.last]
            .into_iter()
            .chain(self.starts.iter().copied())
    }

    pub fn held_frames(&self) -> i64 {
        self.starts.len() as i64
    }

    pub fn fps(&self) -> f64 {
        self.numerator as f64 / DENOMINATOR as f64
    }

    pub fn timecodes(&self) -> Timecodes {
        Timecodes {
            format: TimecodesFormat::V2,
            starts_ms: self.starts.clone(),
            numerator: self.numerator,
            last: self.last,
        }
    }

    /// The frame showing at `ms`, as `agi::vfr::Framerate::FrameAtTime(ms, EXACT)`.
    pub fn frame_at(&self, ms: i64) -> i64 {
        if ms < 0 {
            return (ms.saturating_mul(self.numerator) / DENOMINATOR - 999) / 1000;
        }
        if ms > *self.starts.last().unwrap_or(&0) {
            return ((ms + 1).saturating_mul(self.numerator) - self.last - self.numerator / 2)
                .saturating_add(1000 * DENOMINATOR - 1)
                / (1000 * DENOMINATOR)
                + self.starts.len() as i64
                - 2;
        }
        self.starts.partition_point(|&t| t <= ms) as i64 - 1
    }

    /// The frame's own start in milliseconds, extrapolated past the held frames.
    pub fn start_of(&self, frame: i64) -> i64 {
        if frame < 0 {
            return frame.saturating_mul(DENOMINATOR * 1000) / self.numerator;
        }
        let size = self.starts.len() as i64;
        if frame >= size {
            return (frame - size + 1)
                .saturating_mul(1000 * DENOMINATOR)
                .saturating_add(self.last + self.numerator / 2)
                / self.numerator;
        }
        self.starts[frame as usize]
    }

    pub fn frame_from_ms(&self, ms: i64) -> i64 {
        let reach = i64::MAX / self.numerator - 2;
        self.frame_at(ms.clamp(-reach, reach) - 1) + 1
    }

    pub fn ms_from_frame(&self, frame: i64) -> i64 {
        let reach = (i64::MAX - self.last - self.numerator) / (1000 * DENOMINATOR) - 1;
        let frame = frame.clamp(-reach, self.starts.len() as i64 + reach - 1);
        let prev = self.start_of(frame - 1);
        let cur = self.start_of(frame);
        prev + (cur - prev + 1) / 2
    }
}
