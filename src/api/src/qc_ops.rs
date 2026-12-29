use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::iter::successors;

use hikari_audio_core::{
    ReadingWord, hiragana, morae, run_syllables, suggest_readings, syllable_text,
};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_fonts::detect_char_script;
use hikari_grammar::{SpanKind, checked_text, project, raw_range, utf16_to_byte};
use hikari_hss_session::{HssBinding, LineKind, LineKinds};
use hikari_line_measures::{MeasureOptions, measure_line};
use hikari_override_tags::{TagName, TokenKind, tokenize_bytes};
use hikari_seams::{MorphToken, SpellMark, SpellMarkKind};
use hikari_spelling::{is_all_upper_case, legacy_case_mapping};
use hikari_subtitle::{GroupMarker, Line, LineId, SubtitleFormat, decode_styles};
use hikari_tools::problems::ProblemSeverity;
use hikari_tools::reading_limits::{ReadingLimits, reading_limits};
use hikari_tools::script_resolution::{Resolution, layout_resolution};
use hikari_tools::subtitle_comparison::{
    ComparedDocument, LineComparison, TextUnits, compare_by, compare_subtitles, compare_texts_u32,
};
use serde_json::{Map, Value, json};

use crate::file_ops::load_confined_subtitle_document;
use crate::host::{ApiHost, GrammarHostError, SpellingHostError};
use crate::operations::{can_see_document, target};
use crate::registry::{Api, ApiError, ApiResult, Caller, err, err_with, errors, fail_with};

const DEFAULT_QC_LINE_LIMIT: usize = 5000;
const MAX_QC_LINE_LIMIT: usize = 5000;
const DEFAULT_FINDING_LIMIT: usize = 200;
const MAX_FINDING_LIMIT: usize = 500;
const DEFAULT_SPELLING_LIMIT: usize = 200;
const MAX_SPELLING_LIMIT: usize = 500;
const DEFAULT_GRAMMAR_LIMIT: usize = 50;
const MAX_GRAMMAR_LIMIT: usize = 200;
const DEFAULT_SUGGESTIONS: usize = 5;
const MAX_SUGGESTIONS: usize = 20;
const DEFAULT_COMPARE_LIMIT: usize = 100;
const MAX_COMPARE_LIMIT: usize = 500;
const MAX_TOKENIZE_LINES: usize = 200;
const MAX_TOKENIZE_TEXT_BYTES: usize = 64 * 1024;
const MAX_MYERS_D: usize = 512;

const DEFAULT_FLASH_DURATION_MS: i64 = 200;
const DEFAULT_MIN_DURATION_MS: i64 = 700;
const DEFAULT_MAX_DURATION_MS: i64 = 7000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum QcCategory {
    Cps,
    Cpl,
    MaxLines,
    FlashDuration,
    ShortDuration,
    LongDuration,
    Overlap,
    MalformedTags,
    MissingStyle,
    OutOfFrame,
    DuplicateConsecutive,
    Problem,
}

impl QcCategory {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Cps => "cps",
            Self::Cpl => "cpl",
            Self::MaxLines => "max_lines",
            Self::FlashDuration => "flash_duration",
            Self::ShortDuration => "short_duration",
            Self::LongDuration => "long_duration",
            Self::Overlap => "overlap",
            Self::MalformedTags => "malformed_tags",
            Self::MissingStyle => "missing_style",
            Self::OutOfFrame => "out_of_frame",
            Self::DuplicateConsecutive => "duplicate_consecutive",
            Self::Problem => "problem",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "cps" => Some(Self::Cps),
            "cpl" => Some(Self::Cpl),
            "max_lines" => Some(Self::MaxLines),
            "flash_duration" => Some(Self::FlashDuration),
            "short_duration" => Some(Self::ShortDuration),
            "long_duration" => Some(Self::LongDuration),
            "overlap" => Some(Self::Overlap),
            "malformed_tags" => Some(Self::MalformedTags),
            "missing_style" => Some(Self::MissingStyle),
            "out_of_frame" => Some(Self::OutOfFrame),
            "duplicate_consecutive" => Some(Self::DuplicateConsecutive),
            "problem" => Some(Self::Problem),
            _ => None,
        }
    }
}

fn severity_name(severity: ProblemSeverity) -> &'static str {
    match severity {
        ProblemSeverity::Error => "error",
        ProblemSeverity::Warning => "warning",
        ProblemSeverity::Info => "info",
        ProblemSeverity::Hint => "hint",
    }
}

fn parse_severity(raw: &str) -> Option<ProblemSeverity> {
    match raw {
        "error" => Some(ProblemSeverity::Error),
        "warning" => Some(ProblemSeverity::Warning),
        "info" => Some(ProblemSeverity::Info),
        "hint" => Some(ProblemSeverity::Hint),
        _ => None,
    }
}

fn ms_of(line_time: &hikari_subtitle::TimeField) -> i64 {
    line_time.value.microseconds() / 1000
}

fn bad_param(pointer: &str, why: &str) -> Box<ApiError> {
    err_with(
        errors::INVALID_PARAMS,
        format!("Parameter {pointer}: {why}."),
        json!({ "pointer": pointer }),
    )
}

fn format_name(document: &SubtitleDocument) -> &'static str {
    if HssBinding::of(document).is_some() {
        return "hss";
    }
    match document.parts().format {
        SubtitleFormat::Ass => "ass",
        SubtitleFormat::Srt => "srt",
        SubtitleFormat::TmPlayer => "tmplayer",
        SubtitleFormat::MicroDvd => "microdvd",
        SubtitleFormat::Mpl2 => "mpl2",
        SubtitleFormat::PlainText => "text",
    }
}

fn select_lines<'a>(
    document: &'a SubtitleDocument,
    params: &Value,
    default_limit: usize,
    max_limit: usize,
    include_comments: bool,
) -> Result<Vec<(usize, &'a Line)>, Box<ApiError>> {
    let all_lines: Vec<&Line> = document.lines().map(|l| &**l).collect();
    if let Some(raw_ids) = params.get("lineIds").and_then(Value::as_array) {
        let mut out = Vec::with_capacity(raw_ids.len());
        let mut seen = BTreeSet::new();
        for raw in raw_ids {
            let id = LineId(raw.as_u64().unwrap_or(0));
            let Some((idx, line)) = all_lines.iter().enumerate().find(|(_, l)| l.id == id) else {
                return Err(err_with(
                    errors::NOT_FOUND,
                    format!("No Line {} in the Document.", id.0),
                    json!({ "line": id.0 }),
                ));
            };
            if seen.insert(id) && (include_comments || !line.comment) {
                out.push((idx, *line));
            }
        }
        return Ok(out);
    }

    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(default_limit, |n| (n as usize).clamp(1, max_limit));
    let mut out = Vec::new();
    for (idx, line) in all_lines.into_iter().enumerate().skip(offset) {
        if out.len() >= limit {
            break;
        }
        if include_comments || !line.comment {
            out.push((idx, line));
        }
    }
    Ok(out)
}

fn field_bytes<'a>(line: &'a Line, field: &str) -> &'a [u8] {
    if field == "translation" {
        line.translation()
    } else {
        &line.text
    }
}

fn setting_int(host: &ApiHost<'_>, key: &str, default: i32) -> i32 {
    host.settings
        .as_deref()
        .and_then(|s| s.find(key))
        .and_then(|info| info.value.as_i64())
        .map_or(default, |v| v.clamp(1, 1000) as i32)
}

fn setting_bool(host: &ApiHost<'_>, key: &str, default: bool) -> bool {
    host.settings
        .as_deref()
        .and_then(|s| s.find(key))
        .and_then(|info| info.value.as_bool())
        .unwrap_or(default)
}

struct QcThresholds {
    cps_warning: f64,
    cps_error: f64,
    max_cpl: usize,
    max_lines: usize,
    flash_duration_ms: i64,
    min_duration_ms: i64,
    max_duration_ms: i64,
    all_chars_for_cps: bool,
    all_chars_for_wraps: bool,
}

