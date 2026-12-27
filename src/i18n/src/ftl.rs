#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceholderMode {
    Ui,
    Verbatim,
}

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

    pub fn expected_forms(self) -> usize {
        match self {
            Self::OneOther | Self::ZeroOneOther => 2,
            Self::OneFewOther | Self::OneFewManyOther => 3,
            Self::Single => 1,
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

    pub fn qt_form_index(self, count: i64) -> usize {
        match self {
            Self::Single => 0,
            Self::OneOther => usize::from(count != 1),
            Self::ZeroOneOther => usize::from(!matches!(count.unsigned_abs(), 0 | 1)),
            Self::OneFewOther => {
                if count == 1 {
                    0
                } else {
                    let mod10 = count.rem_euclid(10);
                    let mod100 = count.rem_euclid(100);
                    if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                        1
                    } else {
                        2
                    }
                }
            }
            Self::OneFewManyOther => {
                let abs = count.unsigned_abs();
                let mod10 = abs % 10;
                let mod100 = abs % 100;
                if mod10 == 1 && mod100 != 11 {
                    0
                } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                    1
                } else {
                    2
                }
            }
        }
    }
}

pub fn untranslated_marker(id: &str) -> String {
    format!("# untranslated: {id}\n")
}

pub fn format_comment_block(comment_lines: &[String]) -> String {
    let mut out = String::new();
    for line in comment_lines {
        for sub in line.split('\n') {
            if sub.is_empty() {
                out.push_str("#\n");
            } else {
                out.push_str("# ");
                out.push_str(sub);
                out.push('\n');
            }
        }
    }
    out
}

pub fn encode_single_message(
    id: &str,
    comments: &[String],
    text: &str,
    mode: PlaceholderMode,
) -> String {
    let mut out = format_comment_block(comments);
    let encoded = encode_pattern(text, mode, 1);
    if encoded.contains('\n') {
        out.push_str(id);
        out.push_str(" =\n");
        out.push_str(&encoded);
        out.push('\n');
    } else {
        out.push_str(id);
        out.push_str(" = ");
        out.push_str(&encoded);
        out.push('\n');
    }
    out
}

pub fn encode_plural_message(
    id: &str,
    comments: &[String],
    forms: &[String],
    rule: PluralRule,
    mode: PlaceholderMode,
) -> String {
    assert_eq!(
        forms.len(),
        rule.expected_forms(),
        "plural form count mismatch for {id}"
    );
    if rule == PluralRule::Single {
        return encode_single_message(id, comments, &forms[0], mode);
    }
    let variants: &[(&str, bool, usize)] = match rule {
        PluralRule::OneOther | PluralRule::ZeroOneOther => &[("one", false, 0), ("other", true, 1)],
        PluralRule::OneFewOther => &[("one", false, 0), ("few", false, 1), ("other", true, 2)],
        PluralRule::OneFewManyOther => &[
            ("one", false, 0),
            ("few", false, 1),
            ("many", false, 2),
            ("other", true, 2),
        ],
        PluralRule::Single => unreachable!(),
    };
    let mut out = format_comment_block(comments);
    out.push_str(id);
    out.push_str(" =\n    { $count ->\n");
    for &(key, is_default, idx) in variants {
        let encoded = encode_pattern(&forms[idx], mode, 3);
        let prefix = if is_default { "       *" } else { "        " };
        if encoded.contains('\n') {
            out.push_str(prefix);
            out.push('[');
            out.push_str(key);
            out.push_str("]\n");
            out.push_str(&encoded);
            out.push('\n');
        } else {
            out.push_str(prefix);
            out.push('[');
            out.push_str(key);
            out.push_str("] ");
            out.push_str(&encoded);
            out.push('\n');
        }
    }
    out.push_str("    }\n");
    out
}

