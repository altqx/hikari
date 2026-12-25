use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement, SharedString, Styled, StyledText, UnderlineStyle, div,
    prelude::FluentBuilder as _, px,
};
use hikari_updates::render_markdown;

use crate::controls::{ControlColours, rgba, tooltip_at_pointer};
use crate::{LocaleDirectionExt as _, text_direction};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Run {
    text: String,
    strong: bool,
    code: bool,
    link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Block {
    Paragraph { runs: Vec<Run>, heading: bool },
    Pre(String),
    List(Vec<Vec<Block>>),
    Quote(Vec<Block>),
    Table(Vec<Vec<Vec<Run>>>),
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Open {
        name: String,
        href: Option<String>,
        heading: bool,
    },
    Close(String),
    Text(String),
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(unescape(&tag[start..end]))
}

fn tokenize(html: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(0) => {
                let Some(end) = rest.find('>') else {
                    tokens.push(Token::Text(unescape(rest)));
                    break;
                };
                let inner = &rest[1..end];
                if let Some(name) = inner.strip_prefix('/') {
                    tokens.push(Token::Close(name.trim().to_ascii_lowercase()));
                } else {
                    let name = inner
                        .split(|c: char| c.is_whitespace())
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let style = attribute(inner, "style").unwrap_or_default();
                    tokens.push(Token::Open {
                        href: attribute(inner, "href"),
                        heading: name == "p" && style.contains("font-weight"),
                        name,
                    });
                }
                rest = &rest[end + 1..];
            }
            Some(at) => {
                tokens.push(Token::Text(unescape(&rest[..at])));
                rest = &rest[at..];
            }
            None => {
                tokens.push(Token::Text(unescape(rest)));
                break;
            }
        }
    }
    tokens
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn blocks_until(&mut self, close: &str) -> Vec<Block> {
        let mut blocks = Vec::new();
        let mut loose: Vec<Run> = Vec::new();
        while self.at < self.tokens.len() {
            let token = &self.tokens[self.at];
            self.at += 1;
            match token {
                Token::Close(name) if name == close => break,
                Token::Open { name, heading, .. } => match name.as_str() {
                    "p" => {
                        let heading = *heading;
                        flush_loose(&mut loose, &mut blocks);
                        let runs = self.runs_until("p");
                        if runs.iter().any(|r| !r.text.trim().is_empty()) {
                            blocks.push(Block::Paragraph { runs, heading });
                        }
                    }
                    "pre" => {
                        flush_loose(&mut loose, &mut blocks);
                        let text = self.runs_until("pre").into_iter().map(|r| r.text).collect();
                        blocks.push(Block::Pre(text));
                    }
                    "ul" => {
                        flush_loose(&mut loose, &mut blocks);
                        let mut items = Vec::new();
                        while self.at < self.tokens.len() {
                            let token = &self.tokens[self.at];
                            self.at += 1;
                            match token {
                                Token::Open { name, .. } if name == "li" => {
                                    items.push(self.blocks_until("li"));
                                }
                                Token::Close(name) if name == "ul" => break,
                                _ => {}
                            }
                        }
                        blocks.push(Block::List(items));
                    }
                    "blockquote" => {
                        flush_loose(&mut loose, &mut blocks);
                        blocks.push(Block::Quote(self.blocks_until("blockquote")));
                    }
                    "table" => {
                        flush_loose(&mut loose, &mut blocks);
                        blocks.push(Block::Table(self.table()));
                    }
                    _ => {
                        self.at -= 1;
                        loose.extend(self.inline_one());
                    }
                },
                Token::Text(_) | Token::Close(_) => {
                    self.at -= 1;
                    loose.extend(self.inline_one());
                }
            }
        }
        flush_loose(&mut loose, &mut blocks);
        blocks
    }

    fn table(&mut self) -> Vec<Vec<Vec<Run>>> {
        let mut rows = Vec::new();
        let mut row = Vec::new();
        while self.at < self.tokens.len() {
            let token = &self.tokens[self.at];
            self.at += 1;
            match token {
                Token::Open { name, .. } if name == "th" || name == "td" => {
                    let name = name.clone();
                    row.push(self.runs_until(&name));
                }
                Token::Close(name) if name == "tr" => rows.push(std::mem::take(&mut row)),
                Token::Close(name) if name == "table" => break,
                _ => {}
            }
        }
        rows
    }

    fn inline_one(&mut self) -> Vec<Run> {
        let token = &self.tokens[self.at];
        self.at += 1;
        match token {
            Token::Text(text) => vec![Run {
                text: text.clone(),
                ..Run::default()
            }],
            _ => Vec::new(),
        }
    }

    fn runs_until(&mut self, close: &str) -> Vec<Run> {
        let mut runs = Vec::new();
        let (mut strong, mut code) = (0usize, 0usize);
        let mut link: Option<String> = None;
        while self.at < self.tokens.len() {
            let token = &self.tokens[self.at];
            self.at += 1;
            match token {
                Token::Close(name) if name == close => break,
                Token::Open { name, href, .. } => match name.as_str() {
                    "strong" | "b" => strong += 1,
                    "code" => code += 1,
                    "a" => link = href.clone(),
                    "br" => runs.push(Run {
                        text: "\n".to_owned(),
                        ..Run::default()
                    }),
                    _ => {}
                },
                Token::Close(name) => match name.as_str() {
                    "strong" | "b" => strong = strong.saturating_sub(1),
                    "code" => code = code.saturating_sub(1),
                    "a" => link = None,
                    _ => {}
                },
                Token::Text(text) => runs.push(Run {
                    text: text.clone(),
                    strong: strong > 0,
                    code: code > 0,
                    link: link.clone(),
                }),
            }
        }
        runs
    }
}

