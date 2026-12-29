#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluralRule {
    OneOther,
    ZeroOneOther,
    OneFewOther,
    OneFewManyOther,
    Single,
}

impl PluralRule {
    pub fn for_locale(locale: &str) -> Self {
        match locale {
            "en" | "ta" => Self::OneOther,
            "pt" => Self::ZeroOneOther,
            "pl" => Self::OneFewOther,
            "ru" => Self::OneFewManyOther,
            "ko-KR" | "th-TH" | "zh-Hans" | "zh-Hant" | "id" | "vi" | "ja" => Self::Single,
            other => panic!("unsupported locale for plural rule: {other}"),
        }
    }

    pub fn sample_counts(self) -> &'static [i64] {
        match self {
            Self::OneOther => &[1, 2, 0],
            Self::ZeroOneOther => &[0, 1, 2],
            Self::OneFewOther => &[1, 2, 5, 0, 12, 22],
            Self::OneFewManyOther => &[1, 2, 5, 0, 11, 12, 21, 22, 25],
            Self::Single => &[1, 2],
        }
    }
}