fn resolve_qc_thresholds(
    host: &ApiHost<'_>,
    document: &SubtitleDocument,
    params: &Value,
) -> QcThresholds {
    let defaults = ReadingLimits::default();
    let profile = ReadingLimits {
        cps_warning: setting_int(host, "grid.cpsWarning", defaults.cps_warning),
        cps_error: setting_int(host, "grid.cpsError", defaults.cps_error),
        line_length: setting_int(host, "grid.lineLength", defaults.line_length),
        max_lines: setting_int(host, "grid.maxLines", defaults.max_lines),
    };
    let effective = reading_limits(document, profile);
    let overrides = params.get("thresholds").and_then(Value::as_object);
    let f64_override = |key: &str, fallback: f64| {
        overrides
            .and_then(|o| o.get(key))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(fallback)
    };
    let usize_override = |key: &str, fallback: usize| {
        overrides
            .and_then(|o| o.get(key))
            .and_then(Value::as_u64)
            .map_or(fallback, |v| (v as usize).max(1))
    };
    let i64_override = |key: &str, fallback: i64| {
        overrides
            .and_then(|o| o.get(key))
            .and_then(Value::as_i64)
            .filter(|v| *v > 0)
            .unwrap_or(fallback)
    };
    let bool_override = |key: &str, fallback: bool| {
        overrides
            .and_then(|o| o.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(fallback)
    };

    let cps_warning = f64_override("cpsWarning", f64::from(effective.cps_warning));
    let cps_error = f64_override("cpsError", f64::from(effective.cps_error)).max(cps_warning);
    QcThresholds {
        cps_warning,
        cps_error,
        max_cpl: usize_override("maxCpl", effective.line_length.max(1) as usize),
        max_lines: usize_override("maxLines", effective.max_lines.max(1) as usize),
        flash_duration_ms: i64_override("flashDurationMs", DEFAULT_FLASH_DURATION_MS),
        min_duration_ms: i64_override("minDurationMs", DEFAULT_MIN_DURATION_MS),
        max_duration_ms: i64_override("maxDurationMs", DEFAULT_MAX_DURATION_MS),
        all_chars_for_cps: bool_override(
            "allCharsForCps",
            setting_bool(host, "grid.allCharsForCps", false),
        ),
        all_chars_for_wraps: bool_override(
            "allCharsForWraps",
            setting_bool(host, "grid.allCharsForWraps", false),
        ),
    }
}

struct QcFinding {
    line_id: LineId,
    line_index: usize,
    severity: ProblemSeverity,
    category: QcCategory,
    metric: f64,
    threshold: f64,
    detail: String,
}

impl QcFinding {
    fn to_json(&self) -> Value {
        json!({
            "lineId": self.line_id.0,
            "lineIndex": self.line_index as u64,
            "severity": severity_name(self.severity),
            "category": self.category.as_str(),
            "metric": self.metric,
            "threshold": self.threshold,
            "detail": self.detail,
        })
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn parse_paren_numbers(raw: &[u8]) -> Option<Vec<f64>> {
    let s = std::str::from_utf8(raw).ok()?.trim();
    let inner = s.strip_prefix('(')?.strip_suffix(')')?;
    let mut nums = Vec::new();
    for part in inner.split(',') {
        let parsed = part.trim().parse::<f64>().ok()?;
        if !parsed.is_finite() {
            return None;
        }
        nums.push(parsed);
    }
    Some(nums)
}

fn is_drawing_line(raw: &[u8]) -> bool {
    let text = String::from_utf8_lossy(raw);
    let proj = project(&text);
    let has_drawing = proj
        .spans
        .iter()
        .any(|s| s.kind == SpanKind::DrawingPayload);
    if !has_drawing {
        return false;
    }
    !proj
        .spans
        .iter()
        .any(|s| s.kind == SpanKind::Text && !text[s.raw_start..s.raw_end].trim().is_empty())
}

fn check_malformed_tags(raw: &str) -> Vec<String> {
    let mut issues = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel_close) = raw[i + 1..].find('}') {
                let close = i + 1 + rel_close;
                let inner = &raw[i + 1..close];
                if inner.contains('{') {
                    issues.push(format!("nested '{{' inside override block at byte {i}"));
                }
                if let Some(first_tag) = inner.find('\\') {
                    let mut depth = 0i32;
                    let mut unbalanced_close = false;
                    for b in inner[first_tag..].bytes() {
                        match b {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth < 0 {
                                    unbalanced_close = true;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    if unbalanced_close || depth != 0 {
                        issues.push(format!(
                            "unbalanced parentheses in override block at byte {i}"
                        ));
                    }
                }
                i = close + 1;
            } else {
                issues.push(format!("unclosed '{{' at byte {i}"));
                break;
            }
        } else if bytes[i] == b'}' {
            issues.push(format!("unmatched '}}' at byte {i}"));
            i += 1;
        } else {
            i += 1;
        }
    }

    for tok in tokenize_bytes(bytes) {
        if let TokenKind::Tag {
            name,
            name_span,
            value_span,
        } = tok.kind
        {
            if name == TagName::Unknown && name_span.is_empty() && value_span.is_empty() {
                issues.push(format!(
                    "empty '\\' override tag at byte {}",
                    tok.span.start
                ));
                continue;
            }
            let val = value_span.as_bytes(bytes);
            match name {
                TagName::Pos | TagName::Org
                    if !parse_paren_numbers(val).is_some_and(|n| n.len() == 2) =>
                {
                    issues.push(format!(
                        "malformed \\{} arguments at byte {}",
                        if name == TagName::Pos { "pos" } else { "org" },
                        tok.span.start
                    ));
                }
                TagName::Move
                    if !parse_paren_numbers(val).is_some_and(|n| n.len() == 4 || n.len() == 6) =>
                {
                    issues.push(format!(
                        "malformed \\move arguments at byte {}",
                        tok.span.start
                    ));
                }
                _ => {}
            }
        }
    }
    issues
}

fn check_out_of_frame(raw: &[u8], res: Resolution) -> Vec<(f64, f64, String)> {
    let max_x = f64::from(res.width.max(1));
    let max_y = f64::from(res.height.max(1));
    let mut out = Vec::new();
    let check_point = |tag: &str, x: f64, y: f64, out: &mut Vec<(f64, f64, String)>| {
        if x < 0.0 || x > max_x {
            let bound = if x < 0.0 { 0.0 } else { max_x };
            out.push((
                round2(x),
                bound,
                format!(
                    "\\{tag} coordinate ({}, {}) is outside script width 0..{}",
                    round2(x),
                    round2(y),
                    res.width
                ),
            ));
        } else if y < 0.0 || y > max_y {
            let bound = if y < 0.0 { 0.0 } else { max_y };
            out.push((
                round2(y),
                bound,
                format!(
                    "\\{tag} coordinate ({}, {}) is outside script height 0..{}",
                    round2(x),
                    round2(y),
                    res.height
                ),
            ));
        }
    };
    for tok in tokenize_bytes(raw) {
        if let TokenKind::Tag {
            name, value_span, ..
        } = tok.kind
        {
            match name {
                TagName::Pos => {
                    if let Some(nums) = parse_paren_numbers(value_span.as_bytes(raw))
                        && nums.len() == 2
                    {
                        check_point("pos", nums[0], nums[1], &mut out);
                    }
                }
                TagName::Move => {
                    if let Some(nums) = parse_paren_numbers(value_span.as_bytes(raw))
                        && (nums.len() == 4 || nums.len() == 6)
                    {
                        check_point("move", nums[0], nums[1], &mut out);
                        check_point("move", nums[2], nums[3], &mut out);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn visible_plain_text(raw: &str, format: SubtitleFormat) -> String {
    checked_text(raw, format).text
}

#[derive(Debug, PartialEq, Eq)]
struct ThaiUnicodeDefect {
    code: &'static str,
    count: usize,
    message: String,
}

fn is_thai_consonant(ch: char) -> bool {
    ('\u{0E01}'..='\u{0E2E}').contains(&ch)
}

fn is_thai_combining_vowel(ch: char) -> bool {
    ch == '\u{0E31}' || ('\u{0E34}'..='\u{0E3A}').contains(&ch)
}

fn is_thai_post_vowel_mark(ch: char) -> bool {
    ('\u{0E47}'..='\u{0E4C}').contains(&ch)
}

fn is_thai_tone_mark(ch: char) -> bool {
    ('\u{0E48}'..='\u{0E4B}').contains(&ch)
}

fn is_thai_combining_mark(ch: char) -> bool {
    is_thai_combining_vowel(ch) || ('\u{0E47}'..='\u{0E4E}').contains(&ch)
}

fn check_thai_unicode(visible: &str) -> Vec<ThaiUnicodeDefect> {
    if !visible
        .chars()
        .any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
    {
        return Vec::new();
    }
    let chars: Vec<char> = visible.chars().collect();
    let mut defects = Vec::new();
    let mut anchored = false;
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];

        if ch == '\u{0E40}' && chars.get(i + 1) == Some(&'\u{0E40}') {
            defects.push(ThaiUnicodeDefect {
                code: "thai_unicode.double_sara_e",
                count: 1,
                message: format!(
                    "Double sara e \"เเ\" (U+0E40 U+0E40) at char {i}; replace with \"แ\" (U+0E41)."
                ),
            });
            anchored = false;
            i += 2;
            continue;
        }

        if is_thai_combining_mark(ch) && !anchored {
            let mut end = i + 1;
            while end < chars.len() && is_thai_combining_mark(chars[end]) {
                end += 1;
            }
            let snippet: String = chars[i..end].iter().collect();
            let codes: Vec<String> = chars[i..end]
                .iter()
                .map(|&c| format!("U+{:04X}", c as u32))
                .collect();
            defects.push(ThaiUnicodeDefect {
                code: "thai_unicode.orphan_combining_mark",
                count: end - i,
                message: format!(
                    "Orphan Thai combining mark(s) \"{snippet}\" ({}) at char {i} without a preceding Thai consonant.",
                    codes.join(" ")
                ),
            });
            anchored = false;
            i = end;
            continue;
        }

        if ch == '\u{0E4D}' && chars.get(i + 1) == Some(&'\u{0E32}') {
            defects.push(ThaiUnicodeDefect {
                code: "thai_unicode.decomposed_sara_am",
                count: 1,
                message: format!(
                    "Decomposed sara am (U+0E4D U+0E32) at char {i}; replace with precomposed \"ำ\" (U+0E33)."
                ),
            });
            anchored = false;
            i += 2;
            continue;
        }

        if ch == '\u{0E4D}'
            && let Some(&tone) = chars.get(i + 1)
            && is_thai_tone_mark(tone)
            && chars.get(i + 2) == Some(&'\u{0E32}')
        {
            let mut suggested = String::new();
            if i > 0 && is_thai_consonant(chars[i - 1]) {
                suggested.push(chars[i - 1]);
            }
            suggested.push(tone);
            suggested.push('\u{0E33}');
            defects.push(ThaiUnicodeDefect {
                code: "thai_unicode.decomposed_sara_am",
                count: 1,
                message: format!(
                    "Decomposed sara am with tone mark (U+0E4D U+{:04X} U+0E32) at char {i}; normalize to \"{suggested}\".",
                    tone as u32
                ),
            });
            anchored = false;
            i += 3;
            continue;
        }

        if is_thai_combining_mark(ch) && chars.get(i + 1) == Some(&ch) {
            let mut end = i + 2;
            while end < chars.len() && chars[end] == ch {
                end += 1;
            }
            let run_len = end - i;
            defects.push(ThaiUnicodeDefect {
                code: "thai_unicode.duplicate_combining_mark",
                count: run_len,
                message: format!(
                    "Duplicate Thai combining mark U+{:04X} ({run_len}x) at char {i}; collapse to a single mark.",
                    ch as u32
                ),
            });
            anchored = true;
            i = end - 1;
            continue;
        }

        if is_thai_post_vowel_mark(ch)
            && let Some(&vowel) = chars.get(i + 1)
            && is_thai_combining_vowel(vowel)
        {
            let mut bad = String::new();
            let mut suggested = String::new();
            if i > 0 && is_thai_consonant(chars[i - 1]) {
                bad.push(chars[i - 1]);
                suggested.push(chars[i - 1]);
            }
            bad.push(ch);
            bad.push(vowel);
            suggested.push(vowel);
            suggested.push(ch);
            defects.push(ThaiUnicodeDefect {
                code: "thai_unicode.tone_before_vowel",
                count: 1,
                message: format!(
                    "Thai mark U+{:04X} precedes vowel U+{:04X} (\"{bad}\") at char {i}; normalize to \"{suggested}\".",
                    ch as u32, vowel as u32
                ),
            });
            anchored = true;
            i += 2;
            continue;
        }

        anchored = is_thai_consonant(ch) || (anchored && is_thai_combining_mark(ch));
        i += 1;
    }

    defects
}

fn has_karaoke_tags(raw: &[u8]) -> bool {
    tokenize_bytes(raw).into_iter().any(|tok| {
        matches!(
            tok.kind,
            TokenKind::Tag {
                name: TagName::K | TagName::Kf | TagName::Ko | TagName::Kt,
                ..
            }
        )
    })
}

fn is_karaoke_or_template_line(line: &Line, kinds: &LineKinds<'_>, format: SubtitleFormat) -> bool {
    matches!(
        kinds.kind(line),
        LineKind::Karaoke | LineKind::KaraokePart | LineKind::Generated | LineKind::Template
    ) || (format == SubtitleFormat::Ass && has_karaoke_tags(&line.text))
}

fn is_positioned_sign_line(raw: &[u8]) -> bool {
    tokenize_bytes(raw).into_iter().any(|tok| {
        matches!(
            tok.kind,
            TokenKind::Tag {
                name: TagName::Pos | TagName::Move | TagName::Org,
                ..
            }
        )
    })
}

fn is_synthetic_group_line(line: &Line) -> bool {
    line.group == GroupMarker::Description
}

fn normalized_style_name(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .trim()
        .trim_start_matches('*')
        .to_ascii_lowercase()
}

fn is_non_latin_script_language(lang: &str) -> bool {
    let base = lang
        .trim()
        .to_ascii_lowercase()
        .split(['_', '-'])
        .next()
        .unwrap_or("")
        .to_owned();
    matches!(
        base.as_str(),
        "th" | "thai"
            | "ja"
            | "jp"
            | "japanese"
            | "zh"
            | "chinese"
            | "ko"
            | "korean"
            | "ar"
            | "arabic"
            | "he"
            | "iw"
            | "hebrew"
            | "ru"
            | "uk"
            | "bg"
            | "sr"
            | "mk"
            | "be"
            | "el"
            | "greek"
            | "hi"
            | "mr"
            | "ne"
            | "sa"
            | "ta"
            | "te"
            | "kn"
            | "ml"
            | "bn"
            | "pa"
            | "gu"
            | "lo"
            | "km"
            | "my"
            | "ka"
            | "hy"
    )
}

fn is_pure_ascii_latin_token(word: &str) -> bool {
    word.is_ascii() && word.bytes().any(|b| b.is_ascii_alphabetic())
}

fn is_english_language(lang: &str) -> bool {
    let norm = lang.trim().replace('-', "_").to_ascii_lowercase();
    norm == "en"
        || norm.starts_with("en_")
        || matches!(
            norm.as_str(),
            "english" | "american" | "british" | "canadian" | "australian"
        )
}

fn document_language(document: &SubtitleDocument) -> Option<String> {
    if let Some(binding) = HssBinding::of(document)
        && let Some(lang) = binding.hss().header.language.as_deref()
        && !lang.trim().is_empty()
    {
        return Some(lang.trim().to_owned());
    }
    document
        .script_info(b"Language")
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn is_predominantly_non_latin(text: &str) -> bool {
    let mut latin = 0usize;
    let mut non_latin = 0usize;
    for ch in text.chars() {
        match detect_char_script(ch) {
            Some("latin" | "latin_extended") => latin += 1,
            Some(_) => non_latin += 1,
            None => {}
        }
    }
    non_latin > 0 && non_latin >= latin
}

fn check_path_vs_document_params(
    params: &Value,
) -> Result<Option<(String, Option<String>)>, Box<ApiError>> {
    let has_doc = params.get("document").is_some();
    let path_param = params.get("path").and_then(Value::as_str);
    let folder_param = params.get("folder").and_then(Value::as_str);
    if has_doc && path_param.is_some() {
        return Err(bad_param("", "provide either document or path, not both"));
    }
    if folder_param.is_some() && path_param.is_none() {
        return Err(bad_param("/folder", "folder is only used with path"));
    }
    Ok(path_param.map(|p| (p.to_owned(), folder_param.map(str::to_owned))))
}

pub(crate) fn op_qc_audit(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let owned_doc: Option<SubtitleDocument>;
    let (doc_id, revision, display_path, document): (
        Option<DocumentId>,
        u64,
        Option<String>,
        &SubtitleDocument,
    ) = if let Some((raw_path, folder)) = check_path_vs_document_params(params)? {
        let (loaded, file) = load_confined_subtitle_document(
            api,
            host,
            caller,
            &raw_path,
            folder.as_deref(),
            "/path",
        )?;
        owned_doc = Some(loaded);
        (
            None,
            0,
            Some(file.display_path),
            owned_doc.as_ref().expect("just set"),
        )
    } else {
        let (doc_id, session) = target(host, caller, params)?;
        (Some(doc_id), session.revision(), None, session.document())
    };
    let format = document.parts().format;
    let include_comments = params
        .get("includeComments")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let exclude_karaoke = params
        .get("excludeKaraoke")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let exclude_drawings = params
        .get("excludeDrawings")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let exclude_positioned_signs = params
        .get("excludePositionedSigns")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let exclude_styles: HashSet<String> = params
        .get("excludeStyles")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().trim_start_matches('*').to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let max_findings = params
        .get("maxFindings")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_FINDING_LIMIT, |n| {
            (n as usize).clamp(1, MAX_FINDING_LIMIT)
        });
    let categories: Option<HashSet<QcCategory>> = params
        .get("categories")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().and_then(QcCategory::parse))
                .collect()
        });
    let min_severity = params
        .get("minSeverity")
        .and_then(Value::as_str)
        .and_then(parse_severity);

    let wants_cat = |cat: QcCategory| categories.as_ref().is_none_or(|set| set.contains(&cat));
    let wants_sev = |sev: ProblemSeverity| min_severity.is_none_or(|min| sev <= min);

    let selected = select_lines(
        document,
        params,
        DEFAULT_QC_LINE_LIMIT,
        MAX_QC_LINE_LIMIT,
        include_comments,
    )?;
    let kinds = LineKinds::of(document);
    let is_excluded_style = |line: &Line| {
        !exclude_styles.is_empty() && exclude_styles.contains(&normalized_style_name(&line.style))
    };
    let skip_dialogue_rules = |line: &Line| -> bool {
        if is_synthetic_group_line(line) || is_excluded_style(line) {
            return true;
        }
        if exclude_drawings && format == SubtitleFormat::Ass && is_drawing_line(&line.text) {
            return true;
        }
        if exclude_karaoke && is_karaoke_or_template_line(line, &kinds, format) {
            return true;
        }
        if exclude_positioned_signs
            && format == SubtitleFormat::Ass
            && is_positioned_sign_line(&line.text)
        {
            return true;
        }
        false
    };

    let selected_ids: HashSet<LineId> = selected.iter().map(|(_, l)| l.id).collect();
    let thresholds = resolve_qc_thresholds(host, document, params);
    let video_res = host.media.as_deref().filter(|m| m.video_open()).map(|m| {
        let (w, h) = m.video_size();
        Resolution {
            width: w as i32,
            height: h as i32,
        }
    });
    let res = layout_resolution(document, video_res);

    let defined_styles: HashSet<String> = decode_styles(document)
        .into_iter()
        .map(|s| {
            String::from_utf8_lossy(&s.name)
                .trim_start_matches('*')
                .to_owned()
        })
        .collect();

    let measure_opts = MeasureOptions {
        all_chars_for_cps: thresholds.all_chars_for_cps,
        all_chars_for_wraps: thresholds.all_chars_for_wraps,
        line_length: thresholds.max_cpl,
        max_lines: thresholds.max_lines,
    };

    let mut all_findings: Vec<QcFinding> = Vec::new();
    let mut push = |finding: QcFinding| {
        if wants_cat(finding.category) && wants_sev(finding.severity) {
            all_findings.push(finding);
        }
    };

    for &(line_index, line) in &selected {
        if is_synthetic_group_line(line) || is_excluded_style(line) {
            continue;
        }
        let raw = String::from_utf8_lossy(&line.text);
        let start_ms = ms_of(&line.start);
        let end_ms = ms_of(&line.end);
        let duration_ms = end_ms - start_ms;
        let skip_dialogue = skip_dialogue_rules(line);

        if !skip_dialogue {
            let measured = measure_line(&raw, format, measure_opts);

            if wants_cat(QcCategory::Cps) && measured.chars > 0 && duration_ms > 0 {
                let cps = measured.chars as f64 / (duration_ms as f64 / 1000.0);
                if cps > thresholds.cps_error {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Error,
                        category: QcCategory::Cps,
                        metric: round2(cps),
                        threshold: thresholds.cps_error,
                        detail: format!(
                            "CPS {:.2} exceeds error limit {:.2} ({} chars in {} ms).",
                            cps, thresholds.cps_error, measured.chars, duration_ms
                        ),
                    });
                } else if cps > thresholds.cps_warning {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Warning,
                        category: QcCategory::Cps,
                        metric: round2(cps),
                        threshold: thresholds.cps_warning,
                        detail: format!(
                            "CPS {:.2} exceeds warning limit {:.2} ({} chars in {} ms).",
                            cps, thresholds.cps_warning, measured.chars, duration_ms
                        ),
                    });
                }
            }

            if wants_cat(QcCategory::Cpl) {
                let max_wrap = measured.wrap_counts.iter().copied().max().unwrap_or(0);
                if max_wrap > thresholds.max_cpl {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Warning,
                        category: QcCategory::Cpl,
                        metric: max_wrap as f64,
                        threshold: thresholds.max_cpl as f64,
                        detail: format!(
                            "Wrapped line length {} exceeds limit {} (wraps {}).",
                            max_wrap, thresholds.max_cpl, measured.wraps
                        ),
                    });
                }
            }

            if wants_cat(QcCategory::MaxLines) && measured.wrap_counts.len() > thresholds.max_lines
            {
                push(QcFinding {
                    line_id: line.id,
                    line_index,
                    severity: ProblemSeverity::Warning,
                    category: QcCategory::MaxLines,
                    metric: measured.wrap_counts.len() as f64,
                    threshold: thresholds.max_lines as f64,
                    detail: format!(
                        "Line wraps to {} lines, exceeding limit {} (wraps {}).",
                        measured.wrap_counts.len(),
                        thresholds.max_lines,
                        measured.wraps
                    ),
                });
            }

            if duration_ms <= 0 || duration_ms < thresholds.flash_duration_ms {
                push(QcFinding {
                    line_id: line.id,
                    line_index,
                    severity: ProblemSeverity::Error,
                    category: QcCategory::FlashDuration,
                    metric: duration_ms as f64,
                    threshold: thresholds.flash_duration_ms as f64,
                    detail: if duration_ms <= 0 {
                        format!("Non-positive duration ({duration_ms} ms).")
                    } else {
                        format!(
                            "Flash duration {duration_ms} ms is shorter than {} ms.",
                            thresholds.flash_duration_ms
                        )
                    },
                });
            } else if duration_ms < thresholds.min_duration_ms {
                push(QcFinding {
                    line_id: line.id,
                    line_index,
                    severity: ProblemSeverity::Warning,
                    category: QcCategory::ShortDuration,
                    metric: duration_ms as f64,
                    threshold: thresholds.min_duration_ms as f64,
                    detail: format!(
                        "Short duration {duration_ms} ms is below {} ms.",
                        thresholds.min_duration_ms
                    ),
                });
            } else if duration_ms > thresholds.max_duration_ms {
                push(QcFinding {
                    line_id: line.id,
                    line_index,
                    severity: ProblemSeverity::Warning,
                    category: QcCategory::LongDuration,
                    metric: duration_ms as f64,
                    threshold: thresholds.max_duration_ms as f64,
                    detail: format!(
                        "Long duration {duration_ms} ms exceeds {} ms.",
                        thresholds.max_duration_ms
                    ),
                });
            }
            if wants_cat(QcCategory::Problem) {
                let visible = visible_plain_text(&raw, format);
                for defect in check_thai_unicode(&visible) {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Warning,
                        category: QcCategory::Problem,
                        metric: defect.count as f64,
                        threshold: 0.0,
                        detail: format!("[{}] {}", defect.code, defect.message),
                    });
                }
            }
        }

        if format == SubtitleFormat::Ass {
            if wants_cat(QcCategory::MalformedTags) {
                let issues = check_malformed_tags(&raw);
                if !issues.is_empty() {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Error,
                        category: QcCategory::MalformedTags,
                        metric: issues.len() as f64,
                        threshold: 0.0,
                        detail: issues.join("; "),
                    });
                }
            }

            if wants_cat(QcCategory::MissingStyle) {
                let style_name = String::from_utf8_lossy(&line.style);
                let normalized = style_name.trim_start_matches('*');
                if !normalized.is_empty() && !defined_styles.contains(normalized) {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Error,
                        category: QcCategory::MissingStyle,
                        metric: 1.0,
                        threshold: 0.0,
                        detail: format!("Style \"{normalized}\" is not defined in [V4+ Styles]."),
                    });
                }
            }

            if wants_cat(QcCategory::OutOfFrame) {
                for (metric, threshold, detail) in check_out_of_frame(&line.text, res) {
                    push(QcFinding {
                        line_id: line.id,
                        line_index,
                        severity: ProblemSeverity::Warning,
                        category: QcCategory::OutOfFrame,
                        metric,
                        threshold,
                        detail,
                    });
                }
            }
        }
    }

    if wants_cat(QcCategory::Overlap) {
        let mut timed: Vec<(i64, i64, i64, usize, LineId)> = document
            .lines()
            .enumerate()
            .filter_map(|(idx, line)| {
                if line.comment || skip_dialogue_rules(line) {
                    return None;
                }
                let s = ms_of(&line.start);
                let e = ms_of(&line.end);
                (e > s).then_some((s, e, line.layer.value, idx, line.id))
            })
            .collect();
        timed.sort_by_key(|&(s, _, _, idx, _)| (s, idx));

        let mut latest_by_layer: BTreeMap<i64, (i64, usize, LineId)> = BTreeMap::new();
        for (start, end, layer, idx, id) in timed {
            if let Some(&(prev_end, prev_idx, prev_id)) = latest_by_layer.get(&layer)
                && prev_end > start
                && selected_ids.contains(&id)
            {
                let overlap_ms = prev_end.min(end) - start;
                push(QcFinding {
                    line_id: id,
                    line_index: idx,
                    severity: ProblemSeverity::Warning,
                    category: QcCategory::Overlap,
                    metric: overlap_ms as f64,
                    threshold: 0.0,
                    detail: format!(
                        "Overlaps line {} (index {}) on layer {} by {} ms.",
                        prev_id.0, prev_idx, layer, overlap_ms
                    ),
                });
            }
            latest_by_layer
                .entry(layer)
                .and_modify(|entry| {
                    if end > entry.0 {
                        *entry = (end, idx, id);
                    }
                })
                .or_insert((end, idx, id));
        }
    }

    if wants_cat(QcCategory::DuplicateConsecutive) {
        let mut prev: Option<(LineId, usize, String)> = None;
        for (idx, line) in document.lines().enumerate() {
            if line.comment || skip_dialogue_rules(line) {
                continue;
            }
            let raw = String::from_utf8_lossy(&line.text);
            let visible = visible_plain_text(&raw, format).trim().to_owned();
            if visible.is_empty() {
                prev = None;
                continue;
            }
            if let Some((prev_id, prev_idx, ref prev_text)) = prev
                && prev_text == &visible
                && selected_ids.contains(&line.id)
            {
                push(QcFinding {
                    line_id: line.id,
                    line_index: idx,
                    severity: ProblemSeverity::Warning,
                    category: QcCategory::DuplicateConsecutive,
                    metric: 1.0,
                    threshold: 0.0,
                    detail: format!(
                        "Duplicate visible text matching previous line {} (index {}).",
                        prev_id.0, prev_idx
                    ),
                });
            }
            prev = Some((line.id, idx, visible));
        }
    }

    if wants_cat(QcCategory::Problem)
        && let Some(doc_id) = doc_id
        && let Some(problems) = host.problems.as_deref()
    {
        for held in problems.of(doc_id.0) {
            if !selected_ids.contains(&held.problem.line) {
                continue;
            }
            let line_index = document.row(held.problem.line).unwrap_or(0);
            push(QcFinding {
                line_id: held.problem.line,
                line_index,
                severity: held.problem.severity,
                category: QcCategory::Problem,
                metric: 1.0,
                threshold: 0.0,
                detail: if held.problem.code.is_empty() {
                    held.problem.message
                } else {
                    format!("[{}] {}", held.problem.code, held.problem.message)
                },
            });
        }
    }

    all_findings.sort_by_key(|f| (f.line_index, f.severity, f.category));

    let mut by_severity = Map::new();
    by_severity.insert("error".to_owned(), json!(0u64));
    by_severity.insert("warning".to_owned(), json!(0u64));
    by_severity.insert("info".to_owned(), json!(0u64));
    by_severity.insert("hint".to_owned(), json!(0u64));
    let mut by_category: BTreeMap<&'static str, u64> = BTreeMap::new();

    for finding in &all_findings {
        let sev_key = severity_name(finding.severity);
        let cur = by_severity[sev_key].as_u64().unwrap_or(0);
        by_severity.insert(sev_key.to_owned(), json!(cur + 1));
        *by_category.entry(finding.category.as_str()).or_insert(0) += 1;
    }

    let total_findings = all_findings.len();
    let truncated = total_findings > max_findings;
    let findings_json: Vec<Value> = all_findings
        .into_iter()
        .take(max_findings)
        .map(|f| f.to_json())
        .collect();

    let mut out = json!({
        "document": doc_id.map(|id| Value::from(id.0)).unwrap_or(Value::Null),
        "revision": revision,
        "inspectedLines": selected.len() as u64,
        "totalFindings": total_findings as u64,
        "truncated": truncated,
        "thresholds": {
            "cpsWarning": thresholds.cps_warning,
            "cpsError": thresholds.cps_error,
            "maxCpl": thresholds.max_cpl as u64,
            "maxLines": thresholds.max_lines as u64,
            "flashDurationMs": thresholds.flash_duration_ms,
            "minDurationMs": thresholds.min_duration_ms,
            "maxDurationMs": thresholds.max_duration_ms,
            "playResX": res.width,
            "playResY": res.height,
        },
        "summary": {
            "bySeverity": Value::Object(by_severity),
            "byCategory": by_category,
        },
        "findings": findings_json,
    });
    if let Some(path) = display_path
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("path".to_owned(), Value::String(path));
    }
    Ok(out)
}

