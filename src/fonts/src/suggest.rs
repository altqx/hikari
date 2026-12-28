use std::cmp::Reverse;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FontMatchKind {
    CanonicalAlias,
    NormalizedExact,
    StemExact,
    TokenOverlap,
}

impl FontMatchKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CanonicalAlias => "canonical_alias",
            Self::NormalizedExact => "normalized_exact",
            Self::StemExact => "stem_exact",
            Self::TokenOverlap => "token_overlap",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontSuggestion {
    pub family: String,
    pub match_kind: FontMatchKind,
    pub score: i32,
}

const CANONICAL_ALIASES: &[(&str, &[&str])] = &[
    ("m plus 1p", &["M PLUS 1p", "M PLUS 1"]),
    ("m plus 1c", &["M PLUS 1c", "M PLUS 1", "M PLUS Rounded 1c"]),
    ("m plus 1m", &["M PLUS 1m", "M PLUS 1 Code"]),
    ("m plus 1mn", &["M PLUS 1mn", "M PLUS 1 Code"]),
    ("m plus 2p", &["M PLUS 2p", "M PLUS 2"]),
    ("m plus 2c", &["M PLUS 2c", "M PLUS 2"]),
    ("m plus 2m", &["M PLUS 2m", "M PLUS 2"]),
    ("m plus rounded 1c", &["M PLUS Rounded 1c"]),
    ("rounded m plus 1c", &["M PLUS Rounded 1c"]),
    ("th sarabun new", &["Sarabun"]),
    ("th sarabunpsk", &["Sarabun"]),
    ("th sarabun psk", &["Sarabun"]),
    ("th sarabun it9", &["Sarabun"]),
    ("th sarabun", &["Sarabun"]),
    ("th niramit as", &["Niramit"]),
    ("th niramit", &["Niramit"]),
    ("th kodchasal", &["Kodchasan"]),
    ("th kodchasan", &["Kodchasan"]),
    ("th krub", &["Krub"]),
    ("th baijam", &["Bai Jamjuree"]),
    ("th bai jamjuree", &["Bai Jamjuree"]),
    ("th chakra petch", &["Chakra Petch"]),
    ("th chakrapetch", &["Chakra Petch"]),
    ("th charm of au", &["Charm", "Charmonman"]),
    ("th charmonman", &["Charmonman", "Charm"]),
    ("th charm", &["Charm", "Charmonman"]),
    ("th fahkwang", &["Fahkwang"]),
    ("th k2d july8", &["K2D"]),
    ("th k2d", &["K2D"]),
    ("th koho", &["KoHo"]),
    ("th mali grade6", &["Mali"]),
    ("th mali", &["Mali"]),
    ("th srisakdi", &["Srisakdi"]),
    (
        "source han sans",
        &["Noto Sans CJK JP", "Noto Sans JP", "Source Han Sans JP"],
    ),
    ("source han sans jp", &["Noto Sans CJK JP", "Noto Sans JP"]),
    ("source han sans j", &["Noto Sans CJK JP", "Noto Sans JP"]),
    ("source han sans sc", &["Noto Sans CJK SC", "Noto Sans SC"]),
    ("source han sans cn", &["Noto Sans CJK SC", "Noto Sans SC"]),
    ("source han sans tc", &["Noto Sans CJK TC", "Noto Sans TC"]),
    ("source han sans tw", &["Noto Sans CJK TC", "Noto Sans TC"]),
    ("source han sans kr", &["Noto Sans CJK KR", "Noto Sans KR"]),
    ("source han sans k", &["Noto Sans CJK KR", "Noto Sans KR"]),
    (
        "source han serif",
        &["Noto Serif CJK JP", "Noto Serif JP", "Source Han Serif JP"],
    ),
    (
        "source han serif jp",
        &["Noto Serif CJK JP", "Noto Serif JP"],
    ),
    (
        "noto sans cjk jp",
        &["Noto Sans JP", "Source Han Sans JP", "Source Han Sans"],
    ),
    ("noto sans jp", &["Noto Sans CJK JP", "Source Han Sans JP"]),
    (
        "noto serif cjk jp",
        &["Noto Serif JP", "Source Han Serif JP"],
    ),
    (
        "noto serif jp",
        &["Noto Serif CJK JP", "Source Han Serif JP"],
    ),
    ("noto sans thai", &["Noto Sans Thai Looped"]),
    ("noto sans thai looped", &["Noto Sans Thai"]),
    ("arial", &["Liberation Sans", "Arimo"]),
    ("helvetica", &["Liberation Sans", "Arimo", "Nimbus Sans"]),
    ("times new roman", &["Liberation Serif", "Tinos"]),
    ("courier new", &["Liberation Mono", "Cousine"]),
];

