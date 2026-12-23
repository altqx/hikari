use gpui::{Entity, Global};

/// How far the reading of the installed fonts is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FontScan {
    pub files: usize,
    /// `None` until the number of installed fonts is known.
    pub percent: Option<u8>,
}

/// The [`FontScan`] that is running, if any; the fonts UI keeps it up to date.
pub struct FontScanHandle(pub Entity<Option<FontScan>>);

impl Global for FontScanHandle {}
