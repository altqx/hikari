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

const INLINE_LEXEME_CAP: usize = 14;

#[derive(Clone)]
enum CompactLexemeRepr {
    Inline {
        len: u8,
        bytes: [u8; INLINE_LEXEME_CAP],
    },
    Heap(Box<Box<[u8]>>),
}

/// Authored field bytes stored inline up to 14 bytes (covering canonical ints, ASS and SRT times)
/// and on the heap only for longer non-canonical lexemes.
#[derive(Clone)]
pub struct CompactLexeme(CompactLexemeRepr);

impl Default for CompactLexeme {
    #[inline]
    fn default() -> Self {
        Self(CompactLexemeRepr::Inline {
            len: 0,
            bytes: [0; INLINE_LEXEME_CAP],
        })
    }
}

impl CompactLexeme {
    #[inline]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() <= INLINE_LEXEME_CAP {
            let mut buf = [0u8; INLINE_LEXEME_CAP];
            buf[..bytes.len()].copy_from_slice(bytes);
            Self(CompactLexemeRepr::Inline {
                len: bytes.len() as u8,
                bytes: buf,
            })
        } else {
            Self(CompactLexemeRepr::Heap(Box::new(bytes.into())))
        }
    }

    #[inline]
    pub fn from_vec(vec: Vec<u8>) -> Self {
        if vec.len() <= INLINE_LEXEME_CAP {
            Self::from_bytes(&vec)
        } else {
            Self(CompactLexemeRepr::Heap(Box::new(vec.into_boxed_slice())))
        }
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        match &self.0 {
            CompactLexemeRepr::Inline { len, bytes } => &bytes[..usize::from(*len)],
            CompactLexemeRepr::Heap(boxed) => boxed,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    #[inline]
    pub fn is_inline(&self) -> bool {
        matches!(self.0, CompactLexemeRepr::Inline { .. })
    }

    #[inline]
    pub fn heap_bytes(&self) -> usize {
        match &self.0 {
            CompactLexemeRepr::Inline { .. } => 0,
            CompactLexemeRepr::Heap(boxed) => std::mem::size_of::<Box<[u8]>>() + boxed.len(),
        }
    }
}

impl std::ops::Deref for CompactLexeme {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl AsRef<[u8]> for CompactLexeme {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::borrow::Borrow<[u8]> for CompactLexeme {
    #[inline]
    fn borrow(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::fmt::Debug for CompactLexeme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_slice(), f)
    }
}

impl PartialEq for CompactLexeme {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for CompactLexeme {}

impl std::hash::Hash for CompactLexeme {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_slice().hash(state);
    }
}

impl PartialEq<[u8]> for CompactLexeme {
    #[inline]
    fn eq(&self, other: &[u8]) -> bool {
        self.as_slice() == other
    }
}

impl PartialEq<&[u8]> for CompactLexeme {
    #[inline]
    fn eq(&self, other: &&[u8]) -> bool {
        self.as_slice() == *other
    }
}

impl<const N: usize> PartialEq<[u8; N]> for CompactLexeme {
    #[inline]
    fn eq(&self, other: &[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<&[u8; N]> for CompactLexeme {
    #[inline]
    fn eq(&self, other: &&[u8; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl PartialEq<Vec<u8>> for CompactLexeme {
    #[inline]
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl From<&[u8]> for CompactLexeme {
    #[inline]
    fn from(bytes: &[u8]) -> Self {
        Self::from_bytes(bytes)
    }
}

impl<const N: usize> From<&[u8; N]> for CompactLexeme {
    #[inline]
    fn from(bytes: &[u8; N]) -> Self {
        Self::from_bytes(bytes)
    }
}

impl From<Vec<u8>> for CompactLexeme {
    #[inline]
    fn from(vec: Vec<u8>) -> Self {
        Self::from_vec(vec)
    }
}

impl From<&str> for CompactLexeme {
    #[inline]
    fn from(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl From<String> for CompactLexeme {
    #[inline]
    fn from(s: String) -> Self {
        Self::from_vec(s.into_bytes())
    }
}

fn format_i64_inline(value: i64) -> CompactLexeme {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut mag = value.unsigned_abs();
    loop {
        i -= 1;
        buf[i] = b'0' + (mag % 10) as u8;
        mag /= 10;
        if mag == 0 {
            break;
        }
    }
    if value < 0 {
        i -= 1;
        buf[i] = b'-';
    }
    CompactLexeme::from_bytes(&buf[i..])
}

fn format_ass_time_inline(milliseconds: i64) -> CompactLexeme {
    if milliseconds < 0 {
        let (csec, sec, min, hours) = (
            milliseconds / 10,
            milliseconds / 1000,
            milliseconds / 60_000,
            milliseconds / 3_600_000,
        );
        return CompactLexeme::from(format!(
            "{hours}:{:02}:{:02}.{:02}",
            min % 60,
            sec % 60,
            csec % 100
        ));
    }
    let ms = milliseconds as u64;
    let csec = ((ms / 10) % 100) as u8;
    let sec = ((ms / 1000) % 60) as u8;
    let min = ((ms / 60_000) % 60) as u8;
    let mut hours = ms / 3_600_000;
    let mut buf = [0u8; 32];
    let mut i = buf.len();
    buf[i - 1] = b'0' + csec % 10;
    buf[i - 2] = b'0' + csec / 10;
    buf[i - 3] = b'.';
    buf[i - 4] = b'0' + sec % 10;
    buf[i - 5] = b'0' + sec / 10;
    buf[i - 6] = b':';
    buf[i - 7] = b'0' + min % 10;
    buf[i - 8] = b'0' + min / 10;
    buf[i - 9] = b':';
    i -= 9;
    loop {
        i -= 1;
        buf[i] = b'0' + (hours % 10) as u8;
        hours /= 10;
        if hours == 0 {
            break;
        }
    }
    CompactLexeme::from_bytes(&buf[i..])
}

/// A time read positionally; the authored lexeme is kept for byte-exact saves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimeField {
    pub lexeme: CompactLexeme,
    pub value: DocumentTime,
}

impl TimeField {
    #[inline]
    pub fn new(value: DocumentTime, lexeme: impl Into<CompactLexeme>) -> Self {
        Self {
            lexeme: lexeme.into(),
            value,
        }
    }

    #[inline]
    pub fn empty(value: DocumentTime) -> Self {
        Self {
            lexeme: CompactLexeme::default(),
            value,
        }
    }

    #[inline]
    pub fn canonical(milliseconds: i64) -> Self {
        Self {
            lexeme: format_ass_time_inline(milliseconds),
            value: DocumentTime::from_microseconds(milliseconds.saturating_mul(1000)),
        }
    }
}

/// An integer read like C `atoi`; the authored lexeme is kept for byte-exact saves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntField {
    pub lexeme: CompactLexeme,
    pub value: i64,
}

impl IntField {
    #[inline]
    pub fn new(value: i64, lexeme: impl Into<CompactLexeme>) -> Self {
        Self {
            lexeme: lexeme.into(),
            value,
        }
    }

    #[inline]
    pub fn empty(value: i64) -> Self {
        Self {
            lexeme: CompactLexeme::default(),
            value,
        }
    }

    #[inline]
    pub fn canonical(value: i64) -> Self {
        Self {
            lexeme: format_i64_inline(value),
            value,
        }
    }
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
