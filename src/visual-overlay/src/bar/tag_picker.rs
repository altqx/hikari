use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Focusable as _, KeyDownEvent,
    MouseDownEvent, Render, ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::TextField;
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::ToolOption;

use crate::views::{entry_text, translate};
use crate::widgets::{BoundsCell, Palette, icon};

const ROW: f32 = 24.0;

pub(super) enum TagPicked {
    Tag(usize),
    EditTags,
    Nothing,
}

#[derive(Debug, PartialEq)]
enum Row {
    Section {
        name: String,
        count: usize,
        open: bool,
        folds: bool,
    },
    Tag(usize),
}

pub(super) struct TagPicker {
    tags: ToolOption,
    button: BoundsCell,
    search: Entity<InputState>,
    highlighted: Option<usize>,
    more_open: bool,
    scroll: ScrollHandle,
    _typed: Subscription,
}

impl EventEmitter<TagPicked> for TagPicker {}

fn current(tags: &ToolOption) -> Option<usize> {
    usize::try_from(tags.index)
        .ok()
        .filter(|&index| index < tags.choices.len())
}

fn matching(tags: &ToolOption, query: &str) -> Vec<Row> {
    let plain = |text: &str| text.strip_prefix('\\').unwrap_or(text).to_lowercase();
    let query = plain(query.trim());
    let found = |index: usize| {
        let note = tags.notes.get(index).map_or("", String::as_str);
        tags.choices[index].to_lowercase().contains(&query) || plain(note).contains(&query)
    };
    (0..tags.choices.len())
        .filter(|&index| found(index))
        .map(Row::Tag)
        .collect()
}

fn in_sections(tags: &ToolOption, more_open: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for (section, name) in (0..).zip(&tags.section_names) {
        let members: Vec<usize> = (0..tags.choices.len())
            .filter(|&index| tags.sections.get(index).copied().unwrap_or(0) == section)
            .collect();
        if members.is_empty() {
            continue;
        }
        let folds = name == "More";
        let open =
            !folds || more_open || current(tags).is_some_and(|index| members.contains(&index));
        rows.push(Row::Section {
            name: name.clone(),
            count: members.len(),
            open,
            folds,
        });
        if open {
            rows.extend(members.into_iter().map(Row::Tag));
        }
    }
    rows
}

fn tags_in(rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .filter_map(|row| match row {
            Row::Tag(index) => Some(*index),
            Row::Section { .. } => None,
        })
        .collect()
}

fn next_tag(shown: &[usize], from: Option<usize>, by: isize) -> Option<usize> {
    let last = shown.len().checked_sub(1)?;
    let at = shown.iter().position(|&tag| Some(tag) == from);
    let next = at.map_or(0, |at| at.saturating_add_signed(by).min(last));
    Some(shown[next])
}

