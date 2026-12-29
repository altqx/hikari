use std::collections::BTreeMap;

pub const MAX_SKILL_DESCRIPTION: usize = 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillText {
    pub fields: BTreeMap<String, String>,
    pub body: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkillProblem {
    #[default]
    None,
    NotASkillName,
    NoSkillFile,
    NotText,
    NoFrontmatter,
    NameMismatch,
    NoDescription,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SkillCheck {
    pub problem: SkillProblem,
    pub description: String,
    pub named_as: String,
}

fn is_js_space(ch: char) -> bool {
    ch == '\u{FEFF}' || (ch.is_whitespace() && ch != '\u{85}')
}

fn trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

fn split_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    for i in 0..bytes.len() {
        if bytes[i] == b'\n' {
            let mut end = i;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            out.push(&text[start..end]);
            start = i + 1;
        }
    }
    let mut end = bytes.len();
    if end > start && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    out.push(&text[start..end]);
    out
}

fn unquote(value: &str) -> String {
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        if let Ok(serde_json::Value::String(s)) = serde_json::from_str::<serde_json::Value>(value) {
            return s;
        }
        return value[1..value.len() - 1].to_owned();
    }
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    value.to_owned()
}

fn parse_block(style: &str, continued: &[&str]) -> String {
    let mut joined = String::new();
    for (i, line) in continued.iter().enumerate() {
        if i > 0 {
            joined.push('\n');
        }
        joined.push_str(trim(line));
    }
    let kept = trim(&joined);
    if style.starts_with('|') {
        return kept.to_owned();
    }
    let mut out = String::new();
    let mut paragraph = String::new();
    let mut newlines = 0usize;
    for ch in kept.chars() {
        if ch == '\n' {
            newlines += 1;
            continue;
        }
        if newlines >= 2 {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&paragraph);
            paragraph.clear();
        } else if newlines == 1 {
            paragraph.push(' ');
        }
        newlines = 0;
        paragraph.push(ch);
    }
    if !paragraph.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&paragraph);
    }
    out
}

fn is_key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn parse_field(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_alphabetic() {
        return None;
    }
    let mut colon = 1;
    while colon < bytes.len() && is_key_char(bytes[colon]) {
        colon += 1;
    }
    if colon >= bytes.len() || bytes[colon] != b':' {
        return None;
    }
    let rest = &line[colon + 1..];
    if !rest.is_empty() && !rest.starts_with(is_js_space) {
        return None;
    }
    Some((&line[..colon], trim(rest)))
}

fn is_block_style(v: &str) -> bool {
    let bytes = v.as_bytes();
    matches!(bytes, [b'>' | b'|'] | [b'>' | b'|', b'+' | b'-'])
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for ch in s.chars() {
        if is_js_space(ch) {
            gap = true;
            continue;
        }
        if gap && !out.is_empty() {
            out.push(' ');
        }
        gap = false;
        out.push(ch);
    }
    out
}

fn first_code_points(s: &str, count: usize) -> String {
    s.chars().take(count).collect()
}

/// Parses YAML frontmatter (`--- ... ---`) and markdown body from a `SKILL.md` document.
pub fn parse_skill(raw: &str) -> Option<SkillText> {
    let text = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let all = split_lines(text);
    if all.is_empty() || trim(all[0]) != "---" {
        return None;
    }
    let end = (1..all.len()).find(|&i| trim(all[i]) == "---")?;

    let mut out = SkillText::default();
    let mut i = 1;
    while i < end {
        if let Some((key, val)) = parse_field(all[i]) {
            if is_block_style(val) {
                let mut continued = Vec::new();
                while i + 1 < end {
                    let next = all[i + 1];
                    if next.is_empty() || next.starts_with(is_js_space) {
                        i += 1;
                        continued.push(all[i]);
                    } else {
                        break;
                    }
                }
                out.fields
                    .insert(key.to_owned(), parse_block(val, &continued));
            } else if !val.is_empty() {
                out.fields.insert(key.to_owned(), unquote(val));
            }
        }
        i += 1;
    }

    let mut body = String::new();
    for (idx, line) in all[end + 1..].iter().enumerate() {
        if idx > 0 {
            body.push('\n');
        }
        body.push_str(line);
    }
    out.body = trim(&body).to_owned();
    Some(out)
}

/// Validates a `SKILL.md` document against its enclosing skill folder name.
pub fn check_skill(folder: &str, text: &str) -> SkillCheck {
    let Some(parsed) = parse_skill(text) else {
        return SkillCheck {
            problem: SkillProblem::NoFrontmatter,
            ..Default::default()
        };
    };
    if let Some(name) = parsed.fields.get("name")
        && name != folder
    {
        return SkillCheck {
            problem: SkillProblem::NameMismatch,
            description: String::new(),
            named_as: name.clone(),
        };
    }
    let one_line = parsed
        .fields
        .get("description")
        .map_or_else(String::new, |d| collapse_ws(d));
    if one_line.is_empty() {
        return SkillCheck {
            problem: SkillProblem::NoDescription,
            ..Default::default()
        };
    }
    SkillCheck {
        problem: SkillProblem::None,
        description: first_code_points(&one_line, MAX_SKILL_DESCRIPTION),
        named_as: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_folded_and_literal_frontmatter() {
        let doc = "\u{FEFF}---\nname: my-skill\ndescription: >\n  First line\n  second line.\n\n  Next para.\n---\nBody text.\n";
        let checked = check_skill("my-skill", doc);
        assert_eq!(checked.problem, SkillProblem::None);
        assert_eq!(checked.description, "First line second line. Next para.");

        let mismatch = check_skill("other-skill", doc);
        assert_eq!(mismatch.problem, SkillProblem::NameMismatch);
        assert_eq!(mismatch.named_as, "my-skill");

        let no_fm = check_skill("x", "No frontmatter");
        assert_eq!(no_fm.problem, SkillProblem::NoFrontmatter);

        let no_desc = check_skill("x", "---\nname: x\n---\nBody");
        assert_eq!(no_desc.problem, SkillProblem::NoDescription);
    }

    #[test]
    fn answers_the_cases_shared_with_the_sidecar() {
        let cases = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/api/scripts/skill_texts.jsonl"
        );
        for line in std::fs::read_to_string(cases).unwrap().lines() {
            let case: serde_json::Value = serde_json::from_str(line).unwrap();
            let text = |key: &str| case[key].as_str().unwrap_or_default();
            let checked = check_skill(text("folder"), text("text"));
            let problem = match checked.problem {
                SkillProblem::None => "",
                SkillProblem::NoFrontmatter => "noFrontmatter",
                SkillProblem::NameMismatch => "nameMismatch",
                SkillProblem::NoDescription => "noDescription",
                other => panic!("{other:?}"),
            };
            let answered = (problem, &*checked.description, &*checked.named_as);
            let expected = (text("problem"), text("description"), text("namedAs"));
            assert_eq!(answered, expected, "{}", text("folder"));
        }
    }
}