const TRAILING_EDITION_SUFFIXES: &[&str] = &[
    "new",
    "psk",
    "as",
    "pro",
    "std",
    "stdn",
    "lt",
    "mt",
    "ms",
    "ot",
    "it9",
    "upc",
    "grade6",
    "july8",
    "au",
    "regular",
    "normal",
    "book",
    "medium",
    "bold",
    "italic",
    "light",
    "thin",
    "black",
    "heavy",
    "condensed",
    "narrow",
    "extended",
];

const GENERIC_TOKENS: &[&str] = &[
    "sans",
    "serif",
    "mono",
    "monospace",
    "font",
    "gothic",
    "mincho",
    "thai",
    "jp",
    "sc",
    "tc",
    "kr",
    "cjk",
    "display",
    "script",
    "round",
    "rounded",
    "ui",
    "var",
    "variable",
    "vf",
    "text",
    "new",
    "pro",
    "std",
    "light",
    "bold",
    "regular",
    "italic",
    "medium",
];

fn tokenize_family(name: &str) -> Vec<String> {
    let trimmed = name.trim().trim_start_matches('@');
    let mut expanded = String::with_capacity(trimmed.len() + 8);
    for ch in trimmed.chars() {
        if ch == '+' {
            expanded.push_str(" plus ");
        } else if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                expanded.push(lower);
            }
        } else {
            expanded.push(' ');
        }
    }

    let mut out = Vec::new();
    for raw in expanded.split_whitespace() {
        if raw == "mplus" {
            out.push("m".to_owned());
            out.push("plus".to_owned());
        } else if let Some(rest) = raw.strip_prefix("mplus")
            && !rest.is_empty()
        {
            out.push("m".to_owned());
            out.push("plus".to_owned());
            out.push(rest.to_owned());
        } else {
            out.push(raw.to_owned());
        }
    }
    out
}

/// Normalizes a font family name into a canonical lowercase space-separated token key.
pub fn normalize_family_key(name: &str) -> String {
    tokenize_family(name).join(" ")
}

fn compact_key(tokens: &[String]) -> String {
    let mut out = String::new();
    for tok in tokens {
        out.push_str(tok);
    }
    out
}

/// Extracts core family stem tokens with legacy prefixes (`TH `) and edition suffixes removed.
pub fn stem_family_tokens(name: &str) -> Vec<String> {
    let mut tokens = tokenize_family(name);
    if tokens.len() > 1 && tokens[0] == "th" {
        tokens.remove(0);
    }
    if let Some(last) = tokens.last_mut()
        && last.len() > 5
        && let Some(stripped) = last.strip_suffix("psk")
    {
        *last = stripped.to_owned();
    }
    while tokens.len() > 1
        && tokens
            .last()
            .is_some_and(|t| TRAILING_EDITION_SUFFIXES.contains(&t.as_str()))
    {
        tokens.pop();
    }
    tokens
}

const MAX_FUZZY_TOKEN_LEN: usize = 64;

fn eq_ignoring_spaces(spaced: &str, compact: &str) -> bool {
    spaced.bytes().filter(|&b| b != b' ').eq(compact.bytes())
}

/// Returns known canonical modern equivalent family names for a legacy or aliased family name.
pub fn canonical_equivalents(name: &str) -> &'static [&'static str] {
    let tokens = tokenize_family(name);
    let key = tokens.join(" ");
    for &(alias, targets) in CANONICAL_ALIASES {
        if alias == key {
            return targets;
        }
    }
    let compact = compact_key(&tokens);
    for &(alias, targets) in CANONICAL_ALIASES {
        if eq_ignoring_spaces(alias, &compact) {
            return targets;
        }
    }
    &[]
}

fn levenshtein_bounded(a: &str, b: &str, limit: usize) -> Option<usize> {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    if a_chars.len().abs_diff(b_chars.len()) > limit {
        return None;
    }
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0usize; b_chars.len() + 1];
    for (i, &ac) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        let mut row_min = curr[0];
        for (j, &bc) in b_chars.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
            row_min = row_min.min(curr[j + 1]);
        }
        if row_min > limit {
            return None;
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let dist = prev[b_chars.len()];
    (dist <= limit).then_some(dist)
}

fn is_distinctive_token(tok: &str) -> bool {
    tok.chars().count() >= 2 && !GENERIC_TOKENS.contains(&tok)
}

