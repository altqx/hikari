use unicode_segmentation::UnicodeSegmentation as _;

const MIN_PREFIX_CHARS: usize = 8;
const MIN_TRUNCATION_SAVINGS_BYTES: usize = 24;
const MIN_GROW_BYTES: usize = 64;

/// Returns `true` when `text` contains any right-to-left, Arabic-number, or
/// bidirectional control character whose presence can affect visual ordering
/// or shaping earlier in the line.
pub fn has_bidi_or_rtl(text: &str) -> bool {
    if text.is_ascii() {
        return false;
    }
    text.chars().any(is_bidi_or_rtl_char)
}

const fn is_bidi_or_rtl_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{0590}'..='\u{08FF}'
            | '\u{200E}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFF}'
            | '\u{10800}'..='\u{10FFF}'
            | '\u{1E800}'..='\u{1EFFF}'
    )
}

/// Minimum shaped pixel width a truncated prefix must exceed so elision and
/// off-screen mark clamping remain unaffected by the cut boundary.
pub fn prefix_target_width(room: f32, font_size: f32) -> f32 {
    let overshoot = (font_size.max(0.0) * 2.0).max(24.0);
    if !room.is_finite() {
        return if room.is_sign_positive() {
            f32::INFINITY
        } else {
            overshoot
        };
    }
    room.max(0.0) + overshoot
}

/// Picks a grapheme-safe UTF-8 byte end for an initial prefix whose estimated
/// width reaches `target_width`, or returns `text.len()` when `text` is short
/// or contains RTL/bidi characters.
pub fn initial_prefix_end(text: &str, target_width: f32, font_size: f32) -> usize {
    if !target_width.is_finite() || text.len() <= MIN_PREFIX_CHARS + MIN_TRUNCATION_SAVINGS_BYTES {
        return text.len();
    }
    let em = font_size.max(1.0);
    let end = if text.is_ascii() {
        let bytes = text.as_bytes();
        let mut acc = 0.0f32;
        let mut cut = text.len();
        for (idx, &b) in bytes.iter().enumerate() {
            acc += ascii_char_width_em(b) * em;
            if idx + 1 >= MIN_PREFIX_CHARS && acc >= target_width {
                let mut next = idx + 1;
                if b == b'\r' && bytes.get(next) == Some(&b'\n') {
                    next += 1;
                }
                cut = next;
                break;
            }
        }
        cut
    } else {
        if has_bidi_or_rtl(text) {
            return text.len();
        }
        let mut acc = 0.0f32;
        let mut count = 0usize;
        let mut cut = text.len();
        for (idx, grapheme) in text.grapheme_indices(true) {
            acc += grapheme_width_em(grapheme) * em;
            count += 1;
            if count >= MIN_PREFIX_CHARS && acc >= target_width {
                cut = idx + grapheme.len();
                break;
            }
        }
        cut
    };
    if end.saturating_add(MIN_TRUNCATION_SAVINGS_BYTES) >= text.len() {
        text.len()
    } else {
        end
    }
}

/// Advances a previously truncated prefix byte end when its shaped width
/// `prev_width` did not exceed `target_width`, always landing on a safe
/// grapheme boundary or `text.len()`.
pub fn grow_prefix_end(text: &str, prev_end: usize, prev_width: f32, target_width: f32) -> usize {
    if prev_end >= text.len() || !text.is_char_boundary(prev_end) || !target_width.is_finite() {
        return text.len();
    }
    let scaled = if prev_width > 1.0 && target_width > prev_width {
        ((prev_end as f32) * (target_width / prev_width) * 1.35).ceil() as usize
    } else {
        prev_end.saturating_mul(2)
    };
    let desired = scaled.max(prev_end.saturating_add(MIN_GROW_BYTES));
    if desired.saturating_add(MIN_TRUNCATION_SAVINGS_BYTES) >= text.len() {
        return text.len();
    }
    let cut = if text.is_ascii() {
        let bytes = text.as_bytes();
        let mut next = desired.min(text.len());
        if next > 0 && bytes[next - 1] == b'\r' && bytes.get(next) == Some(&b'\n') {
            next += 1;
        }
        next
    } else {
        let tail = &text[prev_end..];
        let mut next = text.len();
        for (rel_idx, grapheme) in tail.grapheme_indices(true) {
            let candidate = prev_end + rel_idx + grapheme.len();
            if candidate >= desired {
                next = candidate;
                break;
            }
        }
        next
    };
    if cut.saturating_add(MIN_TRUNCATION_SAVINGS_BYTES) >= text.len() {
        text.len()
    } else {
        cut
    }
}

const fn ascii_char_width_em(b: u8) -> f32 {
    match b {
        b'i' | b'l' | b'I' | b'j' | b' ' | b'.' | b',' | b':' | b';' | b'\'' | b'!' | b'|'
        | b'`' | b'\t' | b'\n' | b'\r' => 0.24,
        b't' | b'f' | b'r' | b'"' | b'(' | b')' | b'[' | b']' | b'/' | b'\\' | b'-' => 0.33,
        b'W' | b'M' | b'@' | b'%' | b'm' | b'w' => 0.78,
        b'A'..=b'Z' => 0.58,
        _ => 0.51,
    }
}

