use std::cmp::Ordering;
use std::sync::OnceLock;

use icu_collator::options::CollatorOptions;
use icu_collator::{Collator, CollatorBorrowed};
use icu_locale_core::Locale;

/// Compares `a` and `b` as Qt's default `QCollator` does: ICU collation for the system locale.
pub fn collate(a: &str, b: &str) -> Ordering {
    system_collator().compare(a, b)
}

fn system_collator() -> &'static CollatorBorrowed<'static> {
    static COLLATOR: OnceLock<CollatorBorrowed<'static>> = OnceLock::new();
    COLLATOR.get_or_init(|| {
        let locale = sys_locale::get_locale()
            .and_then(|tag| locale_from_system_tag(&tag))
            .unwrap_or(Locale::UNKNOWN);
        Collator::try_new((&locale).into(), CollatorOptions::default())
            .or_else(|_| Collator::try_new((&Locale::UNKNOWN).into(), CollatorOptions::default()))
            .expect("compiled root collation data")
    })
}

fn locale_from_system_tag(tag: &str) -> Option<Locale> {
    let base = tag.split(['.', '@']).next()?.replace('_', "-");
    if base.is_empty() || base == "C" || base == "POSIX" {
        return None;
    }
    base.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(locale: &str, words: &[&str]) -> Vec<String> {
        let collator = Collator::try_new(
            (&locale.parse::<Locale>().unwrap()).into(),
            CollatorOptions::default(),
        )
        .unwrap();
        let mut out: Vec<String> = words.iter().map(|w| (*w).to_owned()).collect();
        out.sort_by(|a, b| collator.compare(a, b));
        out
    }

    #[test]
    fn sorts_actor_names_like_qt_final_qcollator_in_en_us() {
        let names = [
            "Zoe",
            "ébène",
            "apple",
            "Apple",
            "eclair",
            "あいう",
            "アイウ",
            "Ångström",
            "zoe",
            "Éclair",
            "花子",
            "はな",
            "b",
            "B",
            "item10",
            "item9",
            "Øresund",
            "\u{FB01}sh",
            "co-op",
            "coop",
            "Ä",
            "Z",
        ];
        assert_eq!(
            sorted("en-US", &names),
            [
                "Ä",
                "Ångström",
                "apple",
                "Apple",
                "b",
                "B",
                "co-op",
                "coop",
                "ébène",
                "eclair",
                "Éclair",
                "\u{FB01}sh",
                "item10",
                "item9",
                "Øresund",
                "Z",
                "zoe",
                "Zoe",
                "あいう",
                "アイウ",
                "はな",
                "花子",
            ]
        );
        assert_eq!(
            locale_from_system_tag("pl_PL.UTF-8").map(|l| l.to_string()),
            Some("pl-PL".to_owned())
        );
        assert_eq!(locale_from_system_tag("C.UTF-8"), None);
    }
}
