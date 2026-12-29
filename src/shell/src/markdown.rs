use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement, SharedString, Styled, StyledText, UnderlineStyle, div,
    prelude::FluentBuilder as _, px,
};
use hikari_updates::markdown::{Block, Run, parse_markdown};

use crate::controls::{ControlColours, rgba, tooltip_at_pointer};
use crate::{LocaleDirectionExt as _, text_direction};

fn first_text(blocks: &[Block]) -> &str {
    let runs = match blocks.first() {
        Some(Block::Paragraph { runs, .. }) => runs.as_slice(),
        _ => &[],
    };
    runs.first().map_or("", |run| run.text.as_str())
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
    let blocks: Arc<[Block]> = parse_markdown(markdown).into();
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
        let blocks = parse_markdown(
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
