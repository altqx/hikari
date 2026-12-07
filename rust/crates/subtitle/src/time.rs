/// A position on the subtitle timeline in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentTime(i64);

impl DocumentTime {
    pub const fn from_microseconds(microseconds: i64) -> Self {
        Self(microseconds)
    }

    pub const fn microseconds(self) -> i64 {
        self.0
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
