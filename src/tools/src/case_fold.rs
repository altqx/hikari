/// Unicode simple case folding, one character to one, as Qt's `QString::toCaseFolded`.
pub fn fold_char(c: char) -> char {
    if c == 'ı' {
        return c;
    }
    let upper = single(c.to_uppercase()).unwrap_or(c);
    single(upper.to_lowercase()).unwrap_or(upper)
}

fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

pub fn unicode_fold(text: &str) -> String {
    text.chars().map(fold_char).collect()
}

#[cfg(test)]
mod tests {
    use super::unicode_fold;

    #[test]
    fn letters_fold_beyond_ascii_and_keep_their_count() {
        assert_eq!(unicode_fold("ÄŁĐЖ ΣΑΣ"), unicode_fold("äłđж σας"));
        assert_eq!(unicode_fold("ẞ"), "ß");
        assert_ne!(unicode_fold("ı"), unicode_fold("i"));
        for text in ["İstanbul", "Straße", "ŉ"] {
            assert_eq!(unicode_fold(text).chars().count(), text.chars().count());
        }
    }
}
