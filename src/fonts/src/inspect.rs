use skrifa::charmap::Charmap;
use skrifa::raw::TableProvider;
use skrifa::raw::tables::cmap::{Cmap, PlatformId as CmapPlatformId};
use skrifa::{FontRef, MetadataProvider};

use crate::sfnt::face_at;

const MAX_VARIATION_AXES: usize = 64;

/// One OpenType variation axis declared in a font's `fvar` table.
#[derive(Clone, Debug, PartialEq)]
pub struct VariableAxis {
    pub tag: String,
    pub name: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// Coarse typographic classification inferred from SFNT tables or family name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontCategory {
    Serif,
    Sans,
    Monospace,
    Display,
    Script,
    #[default]
    Unknown,
}

impl FontCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Serif => "serif",
            Self::Sans => "sans",
            Self::Monospace => "monospace",
            Self::Display => "display",
            Self::Script => "script",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "serif" => Some(Self::Serif),
            "sans" | "sans-serif" | "sans_serif" => Some(Self::Sans),
            "mono" | "monospace" => Some(Self::Monospace),
            "display" => Some(Self::Display),
            "script" | "handwriting" => Some(Self::Script),
            _ => None,
        }
    }
}

/// Inspected traits, variation axes, and script coverage of a single SFNT face.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceTraits {
    pub monospace: bool,
    pub category: FontCategory,
    pub variable_axes: Vec<VariableAxis>,
    pub scripts: Vec<&'static str>,
}

/// Result of checking a set of distinct characters against a face.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoverageCheck {
    pub covered: Vec<char>,
    pub missing: Vec<char>,
}

impl CoverageCheck {
    pub fn total(&self) -> usize {
        self.covered.len() + self.missing.len()
    }

    pub fn covers_all(&self) -> bool {
        self.missing.is_empty()
    }

    pub fn ratio(&self) -> f64 {
        let total = self.total();
        if total == 0 {
            1.0
        } else {
            self.covered.len() as f64 / total as f64
        }
    }
}

/// Named script definitions paired with representative non-trivial sample characters.
pub const SCRIPT_PROBES: &[(&str, &str)] = &[
    ("latin", "AaBbCcEeIiOoUuZz0123456789"),
    ("latin_extended", "éàüñçōÀÉÜÑ"),
    ("vietnamese", "ăâđêôơưếệồởữỳ"),
    ("cjk", "あいうえおアイウエオ日本語漢字"),
    ("japanese", "あいうえおアイウエオ日本語漢字"),
    ("hiragana", "あいうえおかきくけこ"),
    ("katakana", "アイウエオカキクケコ"),
    ("chinese", "中文汉字繁體簡體"),
    ("korean", "한글가나다라마바사"),
    ("thai", "กขคงจฉชซดตถทนบปผพฟมยรลวสหอฮะาิีุูเแโใไ่้"),
    (
        "cyrillic",
        "АБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЭЮЯабвгдеёжзийклмнопрстуфхцчшщэюя",
    ),
    ("greek", "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣΤΥΦΧΨΩαβγδεζηθικλμνξοπρστυφχψω"),
    ("arabic", "ابتثجحخدذرزسشصضطظعغفقكلمنهوي"),
    ("hebrew", "אבגדהוזחטיכלמנסעפצקרשת"),
    ("tamil", "அஆஇஈஉஊஎஏஐஒஓகஙசஞடணதநபமயரலவழளறன"),
    ("devanagari", "अआइईउऊएऐओऔकखगघचछजझटठडढतथदधनपफबभमयरलवशषसह"),
    ("lao", "ກຂຄງຈສຊຍດຕຖທນບປຜຝພຟມຢຣລວຫອຮ"),
    ("khmer", "កខគឃងចឆជឈញដឋឌឍណតថទធនបផពភមយរលវសហឡអ"),
    ("myanmar", "ကခဂဃငစဆဇဈညတထဒဓနပဖဗဘမယရလဝသဟဠအ"),
    ("symbols", "♪♫★☆♥♦♣♠→←↑↓•…—–©®™°±×÷"),
];