pub fn encode_pattern(text: &str, mode: PlaceholderMode, indent_level: usize) -> String {
    if text.is_empty() {
        return "{\"\"}".to_string();
    }
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let leading_newlines = raw_lines.iter().take_while(|l| l.is_empty()).count();
    if leading_newlines == raw_lines.len() {
        return "{\"\\u000A\"}".repeat(raw_lines.len() - 1);
    }
    let trailing_newlines = raw_lines.iter().rev().take_while(|l| l.is_empty()).count();
    let content = &raw_lines[leading_newlines..raw_lines.len() - trailing_newlines];

    if content.len() == 1 {
        let mut out = String::new();
        for _ in 0..leading_newlines {
            out.push_str("{\"\\u000A\"}");
        }
        out.push_str(&encode_line(
            content[0],
            mode,
            false,
            trailing_newlines == 0,
        ));
        for _ in 0..trailing_newlines {
            out.push_str("{\"\\u000A\"}");
        }
        return out;
    }

    let indent = " ".repeat(indent_level * 4);
    let mut out = String::new();
    for (idx, line) in content.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if line.is_empty() {
            continue;
        }
        out.push_str(&indent);
        if idx == 0 {
            for _ in 0..leading_newlines {
                out.push_str("{\"\\u000A\"}");
            }
        }
        let is_last = idx + 1 == content.len();
        out.push_str(&encode_line(
            line,
            mode,
            true,
            !is_last || trailing_newlines == 0,
        ));
        if is_last {
            for _ in 0..trailing_newlines {
                out.push_str("{\"\\u000A\"}");
            }
        }
    }
    out
}