impl TagPicker {
    pub(super) fn new(
        tags: ToolOption,
        button: BoundsCell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = translate(cx, "visual-tools-search-tags");
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let typed = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.highlighted = if this.query(cx).is_empty() {
                    current(&this.tags)
                } else {
                    this.shown_tags(cx).first().copied()
                };
                cx.notify();
            }
        });
        window.focus(&search.focus_handle(cx), cx);
        Self {
            highlighted: current(&tags),
            tags,
            button,
            search,
            more_open: false,
            scroll: ScrollHandle::new(),
            _typed: typed,
        }
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        let query = self.query(cx);
        if query.is_empty() {
            in_sections(&self.tags, self.more_open)
        } else {
            matching(&self.tags, &query)
        }
    }

    fn shown_tags(&self, cx: &App) -> Vec<usize> {
        tags_in(&self.rows(cx))
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        self.highlighted = next_tag(&tags_in(&rows), self.highlighted, by);
        if let Some(row) = rows
            .iter()
            .position(|row| matches!(row, Row::Tag(index) if Some(*index) == self.highlighted))
        {
            self.scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    fn take(&self, cx: &mut Context<Self>) {
        let shown = self.shown_tags(cx);
        let picked = self
            .highlighted
            .filter(|index| shown.contains(index))
            .or(shown.first().copied());
        cx.emit(picked.map_or(TagPicked::Nothing, TagPicked::Tag));
    }

    fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            "enter" => self.take(cx),
            "escape" => cx.emit(TagPicked::Nothing),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn section_row(
        &self,
        (name, count, open, folds): (&str, usize, bool, bool),
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(SharedString::from(format!("visual-tag-section-{name}")))
            .h(px(ROW))
            .flex_none()
            .ps_for(p.dir, px(8.0))
            .pe_for(p.dir, px(10.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(6.0))
            .text_color(p.muted)
            .child(div().w(px(14.0)).child(match (open, p.dir) {
                (true, _) => "▾",
                (false, LayoutDirection::Ltr) => "▸",
                (false, LayoutDirection::Rtl) => "◂",
            }))
            .child(
                div()
                    .flex_1()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(SharedString::from(entry_text(name, cx))),
            )
            .when(!open, |row| {
                row.child(SharedString::from(count.to_string()))
            })
            .when(folds, |row| {
                row.on_click(cx.listener(|this, _, _, cx| {
                    this.more_open = !this.more_open;
                    cx.notify();
                }))
            })
            .into_any_element()
    }

    fn tag_row(&self, index: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let lit = self.highlighted == Some(index);
        let chosen = current(&self.tags) == Some(index);
        let name = SharedString::from(self.tags.choices[index].clone());
        let note = self.tags.notes.get(index).cloned().unwrap_or_default();
        let select = p.select;
        div()
            .id(("visual-tag-entry", index))
            .role(gpui::accesskit::Role::ListItem)
            .aria_label(name.clone())
            .h(px(ROW))
            .flex_none()
            .mx(px(2.0))
            .ps_for(p.dir, px(6.0))
            .pe_for(p.dir, px(8.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(6.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(lit, |row| row.bg(select).border_color(p.accent))
            .hover(move |row| row.bg(select))
            .child(div().w(px(14.0)).when(chosen, |mark| mark.child("✓")))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(
                div()
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .text_color(p.muted)
                    .child(SharedString::from(note)),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(TagPicked::Tag(index))))
            .into_any_element()
    }
}

impl Render for TagPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let mut list = div()
            .id("visual-tag-picker-rows")
            .flex()
            .flex_col()
            .max_h(px(ROW * 14.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for row in self.rows(cx) {
            list = list.child(match row {
                Row::Section {
                    name,
                    count,
                    open,
                    folds,
                } => self.section_row((name.as_str(), count, open, folds), &p, cx),
                Row::Tag(index) => self.tag_row(index, &p, cx),
            });
        }
        let separator = || div().h(px(1.0)).bg(p.line);
        let select = p.select;
        let edit_text = translate(cx, "visual-tools-edit-tags-cf44bd47");
        div()
            .id("visual-tag-picker")
            .text_align_for(p.dir)
            .occlude()
            .child(hikari_shell::covers_web_views())
            .w(px(268.0))
            .p(px(4.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(p.panel)
            .border_1()
            .border_color(p.line)
            .shadow_md()
            .text_color(p.text)
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(|this, press: &MouseDownEvent, _, cx| {
                if !this.button.get().contains(&press.position) {
                    cx.emit(TagPicked::Nothing);
                }
            }))
            .child(
                div().m(px(5.0)).child(
                    TextField::new("visual-tag-picker-search", &self.search)
                        .aria_label(translate(cx, "visual-tools-search-tags")),
                ),
            )
            .child(separator())
            .child(list)
            .child(separator())
            .child(
                div()
                    .id("visual-tag-picker-edit")
                    .m(px(2.0))
                    .h(px(ROW))
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(2.0))
                    .hover(move |row| row.bg(select))
                    .role(gpui::accesskit::Role::MenuItem)
                    .aria_label(edit_text.clone())
                    .child(
                        div()
                            .ms_for(p.dir, px(4.0))
                            .w(px(16.0))
                            .flex_shrink_0()
                            .children(icon("tag-edit", 16.0, p.roles.text(), window, cx)),
                    )
                    .child(div().flex_1().child(edit_text))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TagPicked::EditTags))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_skip_the_tags_of_a_closed_section_and_a_search_finds_them() {
        let texts = |texts: [&str; 3]| texts.map(str::to_owned).to_vec();
        let tags = ToolOption {
            choices: texts(["Border", "Border width", "My blur"]),
            notes: texts(["\\bord", "\\xbord", "\\blur"]),
            sections: vec![0, 1, 2],
            section_names: texts(["Common", "More", "Your tags"]),
            index: 0,
            ..ToolOption::default()
        };
        let closed = tags_in(&in_sections(&tags, false));
        assert_eq!(next_tag(&closed, Some(0), 1), Some(2));
        assert_eq!(next_tag(&closed, Some(2), 1), Some(2));
        assert_eq!(tags_in(&matching(&tags, "\\XB")), [1]);
        assert_eq!(tags_in(&matching(&tags, "bor")), [0, 1]);
    }
}