fn flush_loose(loose: &mut Vec<Run>, blocks: &mut Vec<Block>) {
    if loose.iter().any(|r| !r.text.trim().is_empty()) {
        blocks.push(Block::Paragraph {
            runs: std::mem::take(loose),
            heading: false,
        });
    }
    loose.clear();
}

fn first_text(blocks: &[Block]) -> &str {
    let runs = match blocks.first() {
        Some(Block::Paragraph { runs, .. }) => runs.as_slice(),
        _ => &[],
    };
    runs.first().map_or("", |run| run.text.as_str())
}

fn parse(markdown: &str) -> Vec<Block> {
    let html = render_markdown(markdown, "muted", "link", "code");
    let body = html
        .strip_prefix("<html><body>")
        .and_then(|s| s.strip_suffix("</body></html>"))
        .unwrap_or(&html);
    Parser {
        tokens: tokenize(body),
        at: 0,
    }
    .blocks_until("\u{0}")
}

const PARSED_TEXTS: usize = 400;

/// The texts shown last, because a view asks for its text each time it is drawn.
#[derive(Default)]
struct ParsedTexts {
    texts: HashMap<Arc<str>, (u64, Arc<[Block]>)>,
    uses: u64,
}

static PARSED: LazyLock<Mutex<ParsedTexts>> = LazyLock::new(Mutex::default);

fn parsed(markdown: &str) -> Arc<[Block]> {
    let known = || PARSED.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let mut known = known();
        known.uses += 1;
        let now = known.uses;
        if let Some((used, blocks)) = known.texts.get_mut(markdown) {
            *used = now;
            return Arc::clone(blocks);
        }
    }
    let blocks: Arc<[Block]> = parse(markdown).into();
    let mut known = known();
    if known.texts.len() >= PARSED_TEXTS {
        let oldest = known.texts.iter().min_by_key(|(_, (used, _))| *used);
        if let Some(oldest) = oldest.map(|(text, _)| Arc::clone(text)) {
            known.texts.remove(&oldest);
        }
    }
    let entry = (known.uses, Arc::clone(&blocks));
    known.texts.insert(markdown.into(), entry);
    blocks
}

/// Parses a text on the caller's thread, so that [`markdown`] has it at hand.
pub fn prepare_markdown(text: &str) {
    parsed(text);
}

/// What a click on a link does with its address.
pub type OpenLink = Arc<dyn Fn(&str, &mut App)>;

struct Renderer<'a> {
    cx: &'a App,
    open: OpenLink,
    prefix: SharedString,
    next_id: usize,
}