struct VisibleCharPos {
    raw_start: usize,
    raw_end: usize,
    vis_byte_start: usize,
    vis_byte_end: usize,
    vis_char_idx: usize,
}

struct VisibleTextMap {
    visible: String,
    chars: Vec<VisibleCharPos>,
}

impl VisibleTextMap {
    fn from_raw(raw: &str, format: SubtitleFormat) -> Self {
        let mut visible = String::with_capacity(raw.len());
        let mut chars = Vec::new();
        let mut char_idx = 0usize;

        if matches!(format, SubtitleFormat::Ass | SubtitleFormat::PlainText) {
            let proj = project(raw);
            for span in proj.spans {
                if span.display_start == span.display_end {
                    continue;
                }
                match span.kind {
                    SpanKind::Text => {
                        let slice = &raw[span.raw_start..span.raw_end];
                        for (rel, ch) in slice.char_indices() {
                            let r_start = span.raw_start + rel;
                            let r_end = r_start + ch.len_utf8();
                            let v_start = visible.len();
                            visible.push(ch);
                            let v_end = visible.len();
                            chars.push(VisibleCharPos {
                                raw_start: r_start,
                                raw_end: r_end,
                                vis_byte_start: v_start,
                                vis_byte_end: v_end,
                                vis_char_idx: char_idx,
                            });
                            char_idx += 1;
                        }
                    }
                    SpanKind::HardBreak | SpanKind::SoftBreak | SpanKind::HardSpace => {
                        let ch = match span.kind {
                            SpanKind::HardBreak => '\n',
                            SpanKind::SoftBreak => ' ',
                            _ => '\u{00A0}',
                        };
                        let v_start = visible.len();
                        visible.push(ch);
                        let v_end = visible.len();
                        chars.push(VisibleCharPos {
                            raw_start: span.raw_start,
                            raw_end: span.raw_end,
                            vis_byte_start: v_start,
                            vis_byte_end: v_end,
                            vis_char_idx: char_idx,
                        });
                        char_idx += 1;
                    }
                    SpanKind::HiddenOverride | SpanKind::DrawingPayload | SpanKind::Malformed => {}
                }
            }
        } else {
            let checked = checked_text(raw, format);
            for (ch_idx, (v_start, ch)) in checked.text.char_indices().enumerate() {
                let v_end = v_start + ch.len_utf8();
                let u16_pos = checked.text[..v_start]
                    .chars()
                    .map(char::len_utf16)
                    .sum::<usize>();
                let (r_start, r_end) = checked
                    .raw
                    .get(u16_pos)
                    .copied()
                    .unwrap_or((raw.len(), raw.len()));
                visible.push(ch);
                chars.push(VisibleCharPos {
                    raw_start: r_start,
                    raw_end: r_end,
                    vis_byte_start: v_start,
                    vis_byte_end: v_end,
                    vis_char_idx: ch_idx,
                });
            }
        }
        Self { visible, chars }
    }

