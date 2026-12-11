use crate::search_suggestions::parse_search_suggestions;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitationSpan {
    pub start: usize,
    pub end: usize,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CitedSegment {
    Text(String),
    Chip { index: usize },
}

pub fn cited_segments(text: &str, citations: &[CitationSpan]) -> Vec<CitedSegment> {
    let mut chips: Vec<(usize, usize)> = citations
        .iter()
        .filter(|c| {
            c.index > 0
                && c.start < c.end
                && c.end <= text.len()
                && text.is_char_boundary(c.start)
                && text.is_char_boundary(c.end)
        })
        .map(|c| (c.end, c.index))
        .collect();
    chips.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = Vec::new();
    let mut from = 0;
    for (at, index) in chips {
        if at > from {
            out.push(CitedSegment::Text(text[from..at].to_owned()));
        }
        out.push(CitedSegment::Chip { index });
        from = at;
    }
    if from < text.len() {
        out.push(CitedSegment::Text(text[from..].to_owned()));
    }
    out
}

pub fn cited_answer_html(
    text: &str,
    citations: &[CitationSpan],
    chip_hex: &str,
    ink_hex: &str,
) -> String {
    let mut html = String::from("<p style=\"white-space:pre-wrap\">");
    for seg in cited_segments(text, citations) {
        match seg {
            CitedSegment::Text(t) => push_html_escaped(&mut html, &t),
            CitedSegment::Chip { index } => {
                html.push_str(&format!(
                    "<a href=\"cite:{index}\" style=\"text-decoration:none;color:{ink_hex}\"><span style=\"background-color:{chip_hex}\">&nbsp;{index}&nbsp;</span></a>"
                ));
            }
        }
    }
    html.push_str("</p>");
    html
}

fn push_html_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
}

pub fn site_of(raw_url: &str) -> String {
    let Ok(parsed) = Url::parse(raw_url) else {
        return raw_url.to_owned();
    };
    let Some(host) = parsed.host_str() else {
        return raw_url.to_owned();
    };
    let trimmed = host.strip_prefix("www.").unwrap_or(host);
    if trimmed.is_empty() {
        raw_url.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSuggestionChipView {
    pub text: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchSuggestionsViewModel {
    pub chips: Vec<SearchSuggestionChipView>,
    pub light_logo_data_url: String,
    pub dark_logo_data_url: String,
}

impl SearchSuggestionsViewModel {
    pub fn is_empty(&self) -> bool {
        self.chips.is_empty()
    }

    pub fn surface_color_rgb(dark: bool) -> (u8, u8, u8) {
        if dark {
            (0x1f, 0x1f, 0x1f)
        } else {
            (0xfa, 0xfa, 0xfa)
        }
    }
}

pub fn search_suggestions_view(html: &str) -> SearchSuggestionsViewModel {
    let Some(parts) = parse_search_suggestions(html) else {
        return SearchSuggestionsViewModel::default();
    };
    let svg_data_url = |svg: &str| {
        if svg.is_empty() {
            String::new()
        } else {
            format!(
                "data:image/svg+xml;base64,{}",
                hikari_base64::encode(svg.as_bytes())
            )
        }
    };
    SearchSuggestionsViewModel {
        chips: parts
            .chips
            .into_iter()
            .map(|c| SearchSuggestionChipView {
                text: c.text,
                url: c.url,
            })
            .collect(),
        light_logo_data_url: svg_data_url(&parts.light_logo),
        dark_logo_data_url: svg_data_url(&parts.dark_logo),
    }
}