fn score_candidate(
    req_key: &str,
    req_compact: &str,
    req_stem: &[String],
    req_canonical: &[(String, String, usize)],
    cand_family: &str,
) -> Option<(FontMatchKind, i32)> {
    let cand_tokens = tokenize_family(cand_family);
    if cand_tokens.is_empty() {
        return None;
    }
    let cand_key = cand_tokens.join(" ");
    let cand_compact = compact_key(&cand_tokens);

    for (target_key, target_compact, rank) in req_canonical {
        if cand_key == *target_key || cand_compact == *target_compact {
            return Some((FontMatchKind::CanonicalAlias, 1000 - (*rank as i32 * 10)));
        }
    }

    let cand_canonical = canonical_equivalents(cand_family);
    for (rank, &target) in cand_canonical.iter().enumerate() {
        let t_tokens = tokenize_family(target);
        if t_tokens.join(" ") == req_key || compact_key(&t_tokens) == req_compact {
            return Some((FontMatchKind::CanonicalAlias, 950 - (rank as i32 * 10)));
        }
    }

    if cand_key == req_key || cand_compact == req_compact {
        return Some((FontMatchKind::NormalizedExact, 900));
    }

    let cand_stem = stem_family_tokens(cand_family);
    if !req_stem.is_empty() && !cand_stem.is_empty() {
        if cand_stem == req_stem || compact_key(&cand_stem) == compact_key(req_stem) {
            return Some((FontMatchKind::StemExact, 800));
        }

        let (shorter, longer) = if req_stem.len() <= cand_stem.len() {
            (req_stem, cand_stem.as_slice())
        } else {
            (cand_stem.as_slice(), req_stem)
        };
        if longer.starts_with(shorter) && shorter.iter().any(|t| is_distinctive_token(t)) {
            let ratio = (shorter.len() * 100 / longer.len()) as i32;
            return Some((FontMatchKind::TokenOverlap, 620 + ratio.min(100)));
        }

        let req_set: HashSet<&str> = req_stem.iter().map(String::as_str).collect();
        let cand_set: HashSet<&str> = cand_stem.iter().map(String::as_str).collect();
        let shared: Vec<&str> = req_set.intersection(&cand_set).copied().collect();
        let has_distinctive = shared
            .iter()
            .any(|t| t.chars().count() >= 3 && !GENERIC_TOKENS.contains(t));
        if has_distinctive {
            let union_len = req_set.union(&cand_set).count();
            if shared.len() * 2 >= union_len {
                let ratio = (shared.len() * 100 / union_len.max(1)) as i32;
                return Some((FontMatchKind::TokenOverlap, 540 + ratio));
            }
        }

        if req_stem.len() == 1 && cand_stem.len() == 1 {
            let a = &req_stem[0];
            let b = &cand_stem[0];
            let a_len = a.chars().count();
            let b_len = b.chars().count();
            let min_len = a_len.min(b_len);
            let max_len = a_len.max(b_len);
            let max_dist = if max_len > MAX_FUZZY_TOKEN_LEN {
                0
            } else if min_len >= 8 {
                2
            } else if min_len >= 6 {
                1
            } else {
                0
            };
            if max_dist > 0
                && is_distinctive_token(a)
                && is_distinctive_token(b)
                && a.chars().take(3).eq(b.chars().take(3))
                && let Some(dist) = levenshtein_bounded(a, b, max_dist)
            {
                return Some((FontMatchKind::TokenOverlap, 600 - (dist as i32 * 40)));
            }
        }
    }

    None
}