    fn map_raw_range(
        &self,
        raw_start: usize,
        raw_end: usize,
    ) -> Option<(String, usize, usize, usize, usize)> {
        let mut first: Option<&VisibleCharPos> = None;
        let mut last: Option<&VisibleCharPos> = None;
        for c in &self.chars {
            if c.raw_end > raw_start && c.raw_start < raw_end {
                if first.is_none() {
                    first = Some(c);
                }
                last = Some(c);
            }
        }
        let (f, l) = (first?, last?);
        let word = self.visible[f.vis_byte_start..l.vis_byte_end].to_owned();
        Some((
            word,
            f.vis_char_idx,
            l.vis_char_idx + 1,
            f.vis_byte_start,
            l.vis_byte_end,
        ))
    }
}

pub(crate) fn op_spelling_check(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(spelling_host) = host.spelling else {
        return fail_with(
            errors::UNAVAILABLE,
            "Spell checking is not available on this host.",
            json!({ "reason": "no_spelling_host" }),
        );
    };
    let owned_doc: Option<SubtitleDocument>;
    let (doc_id, revision, display_path, document): (
        Option<DocumentId>,
        u64,
        Option<String>,
        &SubtitleDocument,
    ) = if let Some((raw_path, folder)) = check_path_vs_document_params(params)? {
        let (loaded, file) = load_confined_subtitle_document(
            api,
            host,
            caller,
            &raw_path,
            folder.as_deref(),
            "/path",
        )?;
        owned_doc = Some(loaded);
        (
            None,
            0,
            Some(file.display_path),
            owned_doc.as_ref().expect("just set"),
        )
    } else {
        let (doc_id, session) = target(host, caller, params)?;
        (Some(doc_id), session.revision(), None, session.document())
    };
    let requested_lang = params.get("language").and_then(Value::as_str);
    let available = spelling_host.available_languages();
    let checker = match spelling_host.checker_for(requested_lang) {
        Ok(checker) => checker,
        Err(SpellingHostError::Unavailable(msg)) => {
            return fail_with(
                errors::UNAVAILABLE,
                msg,
                json!({
                    "reason": "no_dictionary",
                    "availableLanguages": available,
                }),
            );
        }
        Err(SpellingHostError::UnknownLanguage {
            requested,
            available,
        }) => {
            return fail_with(
                errors::UNAVAILABLE,
                format!("Spelling dictionary \"{requested}\" is not installed."),
                json!({
                    "reason": "language_unavailable",
                    "language": requested,
                    "availableLanguages": available,
                }),
            );
        }
    };
    if checker.is_noop() || !checker.ready() {
        return fail_with(
            errors::UNAVAILABLE,
            "No spelling dictionary is loaded.",
            json!({
                "reason": "no_dictionary",
                "availableLanguages": available,
            }),
        );
    }

    let language = requested_lang
        .map(str::to_owned)
        .or_else(|| checker.active_language())
        .or_else(|| spelling_host.active_language())
        .unwrap_or_default();
    let skip_ascii_latin = is_non_latin_script_language(&language);

    let format = document.parts().format;
    let field = params
        .get("field")
        .and_then(Value::as_str)
        .unwrap_or("text");
    let include_comments = params
        .get("includeComments")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ignore_uppercase = params
        .get("ignoreUppercase")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max_suggestions = params
        .get("maxSuggestions")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_SUGGESTIONS, |n| (n as usize).min(MAX_SUGGESTIONS));
    let max_findings = params
        .get("maxFindings")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_FINDING_LIMIT, |n| {
            (n as usize).clamp(1, MAX_FINDING_LIMIT)
        });

    let selected = select_lines(
        document,
        params,
        DEFAULT_SPELLING_LIMIT,
        MAX_SPELLING_LIMIT,
        include_comments,
    )?;

    let mut marks: Vec<SpellMark> = Vec::new();
    let mut findings: Vec<Value> = Vec::new();
    let mut total_findings = 0usize;

    for &(line_index, line) in &selected {
        if is_synthetic_group_line(line) {
            continue;
        }
        let raw_bytes = field_bytes(line, field);
        let raw = String::from_utf8_lossy(raw_bytes);
        if raw.is_empty() {
            continue;
        }
        marks.clear();
        let _ = checker.check_text_into(&raw, format, true, true, &mut marks);
        if marks.is_empty() {
            continue;
        }
        let vis_map = VisibleTextMap::from_raw(&raw, format);
        struct MergedMisspell {
            char_start: usize,
            char_end: usize,
            byte_start: usize,
            byte_end: usize,
            raw_start: usize,
            raw_end: usize,
        }
        let mut merged: Vec<MergedMisspell> = Vec::new();
        for mark in &marks {
            if mark.kind != SpellMarkKind::Misspelled {
                continue;
            }
            let Some((_, char_start, char_end, byte_start, byte_end)) =
                vis_map.map_raw_range(mark.range.start, mark.range.end)
            else {
                continue;
            };
            if let Some(prev) = merged.last_mut()
                && char_start == prev.char_end
            {
                prev.char_end = char_end;
                prev.byte_end = byte_end;
                prev.raw_end = mark.range.end;
            } else {
                merged.push(MergedMisspell {
                    char_start,
                    char_end,
                    byte_start,
                    byte_end,
                    raw_start: mark.range.start,
                    raw_end: mark.range.end,
                });
            }
        }

        for span in merged {
            let word = &vis_map.visible[span.byte_start..span.byte_end];
            if word.is_empty()
                || (ignore_uppercase && is_all_upper_case(word, legacy_case_mapping(true)))
                || (skip_ascii_latin && is_pure_ascii_latin_token(word))
            {
                continue;
            }
            total_findings += 1;
            if findings.len() < max_findings {
                let suggestions = if max_suggestions == 0 {
                    Vec::new()
                } else {
                    checker.suggestions(word, &[], max_suggestions)
                };
                findings.push(json!({
                    "lineId": line.id.0,
                    "lineIndex": line_index as u64,
                    "word": word,
                    "start": span.char_start as u64,
                    "end": span.char_end as u64,
                    "byteStart": span.byte_start as u64,
                    "byteEnd": span.byte_end as u64,
                    "rawByteStart": span.raw_start as u64,
                    "rawByteEnd": span.raw_end as u64,
                    "ruleId": "spelling.misspelled",
                    "suggestions": suggestions,
                }));
            }
        }
    }

    let mut out = json!({
        "document": doc_id.map(|id| Value::from(id.0)).unwrap_or(Value::Null),
        "revision": revision,
        "language": language,
        "availableLanguages": available,
        "inspectedLines": selected.len() as u64,
        "totalFindings": total_findings as u64,
        "truncated": total_findings > max_findings,
        "findings": findings,
    });
    if let Some(path) = display_path
        && let Some(obj) = out.as_object_mut()
    {
        obj.insert("path".to_owned(), Value::String(path));
    }
    Ok(out)
}

