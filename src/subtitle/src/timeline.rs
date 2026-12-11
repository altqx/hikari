use crate::checked::{ArithmeticError, Checked, Rounding, checked_add, checked_mul, mul_div};
use crate::time::{
    DocumentTime, FrameRate, MICROS_PER_SECOND, Provenance, Rational, VideoFrameIndex,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineDiagnosticKind {
    NotStrictlyIncreasing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineDiagnostic {
    pub kind: TimelineDiagnosticKind,
    pub frame: VideoFrameIndex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FastDivU64 {
    m_low: u64,
    shift: u32,
}

impl FastDivU64 {
    const fn new(d: u64) -> Self {
        debug_assert!(d >= 2 && d <= i64::MAX as u64);
        if d.is_power_of_two() {
            Self {
                m_low: 0,
                shift: d.trailing_zeros() - 1,
            }
        } else {
            let l = 64 - (d - 1).leading_zeros();
            let m = (1_u128 << (64 + l)) / (d as u128) + 1;
            let m_low = (m - (1_u128 << 64)) as u64;
            Self {
                m_low,
                shift: l - 1,
            }
        }
    }

    #[inline(always)]
    const fn div(self, n: u64) -> u64 {
        let t = ((n as u128 * self.m_low as u128) >> 64) as u64;
        (t + ((n - t) >> 1)) >> self.shift
    }
}

const fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConstantFast {
    num: u64,
    den: u64,
    div: FastDivU64,
    max_us_ceil: i64,
    max_us_floor: i64,
}

impl ConstantFast {
    fn from_rate(rate: FrameRate) -> Option<Self> {
        let fps = rate.frames_per_second();
        let num_128 = u128::try_from(fps.numerator()).ok()?;
        let den_128 = u128::try_from(fps.denominator())
            .ok()?
            .checked_mul(MICROS_PER_SECOND as u128)?;
        if num_128 == 0 || den_128 == 0 {
            return None;
        }
        let g = gcd_u128(num_128, den_128);
        let num = u64::try_from(num_128 / g).ok()?;
        let den = u64::try_from(den_128 / g).ok()?;
        if den < 2 || den > i64::MAX as u64 {
            return None;
        }
        let max_us_floor = (u64::MAX / num).min(i64::MAX as u64) as i64;
        let max_us_ceil = ((u64::MAX - (den - 1)) / num).min(i64::MAX as u64) as i64;
        Some(Self {
            num,
            den,
            div: FastDivU64::new(den),
            max_us_ceil,
            max_us_floor,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TimelineData {
    Constant {
        rate: FrameRate,
        origin: DocumentTime,
        frame_count: Option<i64>,
        fast: Option<ConstantFast>,
    },
    Indexed {
        starts: Vec<DocumentTime>,
        last_frame_end: Option<DocumentTime>,
        ordered: bool,
    },
}

/// Exact frame-to-microsecond and microsecond-to-frame timeline (CFR or indexed VFR).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameTimeline {
    data: TimelineData,
    diagnostics: Vec<TimelineDiagnostic>,
}

#[inline]
fn frame_position(rate: FrameRate, relative_us: i64, rounding: Rounding) -> Checked<i64> {
    let fps = rate.frames_per_second();
    mul_div(
        relative_us,
        fps.numerator(),
        fps.denominator(),
        MICROS_PER_SECOND,
        rounding,
    )
}

#[inline]
fn bounded(index: i64, frame_count: Option<i64>) -> Checked<VideoFrameIndex> {
    if index < 0 || frame_count.is_some_and(|count| index >= count) {
        return Err(ArithmeticError::OutOfRange);
    }
    Ok(VideoFrameIndex::new(index))
}

impl FrameTimeline {
    pub fn constant_rate(rate: FrameRate, origin: DocumentTime, frame_count: Option<i64>) -> Self {
        Self {
            data: TimelineData::Constant {
                rate,
                origin,
                frame_count,
                fast: ConstantFast::from_rate(rate),
            },
            diagnostics: Vec::new(),
        }
    }

    pub fn indexed(starts: Vec<DocumentTime>, last_frame_end: Option<DocumentTime>) -> Self {
        let mut diagnostics = Vec::new();
        for i in 1..starts.len() {
            if !(starts[i - 1] < starts[i]) {
                diagnostics.push(TimelineDiagnostic {
                    kind: TimelineDiagnosticKind::NotStrictlyIncreasing,
                    frame: VideoFrameIndex::new(i as i64),
                });
            }
        }
        let ordered = diagnostics.is_empty();
        Self {
            data: TimelineData::Indexed {
                starts,
                last_frame_end,
                ordered,
            },
            diagnostics,
        }
    }

    pub fn provenance(&self) -> Provenance {
        match &self.data {
            TimelineData::Constant { rate, .. } => rate.provenance(),
            TimelineData::Indexed {
                starts, ordered, ..
            } => {
                if *ordered && !starts.is_empty() {
                    Provenance::Exact
                } else {
                    Provenance::Estimated
                }
            }
        }
    }

    pub fn diagnostics(&self) -> &[TimelineDiagnostic] {
        &self.diagnostics
    }

    pub fn frame_count(&self) -> Option<i64> {
        match &self.data {
            TimelineData::Constant { frame_count, .. } => *frame_count,
            TimelineData::Indexed { starts, .. } => Some(starts.len() as i64),
        }
    }

    /// First frame with `B[i] >= t`.
    #[inline]
    pub fn frame_at_or_after(&self, t: DocumentTime) -> Checked<VideoFrameIndex> {
        if let TimelineData::Constant {
            origin,
            frame_count,
            fast: Some(f),
            ..
        } = &self.data
            && let Some(rel) = t.microseconds().checked_sub(origin.microseconds())
            && rel > 0
            && rel <= f.max_us_ceil
        {
            let q = f.div.div((rel as u64) * f.num + (f.den - 1)) as i64;
            return bounded(q, *frame_count);
        }
        self.frame_at_or_after_slow(t)
    }

    #[cold]
    #[inline(never)]
    fn frame_at_or_after_slow(&self, t: DocumentTime) -> Checked<VideoFrameIndex> {
        match &self.data {
            TimelineData::Constant {
                rate,
                origin,
                frame_count,
                ..
            } => {
                let rel = t.minus(*origin)?.microseconds();
                if rel <= 0 {
                    return bounded(0, *frame_count);
                }
                let index = frame_position(*rate, rel, Rounding::Ceil)?;
                bounded(index, *frame_count)
            }
            TimelineData::Indexed {
                starts, ordered, ..
            } => {
                if *ordered {
                    let pos = starts.partition_point(|&s| s < t);
                    if pos == starts.len() {
                        return Err(ArithmeticError::OutOfRange);
                    }
                    return Ok(VideoFrameIndex::new(pos as i64));
                }
                for (i, &s) in starts.iter().enumerate() {
                    if s >= t {
                        return Ok(VideoFrameIndex::new(i as i64));
                    }
                }
                Err(ArithmeticError::OutOfRange)
            }
        }
    }

    /// Frame with `B[i] <= t < B[i + 1]`.
    #[inline]
    pub fn frame_containing(&self, t: DocumentTime) -> Checked<VideoFrameIndex> {
        match &self.data {
            TimelineData::Constant {
                rate,
                origin,
                frame_count,
                fast,
            } => {
                let rel = t.minus(*origin)?.microseconds();
                if rel < 0 {
                    return Err(ArithmeticError::OutOfRange);
                }
                let index = if let Some(f) = fast
                    && rel <= f.max_us_floor
                {
                    let q = f.div.div((rel as u64) * f.num);
                    i64::try_from(q).map_err(|_| ArithmeticError::Overflow)?
                } else {
                    frame_position(*rate, rel, Rounding::Floor)?
                };
                bounded(index, *frame_count)
            }
            TimelineData::Indexed {
                starts,
                last_frame_end,
                ordered,
            } => {
                if starts.is_empty() || t < starts[0] {
                    return Err(ArithmeticError::OutOfRange);
                }
                let index = if *ordered {
                    starts.partition_point(|&s| s <= t) - 1
                } else {
                    let mut idx = 0;
                    for (i, &s) in starts.iter().enumerate() {
                        if s <= t {
                            idx = i;
                        } else {
                            break;
                        }
                    }
                    idx
                };
                if index + 1 == starts.len() {
                    let inside = match last_frame_end {
                        Some(end) => t < *end,
                        None => t == starts[index],
                    };
                    if !inside {
                        return Err(ArithmeticError::OutOfRange);
                    }
                }
                Ok(VideoFrameIndex::new(index as i64))
            }
        }
    }

    /// Last frame with `B[i] < end`.
    #[inline]
    pub fn last_frame_starting_before(&self, end: DocumentTime) -> Checked<VideoFrameIndex> {
        match &self.data {
            TimelineData::Constant {
                rate,
                origin,
                frame_count,
                fast,
            } => {
                let rel = end.minus(*origin)?.microseconds();
                if rel <= 0 {
                    return Err(ArithmeticError::OutOfRange);
                }
                let first = if let Some(f) = fast
                    && rel <= f.max_us_ceil
                {
                    let q = f.div.div((rel as u64) * f.num + (f.den - 1));
                    i64::try_from(q).map_err(|_| ArithmeticError::Overflow)?
                } else {
                    frame_position(*rate, rel, Rounding::Ceil)?
                };
                let mut index = first - 1;
                if let Some(count) = *frame_count
                    && index >= count
                {
                    index = count - 1;
                }
                bounded(index, *frame_count)
            }
            TimelineData::Indexed {
                starts, ordered, ..
            } => {
                let found = if *ordered {
                    let pos = starts.partition_point(|&s| s < end);
                    pos.checked_sub(1)
                } else {
                    let mut last = None;
                    for (i, &s) in starts.iter().enumerate() {
                        if s < end {
                            last = Some(i);
                        }
                    }
                    last
                };
                match found {
                    Some(i) => Ok(VideoFrameIndex::new(i as i64)),
                    None => Err(ArithmeticError::OutOfRange),
                }
            }
        }
    }

    /// Exact start of `frame` in microseconds.
    pub fn frame_start_microseconds(&self, frame: VideoFrameIndex) -> Checked<Rational> {
        match &self.data {
            TimelineData::Constant {
                rate,
                origin,
                frame_count,
                ..
            } => {
                if frame.value() < 0 || frame_count.is_some_and(|c| frame.value() >= c) {
                    return Err(ArithmeticError::OutOfRange);
                }
                let seconds = rate.seconds_at(frame)?;
                let den = seconds.denominator();
                let scaled_origin = checked_mul(origin.microseconds(), den)?;
                let offset = checked_mul(seconds.numerator(), MICROS_PER_SECOND)?;
                let total = checked_add(scaled_origin, offset)?;
                Rational::make(total, den)
            }
            TimelineData::Indexed { starts, .. } => {
                let Ok(idx) = usize::try_from(frame.value()) else {
                    return Err(ArithmeticError::OutOfRange);
                };
                let Some(&start) = starts.get(idx) else {
                    return Err(ArithmeticError::OutOfRange);
                };
                Ok(Rational::integer(start.microseconds()))
            }
        }
    }
}

/// Difference of `frame_at_or_after` indices (`target - anchor`).
pub fn frame_offset(
    timeline: &FrameTimeline,
    anchor: DocumentTime,
    target: DocumentTime,
) -> Checked<i64> {
    let a = timeline.frame_at_or_after(anchor)?;
    let b = timeline.frame_at_or_after(target)?;
    b.minus(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_div_matches_exact_division() {
        for d in [
            2_u64,
            3,
            4,
            5,
            7,
            16,
            25,
            1000,
            1_000_000,
            1_001_000,
            (1_u64 << 32) - 1,
            1_u64 << 32,
            (1_u64 << 32) + 1,
            i64::MAX as u64,
        ] {
            let fast = FastDivU64::new(d);
            let mut probes = vec![
                0,
                1,
                d.saturating_sub(1),
                d,
                d.saturating_add(1),
                d.saturating_mul(2).saturating_sub(1),
                d.saturating_mul(2),
                u64::MAX - 1,
                u64::MAX,
            ];
            let mut state = 0x1234_5678_9abc_def0_u64 ^ d;
            for _ in 0..256 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                probes.push(state);
            }
            for n in probes {
                assert_eq!(fast.div(n), n / d, "n={n}, d={d}");
            }
        }
    }
}