fn grapheme_width_em(grapheme: &str) -> f32 {
    let Some(base) = grapheme.chars().find(|&ch| !is_zero_width_or_combining(ch)) else {
        return 0.0;
    };
    if base.is_ascii() {
        ascii_char_width_em(base as u8)
    } else if is_wide_script_char(base) {
        0.85
    } else {
        0.42
    }
}

const fn is_zero_width_or_combining(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}'
            | '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{200B}'..='\u{200D}'
            | '\u{2060}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{FEFF}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

const fn is_wide_script_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{11FF}'
            | '\u{2E80}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FE30}'..='\u{FE6F}'
            | '\u{FF00}'..='\u{FF60}'
            | '\u{20000}'..='\u{3FFFF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bidi_detection_rejects_rtl_scripts_and_controls_but_allows_ltr_and_cjk() {
        for safe in [
            "",
            "Plain ASCII dialogue line with {\\i1}override tags{\\i0}.",
            "Café naïve résumé — ελληνικά — Привет мир",
            "これはとても長い日本語の字幕テキストです。漢字とかな。",
            "ภาษาไทยที่มีวรรณยุกต์และสระผสม",
            "नमस्ते दुनिया क्ष त्र ज्ञ",
            "👩\u{200D}🔬 family 🇯🇵 emoji",
        ] {
            assert!(!has_bidi_or_rtl(safe), "expected LTR-safe: {safe:?}");
        }

        for bidi in [
            "مرحبا بالعالم",
            "שלום עולם",
            "English prefix with العربية later in the line",
            "English prefix with עברית later in the line",
            "Hidden RLO \u{202E}reversed text",
            "Hidden RLI \u{2067}isolated\u{2069}",
            "Right-to-left mark\u{200F} at end",
            "Arabic-Indic digits ١٢٣٤٥",
            "Adlam script \u{1E900} letter",
            "Syriac \u{0710} and Thaana \u{0780}",
        ] {
            assert!(has_bidi_or_rtl(bidi), "expected bidi/RTL: {bidi:?}");
            let long = format!("{bidi} {}", "word ".repeat(80));
            assert_eq!(
                initial_prefix_end(&long, prefix_target_width(300.0, 13.0), 13.0),
                long.len(),
                "bidi/RTL line must never be prefix-sliced: {bidi:?}"
            );
        }
    }

    #[test]
    fn initial_and_grown_prefix_respect_grapheme_and_utf8_boundaries() {
        let combining = "e\u{0301}\u{0302}".repeat(120);
        let emoji_zwj = "👩\u{200D}🔬".repeat(120);
        let cjk = "漢".repeat(120);
        let thai = "กั่".repeat(120);
        let crlf = "ab\r\n".repeat(120);

        for (label, text, unit_len) in [
            ("combining", combining.as_str(), "e\u{0301}\u{0302}".len()),
            ("emoji_zwj", emoji_zwj.as_str(), "👩\u{200D}🔬".len()),
            ("cjk", cjk.as_str(), "漢".len()),
            ("thai", thai.as_str(), "กั่".len()),
            ("crlf", crlf.as_str(), "ab\r\n".len()),
        ] {
            let target = prefix_target_width(220.0, 13.0);
            let first = initial_prefix_end(text, target, 13.0);
            assert!(
                first > 0 && first < text.len(),
                "{label}: expected strict prefix, got {first}/{}",
                text.len()
            );
            assert!(text.is_char_boundary(first), "{label}: not char boundary");
            if label != "crlf" {
                assert_eq!(
                    first % unit_len,
                    0,
                    "{label}: split inside grapheme cluster at byte {first}"
                );
            } else {
                assert!(
                    !(text.as_bytes()[first - 1] == b'\r'
                        && text.as_bytes().get(first) == Some(&b'\n')),
                    "crlf: split inside CRLF"
                );
            }

            let second = grow_prefix_end(text, first, target * 0.5, target);
            assert!(second > first, "{label}: grow must make strict progress");
            assert!(
                text.is_char_boundary(second),
                "{label}: grown not char boundary"
            );
            if label != "crlf" && second < text.len() {
                assert_eq!(
                    second % unit_len,
                    0,
                    "{label}: grown split inside grapheme cluster at byte {second}"
                );
            }
        }
    }

    #[test]
    fn narrow_chars_and_zero_width_runs_scale_prefix_and_terminate() {
        let target = prefix_target_width(500.0, 13.0);
        let narrow = "i".repeat(400);
        let wide = "W".repeat(400);
        let narrow_end = initial_prefix_end(&narrow, target, 13.0);
        let wide_end = initial_prefix_end(&wide, target, 13.0);
        assert!(
            narrow_end > wide_end * 2,
            "narrow chars ({narrow_end}) should take more chars than wide chars ({wide_end})"
        );

        let zero_width = format!("{}visible tail", "\u{200B}".repeat(120));
        let end = initial_prefix_end(&zero_width, target, 13.0);
        assert_eq!(end, zero_width.len());

        let short = "Short subtitle line.";
        assert_eq!(initial_prefix_end(short, target, 13.0), short.len());
    }
}
