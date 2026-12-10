use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub avoid: String,
    pub prefer: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub from: usize,
    pub to: usize,
    pub avoid: String,
    pub prefer: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct LineInput {
    pub id: u64,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub comment: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Fix {
    pub title: String,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub line: u64,
    pub from: usize,
    pub to: usize,
    pub severity: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixes: Option<Vec<Fix>>,
}

pub fn rules(rows: &[Value]) -> Vec<Rule> {
    let mut out = Vec::new();
    for row in rows {
        let Some(text) = row.as_str() else {
            continue;
        };
        let (avoid_raw, prefer_raw) = if let Some((a, b)) = text.split_once('→') {
            (a, Some(b))
        } else if let Some((a, b)) = text.split_once("->") {
            (a, Some(b))
        } else {
            (text, None)
        };
        let avoid = avoid_raw.trim();
        let prefer = prefer_raw.map(str::trim).unwrap_or("");
        if !avoid.is_empty() {
            out.push(Rule {
                avoid: avoid.to_owned(),
                prefer: (!prefer.is_empty()).then(|| prefer.to_owned()),
            });
        }
    }
    out.sort_by(|a, b| {
        b.avoid
            .len()
            .cmp(&a.avoid.len())
            .then_with(|| a.avoid.cmp(&b.avoid))
    });
    out
}

/// Replaces `{...}` override blocks and `\N`, `\n`, `\h` escapes with ASCII spaces of the same byte length.
fn plain(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel) = bytes[i + 1..].iter().position(|&b| b == b'}')
        {
            let end = i + 1 + rel;
            out[i..=end].fill(b' ');
            i = end + 1;
            continue;
        }
        i += 1;
    }
    let mut j = 0;
    while j + 1 < out.len() {
        if out[j] == b'\\' && matches!(out[j + 1], b'N' | b'n' | b'h') {
            out[j] = b' ';
            out[j + 1] = b' ';
            j += 2;
            continue;
        }
        j += 1;
    }
    out
}

fn word_byte(bytes: &[u8], at: isize) -> bool {
    if at < 0 || (at as usize) >= bytes.len() {
        return false;
    }
    let b = bytes[at as usize];
    b >= 0x80 || b.is_ascii_alphanumeric() || b == b'_'
}

fn utf16(text: &str, bytes: usize) -> usize {
    let mut units = 0;
    for &b in &text.as_bytes()[..bytes.min(text.len())] {
        if !(0x80..0xC0).contains(&b) {
            units += if b >= 0xF0 { 2 } else { 1 };
        }
    }
    units
}

fn cased(found: &str, prefer: &str) -> String {
    let bytes = found.as_bytes();
    let first_upper = bytes.first().is_some_and(u8::is_ascii_uppercase);
    let all_non_lower = bytes.iter().all(|b| !b.is_ascii_lowercase());
    let has_two_adjacent_upper = bytes
        .windows(2)
        .any(|w| w[0].is_ascii_uppercase() && w[1].is_ascii_uppercase());
    if first_upper && all_non_lower && has_two_adjacent_upper {
        return prefer.to_ascii_uppercase();
    }
    if first_upper && !prefer.is_empty() {
        let mut chars = prefer.chars();
        if let Some(first) = chars.next() {
            let mut out = String::with_capacity(prefer.len());
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
            return out;
        }
    }
    prefer.to_owned()
}

pub fn find(text: &str, rules: &[Rule], match_case: bool) -> Vec<Hit> {
    let mut hay = plain(text);
    if !match_case {
        hay.make_ascii_lowercase();
    }
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut found = Vec::new();
    for rule in rules {
        let needle: Vec<u8> = if match_case {
            rule.avoid.as_bytes().to_vec()
        } else {
            rule.avoid.as_bytes().to_ascii_lowercase()
        };
        if needle.is_empty() || needle.len() > hay.len() {
            continue;
        }
        let mut start = 0;
        while start + needle.len() <= hay.len() {
            let Some(rel) = hay[start..]
                .windows(needle.len())
                .position(|w| w == needle.as_slice())
            else {
                break;
            };
            let s = start + rel;
            let e = s + needle.len();
            start = s + 1;
            let free = taken.iter().all(|&(ts, te)| e <= ts || s >= te);
            if free
                && !word_byte(&hay, s as isize - 1)
                && !word_byte(&hay, e as isize)
                && text.is_char_boundary(s)
                && text.is_char_boundary(e)
            {
                taken.push((s, e));
                let original = &text[s..e];
                found.push(Hit {
                    from: utf16(text, s),
                    to: utf16(text, e),
                    avoid: original.to_owned(),
                    prefer: rule.prefer.as_deref().map(|p| cased(original, p)),
                });
            }
        }
    }
    found.sort_by_key(|h| h.from);
    found
}