pub(crate) fn op_grammar_check(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.grammar.is_none() {
        return fail_with(
            errors::UNAVAILABLE,
            "Grammar checking is not available on this host.",
            json!({ "reason": "grammar_unavailable" }),
        );
    }

    let field = params
        .get("field")
        .and_then(Value::as_str)
        .unwrap_or("text");
    let include_comments = params
        .get("includeComments")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dialect = params.get("dialect").and_then(Value::as_str);
    let explicit_language = params
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let rule_filter: Option<HashSet<String>> =
        params.get("rules").and_then(Value::as_array).map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
    let max_findings = params
        .get("maxFindings")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_FINDING_LIMIT, |n| {
            (n as usize).clamp(1, MAX_FINDING_LIMIT)
        });

    let path_spec = check_path_vs_document_params(params)?;
    let (doc_id, revision, display_path, doc_lang, prepared, skipped_non_english) = {
        let owned_doc: Option<SubtitleDocument>;
        let (doc_id, revision, display_path, document): (
            Option<DocumentId>,
            u64,
            Option<String>,
            &SubtitleDocument,
        ) = if let Some((raw_path, folder)) = path_spec {
            let (loaded, file) = load_confined_subtitle_document(
                api,
                host,
                caller,
                &raw_path,
                folder.as_deref(),
                "/path",
            )?;
            owned_doc = Some(loaded);
            (
                None,
                0,
                Some(file.display_path),
                owned_doc.as_ref().expect("just set"),
            )
        } else {
            let (doc_id, session) = target(host, caller, params)?;
            (Some(doc_id), session.revision(), None, session.document())
        };
        let format = document.parts().format;
        let selected = select_lines(
            document,
            params,
            DEFAULT_GRAMMAR_LIMIT,
            MAX_GRAMMAR_LIMIT,
            include_comments,
        )?;
        let detected_lang = explicit_language
            .map(str::to_owned)
            .or_else(|| document_language(document));
        let explicit_english = explicit_language.is_some_and(is_english_language);
        let skip_whole_doc = !force
            && detected_lang
                .as_deref()
                .is_some_and(|lang| !is_english_language(lang));
        let kinds = LineKinds::of(document);
        let mut prepared = Vec::with_capacity(selected.len());
        let mut skipped = 0usize;
        for (line_index, line) in selected {
            if is_synthetic_group_line(line) {
                continue;
            }
            if skip_whole_doc {
                skipped += 1;
                continue;
            }
            if !force && !explicit_english && is_karaoke_or_template_line(line, &kinds, format) {
                skipped += 1;
                continue;
            }
            let raw = String::from_utf8_lossy(field_bytes(line, field)).into_owned();
            let checked = checked_text(&raw, format);
            if !force && !explicit_english && is_predominantly_non_latin(&checked.text) {
                skipped += 1;
                continue;
            }
            prepared.push((line.id, line_index, checked));
        }
        (
            doc_id,
            revision,
            display_path,
            detected_lang,
            prepared,
            skipped,
        )
    };

    let plain_texts: Vec<String> = prepared.iter().map(|(_, _, c)| c.text.clone()).collect();
    let Some(grammar) = host.grammar.as_deref_mut() else {
        return fail_with(
            errors::UNAVAILABLE,
            "Grammar checking is not available on this host.",
            json!({ "reason": "grammar_unavailable" }),
        );
    };
    let effective_dialect = dialect
        .map(str::to_owned)
        .or_else(|| grammar.dialect())
        .unwrap_or_default();

    let batch = if plain_texts.is_empty() {
        Vec::new()
    } else {
        match grammar.check_texts(&plain_texts, dialect) {
            Ok(Some(results)) => results,
            Ok(None) => {
                return fail_with(
                    errors::UNAVAILABLE,
                    "Grammar check is waiting for the grammar service.",
                    json!({ "reason": "grammar_pending" }),
                );
            }
            Err(GrammarHostError::Disabled(msg)) => {
                return fail_with(
                    errors::UNAVAILABLE,
                    msg,
                    json!({ "reason": "grammar_disabled" }),
                );
            }
            Err(GrammarHostError::Unavailable(msg)) => {
                return fail_with(
                    errors::UNAVAILABLE,
                    msg,
                    json!({ "reason": "grammar_unavailable" }),
                );
            }
            Err(GrammarHostError::Failed(msg)) => {
                return fail_with(
                    errors::UNAVAILABLE,
                    msg,
                    json!({ "reason": "grammar_failed" }),
                );
            }
        }
    };

    let mut findings = Vec::new();
    let mut total_findings = 0usize;
    for ((line_id, line_index, checked), line_findings) in prepared.iter().zip(batch) {
        for finding in line_findings {
            if let Some(ref allowed) = rule_filter
                && !allowed.contains(&finding.rule)
            {
                continue;
            }
            let Some(byte_start) = utf16_to_byte(&checked.text, finding.start) else {
                continue;
            };
            let Some(byte_end) = utf16_to_byte(&checked.text, finding.end) else {
                continue;
            };
            if byte_start >= byte_end || byte_end > checked.text.len() {
                continue;
            }
            let char_start = checked.text[..byte_start].chars().count();
            let char_end = checked.text[..byte_end].chars().count();
            let raw_span =
                raw_range(checked, finding.start, finding.end).unwrap_or(byte_start..byte_end);
            let flagged = &checked.text[byte_start..byte_end];

            total_findings += 1;
            if findings.len() < max_findings {
                findings.push(json!({
                    "lineId": line_id.0,
                    "lineIndex": *line_index as u64,
                    "ruleId": finding.rule,
                    "message": finding.message,
                    "text": flagged,
                    "start": char_start as u64,
                    "end": char_end as u64,
                    "byteStart": byte_start as u64,
                    "byteEnd": byte_end as u64,
                    "rawByteStart": raw_span.start as u64,
                    "rawByteEnd": raw_span.end as u64,
                    "suggestions": finding.suggestions,
                }));
            }
        }
    }

    let mut out = json!({
        "document": doc_id.map(|id| Value::from(id.0)).unwrap_or(Value::Null),
        "revision": revision,
        "dialect": effective_dialect,
        "inspectedLines": prepared.len() as u64,
        "totalFindings": total_findings as u64,
        "truncated": total_findings > max_findings,
        "findings": findings,
    });
    if let Some(obj) = out.as_object_mut() {
        if let Some(path) = display_path {
            obj.insert("path".to_owned(), Value::String(path));
        }
        if let Some(lang) = doc_lang {
            obj.insert("language".to_owned(), Value::String(lang));
        }
        if skipped_non_english > 0 {
            obj.insert(
                "skippedLines".to_owned(),
                Value::from(skipped_non_english as u64),
            );
        }
    }
    Ok(out)
}

