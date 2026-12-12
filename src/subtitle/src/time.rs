use crate::checked::{
    ArithmeticError, Checked, Rounding, checked_add, checked_mul, checked_sub, compare_products,
    mul_div,
};
use std::cmp::Ordering;

pub const MICROS_PER_SECOND: i64 = 1_000_000;

/// Signed duration in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeDelta(i64);

impl TimeDelta {
    #[inline]
    pub const fn from_microseconds(microseconds: i64) -> Self {
        Self(microseconds)
    }

    #[inline]
    pub const fn from_milliseconds(milliseconds: i64) -> Checked<Self> {
        match checked_mul(milliseconds, 1000) {
            Ok(us) => Ok(Self(us)),
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub const fn microseconds(self) -> i64 {
        self.0
    }

    #[inline]
    pub const fn plus(self, other: Self) -> Checked<Self> {
        match checked_add(self.0, other.0) {
            Ok(us) => Ok(Self(us)),
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub const fn minus(self, other: Self) -> Checked<Self> {
        match checked_sub(self.0, other.0) {
            Ok(us) => Ok(Self(us)),
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub const fn negated(self) -> Checked<Self> {
        match checked_sub(0, self.0) {
            Ok(us) => Ok(Self(us)),
            Err(e) => Err(e),
        }
    }
}

/// A position on the subtitle timeline in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentTime(i64);

impl DocumentTime {
    #[inline]
    pub const fn from_microseconds(microseconds: i64) -> Self {
        Self(microseconds)
    }

    #[inline]
    pub const fn from_milliseconds(milliseconds: i64) -> Checked<Self> {
        match checked_mul(milliseconds, 1000) {
            Ok(us) => Ok(Self(us)),
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub const fn microseconds(self) -> i64 {
        self.0
    }

    #[inline]
    pub const fn plus(self, delta: TimeDelta) -> Checked<Self> {
        match checked_add(self.0, delta.microseconds()) {
            Ok(us) => Ok(Self(us)),
            Err(e) => Err(e),
        }
    }

    #[inline]
    pub const fn minus(self, other: Self) -> Checked<TimeDelta> {
        match checked_sub(self.0, other.0) {
            Ok(us) => Ok(TimeDelta(us)),
            Err(e) => Err(e),
        }
    }
}

/// Zero-based video frame index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VideoFrameIndex(i64);

impl VideoFrameIndex {
    #[inline]
    pub const fn new(index: i64) -> Self {
        Self(index)
    }

    #[inline]
    pub const fn value(self) -> i64 {
        self.0
    }

    #[inline]
    pub const fn minus(self, other: Self) -> Checked<i64> {
        checked_sub(self.0, other.0)
    }
}

/// One sample position across every audio channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AudioSampleFrame(i64);

impl AudioSampleFrame {
    #[inline]
    pub const fn new(index: i64) -> Self {
        Self(index)
    }

    #[inline]
    pub const fn value(self) -> i64 {
        self.0
    }
}

/// Half-open `[start, end)` interval; reversed ranges stay as authored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TimeRange {
    pub start: DocumentTime,
    pub end: DocumentTime,
}

impl TimeRange {
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.start.microseconds() == self.end.microseconds()
    }

    #[inline]
    pub const fn is_reversed(self) -> bool {
        self.end.microseconds() < self.start.microseconds()
    }

    #[inline]
    pub const fn contains(self, t: DocumentTime) -> bool {
        self.start.microseconds() <= t.microseconds() && t.microseconds() < self.end.microseconds()
    }
}

const fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Exact fraction with positive denominator in lowest terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rational {
    numerator: i64,
    denominator: i64,
}

impl Rational {
    #[inline]
    pub const fn integer(value: i64) -> Self {
        Self {
            numerator: value,
            denominator: 1,
        }
    }

    pub const fn make(mut numerator: i64, mut denominator: i64) -> Checked<Self> {
        if denominator == 0 {
            return Err(ArithmeticError::DivisionByZero);
        }
        if numerator == i64::MIN || denominator == i64::MIN {
            return Err(ArithmeticError::Overflow);
        }
        if denominator < 0 {
            numerator = -numerator;
            denominator = -denominator;
        }
        let g = gcd_u64(numerator.unsigned_abs(), denominator as u64) as i64;
        Ok(Self {
            numerator: numerator / g,
            denominator: denominator / g,
        })
    }

    #[inline]
    pub const fn numerator(self) -> i64 {
        self.numerator
    }

    #[inline]
    pub const fn denominator(self) -> i64 {
        self.denominator
    }
}

impl Ord for Rational {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        compare_products(
            self.numerator,
            other.denominator,
            other.numerator,
            self.denominator,
        )
    }
}

impl PartialOrd for Rational {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A time read positionally; the authored lexeme is kept for byte-exact saves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimeField {
    pub lexeme: Vec<u8>,
    pub value: DocumentTime,
}

/// An integer read like C `atoi`; the authored lexeme is kept for byte-exact saves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntField {
    pub lexeme: Vec<u8>,
    pub value: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Provenance {
    #[default]
    Exact,
    Estimated,
    Unknown,
}

/// Frames per second as an exact positive rational: 24000/1001 stays that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRate {
    pub numerator: i64,
    pub denominator: i64,
    pub provenance: Provenance,
}

impl FrameRate {
    pub const fn make(numerator: i64, denominator: i64, provenance: Provenance) -> Checked<Self> {
        let fps = match Rational::make(numerator, denominator) {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        if fps.numerator() <= 0 {
            return Err(ArithmeticError::InvalidRate);
        }
        Ok(Self {
            numerator: fps.numerator(),
            denominator: fps.denominator(),
            provenance,
        })
    }

    #[inline]
    pub const fn frames_per_second(self) -> Rational {
        Rational {
            numerator: self.numerator,
            denominator: self.denominator,
        }
    }

    #[inline]
    pub const fn provenance(self) -> Provenance {
        self.provenance
    }

    pub const fn seconds_at(self, index: VideoFrameIndex) -> Checked<Rational> {
        let top = match checked_mul(index.value(), self.denominator) {
            Ok(v) => v,
            Err(e) => return Err(e),
        };
        Rational::make(top, self.numerator)
    }
}

/// A media stream timestamp expressed as `ticks * seconds_per_tick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaTimestamp {
    pub ticks: i64,
    pub seconds_per_tick: Rational,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentTimeConversion {
    pub time: DocumentTime,
    pub exact: bool,
}

pub fn to_document_time(timestamp: MediaTimestamp) -> Checked<DocumentTimeConversion> {
    let tb = timestamp.seconds_per_tick;
    if tb.numerator() <= 0 {
        return Err(ArithmeticError::InvalidRate);
    }
    let scaled = checked_mul(tb.numerator(), MICROS_PER_SECOND)?;
    let us = mul_div(
        timestamp.ticks,
        scaled,
        tb.denominator(),
        1,
        Rounding::NearestTiesAway,
    )?;
    let floor = mul_div(
        timestamp.ticks,
        scaled,
        tb.denominator(),
        1,
        Rounding::Floor,
    );
    let ceil = mul_div(timestamp.ticks, scaled, tb.denominator(), 1, Rounding::Ceil);
    Ok(DocumentTimeConversion {
        time: DocumentTime::from_microseconds(us),
        exact: matches!((floor, ceil), (Ok(f), Ok(c)) if f == c),
    })
}