pub fn problems<F>(
    lines: &[LineInput],
    rules: &[Rule],
    match_case: bool,
    severity: &str,
    t: &F,
    most: usize,
) -> Vec<Problem>
where
    F: Fn(&str, &[&str]) -> String,
{
    let mut out = Vec::new();
    for line in lines {
        if line.comment {
            continue;
        }
        let Some(text) = line.text.as_deref() else {
            continue;
        };
        for hit in find(text, rules, match_case) {
            if out.len() >= most {
                return out;
            }
            let (message, fixes) = match &hit.prefer {
                Some(prefer) => (
                    t("use", &[prefer, &hit.avoid]),
                    Some(vec![Fix {
                        title: t("fix", &[prefer]),
                        edits: vec![Edit {
                            from: hit.from,
                            to: hit.to,
                            insert: prefer.clone(),
                        }],
                    }]),
                ),
                None => (t("avoid", &[&hit.avoid]), None),
            };
            out.push(Problem {
                line: line.id,
                from: hit.from,
                to: hit.to,
                severity: severity.to_owned(),
                code: "glossary".into(),
                message,
                fixes,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn translator() -> impl Fn(&str, &[&str]) -> String {
        let map: HashMap<String, String> =
            serde_json::from_str(include_str!("../i18n/en.json")).expect("valid en.json");
        move |key: &str, args: &[&str]| {
            let mut out = map.get(key).cloned().unwrap_or_else(|| key.to_owned());
            for (i, arg) in args.iter().enumerate() {
                out = out.replace(&format!("%{}", i + 1), arg);
            }
            out
        }
    }

    fn hits(text: &str, rows: &[&str], match_case: bool) -> Vec<(usize, usize, String, Option<String>)> {
        let vals: Vec<Value> = rows.iter().map(|s| json!(s)).collect();
        find(text, &rules(&vals), match_case)
            .into_iter()
            .map(|h| (h.from, h.to, h.avoid, h.prefer))
            .collect()
    }

    #[test]
    fn rules_read_both_arrows_trim_and_keep_bare_term() {
        let got = rules(&[
            json!("e-mail → email"),
            json!("  web site->website "),
            json!("utilize"),
            json!(""),
            json!("→ x"),
            json!(7),
        ]);
        assert_eq!(
            got,
            vec![
                Rule { avoid: "web site".into(), prefer: Some("website".into()) },
                Rule { avoid: "utilize".into(), prefer: None },
                Rule { avoid: "e-mail".into(), prefer: Some("email".into()) },
            ]
        );
    }

    #[test]
    fn whole_word_matches_part_does_not() {
        assert_eq!(
            hits("Email the e-mail. Re-e-mails no.", &["e-mail -> email"], false),
            vec![(10, 16, "e-mail".into(), Some("email".into()))]
        );
        assert_eq!(
            hits("okay ok OK", &["ok → fine"], false),
            vec![
                (5, 7, "ok".into(), Some("fine".into())),
                (8, 10, "OK".into(), Some("FINE".into())),
            ]
        );
    }

    #[test]
    fn case_follows_replaced_text_unless_match_case_on() {
        assert_eq!(
            hits("Colour colour", &["colour → color"], false),
            vec![
                (0, 6, "Colour".into(), Some("Color".into())),
                (7, 13, "colour".into(), Some("color".into())),
            ]
        );
        assert_eq!(
            hits("Colour colour", &["colour → color"], true),
            vec![(7, 13, "colour".into(), Some("color".into()))]
        );
    }

    #[test]
    fn override_blocks_and_escapes_break_words() {
        assert_eq!(
            hits("{\\i1}ok{\\i0}\\Nok\\hok {ok}", &["ok → fine"], false),
            vec![
                (5, 7, "ok".into(), Some("fine".into())),
                (14, 16, "ok".into(), Some("fine".into())),
                (18, 20, "ok".into(), Some("fine".into())),
            ]
        );
    }

    #[test]
    fn offsets_count_utf16_units() {
        assert_eq!(
            hits("é 😀 ok", &["ok → fine"], false),
            vec![(5, 7, "ok".into(), Some("fine".into()))]
        );
        assert_eq!(
            hits("caféok café ok", &["ok"], false),
            vec![(12, 14, "ok".into(), None)]
        );
    }

    #[test]
    fn longer_term_wins_on_overlap() {
        assert_eq!(
            hits("web site and site", &["site → page", "web site → website"], false),
            vec![
                (0, 8, "web site".into(), Some("website".into())),
                (13, 17, "site".into(), Some("page".into())),
            ]
        );
    }

    #[test]
    fn problems_skip_comments_and_carry_fix_only_with_preferred() {
        let t = translator();
        let lines = vec![
            LineInput { id: 1, text: Some("Send an e-mail.".into()), comment: false },
            LineInput { id: 2, text: Some("e-mail".into()), comment: true },
            LineInput { id: 3, text: Some("Utilize it.".into()), comment: false },
        ];
        let r = rules(&[json!("e-mail → email"), json!("utilize")]);
        assert_eq!(
            problems(&lines, &r, false, "warning", &t, 100),
            vec![
                Problem {
                    line: 1,
                    from: 8,
                    to: 14,
                    severity: "warning".into(),
                    code: "glossary".into(),
                    message: "Use “email”, not “e-mail”.".into(),
                    fixes: Some(vec![Fix {
                        title: "Change to “email”".into(),
                        edits: vec![Edit { from: 8, to: 14, insert: "email".into() }],
                    }]),
                },
                Problem {
                    line: 3,
                    from: 0,
                    to: 7,
                    severity: "warning".into(),
                    code: "glossary".into(),
                    message: "“Utilize” is on the glossary's avoid list.".into(),
                    fixes: None,
                },
            ]
        );
    }

    #[test]
    fn problems_stop_at_cap() {
        let t = translator();
        let lines: Vec<LineInput> = (1..=10)
            .map(|id| LineInput { id, text: Some("ok ok ok".into()), comment: false })
            .collect();
        let r = rules(&[json!("ok")]);
        assert_eq!(problems(&lines, &r, false, "hint", &t, 25).len(), 25);
    }
}
