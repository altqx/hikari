use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window,
    div, point, prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::catalogue_section_of;
use hikari_shell::controls::{ControlColours, LinkButton, rgba};
use hikari_shell::{InlineBarParts, InlineBarSeverity, SettingsPageId, SettingsTab, inline_bar};

use crate::panel::SettingsPanelView;
use crate::qt_page::{HEADING_TEXT, line_of};
use crate::sidebar::{SidebarEntryKind, parent_page_of};

const CONTENT_X: f32 = 24.0;
const CONTENT_TOP: f32 = 12.0;
const CONTENT_BOTTOM: f32 = 36.0;
const HEADING_TOP: f32 = 12.0;
const PAGE_GAP: f32 = 24.0;
const ROW_GAP: f32 = 12.0;
const FOLLOW_SLACK: f32 = 8.0;
const SHORTCUTS_ROOM_BELOW: f32 = 96.0;
const SHORTCUT_RESULTS: usize = 5;
pub(crate) const SHORTCUTS_PAGE: &str = "hotkeys";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    Page(String),
    Section(String),
    Row(String),
}

/// What the column drew last, where it is scrolled and where it should go next.
#[derive(Default)]
pub(crate) struct ColumnScroll {
    handle: ScrollHandle,
    drawn: Vec<Option<Anchor>>,
    followed: Pixels,
    target: Option<Anchor>,
    landed: bool,
    pub(crate) row_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl ColumnScroll {
    pub(crate) fn go_to(&mut self, target: Anchor) {
        self.row_bounds.set(None);
        self.target = Some(target);
    }

    pub(crate) fn wanted_row(&self) -> Option<&str> {
        match &self.target {
            Some(Anchor::Row(setting)) => Some(setting),
            _ => None,
        }
    }

    fn top_of(&self, anchor: &Anchor) -> Option<Pixels> {
        let index = self
            .drawn
            .iter()
            .position(|drawn| drawn.as_ref() == Some(anchor))?;
        let above = match anchor {
            Anchor::Page(_) => CONTENT_TOP + HEADING_TOP,
            Anchor::Section(_) | Anchor::Row(_) => CONTENT_TOP,
        };
        let item = self.handle.bounds_for_item(index)?;
        Some(item.top() - self.handle.bounds().top() - px(above))
    }

    fn scroll_top_for(&self, target: &Anchor) -> Option<Pixels> {
        let setting = match target {
            Anchor::Page(_) => return self.top_of(target),
            Anchor::Section(section) => {
                let page = Anchor::Page(parent_page_of(section).to_owned());
                return self.top_of(target).or_else(|| self.top_of(&page));
            }
            Anchor::Row(setting) => setting,
        };
        let view = self.handle.bounds();
        self.row_bounds
            .get()
            .map(|row| row.top() - self.handle.offset().y - view.top() - view.size.height / 3.0)
            .or_else(|| {
                let section = catalogue_section_of(setting).to_owned();
                self.scroll_top_for(&Anchor::Section(section))
            })
    }

    /// Scrolls to the target and returns it.
    fn settle(&mut self) -> Option<Anchor> {
        self.landed = true;
        let target = self.target.take()?;
        if let Some(top) = self.scroll_top_for(&target) {
            let top = top.min(self.handle.max_offset().y).max(px(0.0));
            self.handle.set_offset(point(self.handle.offset().x, -top));
            self.followed = -top;
        }
        Some(target)
    }

    /// The page and section at the top of the view, when it was scrolled since the last call.
    fn scrolled_to(&mut self) -> Option<(String, Option<String>)> {
        let offset = self.handle.offset().y;
        if self.target.is_some() || offset == self.followed {
            return None;
        }
        self.followed = offset;
        let top = self.handle.bounds().top() - offset + px(CONTENT_TOP + FOLLOW_SLACK);
        let mut at = None;
        for (index, drawn) in self.drawn.iter().enumerate() {
            let above = self
                .handle
                .bounds_for_item(index)
                .is_some_and(|item| item.top() <= top);
            match drawn {
                Some(Anchor::Section(section)) if above => {
                    at = Some((parent_page_of(section).to_owned(), Some(section.clone())));
                }
                Some(Anchor::Page(page)) if above && !self.has_sections(index) => {
                    at = Some((page.clone(), None));
                }
                _ => {}
            }
        }
        at
    }

    fn has_sections(&self, page: usize) -> bool {
        matches!(self.drawn.get(page + 1), Some(Some(Anchor::Section(_))))
    }
}

#[derive(Default)]
struct Column {
    anchors: Vec<Option<Anchor>>,
    children: Vec<AnyElement>,
}

impl Column {
    fn push(&mut self, anchor: Option<Anchor>, child: impl IntoElement) {
        self.anchors.push(anchor);
        self.children.push(child.into_any_element());
    }
}

impl SettingsPanelView {
    /// Marks the page and section scrolled to in the page list, as qt-final's `followScroll` does.
    pub(crate) fn follow_scroll(&mut self, cx: &mut Context<Self>) {
        let Some((page, section)) = self.column.scrolled_to() else {
            return;
        };
        let turned = self.active_page != page;
        self.active_page = page;
        self.active_section = section;
        if turned && self.tab(cx) == SettingsTab::Yours {
            let panel = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = panel.update(cx, |this, cx| {
                    let page = this.active_page.clone();
                    this.persist_active_page(&page, cx);
                });
            });
        }
    }

    pub(crate) fn render_column(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        self.load_style_choices(cx);
        let mut column = Column::default();
        if let Some(problem) = self.render_file_problem(window, cx) {
            column.push(None, problem);
        }
        if let Some(text) = self.landing_note.clone() {
            let close = cx.listener(|this, _: &ClickEvent, _, cx| {
                this.landing_note = None;
                cx.notify();
            });
            let note = InlineBarParts {
                severity: InlineBarSeverity::Info,
                icon_role: None,
                text,
                actions: Vec::new(),
                on_close: Some(Box::new(close)),
            };
            column.push(None, inline_bar("settings-landing-note", note, window, cx));
        }
        if let Some(text) = self.no_results(cx) {
            column.push(None, div().text_color(rgba(c.muted)).child(text));
        }
        let project = (self.tab(cx) == SettingsTab::Project)
            .then(|| self.render_project_column(window, cx))
            .flatten();
        if let Some(pages) = project {
            for (anchor, content) in pages {
                column.push(anchor, content);
            }
        } else {
            for entry in self.sidebar_entries(cx) {
                if let SidebarEntryKind::Page { page_id, .. } = entry.kind {
                    self.push_page(&mut column, page_id, entry.label, window, cx);
                }
            }
            if let Some(results) = self.shortcut_results(window, cx) {
                column.push(None, results);
            }
        }
        self.column.drawn = column.anchors;
        if self.column.handle.bounds().size.height == px(0.0) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else if self.column.target.is_some() {
            cx.on_next_frame(window, |this, window, cx| {
                if let Some(Anchor::Row(setting)) = this.column.settle() {
                    this.land_on_row(&setting, window, cx);
                }
                cx.notify();
            });
        }
        let rows = div()
            .id("settings-rows")
            .track_scroll(&self.column.handle)
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .px(px(CONTENT_X))
            .pt(px(CONTENT_TOP))
            .pb(px(CONTENT_BOTTOM))
            .gap(px(ROW_GAP))
            .when(!self.column.landed && self.column.target.is_some(), |el| {
                el.opacity(0.0)
            })
            .children(column.children);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgba(c.panel))
            .child(rows)
            .into_any_element()
    }

    fn push_page(
        &mut self,
        column: &mut Column,
        page: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let c = ControlColours::active(cx);
        let gap = if column.children.is_empty() {
            0.0
        } else {
            PAGE_GAP - ROW_GAP
        };
        let heading = div()
            .mt(px(gap + HEADING_TOP))
            .text_size(px(HEADING_TEXT))
            .line_height(line_of(HEADING_TEXT, cx))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgba(c.text))
            .child(title);
        column.push(Some(Anchor::Page(page.clone())), heading);
        let registered = SettingsPageId::new(page.clone());
        if let Some(view) = self.ensure_external_view(&registered, window, cx) {
            column.push(None, view);
        } else if page == SHORTCUTS_PAGE {
            let shortcuts = self.shortcuts_page(window, cx);
            let room = self.column.handle.bounds().size.height;
            shortcuts.update(cx, |page, _| {
                page.set_height(room - px(SHORTCUTS_ROOM_BELOW));
            });
            column.push(None, shortcuts);
        } else {
            for (index, (section, rows)) in self.page_sections(&page, cx).into_iter().enumerate() {
                let content = self.render_section(index, section, rows, window, cx);
                column.push(Some(Anchor::Section(section.to_owned())), content);
            }
        }
    }

    pub(crate) fn no_results(&self, cx: &gpui::App) -> Option<String> {
        let found = self.search_result().filter(|found| found.count == 0)?;
        let i18n = self.i18n.read(cx);
        let query = self.search_query().trim();
        if found.modified && query.replace("@modified", "").trim().is_empty() {
            return Some(i18n.get("options-nothing-is-changed-here").into_owned());
        }
        let mut args = FluentArgs::new();
        args.set("arg1", query.to_owned());
        Some(i18n.format("options-no-settings-match", &args))
    }

    fn shortcut_results(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let words: Vec<&str> = self
            .search_query()
            .split_whitespace()
            .filter(|word| !word.starts_with('@'))
            .collect();
        if words.is_empty() {
            return None;
        }
        let words = words.join(" ");
        let matches = self.shortcuts_page(window, cx).read(cx).matching(&words);
        if matches.is_empty() {
            return None;
        }
        let c = ControlColours::active(cx);
        let mut args = FluentArgs::new();
        args.set("count", matches.len() as i64);
        let show_all = self
            .i18n
            .read(cx)
            .format("options-show-all-shortcuts", &args);
        let rows = matches
            .into_iter()
            .take(SHORTCUT_RESULTS)
            .map(|(name, key)| {
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(name))
                    .child(div().text_color(rgba(c.muted)).children(key))
            });
        Some(
            div()
                .mt(px(PAGE_GAP - ROW_GAP))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(self.tr("options-shortcuts", cx)),
                )
                .children(rows)
                .child(
                    div().flex().child(
                        LinkButton::new("settings-all-shortcuts", show_all)
                            .icon("hotkeys")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.show_shortcuts_for(&words, window, cx);
                            })),
                    ),
                )
                .into_any_element(),
        )
    }

    fn show_shortcuts_for(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_search("", cx);
        self.shortcuts_page(window, cx)
            .update(cx, |page, cx| page.show_search(words, window, cx));
        self.select_page(SHORTCUTS_PAGE, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext, size};
    use hikari_settings::{Defaults, WindowId, ids};
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn page_list_and_rows_stay_together(cx: &mut TestAppContext) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let shown = settings.clone();
        let (panel, cx) = cx.add_window_view(move |_, cx| SettingsPanelView::new(shown, i18n, cx));
        cx.simulate_resize(size(px(960.0), px(500.0)));
        cx.run_until_parked();

        let zoom = Anchor::Section("video.view".to_owned());
        panel.update(cx, |panel, cx| panel.select_section("video.view", cx));
        cx.run_until_parked();
        panel.update(cx, |panel, cx| {
            panel.column.go_to(zoom.clone());
            panel.column.settle();
            let top = panel.column.top_of(&zoom).expect("drawn");
            assert!(top > px(0.0));
            assert_eq!(panel.column.handle.offset().y, -top);
            cx.notify();
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.active_section(), Some("video.view"));
        });

        panel.update(cx, |panel, cx| {
            let playback = Anchor::Section("audio.playback".to_owned());
            let top = panel.column.top_of(&playback).expect("drawn");
            panel.column.handle.set_offset(point(px(0.0), -top));
            cx.notify();
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, cx| {
            assert_eq!(panel.active_section(), Some("audio.playback"));
            assert_eq!(panel.active_page(), "audio");
            let saved = settings
                .read(cx)
                .text(ids::WORKSPACE_SETTINGS_PAGE, WindowId::YOURS);
            assert_eq!(saved, "audio");
        });
    }
}