/// Suggests installed font families that are close or canonical equivalents of `requested`.
/// Never returns names outside `available_families`.
pub fn suggest_installed_equivalents(
    requested: &str,
    available_families: &[String],
    max_results: usize,
) -> Vec<FontSuggestion> {
    if max_results == 0 {
        return Vec::new();
    }
    let req_tokens = tokenize_family(requested);
    if req_tokens.is_empty() {
        return Vec::new();
    }
    let req_key = req_tokens.join(" ");
    let req_compact = compact_key(&req_tokens);
    let req_stem = stem_family_tokens(requested);
    let req_canonical: Vec<(String, String, usize)> = canonical_equivalents(requested)
        .iter()
        .enumerate()
        .map(|(rank, &name)| {
            let toks = tokenize_family(name);
            (toks.join(" "), compact_key(&toks), rank)
        })
        .collect();

    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    for family in available_families {
        let dedup_key = family.trim().trim_start_matches('@').to_ascii_lowercase();
        if dedup_key.is_empty() || !seen.insert(dedup_key) {
            continue;
        }
        if let Some((match_kind, score)) =
            score_candidate(&req_key, &req_compact, &req_stem, &req_canonical, family)
        {
            matches.push(FontSuggestion {
                family: family.clone(),
                match_kind,
                score,
            });
        }
    }

    matches.sort_by(|a, b| {
        Reverse(a.score).cmp(&Reverse(b.score)).then_with(|| {
            a.family
                .to_ascii_lowercase()
                .cmp(&b.family.to_ascii_lowercase())
        })
    });
    matches.truncate(max_results);
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_catalog() -> Vec<String> {
        [
            "M PLUS 1p",
            "M PLUS 1c",
            "M PLUS 1m",
            "Sarabun",
            "Niramit",
            "Kodchasan",
            "Krub",
            "Bai Jamjuree",
            "Chakra Petch",
            "Charm",
            "Charmonman",
            "Fahkwang",
            "K2D",
            "KoHo",
            "Mali",
            "Srisakdi",
            "Noto Sans",
            "Noto Sans Thai Looped",
            "Liberation Sans",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    }

    #[test]
    fn canonical_and_fuzzy_suggestions_match_installed_equivalents_only() {
        let catalog = fixture_catalog();

        let cases = [
            ("Mplus 1p", "M PLUS 1p", FontMatchKind::CanonicalAlias),
            ("M+ 1p", "M PLUS 1p", FontMatchKind::CanonicalAlias),
            ("M+ 1c", "M PLUS 1c", FontMatchKind::CanonicalAlias),
            ("M+ 1m", "M PLUS 1m", FontMatchKind::CanonicalAlias),
            ("TH Sarabun New", "Sarabun", FontMatchKind::CanonicalAlias),
            ("TH SarabunPSK", "Sarabun", FontMatchKind::CanonicalAlias),
            ("TH Niramit AS", "Niramit", FontMatchKind::CanonicalAlias),
            ("TH Kodchasal", "Kodchasan", FontMatchKind::CanonicalAlias),
            ("TH Krub", "Krub", FontMatchKind::CanonicalAlias),
            ("TH Baijam", "Bai Jamjuree", FontMatchKind::CanonicalAlias),
            (
                "TH Chakra Petch",
                "Chakra Petch",
                FontMatchKind::CanonicalAlias,
            ),
            ("TH Charm of AU", "Charm", FontMatchKind::CanonicalAlias),
            ("TH Fahkwang", "Fahkwang", FontMatchKind::CanonicalAlias),
            ("TH K2D July8", "K2D", FontMatchKind::CanonicalAlias),
            ("TH KoHo", "KoHo", FontMatchKind::CanonicalAlias),
            ("TH Mali Grade6", "Mali", FontMatchKind::CanonicalAlias),
            ("TH Srisakdi", "Srisakdi", FontMatchKind::CanonicalAlias),
            ("Arial", "Liberation Sans", FontMatchKind::CanonicalAlias),
            ("NotoSans", "Noto Sans", FontMatchKind::NormalizedExact),
            ("Sarabun Pro", "Sarabun", FontMatchKind::StemExact),
            (
                "Noto Sans Thai",
                "Noto Sans Thai Looped",
                FontMatchKind::CanonicalAlias,
            ),
        ];

        for (requested, expected_top, expected_kind) in cases {
            let suggestions = suggest_installed_equivalents(requested, &catalog, 5);
            assert!(
                !suggestions.is_empty(),
                "expected suggestion for {requested}"
            );
            assert_eq!(
                suggestions[0].family, expected_top,
                "wrong top suggestion for {requested}: {suggestions:?}"
            );
            assert_eq!(
                suggestions[0].match_kind, expected_kind,
                "wrong match kind for {requested}: {suggestions:?}"
            );
        }

        assert!(suggest_installed_equivalents("NonExistentFontFamily", &catalog, 5).is_empty());
        assert!(suggest_installed_equivalents("Random Sans", &catalog, 5).is_empty());

        let small_catalog = vec!["Noto Sans".to_owned()];
        assert!(
            suggest_installed_equivalents("TH Sarabun New", &small_catalog, 5).is_empty(),
            "must never suggest uninstalled canonical targets"
        );
        assert!(
            suggest_installed_equivalents("Mplus 1p", &small_catalog, 5).is_empty(),
            "must never hallucinate M PLUS 1p when absent"
        );
    }
}