fn encode_line(
    line: &str,
    mode: PlaceholderMode,
    protect_syntax_start: bool,
    escape_trailing_space: bool,
) -> String {
    if line.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let bytes = line.as_bytes();
    let mut i = 0;

    let first = line.chars().next().expect("non-empty line");
    let protect_first = first == ' ' || (protect_syntax_start && matches!(first, '.' | '*' | '['));
    if protect_first {
        out.push_str("{\"");
        out.push(first);
        out.push_str("\"}");
        i = first.len_utf8();
    }

    let end_limit = if escape_trailing_space && i < bytes.len() && bytes[bytes.len() - 1] == b' ' {
        bytes.len() - 1
    } else {
        bytes.len()
    };

    while i < end_limit {
        if mode == PlaceholderMode::Ui && bytes[i] == b'%' && i + 1 < end_limit {
            let next = bytes[i + 1];
            if (b'1'..=b'6').contains(&next) {
                out.push_str("{ $arg");
                out.push(next as char);
                out.push_str(" }");
                i += 2;
                continue;
            }
            if next == b'n' {
                out.push_str("{ $count }");
                i += 2;
                continue;
            }
        }
        let ch = line[i..end_limit].chars().next().expect("valid utf-8");
        match ch {
            '{' => out.push_str("{\"{\"}"),
            '}' => out.push_str("{\"}\"}"),
            '\t' => out.push_str("{\"\\u0009\"}"),
            '\r' => out.push_str("{\"\\u000D\"}"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }

    if end_limit < bytes.len() {
        out.push_str("{\" \"}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
    use unic_langid::LanguageIdentifier;

    fn eval(locale: &str, ftl: &str, id: &str, args: Option<&FluentArgs<'_>>) -> String {
        let res = FluentResource::try_new(ftl.to_string()).expect("valid ftl");
        let lang: LanguageIdentifier = locale.parse().expect("valid langid");
        let mut bundle = FluentBundle::new(vec![lang]);
        bundle.set_use_isolating(false);
        bundle.add_resource(res).expect("add resource");
        let msg = bundle.get_message(id).expect("message present");
        let pat = msg.value().expect("message value");
        let mut errors = Vec::new();
        let out = bundle.format_pattern(pat, args, &mut errors).into_owned();
        assert!(errors.is_empty(), "fluent errors: {errors:?}");
        out
    }

    #[test]
    fn lossless_round_trip_for_edge_cases() {
        let cases = [
            "Simple text",
            "Syllables marked {\\-paint} and {note}",
            " tabs: ",
            ", ",
            "In styles:\n",
            "Line 1\nLine 2\n\nLine 4",
            "  indented\n.dot\n*star\n[bracket]\n\tTabbed",
            "\nLeading newline",
            "50 % and 100%",
        ];
        for (idx, text) in cases.iter().enumerate() {
            let id = format!("case-{idx}");
            let ftl = encode_single_message(&id, &[], text, PlaceholderMode::Verbatim);
            assert_eq!(eval("en", &ftl, &id, None), *text, "ftl:\n{ftl}");
        }
    }

    #[test]
    fn polish_plurals_and_placeholders_round_trip() {
        let ftl = encode_plural_message(
            "grid-lines",
            &["translator note".to_string()],
            &[
                "%1 · %n linijka".to_string(),
                "%1 · %n linijki".to_string(),
                "%1 · %n linijek".to_string(),
            ],
            PluralRule::OneFewOther,
            PlaceholderMode::Ui,
        );
        for (count, expected) in [
            (1, "A · 1 linijka"),
            (2, "A · 2 linijki"),
            (5, "A · 5 linijek"),
            (0, "A · 0 linijek"),
            (12, "A · 12 linijek"),
            (22, "A · 22 linijki"),
        ] {
            let mut args = FluentArgs::new();
            args.set("arg1", "A");
            args.set("count", count);
            assert_eq!(eval("pl", &ftl, "grid-lines", Some(&args)), expected);
        }
    }

    #[test]
    fn russian_portuguese_and_single_form_plural_rules_match_fluent() {
        let ru_rule = PluralRule::for_locale("ru");
        assert_eq!(ru_rule, PluralRule::OneFewManyOther);
        let ru_forms = [
            "%n строка".to_string(),
            "%n строки".to_string(),
            "%n строк".to_string(),
        ];
        let ru_ftl = encode_plural_message("lines", &[], &ru_forms, ru_rule, PlaceholderMode::Ui);
        assert!(ru_ftl.contains("[many]"));
        assert!(ru_ftl.contains("*[other]"));
        for (count, expected, form_idx) in [
            (0, "0 строк", 2),
            (1, "1 строка", 0),
            (2, "2 строки", 1),
            (4, "4 строки", 1),
            (5, "5 строк", 2),
            (11, "11 строк", 2),
            (12, "12 строк", 2),
            (21, "21 строка", 0),
            (22, "22 строки", 1),
            (25, "25 строк", 2),
            (101, "101 строка", 0),
            (111, "111 строк", 2),
        ] {
            assert_eq!(ru_rule.qt_form_index(count), form_idx, "ru {count}");
            let mut args = FluentArgs::new();
            args.set("count", count);
            assert_eq!(eval("ru", &ru_ftl, "lines", Some(&args)), expected);
        }

        let pt_rule = PluralRule::for_locale("pt");
        assert_eq!(pt_rule, PluralRule::ZeroOneOther);
        let pt_forms = ["%n linha".to_string(), "%n linhas".to_string()];
        let pt_ftl = encode_plural_message("lines", &[], &pt_forms, pt_rule, PlaceholderMode::Ui);
        for (count, expected, form_idx) in [
            (0, "0 linha", 0),
            (1, "1 linha", 0),
            (2, "2 linhas", 1),
            (10, "10 linhas", 1),
        ] {
            assert_eq!(pt_rule.qt_form_index(count), form_idx, "pt {count}");
            let mut args = FluentArgs::new();
            args.set("count", count);
            assert_eq!(eval("pt", &pt_ftl, "lines", Some(&args)), expected);
        }

        for locale in ["ja", "zh-Hans", "zh-Hant", "id", "vi"] {
            let rule = PluralRule::for_locale(locale);
            assert_eq!(rule, PluralRule::Single, "{locale}");
            let ftl =
                encode_plural_message("lines", &[], &["%n".to_string()], rule, PlaceholderMode::Ui);
            assert!(!ftl.contains("->"), "{locale}: {ftl}");
            let mut args = FluentArgs::new();
            args.set("count", 5);
            assert_eq!(eval(locale, &ftl, "lines", Some(&args)), "5");
        }
    }
}