impl Renderer<'_> {
    fn text(&mut self, runs: &[Run], heading: bool) -> AnyElement {
        let c = ControlColours::active(self.cx);
        let mut text = String::new();
        let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut links: Vec<(Range<usize>, String)> = Vec::new();
        for run in runs {
            let start = text.len();
            text.push_str(&run.text);
            let range = start..text.len();
            if range.is_empty() {
                continue;
            }
            let mut style = HighlightStyle::default();
            if run.strong || heading {
                style.font_weight = Some(FontWeight::SEMIBOLD);
            }
            if heading {
                style.color = Some(rgba(c.muted).into());
            }
            if run.code {
                style.background_color = Some(rgba(c.raised).into());
            }
            if let Some(url) = &run.link {
                style.color = Some(rgba(c.accent).into());
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(rgba(c.accent).into()),
                    wavy: false,
                });
                links.push((range.clone(), url.clone()));
            }
            if style != HighlightStyle::default() {
                highlights.push((range, style));
            }
        }
        let trimmed_end = text.trim_end().len();
        text.truncate(trimmed_end);
        let line = div().text_align_by(&text);
        let highlights = highlights
            .into_iter()
            .filter_map(|(r, s)| {
                let end = r.end.min(trimmed_end);
                (r.start < end).then_some((r.start..end, s))
            })
            .collect::<Vec<_>>();
        let styled = StyledText::new(SharedString::from(text)).with_highlights(highlights);
        self.next_id += 1;
        let id = ElementId::Name(format!("{}-{}", self.prefix, self.next_id).into());
        if links.is_empty() {
            return line.child(styled).into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        let open = Arc::clone(&self.open);
        let places: Vec<_> = ranges.iter().cloned().zip(urls.clone()).collect();
        let text = InteractiveText::new(id, styled)
            .on_click(ranges, move |ix, _, cx| {
                if let Some(url) = urls.get(ix) {
                    open(url, cx);
                }
            })
            .tooltip(move |at, _, cx| {
                let mut places = places.iter();
                let (_, url) = places.find(|(range, _)| range.contains(&at))?;
                Some(tooltip_at_pointer(url.clone(), cx))
            });
        line.child(text).into_any_element()
    }

    fn blocks(&mut self, blocks: &[Block]) -> Vec<AnyElement> {
        let c = ControlColours::active(self.cx);
        let mut out = Vec::new();
        for block in blocks {
            out.push(match block {
                Block::Paragraph { runs, heading } => self.text(runs, *heading),
                Block::Pre(text) => div()
                    .bg(rgba(c.raised))
                    .p(px(6.0))
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .child(SharedString::from(text.trim_end().to_owned()))
                    .into_any_element(),
                Block::List(items) => {
                    let mut list = div().flex().flex_col().gap(px(6.0));
                    for item in items {
                        let dir = text_direction(first_text(item));
                        let children = self.blocks(item);
                        list = list.child(
                            div()
                                .flex()
                                .flex_row_for(dir)
                                .ps_for(dir, px(30.0))
                                .gap(px(4.0))
                                .child(div().flex_shrink_0().child("•"))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .flex_1()
                                        .min_w_0()
                                        .children(children),
                                ),
                        );
                    }
                    list.into_any_element()
                }
                Block::Quote(children) => {
                    let children = self.blocks(children);
                    div()
                        .border_l_2()
                        .border_color(rgba(c.line))
                        .pl(px(10.0))
                        .text_color(rgba(c.muted))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(children)
                        .into_any_element()
                }
                Block::Table(rows) => {
                    let mut table = div()
                        .flex()
                        .flex_col()
                        .border_1()
                        .border_color(rgba(c.line));
                    for (row_ix, row) in rows.iter().enumerate() {
                        let mut line = div().flex();
                        for cell in row {
                            let rendered = self.text(cell, false);
                            line = line.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(4.0))
                                    .when(row_ix == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    .child(rendered),
                            );
                        }
                        table = table.child(line);
                    }
                    table.into_any_element()
                }
            });
        }
        out
    }
}

/// Shows Markdown without its images. `prefix` tells its links from those of other texts.
pub fn markdown(prefix: impl Into<SharedString>, text: &str, open: OpenLink, cx: &App) -> Div {
    let mut renderer = Renderer {
        cx,
        open,
        prefix: prefix.into(),
        next_id: 0,
    };
    let children = renderer.blocks(&parsed(text));
    div().flex().flex_col().gap(px(6.0)).children(children)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lists_and_headings_are_kept() {
        let blocks = parse(
            "Intro with [What's new](https://hikarisub.org/n) & <b>raw</b>.\n\n\
             ### New features\n\n- **Home page.** Start here.\n- Second `code`\n",
        );
        assert_eq!(blocks.len(), 3, "{blocks:?}");
        let Block::Paragraph { runs, heading } = &blocks[0] else {
            panic!("{blocks:?}");
        };
        assert!(!heading);
        let link = runs.iter().find(|r| r.link.is_some()).expect("link run");
        assert_eq!(link.text, "What's new");
        assert_eq!(link.link.as_deref(), Some("https://hikarisub.org/n"));
        let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(joined, "Intro with What's new & raw.");
        assert!(matches!(&blocks[1], Block::Paragraph { heading: true, .. }));
        let Block::List(items) = &blocks[2] else {
            panic!("{blocks:?}");
        };
        assert_eq!(items.len(), 2);
        let Block::Paragraph { runs, .. } = &items[0][0] else {
            panic!("{items:?}");
        };
        assert!(runs[0].strong && runs[0].text == "Home page.");
        let Block::Paragraph { runs, .. } = &items[1][0] else {
            panic!("{items:?}");
        };
        assert!(runs.iter().any(|r| r.code && r.text == "code"));
    }
}
