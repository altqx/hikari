use crate::checked::{ArithmeticError, Checked, Rounding, mul_div};
use crate::time::{DocumentTime, FrameRate, MICROS_PER_SECOND, VideoFrameIndex};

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
        let max_us_ceil = ((u64::MAX - (den - 1)) / num).min(i64::MAX as u64) as i64;
        Some(Self {
            num,
            den,
            div: FastDivU64::new(den),
            max_us_ceil,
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
        ordered: bool,
    },
}

/// Exact microsecond-to-frame timeline (CFR or indexed VFR).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameTimeline {
    data: TimelineData,
}

#[inline]
fn frame_position(rate: FrameRate, relative_us: i64) -> Checked<i64> {
    let fps = rate.frames_per_second();
    mul_div(
        relative_us,
        fps.numerator(),
        fps.denominator(),
        MICROS_PER_SECOND,
        Rounding::Ceil,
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
        }
    }

    pub fn indexed(starts: Vec<DocumentTime>) -> Self {
        let ordered = starts.windows(2).all(|pair| pair[0] < pair[1]);
        Self {
            data: TimelineData::Indexed { starts, ordered },
        }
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
                let index = frame_position(*rate, rel)?;
                bounded(index, *frame_count)
            }
            TimelineData::Indexed { starts, ordered } => {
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