/// Normalizes a script alias to its canonical name in [`SCRIPT_PROBES`].
pub fn canonical_script_name(script: &str) -> Option<&'static str> {
    let norm = script.trim().to_ascii_lowercase().replace('-', "_");
    match norm.as_str() {
        "hangul" => Some("korean"),
        "han" | "hanzi" | "zh" => Some("chinese"),
        "jp" | "ja" => Some("japanese"),
        "vi" => Some("vietnamese"),
        "th" => Some("thai"),
        "ru" => Some("cyrillic"),
        "el" => Some("greek"),
        "ar" => Some("arabic"),
        "he" => Some("hebrew"),
        "ta" => Some("tamil"),
        "hi" | "sa" => Some("devanagari"),
        "lo" => Some("lao"),
        "km" => Some("khmer"),
        "my" => Some("myanmar"),
        "symbol" => Some("symbols"),
        other => SCRIPT_PROBES
            .iter()
            .find(|&&(name, _)| name == other)
            .map(|&(name, _)| name),
    }
}

/// Classifies a Unicode scalar value into its canonical writing script name, or `None` for
/// script-neutral characters (whitespace, digits, punctuation, and symbols).
pub fn detect_char_script(ch: char) -> Option<&'static str> {
    match ch as u32 {
        0x0041..=0x005A | 0x0061..=0x007A => Some("latin"),
        0x00C0..=0x00D6 | 0x00D8..=0x00F6 | 0x00F8..=0x024F | 0x1E00..=0x1EFF => {
            Some("latin_extended")
        }
        0x0370..=0x03FF | 0x1F00..=0x1FFF => Some("greek"),
        0x0400..=0x052F => Some("cyrillic"),
        0x0590..=0x05FF => Some("hebrew"),
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF => Some("arabic"),
        0x0900..=0x097F => Some("devanagari"),
        0x0B80..=0x0BFF => Some("tamil"),
        0x0E01..=0x0E3A | 0x0E40..=0x0E4E | 0x0E50..=0x0E59 => Some("thai"),
        0x0E80..=0x0EFF => Some("lao"),
        0x1000..=0x109F => Some("myanmar"),
        0x1780..=0x17FF => Some("khmer"),
        0x3040..=0x309F | 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Some("japanese"),
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2A6DF => Some("cjk"),
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => Some("korean"),
        _ => None,
    }
}

/// Returns the representative sample characters for a canonical or aliased script name.
pub fn script_sample_chars(script: &str) -> Option<&'static str> {
    let canonical = canonical_script_name(script)?;
    SCRIPT_PROBES
        .iter()
        .find(|&&(name, _)| name == canonical)
        .map(|&(_, chars)| chars)
}

/// Returns whether a lowercase file extension is a supported font binary extension.
pub fn is_font_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ttf" | "otf" | "ttc" | "otc" | "pfb"
    )
}

fn family_name_tokens(family: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for ch in family.chars() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if prev_lower && ch.is_uppercase() && !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
        for lc in ch.to_lowercase() {
            cur.push(lc);
        }
        prev_lower = ch.is_lowercase();
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Infers monospace flag and coarse category from a family name when SFNT bytes are unavailable.
pub fn infer_traits_from_name(family: &str) -> (bool, FontCategory) {
    let tokens = family_name_tokens(family);
    let has_token = |wanted: &[&str]| tokens.iter().any(|t| wanted.contains(&t.as_str()));
    let has_prefix = |prefixes: &[&str]| {
        tokens
            .iter()
            .any(|t| prefixes.iter().any(|p| t.starts_with(p)))
    };

    if has_token(&[
        "mono",
        "monospace",
        "code",
        "courier",
        "consolas",
        "fixed",
        "terminal",
        "menlo",
        "monaco",
        "inconsolata",
        "jetbrains",
        "cascadia",
        "iosevka",
    ]) || has_prefix(&["mono", "courier", "consola"])
    {
        return (true, FontCategory::Monospace);
    }
    if has_token(&[
        "sans",
        "gothic",
        "grotesk",
        "grotesque",
        "arial",
        "helvetica",
        "verdana",
        "inter",
        "roboto",
        "sarabun",
        "kanit",
        "prompt",
        "mitr",
        "athiti",
        "chakra",
        "jamjuree",
        "krub",
        "niramit",
        "thasadith",
        "garuda",
        "loma",
        "waree",
        "umpush",
        "sawasdee",
        "tahoma",
        "segoe",
        "calibri",
        "ubuntu",
        "cantarell",
        "lato",
        "montserrat",
        "poppins",
        "nunito",
        "meiryo",
        "malgun",
        "pretendard",
    ]) {
        return (false, FontCategory::Sans);
    }
    if has_token(&[
        "serif",
        "mincho",
        "song",
        "songti",
        "ming",
        "mingti",
        "times",
        "georgia",
        "garamond",
        "palatino",
        "baskerville",
        "cambria",
        "didot",
        "bodoni",
        "merriweather",
        "playfair",
        "lora",
        "norasi",
        "kinnari",
        "taviraj",
        "pridi",
        "trirong",
        "maitree",
    ]) {
        return (false, FontCategory::Serif);
    }
    if has_token(&[
        "script",
        "hand",
        "handwriting",
        "brush",
        "cursive",
        "calligraphy",
        "sriracha",
        "charmonman",
    ]) || has_prefix(&["callig"])
    {
        return (false, FontCategory::Script);
    }
    if has_token(&["display", "poster", "impact"]) {
        return (false, FontCategory::Display);
    }
    (false, FontCategory::Unknown)
}

struct ParsedGlyphLookup<'a> {
    charmap: Charmap<'a>,
    symbol_cmap: Option<Cmap<'a>>,
}

