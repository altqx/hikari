use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, ElementId, FontWeight,
    HighlightStyle, Image, ImageFormat, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, Rgba, SharedString, StyledText, TextLayout, Window, anchored, deferred, div,
    img, point, prelude::*, px, rgb,
};
use hikari_ai::cited_answer::{CitationSpan, CitedSegment, cited_segments};
use hikari_ai::search_suggestions::parse_search_suggestions;
use hikari_shell::qt_controls::icon as qt_icon;
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{ThemeMetrics, ThemeType, TypeRole, UiFontStyled};
use serde_json::Value;

use super::AgentPanelView;
use super::popups::{menu_frame, menu_row, menu_separator};
use super::timeline::link_button;
use crate::tr_cx;

const HOVER_LEAVE: Duration = Duration::from_millis(300);
const HOVER_MAX_WIDTH: f32 = 320.0;
const HOVER_MARGIN: f32 = 8.0;

pub(super) struct AnswerText {
    text: String,
    chips: Vec<(Range<usize>, u64)>,
}

impl AnswerText {
    fn chip_at(&self, ix: usize) -> Option<u64> {
        self.chips
            .iter()
            .find(|(range, _)| range.contains(&ix))
            .map(|(_, number)| *number)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct AnswerSelection {
    item: usize,
    anchor: usize,
    head: usize,
}

impl AnswerSelection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct CitationHover {
    item: usize,
    number: u64,
    at: Point<Pixels>,
    from_text: bool,
}

#[derive(Default)]
pub(super) struct AnswerState {
    selection: Option<AnswerSelection>,
    dragging: bool,
    pressed_chip: Option<(usize, u64)>,
    focused: Option<usize>,
    menu: Option<(usize, Point<Pixels>)>,
    hover: Option<CitationHover>,
    card_hovered: bool,
    leave_epoch: u64,
}

impl AnswerState {
    pub(super) fn clear(&mut self) {
        *self = Self {
            leave_epoch: self.leave_epoch + 1,
            ..Self::default()
        };
    }

    pub(super) fn close_popups(&mut self) -> bool {
        let open = self.menu.is_some() || self.hover.is_some();
        self.menu = None;
        self.hover = None;
        self.card_hovered = false;
        open
    }

    pub(super) fn blur(&mut self) {
        self.focused = None;
    }
}

fn citations(item: &Value) -> &[Value] {
    item.get("citations")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn number_of(citation: &Value) -> u64 {
    citation.get("index").and_then(Value::as_u64).unwrap_or(0)
}

fn spans(item: &Value) -> Option<Vec<CitationSpan>> {
    let list = citations(item);
    if !list.iter().any(|c| c.get("end").is_some()) {
        return None;
    }
    Some(
        list.iter()
            .filter_map(|c| {
                Some(CitationSpan {
                    start: c.get("start").and_then(Value::as_u64)? as usize,
                    end: c.get("end").and_then(Value::as_u64)? as usize,
                    index: number_of(c) as usize,
                })
            })
            .collect(),
    )
}

pub(super) fn answer_text(item: &Value, streaming: bool) -> AnswerText {
    let raw = item.get("text").and_then(Value::as_str).unwrap_or("");
    let Some(spans) = spans(item) else {
        let mut text = raw.to_owned();
        if streaming {
            text.push_str(" ▍");
        }
        return AnswerText {
            text,
            chips: Vec::new(),
        };
    };
    let mut text = String::new();
    let mut chips = Vec::new();
    for segment in cited_segments(raw, &spans) {
        match segment {
            CitedSegment::Text(part) => text.push_str(&part),
            CitedSegment::Chip { index } => {
                let start = text.len();
                text.push_str(&format!("\u{a0}{index}\u{a0}"));
                chips.push((start..text.len(), index as u64));
            }
        }
    }
    AnswerText { text, chips }
}

fn word_at(text: &str, ix: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let ix = ix.min(text.len());
    let start = text[..ix]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(ix, |(i, _)| i);
    let end = text[ix..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| ix + i);
    start..end
}

fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

fn position_ix(layout: &TextLayout, at: Point<Pixels>) -> usize {
    match layout.index_for_position(at) {
        Ok(ix) | Err(ix) => ix,
    }
}

impl AgentPanelView {
    fn answer_text_for(&self, index: usize) -> Option<AnswerText> {
        let items = self.items();
        let item = items.get(index)?;
        let streaming =
            index + 1 == items.len() && self.controller.thread().is_some_and(|t| t.running);
        Some(answer_text(item, streaming))
    }

    pub(super) fn copy_answer_selection(&self, cx: &mut App) -> bool {
        let Some(selection) = self.answer.selection else {
            return false;
        };
        let Some(answer) = self.answer_text_for(selection.item) else {
            return false;
        };
        let range = selection.range();
        let Some(text) = answer.text.get(range).filter(|t| !t.is_empty()) else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        true
    }

    pub(super) fn select_all_answer(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = self.answer.focused else {
            return false;
        };
        let Some(answer) = self.answer_text_for(item) else {
            return false;
        };
        self.answer.selection = Some(AnswerSelection {
            item,
            anchor: 0,
            head: answer.text.len(),
        });
        cx.notify();
        true
    }

    fn show_citation(&mut self, hover: CitationHover, cx: &mut Context<Self>) {
        self.answer.leave_epoch += 1;
        if self.answer.hover != Some(hover) {
            self.answer.hover = Some(hover);
            cx.notify();
        }
    }

    fn leave_citation(&mut self, cx: &mut Context<Self>) {
        if self.answer.hover.is_none() {
            return;
        }
        self.answer.leave_epoch += 1;
        let epoch = self.answer.leave_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_LEAVE).await;
            let _ = this.update(cx, |this, cx| {
                if this.answer.leave_epoch == epoch && !this.answer.card_hovered {
                    this.answer.hover = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_answer_text(
        &self,
        index: usize,
        answer: AnswerText,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let select: Rgba = colour_to_rgba(roles.select());
        let mut ranges: Vec<Range<usize>> = answer.chips.iter().map(|(r, _)| r.clone()).collect();
        if let Some(selection) = self.answer.selection.filter(|s| s.item == index) {
            ranges.push(selection.range());
        }
        let highlight = HighlightStyle {
            background_color: Some(select.into()),
            ..HighlightStyle::default()
        };
        let styled = StyledText::new(SharedString::from(answer.text.clone()))
            .with_highlights(merged(ranges).into_iter().map(|r| (r, highlight)));
        let layout = styled.layout().clone();
        let answer = Rc::new(answer);
        let over_chip = self
            .answer
            .hover
            .is_some_and(|h| h.from_text && h.item == index);

        let down_layout = layout.clone();
        let down_answer = answer.clone();
        let move_layout = layout.clone();
        let move_answer = answer.clone();
        let up_layout = layout.clone();
        let up_answer = answer.clone();
        div()
            .id(("agentAnswerText", index))
            .w_full()
            .when(over_chip, |d| d.cursor_pointer())
            .when(!over_chip, |d| d.cursor_text())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.answer.focused = Some(index);
                    this.answer.menu = None;
                    let hit = down_layout.index_for_position(event.position);
                    if let Ok(ix) = hit
                        && let Some(number) = down_answer.chip_at(ix)
                        && event.click_count == 1
                    {
                        this.answer.pressed_chip = Some((index, number));
                        return;
                    }
                    let ix = position_ix(&down_layout, event.position);
                    let range = match event.click_count {
                        2 => word_at(&down_answer.text, ix),
                        n if n >= 3 => 0..down_answer.text.len(),
                        _ => ix..ix,
                    };
                    let extend = event.modifiers.shift
                        && this.answer.selection.is_some_and(|s| s.item == index);
                    this.answer.selection = Some(match this.answer.selection {
                        Some(s) if extend => AnswerSelection { head: ix, ..s },
                        _ => AnswerSelection {
                            item: index,
                            anchor: range.start,
                            head: range.end,
                        },
                    });
                    this.answer.dragging = event.click_count == 1;
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if this.answer.dragging && event.pressed_button == Some(MouseButton::Left) {
                    let ix = position_ix(&move_layout, event.position);
                    if let Some(selection) = this.answer.selection.as_mut()
                        && selection.item == index
                        && selection.head != ix
                    {
                        selection.head = ix;
                        cx.notify();
                    }
                    return;
                }
                let chip = move_layout
                    .index_for_position(event.position)
                    .ok()
                    .and_then(|ix| {
                        let number = move_answer.chip_at(ix)?;
                        let (range, _) = move_answer.chips.iter().find(|(_, n)| *n == number)?;
                        Some((number, range.start))
                    });
                match chip {
                    Some((number, start)) => {
                        let Some(top) = move_layout.position_for_index(start) else {
                            return;
                        };
                        let at = point(top.x, top.y + move_layout.line_height() + px(2.0));
                        this.show_citation(
                            CitationHover {
                                item: index,
                                number,
                                at,
                                from_text: true,
                            },
                            cx,
                        );
                    }
                    None if this.answer.hover.is_some_and(|h| h.from_text) => {
                        this.leave_citation(cx);
                    }
                    None => {}
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !hovered
                    && this
                        .answer
                        .hover
                        .is_some_and(|h| h.from_text && h.item == index)
                {
                    this.leave_citation(cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    this.answer.dragging = false;
                    let Some((item, number)) = this.answer.pressed_chip.take() else {
                        return;
                    };
                    let released = up_layout
                        .index_for_position(event.position)
                        .ok()
                        .and_then(|ix| up_answer.chip_at(ix));
                    if item == index && released == Some(number) {
                        this.open_citation(index, number, cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    this.answer.dragging = false;
                    this.answer.pressed_chip = None;
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.answer.focused = Some(index);
                    this.answer.menu = Some((index, event.position));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(styled)
            .into_any_element()
    }

    fn citation(&self, index: usize, number: u64) -> Option<Value> {
        let items = self.items();
        citations(items.get(index)?)
            .iter()
            .find(|c| number_of(c) == number)
            .cloned()
    }

    fn open_citation(&mut self, index: usize, number: u64, cx: &mut Context<Self>) {
        if let Some(citation) = self.citation(index, number) {
            self.controller
                .open_link(citation.get("url").and_then(Value::as_str).unwrap_or(""));
        }
        cx.notify();
    }

    pub(super) fn source_link_hover(
        &self,
        index: usize,
        number: u64,
        bounds: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                let b = bounds.get();
                this.show_citation(
                    CitationHover {
                        item: index,
                        number,
                        at: point(b.origin.x, b.origin.y + b.size.height + px(2.0)),
                        from_text: false,
                    },
                    cx,
                );
            } else {
                this.leave_citation(cx);
            }
        })
    }

    pub(super) fn render_citation_hover(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hover = self.answer.hover?;
        let citation = self.citation(hover.item, hover.number)?;
        let roles = active_theme(cx).roles;
        let panel = self.anchors.panel.get();
        let width = px(HOVER_MAX_WIDTH).min(panel.size.width - px(16.0));
        let text = |key: &str| {
            citation
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let url = text("url");
        let quote = text("quote");
        let site = self.controller.site_of(&url);
        let card = div()
            .id("agentCitationHover")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .w(width)
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .shadow_md()
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.answer.card_hovered = *hovered;
                if !hovered {
                    this.leave_citation(cx);
                } else {
                    this.answer.leave_epoch += 1;
                }
            }))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if this.answer.hover.take().is_some() {
                    this.answer.card_hovered = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .w_full()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(text("title"))),
            )
            .child(
                div()
                    .w_full()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(site)),
            )
            .when(!quote.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .italic()
                        .line_clamp(6)
                        .child(SharedString::from(format!("“{quote}”"))),
                )
            })
            .child(
                div().flex().child(
                    link_button(
                        "agentCitationOpen",
                        "open-link",
                        tr_cx(cx, "agent-open-in-browser"),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.controller.open_link(&url);
                            this.answer.hover = None;
                            this.answer.card_hovered = false;
                            cx.notify();
                        },
                    )),
                ),
            );
        Some(
            deferred(
                anchored()
                    .position(hover.at)
                    .snap_to_window_with_margin(px(HOVER_MARGIN))
                    .child(card),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn render_answer_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (item, at) = self.answer.menu?;
        let roles = active_theme(cx).roles;
        let can_copy = self
            .answer
            .selection
            .is_some_and(|s| s.item == item && s.anchor != s.head);
        let shortcut = |text: &'static str| {
            div()
                .text_color(colour_to_rgba(roles.muted()))
                .group_hover("agent-menu-row", |s| {
                    s.text_color(colour_to_rgba(roles.on_accent()))
                })
                .child(text)
        };
        let copy = menu_row("agentAnswerCopy", can_copy, &roles)
            .child(qt_icon("edit-copy", 16.0, can_copy, window, cx))
            .child(
                div()
                    .flex_1()
                    .whitespace_nowrap()
                    .child(tr_cx(cx, "main-window-copy")),
            )
            .child(shortcut("Ctrl+C"))
            .when(can_copy, |d| {
                d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.copy_answer_selection(cx);
                    this.answer.menu = None;
                    cx.notify();
                }))
            });
        let select_all = menu_row("agentAnswerSelectAll", true, &roles)
            .child(qt_icon("select-all", 16.0, true, window, cx))
            .child(
                div()
                    .flex_1()
                    .whitespace_nowrap()
                    .child(tr_cx(cx, "main-window-select-all")),
            )
            .child(shortcut("Ctrl+A"))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.answer.focused = Some(item);
                this.answer.menu = None;
                this.select_all_answer(cx);
            }));
        let menu = menu_frame("agentAnswerMenu", &roles)
            .min_w(px(200.0))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.answer.menu = None;
                cx.notify();
            }))
            .child(copy)
            .child(menu_separator(&roles))
            .child(select_all);
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(HOVER_MARGIN))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn render_search_suggestions(
        &self,
        index: usize,
        html: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let parts = parse_search_suggestions(html)?;
        if parts.chips.is_empty() {
            return None;
        }
        let dark = matches!(
            active_theme(cx).theme_type,
            ThemeType::Dark | ThemeType::HighContrastDark
        );
        let pick = |dark_hex: u32, light_hex: u32| rgb(if dark { dark_hex } else { light_hex });
        let surface = pick(0x1f1f1f, 0xfafafa);
        let edge = if dark {
            gpui::rgba(0xffffff26)
        } else {
            gpui::rgba(0x0000000f)
        };
        let logo = if dark {
            &parts.dark_logo
        } else {
            &parts.light_logo
        };
        let mut row = div()
            .id(("searchSuggestionsRow", index))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_x_scroll();
        for (n, chip) in parts.chips.into_iter().enumerate() {
            let url = chip.url;
            let hover = pick(0x353536, 0xf2f2f2);
            let down = pick(0x464849, 0xd8d8d8);
            let down_edge = pick(0x53575b, 0xb6b6b6);
            row = row.child(
                div().flex_none().px(px(8.0)).child(
                    div()
                        .id(ElementId::NamedInteger(
                            format!("searchSuggestion_{index}").into(),
                            n as u64,
                        ))
                        .px(px(16.0))
                        .py(px(5.0))
                        .rounded(px(16.0))
                        .border_1()
                        .border_color(pick(0x3c4043, 0xd2d2d2))
                        .bg(pick(0x2c2c2c, 0xffffff))
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(down).border_color(down_edge))
                        .cursor_pointer()
                        .font_family("Roboto")
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .whitespace_nowrap()
                        .text_color(pick(0xffffff, 0x5e5e5e))
                        .child(SharedString::from(chip.text))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.controller.open_link(&url);
                        })),
                ),
            );
        }
        Some(
            div()
                .id(("searchSuggestions", index))
                .w_full()
                .h(px(48.0))
                .pl(px(12.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .rounded(px(8.0))
                .bg(surface)
                .border_1()
                .border_color(edge)
                .when(!logo.is_empty(), |d| {
                    d.child(
                        img(Arc::new(Image::from_bytes(
                            ImageFormat::Svg,
                            logo.as_bytes().to_vec(),
                        )))
                        .flex_none()
                        .size(px(18.0)),
                    )
                })
                .child(row)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cited_answer_text_places_chips_after_their_spans() {
        let item = json!({
            "text": "Retimed line 2. See the guide.",
            "citations": [
                {"index": 1, "url": "https://a", "start": 0, "end": 15},
                {"index": 2, "url": "https://b", "start": 16, "end": 30}
            ]
        });
        let answer = answer_text(&item, true);
        assert_eq!(
            answer.text,
            "Retimed line 2.\u{a0}1\u{a0} See the guide.\u{a0}2\u{a0}"
        );
        let chip_texts: Vec<&str> = answer
            .chips
            .iter()
            .map(|(r, _)| &answer.text[r.clone()])
            .collect();
        assert_eq!(chip_texts, ["\u{a0}1\u{a0}", "\u{a0}2\u{a0}"]);
        assert_eq!(answer.chip_at(answer.chips[1].0.start + 1), Some(2));
        assert_eq!(answer_text(&json!({"text": "Hi"}), true).text, "Hi ▍");
    }
}
