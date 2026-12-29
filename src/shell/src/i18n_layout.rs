use gpui::{App, Pixels, Styled};
use unicode_bidi::{Direction, get_base_direction};

use crate::overlays::SheetSide;
use crate::seams_adapters::I18nHandle;

/// The program language's direction; left-to-right before the languages load.
pub fn program_direction(cx: &App) -> LayoutDirection {
    cx.try_global::<I18nHandle>()
        .map(|i18n| i18n.0.read(cx).direction())
        .unwrap_or_default()
}

/// Horizontal reading and layout direction derived from the active locale.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LayoutDirection {
    #[default]
    Ltr,
    Rtl,
}

impl LayoutDirection {
    pub const fn from_rtl(right_to_left: bool) -> Self {
        if right_to_left { Self::Rtl } else { Self::Ltr }
    }

    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }

    pub const fn flipped(self) -> Self {
        Self::from_rtl(!self.is_rtl())
    }

    /// Submenu or forward-navigation chevron pointing in the reading direction.
    pub const fn chevron_forward(self) -> &'static str {
        match self {
            Self::Ltr => "›",
            Self::Rtl => "‹",
        }
    }

    /// Back-navigation chevron pointing opposite the reading direction.
    pub const fn chevron_back(self) -> &'static str {
        match self {
            Self::Ltr => "‹",
            Self::Rtl => "›",
        }
    }

    /// Mirrors logical left/right slide-over sheets in RTL while leaving bottom sheets anchored.
    pub const fn flip_sheet_side(self, side: SheetSide) -> SheetSide {
        match (self, side) {
            (Self::Rtl, SheetSide::Left) => SheetSide::Right,
            (Self::Rtl, SheetSide::Right) => SheetSide::Left,
            (_, other) => other,
        }
    }
}

/// Direction-aware layout helpers for GPUI styled elements.
pub trait LocaleDirectionExt: Styled + Sized {
    fn flex_row_for(self, dir: LayoutDirection) -> Self {
        match dir {
            LayoutDirection::Ltr => self.flex_row(),
            LayoutDirection::Rtl => self.flex_row_reverse(),
        }
    }

    fn text_align_for(self, dir: LayoutDirection) -> Self {
        match dir {
            LayoutDirection::Ltr => self.text_left(),
            LayoutDirection::Rtl => self.text_right(),
        }
    }

    /// Aligns a field's text the way it reads, whatever the program language is.
    fn text_align_by(self, text: &str) -> Self {
        self.text_align_for(text_direction(text))
    }

    /// Padding on the side a line starts.
    fn ps_for(self, dir: LayoutDirection, length: Pixels) -> Self {
        match dir {
            LayoutDirection::Ltr => self.pl(length),
            LayoutDirection::Rtl => self.pr(length),
        }
    }

    /// Padding on the side a line ends.
    fn pe_for(self, dir: LayoutDirection, length: Pixels) -> Self {
        self.ps_for(dir.flipped(), length)
    }

    /// Margin on the side a line starts.
    fn ms_for(self, dir: LayoutDirection, length: Pixels) -> Self {
        match dir {
            LayoutDirection::Ltr => self.ml(length),
            LayoutDirection::Rtl => self.mr(length),
        }
    }

    /// Places an absolute element `inset` from the side a line ends.
    fn end_for(self, dir: LayoutDirection, inset: Pixels) -> Self {
        match dir {
            LayoutDirection::Ltr => self.right(inset),
            LayoutDirection::Rtl => self.left(inset),
        }
    }

    fn justify_start_for(self, dir: LayoutDirection) -> Self {
        match dir {
            LayoutDirection::Ltr => self.justify_start(),
            LayoutDirection::Rtl => self.justify_end(),
        }
    }

    fn justify_end_for(self, dir: LayoutDirection) -> Self {
        match dir {
            LayoutDirection::Ltr => self.justify_end(),
            LayoutDirection::Rtl => self.justify_start(),
        }
    }
}

impl<T: Styled + Sized> LocaleDirectionExt for T {}

/// The direction of `text` by its first letter; left-to-right without one, as in "10" or a time.
pub fn text_direction(text: &str) -> LayoutDirection {
    LayoutDirection::from_rtl(get_base_direction(text) == Direction::Rtl)
}

/// Returns `true` if `text` carries pseudo-locale markers (`[...~]`, with optional RTL bidi wraps)
/// or contains no ASCII letters (punctuation, digits, symbols).
pub fn is_pseudo_localized(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.bytes().any(|b| b.is_ascii_alphabetic()) {
        return true;
    }
    let unwrapped = trimmed
        .strip_prefix("\u{200F}\u{202E}")
        .and_then(|s| s.strip_suffix("\u{202C}\u{200F}"))
        .unwrap_or(trimmed);
    let core = unwrapped.strip_prefix("✓ ").unwrap_or(unwrapped);
    core.starts_with('[') && core.ends_with("~]")
}

/// Panics with a readable report if any `(surface, text)` pair failed to pass through `Pseudo::Accents`.
pub fn assert_pseudo_localized<'a, I>(texts: I, allowed: &[&str])
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut leaks = Vec::new();
    for (surface, text) in texts {
        if allowed.contains(&text) || is_pseudo_localized(text) {
            continue;
        }
        leaks.push(format!("{surface}: {text:?}"));
    }
    assert!(
        leaks.is_empty(),
        "unlocalized UI strings under Pseudo::Accents:\n{}",
        leaks.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_reads_the_way_its_first_letter_does() {
        for text in [
            "שלום Alice",
            "10 مرحبا",
            "\u{1E900}\u{1E901}",
            "\u{200F}\u{202E}[~Find]\u{202C}\u{200F}",
        ] {
            assert_eq!(text_direction(text), LayoutDirection::Rtl, "{text:?}");
        }
        for text in ["Alice שלום", "10", "0:00:16.00", ""] {
            assert_eq!(text_direction(text), LayoutDirection::Ltr, "{text:?}");
        }
    }
}