fn katakana_to_hiragana_str(text: &str) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16_lossy(&hiragana(&units))
}

fn hiragana_to_katakana_str(text: &str) -> String {
    text.chars()
        .map(|c| {
            let code = c as u32;
            if (0x3041..=0x3096).contains(&code) || code == 0x309D || code == 0x309E {
                char::from_u32(code + 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn is_all_kana(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            let code = c as u32;
            (0x3040..=0x309F).contains(&code) || (0x30A0..=0x30FF).contains(&code) || c == 'ー'
        })
}

fn tokenize_visible_text(
    morph: &dyn hikari_seams::MorphAnalyzer,
    visible: &str,
) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut raw_tokens: Vec<MorphToken> = Vec::new();
    morph.tokenize(visible, &mut raw_tokens);

    let mut tokens_json = Vec::with_capacity(raw_tokens.len());
    for tok in &raw_tokens {
        let reading = if !tok.reading.is_empty() {
            tok.reading.clone()
        } else if is_all_kana(&tok.surface) {
            hiragana_to_katakana_str(&tok.surface)
        } else {
            String::new()
        };
        let hira = if !reading.is_empty() {
            katakana_to_hiragana_str(&reading)
        } else {
            String::new()
        };
        let lemma = if tok.lemma.is_empty() {
            tok.surface.clone()
        } else {
            tok.lemma.clone()
        };
        let byte_start = tok.range.start.min(visible.len());
        let byte_end = tok.range.end.min(visible.len());
        let char_start = if visible.is_char_boundary(byte_start) {
            visible[..byte_start].chars().count()
        } else {
            0
        };
        let char_end = if visible.is_char_boundary(byte_end) {
            visible[..byte_end].chars().count()
        } else {
            char_start
        };
        tokens_json.push(json!({
            "surface": tok.surface,
            "reading": reading,
            "hiragana": hira,
            "lemma": lemma,
            "pos": tok.pos,
            "start": char_start as u64,
            "end": char_end as u64,
            "byteStart": byte_start as u64,
            "byteEnd": byte_end as u64,
        }));
    }

    let visible_u16: Vec<u16> = visible.encode_utf16().collect();
    let reader = |piece: &[u16]| -> Vec<ReadingWord> {
        let mut sub = Vec::new();
        morph.tokenize(&String::from_utf16_lossy(piece), &mut sub);
        sub.into_iter()
            .map(|t| ReadingWord {
                surface: t.surface.encode_utf16().collect(),
                reading: t.reading.encode_utf16().collect(),
            })
            .collect()
    };
    let runs = suggest_readings(&visible_u16, Some(&reader));
    let mut furigana_json = Vec::with_capacity(runs.len());
    let mut syllables_json = Vec::new();

    let utf16_to_char = |u16_offset: usize| -> usize {
        utf16_to_byte(visible, u16_offset)
            .map_or_else(|| visible.chars().count(), |b| visible[..b].chars().count())
    };
    for run in &runs {
        let base_str = String::from_utf16_lossy(&run.base);
        let reading_str = String::from_utf16_lossy(run.reading());
        let pieces = morae(run.reading());
        let run_syls = run_syllables(&run.base, &pieces, 0);
        let karaoke_parts: Vec<String> = run_syls
            .iter()
            .map(|s| String::from_utf16_lossy(&syllable_text(s)))
            .collect();
        furigana_json.push(json!({
            "base": base_str,
            "reading": reading_str,
            "start": utf16_to_char(run.begin) as u64,
            "end": utf16_to_char(run.end) as u64,
            "karaoke": karaoke_parts,
        }));
    }

    let mut cursor_u16 = 0usize;
    for run in &runs {
        if run.begin > cursor_u16 {
            let plain = &visible_u16[cursor_u16..run.begin];
            for mora in morae(plain) {
                let text = String::from_utf16_lossy(&mora);
                if text.trim().is_empty() {
                    continue;
                }
                let reading = katakana_to_hiragana_str(&text);
                syllables_json.push(json!({
                    "base": text,
                    "reading": reading,
                    "karaoke": text,
                }));
            }
        }
        let pieces = morae(run.reading());
        let run_syls = run_syllables(&run.base, &pieces, 0);
        for syl in run_syls {
            syllables_json.push(json!({
                "base": String::from_utf16_lossy(&syl.base),
                "reading": String::from_utf16_lossy(&syl.reading),
                "karaoke": String::from_utf16_lossy(&syllable_text(&syl)),
            }));
        }
        cursor_u16 = run.end;
    }
    if cursor_u16 < visible_u16.len() {
        let tail = &visible_u16[cursor_u16..];
        for mora in morae(tail) {
            let text = String::from_utf16_lossy(&mora);
            if text.trim().is_empty() {
                continue;
            }
            let reading = katakana_to_hiragana_str(&text);
            syllables_json.push(json!({
                "base": text,
                "reading": reading,
                "karaoke": text,
            }));
        }
    }

    (tokens_json, furigana_json, syllables_json)
}

pub(crate) fn op_japanese_tokenize(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(morph) = host.morph.filter(|m| !m.is_noop() && m.is_available()) else {
        return fail_with(
            errors::UNAVAILABLE,
            "Japanese morphological analysis (MeCab / UniDic) is not available.",
            json!({ "reason": "mecab_unavailable" }),
        );
    };

    let has_text = params.get("text").and_then(Value::as_str);
    let has_lines = params.get("lineIds").and_then(Value::as_array);
    match (has_text, has_lines) {
        (Some(raw_text), None) => {
            if raw_text.len() > MAX_TOKENIZE_TEXT_BYTES {
                return Err(bad_param(
                    "/text",
                    "text exceeds the 64 KiB tokenization limit",
                ));
            }
            let visible = checked_text(raw_text, SubtitleFormat::Ass).text;
            let (tokens, furigana, syllables) = tokenize_visible_text(morph, &visible);
            Ok(json!({
                "items": [{
                    "text": visible,
                    "tokens": tokens,
                    "furigana": furigana,
                    "syllables": syllables,
                }],
            }))
        }
        (None, Some(ids)) => {
            if ids.is_empty() || ids.len() > MAX_TOKENIZE_LINES {
                return Err(bad_param("/lineIds", "provide between 1 and 200 lineIds"));
            }
            let (doc_id, session) = target(host, caller, params)?;
            let document = session.document();
            let format = document.parts().format;
            let field = params
                .get("field")
                .and_then(Value::as_str)
                .unwrap_or("text");
            let selected = select_lines(
                document,
                params,
                MAX_TOKENIZE_LINES,
                MAX_TOKENIZE_LINES,
                true,
            )?;
            let mut items = Vec::with_capacity(selected.len());
            for (line_index, line) in selected {
                let raw = String::from_utf8_lossy(field_bytes(line, field));
                let visible = checked_text(&raw, format).text;
                let (tokens, furigana, syllables) = tokenize_visible_text(morph, &visible);
                items.push(json!({
                    "lineId": line.id.0,
                    "lineIndex": line_index as u64,
                    "text": visible,
                    "tokens": tokens,
                    "furigana": furigana,
                    "syllables": syllables,
                }));
            }
            Ok(json!({
                "document": doc_id.0,
                "revision": session.revision(),
                "items": items,
            }))
        }
        _ => Err(bad_param("", "provide either text or lineIds, not both")),
    }
}

fn load_confined_document(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    other_path: &str,
    other_folder: Option<&str>,
) -> Result<(SubtitleDocument, String, String), Box<ApiError>> {
    let (doc, file) =
        load_confined_subtitle_document(api, host, caller, other_path, other_folder, "/otherPath")?;
    let title = file.real.file_name().map_or_else(
        || file.display_path.clone(),
        |n| n.to_string_lossy().into_owned(),
    );
    Ok((doc, title, file.display_path))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LineKey {
    comment: bool,
    layer: i64,
    start_ms: i64,
    end_ms: i64,
    style: Vec<u8>,
    actor: Vec<u8>,
    margin_l: i64,
    margin_r: i64,
    margin_v: i64,
    effect: Vec<u8>,
    text: String,
    translation: String,
}

fn line_key(line: &Line, format: SubtitleFormat, ignore_tags: bool) -> LineKey {
    let raw_str = String::from_utf8_lossy(&line.text);
    let text = if ignore_tags {
        visible_plain_text(&raw_str, format)
    } else {
        raw_str.into_owned()
    };
    let translation = String::from_utf8_lossy(line.translation()).into_owned();
    LineKey {
        comment: line.comment,
        layer: line.layer.value,
        start_ms: ms_of(&line.start),
        end_ms: ms_of(&line.end),
        style: line.style.to_vec(),
        actor: line.actor.to_vec(),
        margin_l: line.margin_left.value,
        margin_r: line.margin_right.value,
        margin_v: line.margin_vertical.value,
        effect: line.effect.to_vec(),
        text,
        translation,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiffOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

impl DiffOp {
    fn shifted(self, a: usize, b: usize) -> Self {
        match self {
            Self::Equal(i, j) => Self::Equal(a + i, b + j),
            Self::Delete(i) => Self::Delete(a + i),
            Self::Insert(j) => Self::Insert(b + j),
        }
    }
}

fn myers_diff<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<DiffOp> {
    let n = a.len();
    let m = b.len();
    if n == 0 {
        return (0..m).map(DiffOp::Insert).collect();
    }
    if m == 0 {
        return (0..n).map(DiffOp::Delete).collect();
    }

    let mut prefix = 0;
    while prefix < n && prefix < m && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < n - prefix && suffix < m - prefix && a[n - 1 - suffix] == b[m - 1 - suffix] {
        suffix += 1;
    }

    let mut ops = Vec::with_capacity(n + m);
    for i in 0..prefix {
        ops.push(DiffOp::Equal(i, i));
    }

    let mid_a = &a[prefix..n - suffix];
    let mid_b = &b[prefix..m - suffix];
    if !mid_a.is_empty() || !mid_b.is_empty() {
        let mid_ops =
            myers_core(mid_a, mid_b).unwrap_or_else(|| diff_around_unique_matches(mid_a, mid_b));
        ops.extend(mid_ops.into_iter().map(|op| op.shifted(prefix, prefix)));
    }

    for k in 0..suffix {
        ops.push(DiffOp::Equal(n - suffix + k, m - suffix + k));
    }
    ops
}

fn diff_around_unique_matches<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<DiffOp> {
    let matches = longest_ordered_unique_matches(a, b);
    let mut ops = Vec::with_capacity(a.len() + b.len());
    if matches.is_empty() {
        ops.extend((0..a.len()).map(DiffOp::Delete));
        ops.extend((0..b.len()).map(DiffOp::Insert));
        return ops;
    }
    let (mut next_a, mut next_b) = (0, 0);
    for (i, j) in matches {
        let gap = myers_diff(&a[next_a..i], &b[next_b..j]);
        ops.extend(gap.into_iter().map(|op| op.shifted(next_a, next_b)));
        ops.push(DiffOp::Equal(i, j));
        (next_a, next_b) = (i + 1, j + 1);
    }
    let tail = myers_diff(&a[next_a..], &b[next_b..]);
    ops.extend(tail.into_iter().map(|op| op.shifted(next_a, next_b)));
    ops
}

fn longest_ordered_unique_matches<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let in_a = unique_positions(a);
    let in_b = unique_positions(b);
    let pairs: Vec<(usize, usize)> = a
        .iter()
        .enumerate()
        .filter(|(_, item)| in_a[item].is_some())
        .filter_map(|(i, item)| Some((i, (*in_b.get(item)?)?)))
        .collect();
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = Vec::with_capacity(pairs.len());
    for (at, &(_, j)) in pairs.iter().enumerate() {
        let length = tails.partition_point(|&tail| pairs[tail].1 < j);
        previous.push(length.checked_sub(1).map(|shorter| tails[shorter]));
        if length == tails.len() {
            tails.push(at);
        } else {
            tails[length] = at;
        }
    }
    let mut chain: Vec<_> = successors(tails.last().copied(), |&at| previous[at])
        .map(|at| pairs[at])
        .collect();
    chain.reverse();
    chain
}

fn unique_positions<T: Eq + Hash>(items: &[T]) -> HashMap<&T, Option<usize>> {
    let mut positions = HashMap::with_capacity(items.len());
    for (at, item) in items.iter().enumerate() {
        positions
            .entry(item)
            .and_modify(|position| *position = None)
            .or_insert(Some(at));
    }
    positions
}

fn myers_core<T: PartialEq>(a: &[T], b: &[T]) -> Option<Vec<DiffOp>> {
    let n = a.len();
    let m = b.len();
    let max_d = (n + m).min(MAX_MYERS_D);
    let offset = max_d as isize;
    let mut v = vec![0usize; 2 * max_d + 1];
    let mut trace: Vec<Vec<usize>> = Vec::new();

    for d in 0..=max_d {
        trace.push(v.clone());
        let d_isize = d as isize;
        let mut k = -d_isize;
        while k <= d_isize {
            let idx = (k + offset) as usize;
            let mut x = if k == -d_isize || (k != d_isize && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = (x as isize - k) as usize;
            while x < n && y < m && a[x] == b[y] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                return Some(backtrack_myers(&trace, n, m, offset));
            }
            k += 2;
        }
    }

    None
}

fn backtrack_myers(trace: &[Vec<usize>], mut x: usize, mut y: usize, offset: isize) -> Vec<DiffOp> {
    let mut rev = Vec::new();
    for (d, v) in trace.iter().enumerate().rev() {
        if d == 0 {
            while x > 0 && y > 0 {
                x -= 1;
                y -= 1;
                rev.push(DiffOp::Equal(x, y));
            }
            break;
        }
        let d_isize = d as isize;
        let k = x as isize - y as isize;
        let prev_k = if k == -d_isize
            || (k != d_isize && v[(k - 1 + offset) as usize] < v[(k + 1 + offset) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = v[(prev_k + offset) as usize];
        let prev_y = (prev_x as isize - prev_k) as usize;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            rev.push(DiffOp::Equal(x, y));
        }
        if x == prev_x {
            y -= 1;
            rev.push(DiffOp::Insert(y));
        } else {
            x -= 1;
            rev.push(DiffOp::Delete(x));
        }
    }
    rev.reverse();
    rev
}

fn line_snapshot(line: &Line) -> Value {
    json!({
        "comment": line.comment,
        "layer": line.layer.value,
        "start": ms_of(&line.start),
        "end": ms_of(&line.end),
        "style": String::from_utf8_lossy(&line.style),
        "actor": String::from_utf8_lossy(&line.actor),
        "text": String::from_utf8_lossy(&line.text),
    })
}

fn text_diff_spans(base_text: &str, other_text: &str) -> Value {
    let u1: Vec<u32> = base_text.chars().map(u32::from).collect();
    let u2: Vec<u32> = other_text.chars().map(u32::from).collect();
    let mut c1 = LineComparison::default();
    let mut c2 = LineComparison::default();
    compare_texts_u32(&mut c1, &mut c2, &u1, &u2);
    let to_pairs = |marks: &[i32]| -> Vec<Value> {
        if marks.len() <= 2 {
            return Vec::new();
        }
        marks[1..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| json!([pair[0], pair[1] + 1]))
            .collect()
    };
    json!({
        "baseSpans": to_pairs(&c1.marks),
        "otherSpans": to_pairs(&c2.marks),
    })
}

fn field_deltas(
    base: &Line,
    other: &Line,
    base_fmt: SubtitleFormat,
    other_fmt: SubtitleFormat,
    translation_mode: bool,
    ignore_tags: bool,
) -> (Vec<Value>, Option<Value>) {
    let mut deltas = Vec::new();
    let mut push = |field: &str, before: Value, after: Value| {
        if before != after {
            deltas.push(json!({ "field": field, "before": before, "after": after }));
        }
    };
    push("comment", json!(base.comment), json!(other.comment));
    push("layer", json!(base.layer.value), json!(other.layer.value));
    push(
        "start",
        json!(ms_of(&base.start)),
        json!(ms_of(&other.start)),
    );
    push("end", json!(ms_of(&base.end)), json!(ms_of(&other.end)));
    push(
        "style",
        json!(String::from_utf8_lossy(&base.style)),
        json!(String::from_utf8_lossy(&other.style)),
    );
    push(
        "actor",
        json!(String::from_utf8_lossy(&base.actor)),
        json!(String::from_utf8_lossy(&other.actor)),
    );
    push(
        "marginL",
        json!(base.margin_left.value),
        json!(other.margin_left.value),
    );
    push(
        "marginR",
        json!(base.margin_right.value),
        json!(other.margin_right.value),
    );
    push(
        "marginV",
        json!(base.margin_vertical.value),
        json!(other.margin_vertical.value),
    );
    push(
        "effect",
        json!(String::from_utf8_lossy(&base.effect)),
        json!(String::from_utf8_lossy(&other.effect)),
    );

    let base_raw = String::from_utf8_lossy(&base.text);
    let other_raw = String::from_utf8_lossy(&other.text);
    let base_cmp = if ignore_tags {
        visible_plain_text(&base_raw, base_fmt)
    } else {
        base_raw.clone().into_owned()
    };
    let other_cmp = if ignore_tags {
        visible_plain_text(&other_raw, other_fmt)
    } else {
        other_raw.clone().into_owned()
    };
    let mut text_diff = None;
    if base_cmp != other_cmp {
        push("text", json!(base_raw), json!(other_raw));
        text_diff = Some(text_diff_spans(&base_cmp, &other_cmp));
    }

    let base_tr = String::from_utf8_lossy(base.translation());
    let other_tr = String::from_utf8_lossy(other.translation());
    if base_tr != other_tr {
        push("translation", json!(base_tr), json!(other_tr));
        if translation_mode && text_diff.is_none() {
            text_diff = Some(text_diff_spans(&base_tr, &other_tr));
        }
    }

    (deltas, text_diff)
}

fn build_compare_changes_aligned(
    base_doc: &SubtitleDocument,
    other_doc: &SubtitleDocument,
    flags: i32,
    translation_mode: bool,
    ignore_comments: bool,
    ignore_tags: bool,
) -> (usize, usize, usize, usize, Vec<Value>) {
    let first = ComparedDocument {
        document: base_doc,
        selected: BTreeSet::new(),
        translation_mode,
    };
    let second = ComparedDocument {
        document: other_doc,
        selected: BTreeSet::new(),
        translation_mode,
    };
    let cmp = compare_subtitles(&first, &second, flags, &[], TextUnits::CodePoints);
    let base_lines: Vec<&Line> = base_doc.lines().map(|l| &**l).collect();
    let other_lines: Vec<&Line> = other_doc.lines().map(|l| &**l).collect();
    let base_fmt = base_doc.parts().format;
    let other_fmt = other_doc.parts().format;

    let mut unchanged = 0usize;
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut modified = 0usize;
    let mut changes = Vec::new();
    let mut matched_other = HashSet::new();

    for (i, line1) in base_lines.iter().enumerate() {
        if is_synthetic_group_line(line1) || (ignore_comments && line1.comment) {
            continue;
        }
        if let Some(j) = cmp.first[i].matched_row
            && !is_synthetic_group_line(other_lines[j])
        {
            matched_other.insert(j);
            let line2 = other_lines[j];
            let (deltas, text_diff) = field_deltas(
                line1,
                line2,
                base_fmt,
                other_fmt,
                translation_mode,
                ignore_tags,
            );
            if deltas.is_empty() {
                unchanged += 1;
            } else {
                modified += 1;
                let mut item = json!({
                    "kind": "modified",
                    "baseLineId": line1.id.0,
                    "baseIndex": i as u64,
                    "otherLineId": line2.id.0,
                    "otherIndex": j as u64,
                    "fields": deltas,
                });
                if let Some(td) = text_diff {
                    item["textDiff"] = td;
                }
                changes.push(item);
            }
        } else {
            removed += 1;
            changes.push(json!({
                "kind": "removed",
                "baseLineId": line1.id.0,
                "baseIndex": i as u64,
                "line": line_snapshot(line1),
            }));
        }
    }

    for (j, line2) in other_lines.iter().enumerate() {
        if is_synthetic_group_line(line2)
            || (ignore_comments && line2.comment)
            || matched_other.contains(&j)
        {
            continue;
        }
        added += 1;
        changes.push(json!({
            "kind": "added",
            "otherLineId": line2.id.0,
            "otherIndex": j as u64,
            "line": line_snapshot(line2),
        }));
    }

    (unchanged, added, removed, modified, changes)
}

fn build_compare_changes_myers(
    base_doc: &SubtitleDocument,
    other_doc: &SubtitleDocument,
    translation_mode: bool,
    ignore_comments: bool,
    ignore_tags: bool,
) -> (usize, usize, usize, usize, Vec<Value>) {
    let base_fmt = base_doc.parts().format;
    let other_fmt = other_doc.parts().format;
    let base_rows: Vec<(usize, &Line)> = base_doc
        .lines()
        .enumerate()
        .filter(|(_, l)| !is_synthetic_group_line(l) && (!ignore_comments || !l.comment))
        .map(|(i, l)| (i, &**l))
        .collect();
    let other_rows: Vec<(usize, &Line)> = other_doc
        .lines()
        .enumerate()
        .filter(|(_, l)| !is_synthetic_group_line(l) && (!ignore_comments || !l.comment))
        .map(|(i, l)| (i, &**l))
        .collect();

    let base_keys: Vec<LineKey> = base_rows
        .iter()
        .map(|(_, l)| line_key(l, base_fmt, ignore_tags))
        .collect();
    let other_keys: Vec<LineKey> = other_rows
        .iter()
        .map(|(_, l)| line_key(l, other_fmt, ignore_tags))
        .collect();

    let ops = myers_diff(&base_keys, &other_keys);
    let mut unchanged = 0usize;
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut modified = 0usize;
    let mut changes = Vec::new();

    let mut idx = 0usize;
    while idx < ops.len() {
        match ops[idx] {
            DiffOp::Equal(_, _) => {
                unchanged += 1;
                idx += 1;
            }
            DiffOp::Delete(_) | DiffOp::Insert(_) => {
                let mut dels = Vec::new();
                let mut ins = Vec::new();
                while idx < ops.len() {
                    match ops[idx] {
                        DiffOp::Delete(i) => dels.push(i),
                        DiffOp::Insert(j) => ins.push(j),
                        DiffOp::Equal(_, _) => break,
                    }
                    idx += 1;
                }
                let paired = dels.len().min(ins.len());
                for p in 0..paired {
                    let (b_idx, line1) = base_rows[dels[p]];
                    let (o_idx, line2) = other_rows[ins[p]];
                    let (deltas, text_diff) = field_deltas(
                        line1,
                        line2,
                        base_fmt,
                        other_fmt,
                        translation_mode,
                        ignore_tags,
                    );
                    if deltas.is_empty() {
                        unchanged += 1;
                    } else {
                        modified += 1;
                        let mut item = json!({
                            "kind": "modified",
                            "baseLineId": line1.id.0,
                            "baseIndex": b_idx as u64,
                            "otherLineId": line2.id.0,
                            "otherIndex": o_idx as u64,
                            "fields": deltas,
                        });
                        if let Some(td) = text_diff {
                            item["textDiff"] = td;
                        }
                        changes.push(item);
                    }
                }
                for &d in &dels[paired..] {
                    let (b_idx, line1) = base_rows[d];
                    removed += 1;
                    changes.push(json!({
                        "kind": "removed",
                        "baseLineId": line1.id.0,
                        "baseIndex": b_idx as u64,
                        "line": line_snapshot(line1),
                    }));
                }
                for &a in &ins[paired..] {
                    let (o_idx, line2) = other_rows[a];
                    added += 1;
                    changes.push(json!({
                        "kind": "added",
                        "otherLineId": line2.id.0,
                        "otherIndex": o_idx as u64,
                        "line": line_snapshot(line2),
                    }));
                }
            }
        }
    }

    (unchanged, added, removed, modified, changes)
}

pub(crate) fn op_document_compare(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (base_id, base_session) = target(host, caller, params)?;
    let base_doc = base_session.document();
    let docs = host
        .documents
        .as_deref()
        .ok_or_else(|| err(errors::UNAVAILABLE, "No documents are available."))?;
    let base_title = docs
        .documents()
        .into_iter()
        .find(|d| d.id == base_id)
        .map(|d| d.title)
        .unwrap_or_default();

    let other_doc_id = params.get("otherDocumentId").and_then(Value::as_u64);
    let other_path = params.get("otherPath").and_then(Value::as_str);
    let other_folder = params.get("otherFolder").and_then(Value::as_str);

    let owned_other: Option<SubtitleDocument>;
    let (other_doc, other_meta): (&SubtitleDocument, Value) = match (other_doc_id, other_path) {
        (Some(raw_other), None) => {
            if other_folder.is_some() {
                return Err(bad_param(
                    "/otherFolder",
                    "otherFolder is only used with otherPath",
                ));
            }
            let other_id = hikari_document::DocumentId(raw_other);
            if !can_see_document(caller, docs, other_id) {
                return fail_with(
                    errors::NOT_GRANTED,
                    "Only the active Document and the attached ones are available without the documents.all grant.",
                    json!({ "document": raw_other }),
                );
            }
            let Some(other_session) = docs.session(other_id) else {
                return fail_with(
                    errors::NOT_FOUND,
                    format!("No open Document has id {raw_other}."),
                    json!({ "document": raw_other }),
                );
            };
            let title = docs
                .documents()
                .into_iter()
                .find(|d| d.id == other_id)
                .map(|d| d.title)
                .unwrap_or_default();
            let doc_ref = other_session.document();
            let meta = json!({
                "documentId": other_id.0,
                "title": title,
                "format": format_name(doc_ref),
                "lineCount": doc_ref.lines().count() as u64,
            });
            (doc_ref, meta)
        }
        (None, Some(path)) => {
            let (loaded_doc, title, display_path) =
                load_confined_document(api, host, caller, path, other_folder)?;
            let meta = json!({
                "path": display_path,
                "title": title,
                "format": format_name(&loaded_doc),
                "lineCount": loaded_doc.lines().count() as u64,
            });
            owned_other = Some(loaded_doc);
            (owned_other.as_ref().expect("just set"), meta)
        }
        _ => {
            return Err(bad_param(
                "",
                "provide either otherDocumentId or otherPath, not both",
            ));
        }
    };

    let translation_mode = params
        .get("translationMode")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ignore_comments = params
        .get("ignoreComments")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ignore_tags = params
        .get("ignoreTagOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_COMPARE_LIMIT, |n| {
            (n as usize).clamp(1, MAX_COMPARE_LIMIT)
        });

    let mut align_flags = 0i32;
    if let Some(arr) = params.get("compareBy").and_then(Value::as_array) {
        for item in arr {
            match item.as_str() {
                Some("times") => align_flags |= compare_by::TIMES,
                Some("styles") => align_flags |= compare_by::STYLES,
                Some("visible") => align_flags |= compare_by::VISIBLE,
                _ => {}
            }
        }
    }

    let (unchanged, added, removed, modified, all_changes) = if align_flags != 0 {
        build_compare_changes_aligned(
            base_doc,
            other_doc,
            align_flags,
            translation_mode,
            ignore_comments,
            ignore_tags,
        )
    } else {
        build_compare_changes_myers(
            base_doc,
            other_doc,
            translation_mode,
            ignore_comments,
            ignore_tags,
        )
    };

    let total_changes = all_changes.len();
    let truncated = offset.saturating_add(limit) < total_changes;
    let changes: Vec<Value> = all_changes.into_iter().skip(offset).take(limit).collect();

    Ok(json!({
        "base": {
            "documentId": base_id.0,
            "title": base_title,
            "format": format_name(base_doc),
            "lineCount": base_doc.lines().count() as u64,
        },
        "other": other_meta,
        "summary": {
            "unchanged": unchanged as u64,
            "added": added as u64,
            "removed": removed as u64,
            "modified": modified as u64,
            "totalChanges": total_changes as u64,
        },
        "truncated": truncated,
        "changes": changes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thai_unicode_lint_catches_all_five_defect_classes_with_zero_false_positives() {
        let defect_cases: &[(&str, &str, &str)] = &[
            ("น้ัน", "thai_unicode.tone_before_vowel", "นั้"),
            ("เช่ียวชาญ", "thai_unicode.tone_before_vowel", "ชี่"),
            ("กู้ภัย", "thai_unicode.tone_before_vowel", "กู้"),
            ("พ์ิเศษ", "thai_unicode.tone_before_vowel", "พิ์"),
            ("ยักษ์์", "thai_unicode.duplicate_combining_mark", "U+0E4C"),
            ("ก่่", "thai_unicode.duplicate_combining_mark", "U+0E48"),
            ("กิิ", "thai_unicode.duplicate_combining_mark", "U+0E34"),
            ("เเขาวงกต", "thai_unicode.double_sara_e", "U+0E41"),
            ("เเล้ว", "thai_unicode.double_sara_e", "U+0E41"),
            (
                "ค\u{0E4D}\u{0E32}",
                "thai_unicode.decomposed_sara_am",
                "U+0E33",
            ),
            (
                "น\u{0E4D}\u{0E49}\u{0E32}",
                "thai_unicode.decomposed_sara_am",
                "น้ำ",
            ),
            (
                "น\u{0E49}\u{0E4D}\u{0E32}",
                "thai_unicode.decomposed_sara_am",
                "U+0E33",
            ),
            ("ี่นาย", "thai_unicode.orphan_combining_mark", "U+0E35 U+0E48"),
            ("สวัสดี ่ครับ", "thai_unicode.orphan_combining_mark", "U+0E48"),
            ("ABCิ", "thai_unicode.orphan_combining_mark", "U+0E34"),
            ("123้", "thai_unicode.orphan_combining_mark", "U+0E49"),
            ("(่)", "thai_unicode.orphan_combining_mark", "U+0E48"),
            ("เ่", "thai_unicode.orphan_combining_mark", "U+0E48"),
            ("า้", "thai_unicode.orphan_combining_mark", "U+0E49"),
            ("นำ้", "thai_unicode.orphan_combining_mark", "U+0E49"),
        ];

        for &(sample, expected_code, expected_hint) in defect_cases {
            let defects = check_thai_unicode(sample);
            assert_eq!(
                defects.len(),
                1,
                "expected 1 defect for {sample:?}, got {defects:?}"
            );
            assert_eq!(defects[0].code, expected_code, "sample {sample:?}");
            assert!(
                defects[0].message.contains(expected_hint),
                "expected {expected_hint:?} in {:?}",
                defects[0].message
            );
        }

        let tagged_clean = visible_plain_text(
            "{TL: เเ น้ัน ี่นาย}{\\i1}เชี่ยวชาญ{\\i0}\\Nน้ำที่ผู้กั้นยักษ์",
            SubtitleFormat::Ass,
        );
        assert!(
            check_thai_unicode(&tagged_clean).is_empty(),
            "ASS tags and comments must not cause false positives: {tagged_clean:?}"
        );

        let tagged_bad = visible_plain_text("{\\b1}น้ัน{\\b0}\\Nี่นาย", SubtitleFormat::Ass);
        let tagged_defects = check_thai_unicode(&tagged_bad);
        let tagged_codes: Vec<&str> = tagged_defects.iter().map(|d| d.code).collect();
        assert_eq!(
            tagged_codes,
            vec![
                "thai_unicode.tone_before_vowel",
                "thai_unicode.orphan_combining_mark",
            ]
        );

        let clean_samples = [
            "น้ำ ที่ ผู้ เชี่ยวชาญ กั้น ยักษ์ พันธุ์ สิทธิ์ ก็ เป็น อยู่ อื่นๆ อึ้ง",
            "สงครามของเหล่าไคจู ก๋วยเตี๋ยว เดี๋ยว เกี๊ยว เปรี้ยงปร้าง",
            "พุทธํ พรหฺม ฤดู ฤษี ฯลฯ ๑๒๓๔๕๖๗๘๙๐",
            "Hello world 123 — 日本語 한국어",
        ];
        for clean in clean_samples {
            let defects = check_thai_unicode(clean);
            assert!(
                defects.is_empty(),
                "false positive on clean text {clean:?}: {defects:?}"
            );
        }
    }
}
