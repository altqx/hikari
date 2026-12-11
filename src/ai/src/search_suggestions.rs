pub const MAX_SEARCH_SUGGESTIONS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSuggestion {
    pub text: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchSuggestions {
    pub chips: Vec<SearchSuggestion>,
    pub light_logo: String,
    pub dark_logo: String,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn numeric_entity(body: &str) -> Option<char> {
    let (digits, radix) =
        if let Some(rest) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
            (rest, 16)
        } else {
            (body.strip_prefix('#')?, 10)
        };
    if digits.is_empty() {
        return None;
    }
    let code = u32::from_str_radix(digits, radix).ok()?;
    char::from_u32(code)
}

fn decoded(text: &str) -> String {
    const NAMED: &[(&str, &str)] = &[
        ("amp", "&"),
        ("lt", "<"),
        ("gt", ">"),
        ("quot", "\""),
        ("apos", "'"),
        ("nbsp", " "),
    ];
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(rel_semi) = text[i..].find(';')
            && rel_semi <= 10
        {
            let body = &text[i + 1..i + rel_semi];
            if body.starts_with('#') {
                if let Some(ch) = numeric_entity(body) {
                    out.push(ch);
                    i += rel_semi + 1;
                    continue;
                }
            } else if let Some(&(_, value)) = NAMED.iter().find(|&&(name, _)| name == body) {
                out.push_str(value);
                i += rel_semi + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn plain_text(inner: &str) -> String {
    let bytes = inner.as_bytes();
    let mut stripped = String::with_capacity(inner.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let ch = inner[i..].chars().next().unwrap();
            stripped.push(ch);
            i += ch.len_utf8();
            continue;
        }
        match inner[i..].find('>') {
            Some(rel_close) => i += rel_close + 1,
            None => break,
        }
    }
    let dec = decoded(&stripped);
    let mut out = String::with_capacity(dec.len());
    for ch in dec.chars() {
        if ch.is_ascii() && is_space(ch as u8) {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn attribute(tag: &str, name: &str) -> String {
    let lower = tag.to_ascii_lowercase();
    let bytes = tag.as_bytes();
    let lbytes = lower.as_bytes();
    let mut search = 0;
    while let Some(rel) = lower[search..].find(name) {
        let at = search + rel;
        search = at + 1;
        let starts = at == 0 || !(lbytes[at - 1].is_ascii_alphanumeric() || lbytes[at - 1] == b'-');
        let mut i = at + name.len();
        while i < bytes.len() && is_space(bytes[i]) {
            i += 1;
        }
        if !starts || i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && is_space(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            continue;
        }
        let quote = bytes[i] as char;
        let Some(rel_close) = tag[i + 1..].find(quote) else {
            return String::new();
        };
        return tag[i + 1..i + 1 + rel_close].to_owned();
    }
    String::new()
}

fn has_class(tag: &str, cls: &str) -> bool {
    let classes = attribute(tag, "class");
    classes
        .split(|c: char| c.is_ascii() && is_space(c as u8))
        .any(|part| part == cls)
}

struct Element<'a> {
    start: usize,
    tag: &'a str,
    inner: &'a str,
    end: usize,
}

fn next_element<'a>(
    html: &'a str,
    lower: &str,
    tag_name: &str,
    from: usize,
) -> Option<Element<'a>> {
    let open = format!("<{tag_name}");
    let close = format!("</{tag_name}");
    let lbytes = lower.as_bytes();
    let mut pos = from;
    while let Some(rel_at) = lower[pos..].find(&open) {
        let at = pos + rel_at;
        pos = at + 1;
        let after = at + open.len();
        if after >= lbytes.len() || !(is_space(lbytes[after]) || lbytes[after] == b'>') {
            continue;
        }
        let rel_end = lower[after..].find('>')?;
        let tag_end = after + rel_end;
        let mut cpos = tag_end;
        while let Some(rel_c) = lower[cpos..].find(&close) {
            let c = cpos + rel_c;
            cpos = c + 1;
            let mut i = c + close.len();
            while i < lbytes.len() && is_space(lbytes[i]) {
                i += 1;
            }
            if i < lbytes.len() && lbytes[i] == b'>' {
                return Some(Element {
                    start: at,
                    tag: &html[at..=tag_end],
                    inner: &html[tag_end + 1..c],
                    end: i + 1,
                });
            }
        }
        return None;
    }
    None
}

fn logo(html: &str, lower: &str, cls: &str) -> String {
    let mut pos = 0;
    while let Some(svg) = next_element(html, lower, "svg", pos) {
        if attribute(svg.tag, "class") == cls {
            return html[svg.start..svg.end].to_owned();
        }
        pos = svg.end;
    }
    String::new()
}

pub fn parse_search_suggestions(html: &str) -> Option<SearchSuggestions> {
    let lower = html.to_ascii_lowercase();
    let mut parts = SearchSuggestions::default();
    let mut pos = 0;
    while parts.chips.len() < MAX_SEARCH_SUGGESTIONS
        && let Some(a) = next_element(html, &lower, "a", pos)
    {
        pos = a.end;
        if !has_class(a.tag, "chip") {
            continue;
        }
        let url = decoded(&attribute(a.tag, "href"));
        let text = plain_text(a.inner);
        if url.starts_with("https://") && !text.is_empty() {
            parts.chips.push(SearchSuggestion { text, url });
        }
    }
    if parts.chips.is_empty() {
        return None;
    }
    parts.light_logo = logo(html, &lower, "logo-light");
    parts.dark_logo = logo(html, &lower, "logo-dark");
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn google_sample() -> String {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/gemini_search_suggestions.html");
        std::fs::read_to_string(&fixture).expect("read gemini_search_suggestions.html fixture")
    }

    fn with_chips(chips: &str) -> String {
        format!(
            "<style>.chip{{}}</style><div class=\"container\"><div class=\"carousel\">{chips}</div></div>"
        )
    }

    // parity: SearchSuggestions.GooglesSnippetGivesItsChipsAndBothLogosAsSent
    #[test]
    fn search_suggestions_google_snippet_gives_chips_and_both_logos() {
        let parts = parse_search_suggestions(&google_sample()).expect("parsed sample");
        assert_eq!(parts.chips.len(), 1);
        assert_eq!(parts.chips[0].text, "current Google stock price");
        assert!(parts.chips[0].url.starts_with(
            "https://vertexaisearch.cloud.google.com/grounding-api-redirect/AUBnsYugjN8g"
        ));
        assert!(parts.light_logo.starts_with("<svg class=\"logo-light\""));
        assert!(parts.light_logo.ends_with("</svg>"));
        assert!(parts.light_logo.contains("#4285F4"));
        assert!(parts.dark_logo.starts_with("<svg class=\"logo-dark\""));
        assert!(parts.dark_logo.contains("<circle"));
    }

    // parity: SearchSuggestions.EntitiesInTextAndLinksAreDecodedAndInnerTagsDropped
    #[test]
    fn search_suggestions_entities_decoded_and_inner_tags_dropped() {
        let parts = parse_search_suggestions(&with_chips(
            "<a class=\"chip\" href=\"https://www.google.com/search?q=a&amp;b\">Tom &amp; Jerry <b>&#39;s</b>&#x21;</a>",
        ))
        .expect("parsed chips");
        assert_eq!(parts.chips.len(), 1);
        assert_eq!(parts.chips[0].text, "Tom & Jerry 's!");
        assert_eq!(parts.chips[0].url, "https://www.google.com/search?q=a&b");
    }

    // parity: SearchSuggestions.OnlyHttpsChipsCountAndNoMoreThanFiveAreKept
    #[test]
    fn search_suggestions_only_https_chips_and_at_most_five() {
        let mut chips = String::from(
            "<a class=\"chip\" href=\"javascript:alert(1)\">bad</a><a href=\"https://x.test\">not a chip</a>",
        );
        for i in 1..=7 {
            chips.push_str(&format!(
                "<a class='chip' href='https://www.google.com/search?q={i}'>q{i}</a>"
            ));
        }
        let parts = parse_search_suggestions(&with_chips(&chips)).expect("parsed");
        assert_eq!(parts.chips.len(), 5);
        assert_eq!(parts.chips[0].text, "q1");
        assert_eq!(parts.chips[4].text, "q5");
        assert!(parts.light_logo.is_empty());
    }

    // parity: SearchSuggestions.ASnippetWithoutChipsGivesNothing
    #[test]
    fn search_suggestions_snippet_without_chips_gives_nothing() {
        assert_eq!(parse_search_suggestions(""), None);
        assert_eq!(parse_search_suggestions("<div>chips</div>"), None);
        assert_eq!(
            parse_search_suggestions(&with_chips(
                "<a class=\"chip\" href=\"https://www.google.com/search?q=x\"> </a>"
            )),
            None
        );
    }
}
