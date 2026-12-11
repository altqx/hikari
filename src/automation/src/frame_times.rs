// Ported from libaegisub/common/vfr.cpp (Aegisub 3.5.1):
// Copyright (c) 2010, Thomas Goyne <plorkyeran@aegisub.org>
//
// Permission to use, copy, modify, and distribute this software for any
// purpose with or without fee is hereby granted, provided that the above
// copyright notice and this permission notice appear in all copies.

pub const TIMECODES_DENOMINATOR: i64 = 1_000_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Timecodes {
    pub starts_ms: Vec<i64>,
    pub numerator: i64,
    pub last: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AegisubFrameTimes {
    starts: Vec<i64>,
    numerator: i64,
    last: i64,
}

impl AegisubFrameTimes {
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
        let numerator = frames * TIMECODES_DENOMINATOR * 1000 / back;
        let last = frames * TIMECODES_DENOMINATOR * 1000;
        Some(Self {
            starts: starts_ms,
            numerator,
            last,
        })
    }

    pub fn from_timecodes(timecodes: Timecodes) -> Self {
        Self {
            starts: timecodes.starts_ms,
            numerator: timecodes.numerator,
            last: timecodes.last,
        }
    }

    pub fn held_frames(&self) -> i64 {
        self.starts.len() as i64
    }

    pub fn fps(&self) -> f64 {
        self.numerator as f64 / TIMECODES_DENOMINATOR as f64
    }

    pub fn timecodes(&self) -> Timecodes {
        Timecodes {
            starts_ms: self.starts.clone(),
            numerator: self.numerator,
            last: self.last,
        }
    }

    pub fn frame_at(&self, ms: i64) -> i64 {
        if ms < 0 {
            return (ms * self.numerator / TIMECODES_DENOMINATOR - 999) / 1000;
        }
        let last_start = *self.starts.last().unwrap_or(&0);
        if ms > last_start {
            return ((ms + 1) * self.numerator - self.last - self.numerator / 2
                + (1000 * TIMECODES_DENOMINATOR - 1))
                / (1000 * TIMECODES_DENOMINATOR)
                + self.starts.len() as i64
                - 2;
        }
        let upper = self.starts.partition_point(|&start| start <= ms);
        upper as i64 - 1
    }

    pub fn start_of(&self, frame: i64) -> i64 {
        if frame < 0 {
            return frame * TIMECODES_DENOMINATOR * 1000 / self.numerator;
        }
        let size = self.starts.len() as i64;
        if frame >= size {
            return ((frame - size + 1) * 1000 * TIMECODES_DENOMINATOR
                + self.last
                + self.numerator / 2)
                / self.numerator;
        }
        self.starts[frame as usize]
    }

    pub fn frame_from_ms(&self, ms: i64) -> i64 {
        let reach = i64::MAX / self.numerator - 2;
        self.frame_at(ms.clamp(-reach, reach) - 1) + 1
    }

    pub fn ms_from_frame(&self, frame: i64) -> i64 {
        let reach = (i64::MAX - self.last - self.numerator) / (1000 * TIMECODES_DENOMINATOR) - 1;
        let frame = frame.clamp(-reach, self.starts.len() as i64 + reach - 1);
        let prev = self.start_of(frame - 1);
        let cur = self.start_of(frame);
        prev + (cur - prev + 1) / 2
    }
}