impl<'a> ParsedGlyphLookup<'a> {
    fn new(face: &FontRef<'a>) -> Self {
        let symbol_cmap = face.cmap().ok().filter(|cmap| {
            cmap.encoding_records()
                .iter()
                .any(|rec| rec.platform_id() == CmapPlatformId::Windows && rec.encoding_id() == 0)
        });
        Self {
            charmap: face.charmap(),
            symbol_cmap,
        }
    }

    fn contains(&self, ch: char) -> bool {
        if ch == '\0' {
            return false;
        }
        if self.charmap.map(ch).is_some_and(|gid| gid.to_u32() != 0) {
            return true;
        }
        if (ch as u32) <= 0xFF
            && let Some(ref cmap) = self.symbol_cmap
        {
            let offset_data = cmap.offset_data();
            for record in cmap.encoding_records() {
                if record.platform_id() == CmapPlatformId::Windows
                    && record.encoding_id() == 0
                    && let Ok(sub) = record.subtable(offset_data)
                {
                    if sub
                        .map_codepoint(0xF000 + ch as u32)
                        .is_some_and(|gid| gid.to_u32() != 0)
                    {
                        return true;
                    }
                    if sub
                        .map_codepoint(ch as u32)
                        .is_some_and(|gid| gid.to_u32() != 0)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn scripts_for_lookup(lookup: &ParsedGlyphLookup<'_>) -> Vec<&'static str> {
    let mut out = Vec::new();
    for &(script, sample) in SCRIPT_PROBES {
        if sample.chars().all(|ch| lookup.contains(ch)) {
            out.push(script);
        }
    }
    out
}

/// Inspects variable axes, monospace/serif/sans classification, and script coverage of an SFNT face.
pub fn inspect_face_traits(bytes: &[u8], index: u32, family_hint: &str) -> FaceTraits {
    let Some(face) = face_at(bytes, index) else {
        let (monospace, category) = infer_traits_from_name(family_hint);
        return FaceTraits {
            monospace,
            category,
            variable_axes: Vec::new(),
            scripts: Vec::new(),
        };
    };

    let mut monospace = face.post().is_ok_and(|post| post.is_fixed_pitch() != 0);
    let mut category = FontCategory::Unknown;

    if let Ok(os2) = face.os2() {
        let panose = os2.panose_10();
        match panose[0] {
            2 => {
                if panose[3] == 9 {
                    monospace = true;
                    category = FontCategory::Monospace;
                } else if (2..=10).contains(&panose[1]) {
                    category = FontCategory::Serif;
                } else if (11..=15).contains(&panose[1]) {
                    category = FontCategory::Sans;
                }
            }
            3 => category = FontCategory::Script,
            4 => category = FontCategory::Display,
            _ => {}
        }
        if category == FontCategory::Unknown {
            match (os2.s_family_class() >> 8) as u8 {
                1..=5 | 7 => category = FontCategory::Serif,
                8 => category = FontCategory::Sans,
                9 => category = FontCategory::Display,
                10 => category = FontCategory::Script,
                _ => {}
            }
        }
    }

    let (name_mono, name_cat) = infer_traits_from_name(family_hint);
    if monospace {
        category = FontCategory::Monospace;
    } else if category == FontCategory::Unknown {
        monospace = name_mono;
        category = name_cat;
    }

    let variable_axes = face
        .axes()
        .iter()
        .take(MAX_VARIATION_AXES)
        .map(|axis| {
            let tag = axis.tag().to_string();
            let name = face
                .localized_strings(axis.name_id())
                .english_or_first()
                .map(|s| s.to_string())
                .unwrap_or_else(|| tag.clone());
            VariableAxis {
                tag,
                name,
                min: axis.min_value(),
                default: axis.default_value(),
                max: axis.max_value(),
            }
        })
        .collect();

    let lookup = ParsedGlyphLookup::new(&face);
    let scripts = scripts_for_lookup(&lookup);

    FaceTraits {
        monospace,
        category,
        variable_axes,
        scripts,
    }
}

/// Returns canonical script names whose representative sample characters are covered by the face.
pub fn supported_scripts(bytes: &[u8], index: u32) -> Vec<&'static str> {
    let Some(face) = face_at(bytes, index) else {
        return Vec::new();
    };
    let lookup = ParsedGlyphLookup::new(&face);
    scripts_for_lookup(&lookup)
}

/// Checks each character in `chars` against the SFNT face and partitions them into covered vs missing.
pub fn check_chars_coverage(bytes: &[u8], index: u32, chars: &[char]) -> CoverageCheck {
    let Some(face) = face_at(bytes, index) else {
        return CoverageCheck {
            covered: Vec::new(),
            missing: chars.to_vec(),
        };
    };
    let lookup = ParsedGlyphLookup::new(&face);
    let mut covered = Vec::new();
    let mut missing = Vec::new();
    for &ch in chars {
        if lookup.contains(ch) {
            covered.push(ch);
        } else {
            missing.push(ch);
        }
    }
    CoverageCheck { covered, missing }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo_font(rel: &str) -> Vec<u8> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        std::fs::read(root.join(rel)).expect("read bundled font fixture")
    }

    #[test]
    fn bundled_noto_faces_report_accurate_traits_and_script_coverage() {
        let sans = repo_font("assets/fonts/noto/NotoSans-Regular.ttf");
        let mono = repo_font("assets/fonts/noto/NotoSansMono-Regular.ttf");
        let thai = repo_font("assets/fonts/noto/NotoSansThaiLooped-Regular.ttf");

        let sans_traits = inspect_face_traits(&sans, 0, "Noto Sans");
        assert!(!sans_traits.monospace);
        assert_eq!(sans_traits.category, FontCategory::Sans);
        assert!(sans_traits.scripts.contains(&"latin"));
        assert!(!sans_traits.scripts.contains(&"thai"));
        assert!(!sans_traits.scripts.contains(&"cjk"));

        let mono_traits = inspect_face_traits(&mono, 0, "Noto Sans Mono");
        assert!(mono_traits.monospace);
        assert_eq!(mono_traits.category, FontCategory::Monospace);

        let thai_traits = inspect_face_traits(&thai, 0, "Noto Sans Thai Looped");
        assert!(thai_traits.scripts.contains(&"thai"));

        let check = check_chars_coverage(&sans, 0, &['A', 'é', 'あ', 'ก']);
        assert_eq!(check.covered, vec!['A', 'é']);
        assert_eq!(check.missing, vec!['あ', 'ก']);
        assert!(!check.covers_all());
        assert!((check.ratio() - 0.5).abs() < 1e-6);

        let thai_check = check_chars_coverage(&thai, 0, &['ก', 'ข', 'ค']);
        assert!(thai_check.covers_all());
        assert_eq!(canonical_script_name("hangul"), Some("korean"));
        assert_eq!(canonical_script_name("ta"), Some("tamil"));
        assert_eq!(canonical_script_name("unknown_script"), None);
        assert_eq!(detect_char_script('ส'), Some("thai"));
        assert_eq!(detect_char_script('๑'), Some("thai"));
        assert_eq!(detect_char_script('こ'), Some("japanese"));
        assert_eq!(detect_char_script('漢'), Some("cjk"));
        assert_eq!(detect_char_script('한'), Some("korean"));
        assert_eq!(detect_char_script('П'), Some("cyrillic"));
        assert_eq!(detect_char_script('வ'), Some("tamil"));
        assert_eq!(detect_char_script('A'), Some("latin"));
        assert_eq!(detect_char_script('1'), None);
        assert_eq!(detect_char_script('♪'), None);
        assert_eq!(
            infer_traits_from_name("Winter Serif"),
            (false, FontCategory::Serif)
        );
        assert_eq!(infer_traits_from_name("Inter"), (false, FontCategory::Sans));
        assert_eq!(
            infer_traits_from_name("YuMincho"),
            (false, FontCategory::Serif)
        );
        assert_eq!(
            infer_traits_from_name("Consolas"),
            (true, FontCategory::Monospace)
        );
        assert_eq!(
            infer_traits_from_name("Sarabun"),
            (false, FontCategory::Sans)
        );
    }
}
